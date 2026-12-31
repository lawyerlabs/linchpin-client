//! Apps that a firm downloads separately from the release. The contract is
//! `linchpin/contracts/firm-apps/app-package-v1.md`.
//!
//! Each app is its own Compose project, which this module writes. Nothing in a package can select a
//! folder, a network, a port or a right. The guided setup made the settings of each app, so an
//! installation changes nothing in Linchpin and restarts none of its services.
//!
//! An installation stops the app and the apps that need it, and copies their data. If a step fails, it
//! restores all of them together. It never deletes a data folder.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::Ipv4Addr,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use linchpin_app_package::{
    Archive, Connection, MAX_ENVELOPE_BYTES, Package, PackageId,
    download::{Licence, Refused, agent, fetch, offer},
    hex,
};
use rustix::fs::OFlags;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use super::{COPY, Container, DISCARD, Data, Error, HEALTH, Place, Project, RESTORE, SAVE, START, Stack, image, replace};
use crate::{prepare::PullError, release::VerifiedRelease};

mod egress;
#[cfg(test)]
pub(super) mod tests;

/// The folder of the records, in `.release`. It also has the generated Compose files.
const RECORDS: &str = "apps";
const INSTALLED: &str = "installed.json";
const COMPOSE: &str = "compose.json";
const GATE: &str = "gate.conf";
const EGRESS_GATE: &str = "egress.conf";
const EGRESS_HOSTS: &str = "egress-hosts";
/// The highest revision that this computer accepted. It stays after a removal.
const REVISION: &str = "revision";
/// It exists only while a change is not complete.
const PENDING: &str = "pending.json";
const INCOMING: &str = "incoming.tar";
/// The copy step refuses this name, so that it never copies the key of the saved plugin keys.
const VAULT_KEY: &str = "plugin-vault.key";
/// In the stack folder: the settings and the data of each app, which the guided setup makes.
const FOLDERS: &str = "data/apps";
/// In the stack folder: the app manifests that the plugin service reads.
const MANIFESTS: &str = "data/app-packages";
/// The Compose names in `compose.desktop.yaml`.
const NETWORK: &str = "finance";
const MAIN_GATE: &str = "app-gate";
/// The places of the network, after its first address. Docker has the first one.
const LINCHPIN: u32 = 2;
const LOOPBACK: &str = "127.0.0.2";
const REMOVE: Duration = Duration::from_secs(60);
/// The copy step reads all data two times, and has 30 minutes.
const MAX_DATA_BYTES: u64 = 50 * 1024 * 1024 * 1024;

/// The place of an app in the network.
fn place(app: PackageId) -> u32 {
    match app {
        PackageId::Finance => 3,
        PackageId::Register => 4,
        PackageId::Assistant => 5,
        PackageId::Time => 7,
        PackageId::Draft => 8,
    }
}

/// Apps that must stop and recover with a changed dependency.
fn users(app: PackageId) -> &'static [PackageId] {
    match app {
        PackageId::Register => &[PackageId::Finance, PackageId::Time],
        PackageId::Finance | PackageId::Time | PackageId::Assistant | PackageId::Draft => &[],
    }
}

/// Where the apps join Linchpin.
struct Host {
    /// The Compose project of Linchpin.
    project: String,
    /// The Docker name of the network.
    network: String,
    first: Ipv4Addr,
    /// The pinned image of the network gates.
    gate: String,
    assistant_relay: bool,
    time_relay: bool,
    draft_relay: bool,
    legacy_network: bool,
}

/// What a person approved.
#[derive(Clone, Copy)]
pub enum Approved<'a> {
    /// The title of the app. The person made the download folder, so its other packages are also approved.
    Title(&'a str),
    /// The SHA-256 of the file of the app, and of each file that it needs.
    Files { app: &'a str, needs: &'a [String] },
}

/// A change that is not complete.
#[derive(Deserialize, Serialize)]
struct Pending {
    app: String,
    /// The digest of the new package. If it is the installed one, only the end of the change is absent.
    package: String,
    /// The data that was copied. Without it, the data did not change.
    copied: Option<Data>,
}

/// Download an app and the packages that it needs, with the licence of this installation.
pub fn download(stack: &Path, folder: &Path, app: PackageId) -> Result<Package, Error> {
    #[derive(Deserialize)]
    struct Settings {
        licence: Option<Authority>,
    }
    #[derive(Deserialize)]
    struct Authority {
        origin: String,
        deployment_id: String,
    }
    let absent = Error::Package("the stack is not connected to the licensing service");
    let settings = stack.join("data/app-config");
    let connection = read_json::<Settings>(&settings.join("app.json")).and_then(|settings| settings.licence).ok_or(absent)?;
    let credential = Zeroizing::new(fs::read_to_string(settings.join("licence.credential")).map_err(|_| Error::Storage)?);
    let agent = agent();
    let origin = connection.origin.trim_end_matches('/');
    let licence = Licence { origin, deployment: &connection.deployment_id, credential: credential.trim() };
    let refused = |refused| {
        Error::Package(match refused {
            Refused::Licence => "this firm has no active licence for it",
            Refused::Absent => "the licensing service does not have it",
            Refused::RateLimited => "there were too many requests. Wait one minute",
            Refused::Unavailable => "the licensing service is not available",
            Refused::Package => "the download is not correct",
            Refused::Storage => "the download folder cannot be written",
        })
    };
    let offer = offer(&agent, &licence, app).map_err(refused)?;
    fs::create_dir_all(folder).map_err(|_| Error::Storage)?;
    // A container can put a link in the folders of the stack.
    let place = |path: &Path| path.canonicalize().map_err(|_| Error::Storage);
    if place(folder)?.starts_with(place(stack)?) {
        return Err(Error::Package("the download folder is in the stack folder. Use another one"));
    }
    fetch(&agent, origin, &offer, folder, |_| ()).map_err(refused)?;
    offer.app().cloned().ok_or(Error::Archive)
}

/// Read a package in a download folder without any change, so that a person can approve it.
pub fn preview(folder: &Path, app: PackageId) -> Result<Package, Error> {
    read_package(&folder.join(format!("{}.json", app.name())), linchpin_app_package::verify).map(|(_, package)| package)
}

impl Stack {
    /// The installed apps. The Register is first.
    pub fn apps(&self) -> Result<Vec<Package>, Error> {
        PackageId::ALL.into_iter().filter_map(|app| self.installed_app(app).transpose()).collect()
    }

    /// Install an app from a download folder, or replace the installed version. If the app needs a
    /// Register that is absent or too old, the Register in the folder is installed first.
    ///
    /// It accepts only the packages that a person approved.
    pub fn install_app(&self, folder: &Path, app: PackageId, approved: Approved<'_>) -> Result<(), Error> {
        let _lock = self.lock()?;
        let (release, host) = self.app_host()?;
        host.check_relay(app)?;
        if app == PackageId::Assistant {
            egress::Egress::read(&self.directory)?;
        }
        let (envelope, package) = self.accept(folder, app)?;
        if !match approved {
            Approved::Title(title) => package.title() == title,
            Approved::Files { app, .. } => linchpin_app_package::sha256_hex(&envelope) == app,
        } {
            return Err(Error::NotApproved);
        }
        let mut wanted = vec![];
        for (other, lowest) in &package.requires {
            if self.installed_app(*other)?.is_none_or(|installed| installed.revision < *lowest) {
                let (envelope, package) = self.accept(folder, *other)?;
                if package.revision < *lowest {
                    return Err(Error::Package("the package that it needs is too old"));
                }
                if matches!(approved, Approved::Files { needs, .. } if !needs.contains(&linchpin_app_package::sha256_hex(&envelope))) {
                    return Err(Error::NotApproved);
                }
                wanted.push((envelope, package));
            }
        }
        let added: Vec<_> = wanted.iter().filter(|(_, package)| !self.record_of(package.id).exists()).map(|(_, package)| package.id).collect();
        wanted.push((envelope, package));
        // An app that somebody took over could leave data that stops each update.
        for (_, package) in &wanted {
            check_data(&self.app_data(&host, package.id)?)?;
        }
        // Load each image before a service stops.
        for (_, package) in &wanted {
            self.load(folder, package)?;
        }
        for (envelope, package) in &wanted {
            if let Err(error) = self.change_app(&release, &host, envelope, package) {
                if error == Error::App {
                    for app in added.iter().filter(|added| **added != package.id) {
                        self.take_out(&host, *app)?;
                    }
                }
                return Err(error);
            }
        }
        Ok(())
    }

    /// Stop an app and remove its containers. Its data stays. The Register also goes, if no app needs it.
    pub fn remove_app(&self, app: PackageId) -> Result<(), Error> {
        let _lock = self.lock()?;
        let (_, host) = self.app_host()?;
        if self.installed_app(app)?.is_none() {
            return Err(Error::Package("this app is not installed"));
        }
        if self.installed_users(app)?.next().is_some() {
            return Err(Error::Package("another installed app needs this app"));
        }
        self.take_out(&host, app)?;
        for other in PackageId::ALL.into_iter().filter(|other| users(*other).contains(&app)) {
            if self.installed_app(other)?.is_some() && self.installed_users(other)?.next().is_none() {
                self.take_out(&host, other)?;
            }
        }
        Ok(())
    }

    pub(super) fn app_change_is_pending(&self) -> bool {
        self.app_records().join(PENDING).exists()
    }

    /// Return each app to the version and the data from before a change that was interrupted.
    pub(super) fn recover_apps(&self, release: &VerifiedRelease) -> Result<(), Error> {
        if !self.app_change_is_pending() {
            return Ok(());
        }
        let pending: Pending = read_json(&self.app_records().join(PENDING)).ok_or(Error::Interrupted)?;
        let app = PackageId::parse(&pending.app).ok_or(Error::Interrupted)?;
        let host = self.find_host(&self.project(release)?)?;
        let complete = fs::read(self.record_of(app)).is_ok_and(|installed| linchpin_app_package::sha256_hex(&installed) == pending.package);
        if complete { self.finish_change(release, pending.copied.as_ref()) } else { self.undo_change(release, &host, app, &pending) }
    }

    /// Start the installed apps, after Linchpin.
    pub(super) fn start_apps(&self, release: &VerifiedRelease) -> Result<(), Error> {
        let packages = self.apps()?;
        if packages.is_empty() {
            return Ok(());
        }
        // A new release may move the private network. Refresh every gate before restarting its app.
        let host = self.find_host(&self.project(release)?)?;
        for package in packages {
            self.write_project(&host, &package)?;
            self.start_app(&package).map_err(|_| Error::AppUnhealthy)?;
        }
        Ok(())
    }

    /// Stop the installed apps, before Linchpin. An app stops before the app that it needs.
    pub(super) fn stop_apps(&self, release: &VerifiedRelease) -> Result<(), Error> {
        let packages = self.apps()?;
        if packages.is_empty() {
            return Ok(());
        }
        // Detach the old app projects so Compose can replace the /29 network. Keep their images and data.
        let host = self.find_host(&self.project(release)?)?;
        let arguments: &[&str] = if host.legacy_network { &["down", "--remove-orphans"] } else { &["stop"] };
        for package in packages.iter().rev() {
            self.compose_app(package.id, arguments, START).map_err(|_| Error::Stack("Docker could not stop an app"))?;
        }
        Ok(())
    }

    pub(super) fn check_apps(&self) -> Result<(), Error> {
        for package in self.apps()? {
            if self.app_is_healthy(&package) != Ok(true) {
                return Err(Error::AppUnhealthy);
            }
        }
        Ok(())
    }

    /// Each installed app must work with this Linchpin release.
    pub(super) fn apps_fit(&self) -> Result<(), Error> {
        let fit = self.apps()?.iter().all(|package| package.host_contract == linchpin_app_package::HOST_CONTRACT);
        if fit { Ok(()) } else { Err(Error::Package("an installed app needs another Linchpin release. First update the app")) }
    }

    /// The installed release, if it is healthy, and the place of the apps in it.
    fn app_host(&self) -> Result<(VerifiedRelease, Host), Error> {
        let release = self.settled()?;
        // A root process would make files that the apps cannot read.
        let ours = |folder: &&str| fs::metadata(self.directory.join(folder)).is_ok_and(|folder| folder.uid() == rustix::process::geteuid().as_raw());
        if ![FOLDERS, MANIFESTS].iter().all(ours) {
            return Err(Error::Package("run the guided setup again, and run this tool as the owner of the stack folder"));
        }
        let host = self.find_host(&self.project(&release)?)?;
        if self.healthy(&release, std::time::Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        Ok((release, host))
    }

    fn find_host(&self, project: &Project) -> Result<Host, Error> {
        let absent = Error::Package("the stack files have no network for apps");
        let network = project.fixed.pointer(&format!("/networks/{NETWORK}")).ok_or(absent)?;
        let text = |path: &str| network.pointer(path).and_then(Value::as_str);
        let host = || {
            let (subnet, prefix) = text("/ipam/config/0/subnet")?.split_once('/')?;
            let first: Ipv4Addr = subnet.parse().ok()?;
            let size = match prefix {
                "28" => 16,
                "29" => 8, // Earlier releases have room for Finance and Assistant only.
                _ => return None,
            };
            if !first.to_bits().is_multiple_of(size) {
                return None;
            }
            let relay = |app, variable| {
                let address = Ipv4Addr::from(first.to_bits() + place(app)).to_string();
                text("/driver_opts/com.docker.network.bridge.gateway_mode_ipv4") == Some("isolated")
                    && project.fixed.pointer(variable).and_then(Value::as_str) == Some(&address)
            };
            let assistant_relay = relay(PackageId::Assistant, "/services/app-gate/environment/ASSISTANT_ADDRESS");
            let time_relay = size == 16 && relay(PackageId::Time, "/services/app-gate/environment/TIME_ADDRESS");
            let gate = project.services.get(MAIN_GATE)?.image.clone()?;
            // Without this, an app could reach the internet.
            let internal = network.get("internal")?.as_bool()?;
            internal.then_some(Host {
                project: project.name.clone(),
                network: text("/name")?.to_owned(),
                first,
                gate,
                assistant_relay,
                time_relay,
                draft_relay: size == 16
                    && !project.services.contains_key("draft")
                    && relay(PackageId::Draft, "/services/app-gate/environment/DRAFT_ADDRESS"),
                legacy_network: size == 8,
            })
        };
        host().ok_or(Error::Package("the network for apps in the stack files is not correct"))
    }

    fn installed_app(&self, app: PackageId) -> Result<Option<Package>, Error> {
        let path = self.record_of(app);
        if !path.try_exists().map_err(|_| Error::Storage)? {
            return Ok(None);
        }
        read_package(&path, linchpin_app_package::read_accepted).map(|(_, package)| Some(package))
    }

    fn installed_users(&self, app: PackageId) -> Result<impl Iterator<Item = Package>, Error> {
        let users: Vec<_> = users(app).iter().filter_map(|user| self.installed_app(*user).transpose()).collect::<Result<_, _>>()?;
        Ok(users.into_iter())
    }

    /// Read a package from the download folder. It must be newer than each one that was accepted here,
    /// or the last accepted one.
    fn accept(&self, folder: &Path, app: PackageId) -> Result<(Vec<u8>, Package), Error> {
        let (envelope, package) = read_package(&folder.join(format!("{}.json", app.name())), self.verify_package)?;
        if package.id != app {
            return Err(Error::Package("the file has another package"));
        }
        if !package.can_install() {
            return Err(Error::Package("the package is withdrawn, or it needs another Linchpin release"));
        }
        let floor = match fs::read_to_string(self.app_folder(app).join(REVISION)) {
            Ok(text) => text.trim().parse().map_err(|_| Error::Storage)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(_) => return Err(Error::Storage),
        };
        if package.revision < floor {
            return Err(Error::Package("the package is older than the last accepted one"));
        }
        if self.installed_app(app)?.is_some_and(|installed| installed.revision == package.revision) {
            return Err(Error::Package("this version is already installed"));
        }
        Ok((envelope, package))
    }

    /// Load the image of a package, if Docker does not have it. The archive is copied first, so that
    /// nobody can change it after the check.
    fn load(&self, folder: &Path, package: &Package) -> Result<(), Error> {
        if self.has_image(&package.service.image) {
            return Ok(());
        }
        make_folder(&self.app_records())?;
        let copy = self.app_records().join(INCOMING);
        let archive = &package.service.archive;
        let copied = copy_archive(&folder.join(format!("{}.tar", archive.sha256)), &copy, archive);
        let loaded = copied.and_then(|()| {
            let mut command = self.image_command();
            command.args(["load", "--quiet", "--input"]).arg(&copy);
            self.run(command, COPY).map(drop).map_err(|_| Error::Archive)
        });
        let _ = fs::remove_file(&copy);
        loaded?;
        if self.has_image(&package.service.image) { Ok(()) } else { Err(Error::Archive) }
    }

    fn has_image(&self, digest: &str) -> bool {
        #[derive(Deserialize)]
        struct Found {
            #[serde(rename = "Id")]
            id: String,
            #[serde(rename = "Os")]
            system: String,
            #[serde(rename = "Architecture")]
            processor: String,
        }
        let mut command = self.image_command();
        command.args(["inspect", "--platform", "linux/amd64", "--format", "{{json .}}", digest]);
        let found = self.run(command, HEALTH).ok().and_then(|output| serde_json::from_slice::<Found>(&output).ok());
        found.is_some_and(|found| found.id == digest && found.system == "linux" && found.processor == "amd64")
    }

    /// Replace the installed version of one app, or add the app.
    fn change_app(&self, release: &VerifiedRelease, host: &Host, envelope: &[u8], package: &Package) -> Result<(), Error> {
        make_folder(&self.app_folder(package.id))?;
        let previous = self.installed_app(package.id)?.map(|previous| previous.service.image);
        let mut pending = Pending { app: package.id.id().to_owned(), package: linchpin_app_package::sha256_hex(envelope), copied: None };
        let write = |pending: &Pending| {
            let text = serde_json::to_vec(pending).map_err(|_| Error::Storage)?;
            replace(&self.app_records().join(PENDING), &text)
        };
        write(&pending)?;
        let changed = || -> Result<(), PullError> {
            let failed = |_: Error| PullError;
            self.stop_for_change(package.id)?;
            for folder in &package.service.folders {
                make_folder(&self.state_of(package.id).join(folder)).map_err(failed)?;
            }
            let data = self.app_data(host, package.id).map_err(failed)?;
            self.copy(SAVE, &data, image(release, "auth").ok_or(PullError)?, Place::Apps)?;
            pending.copied = Some(data);
            write(&pending).map_err(failed)?;
            self.write_project(host, package).map_err(failed)?;
            self.start_app(package)?;
            for user in self.installed_users(package.id).map_err(failed)? {
                self.start_app(&user)?;
            }
            self.write_manifest(package).map_err(failed)?;
            let folder = self.app_folder(package.id);
            replace(&folder.join(REVISION), package.revision.to_string().as_bytes()).map_err(failed)?;
            replace(&folder.join(INSTALLED), envelope).map_err(failed)
        }();
        if changed.is_ok() {
            self.finish_change(release, pending.copied.as_ref())?;
            if let Some(previous) = previous.filter(|previous| *previous != package.service.image) {
                self.forget_image(&previous);
            }
            return Ok(());
        }
        self.undo_change(release, host, package.id, &pending).map_err(|_| Error::Interrupted)?;
        Err(Error::App)
    }

    fn finish_change(&self, release: &VerifiedRelease, copied: Option<&Data>) -> Result<(), Error> {
        remove(&self.app_records().join(PENDING))?;
        // The next change also removes an old copy, so a failure here does not change the result.
        if let (Some(copied), Some(image)) = (copied, image(release, "auth")) {
            let _ = self.copy(DISCARD, copied, image, Place::Apps);
        }
        Ok(())
    }

    fn undo_change(&self, release: &VerifiedRelease, host: &Host, app: PackageId, pending: &Pending) -> Result<(), Error> {
        self.stop_for_change(app).map_err(|_| Error::Interrupted)?;
        if let Some(copied) = &pending.copied {
            // RESTORE deletes the content of each folder first.
            if *copied != self.app_data(host, app)? {
                return Err(Error::Stack("its name or data folders are not the same as when the copy was made"));
            }
            self.copy(RESTORE, copied, image(release, "auth").ok_or(Error::Release)?, Place::Apps).map_err(|_| Error::Interrupted)?;
        }
        if let Some(previous) = self.installed_app(app)? {
            self.write_project(host, &previous)?;
            self.write_manifest(&previous)?;
            self.start_app(&previous).map_err(|_| Error::Interrupted)?;
        } else {
            self.remove_manifest(app)?;
            remove(&self.app_folder(app).join(COMPOSE))?;
        }
        for user in self.installed_users(app)? {
            self.start_app(&user).map_err(|_| Error::Interrupted)?;
        }
        self.finish_change(release, pending.copied.as_ref())
    }

    /// Remove the containers of an app, and stop each app that needs it.
    fn stop_for_change(&self, app: PackageId) -> Result<(), PullError> {
        for user in self.installed_users(app).map_err(|_| PullError)? {
            self.compose_app(user.id, &["stop"], START)?;
        }
        self.compose_app(app, &["down", "--remove-orphans"], START).map(drop)
    }

    /// Remove an installed app. If this is interrupted, a second removal completes it.
    fn take_out(&self, host: &Host, app: PackageId) -> Result<(), Error> {
        let image = self.installed_app(app)?.map(|package| package.service.image);
        // Hide the app, but leave the signature so Register refuses closure until Docker confirms removal.
        let manifests = self.directory.join(MANIFESTS).join(app.name());
        remove(&manifests.join("manifest.json"))?;
        self.compose_app(app, &["down", "--remove-orphans"], START).map_err(|_| Error::Stack("Docker could not stop an app"))?;
        remove(&manifests.join("manifest.sig"))?;
        let folder = self.app_folder(app);
        for name in [COMPOSE, GATE, EGRESS_GATE, EGRESS_HOSTS, INSTALLED] {
            remove(&folder.join(name))?;
        }
        if let Some(image) = image.filter(|image| *image != host.gate) {
            self.forget_image(&image);
        }
        Ok(())
    }

    fn image_command(&self) -> Command {
        let mut command = Command::new(&self.docker);
        command.current_dir(&self.directory).arg("image");
        command
    }

    /// Delete an image that no app uses. It only uses disk space, so a failure changes nothing.
    fn forget_image(&self, image: &str) {
        let mut command = self.image_command();
        command.args(["rm", image]);
        let _ = self.run(command, REMOVE);
    }

    fn start_app(&self, package: &Package) -> Result<(), PullError> {
        let mut arguments = vec!["up", "--detach", "--no-build", "--pull", "never", "--wait", "--wait-timeout", "180"];
        if package.id == PackageId::Assistant {
            // Disabling egress removes the previous relay from the generated project.
            arguments.push("--remove-orphans");
        }
        self.compose_app(package.id, &arguments, START)?;
        if self.app_is_healthy(package)? { Ok(()) } else { Err(PullError) }
    }

    fn app_is_healthy(&self, package: &Package) -> Result<bool, PullError> {
        let output = self.compose_app(package.id, &["ps", "--all", "--format", "json"], HEALTH)?;
        let running: Vec<Container> = serde_json::Deserializer::from_slice(&output).into_iter().collect::<Result<_, _>>().map_err(|_| PullError)?;
        Ok(["net", "gate", "app"].iter().all(|name| {
            running.iter().any(|container| {
                container.service == *name
                    && container.state == "running"
                    && (*name != "app" || container.health == "healthy" && container.image == package.service.image)
            })
        }))
    }

    /// Run `docker compose` for one app. An app that was never started has no project.
    fn compose_app(&self, app: PackageId, arguments: &[&str], timeout: Duration) -> Result<Vec<u8>, PullError> {
        #[derive(Deserialize)]
        struct Named {
            name: String,
        }
        let folder = self.app_folder(app);
        if !folder.join(COMPOSE).exists() {
            return Ok(Vec::new());
        }
        let project: Named = read_json(&folder.join(COMPOSE)).ok_or(PullError)?;
        let mut command = self.compose_command();
        // The folder and the name are explicit, so that `.env` in the stack folder can never make this
        // the project of Linchpin.
        command.current_dir(folder).args(["--project-name", &project.name, "--file", COMPOSE]).args(arguments);
        self.run(command, timeout)
    }

    /// Write the Compose project of an app. All that is not in the package is fixed here.
    fn write_project(&self, host: &Host, package: &Package) -> Result<(), Error> {
        host.check_relay(package.id)?;
        let folder = self.app_folder(package.id);
        let program = json!({
            "user": format!("{0}:{1}", rustix::process::geteuid().as_raw(), rustix::process::getegid().as_raw()),
            "init": true, "read_only": true, "cap_drop": ["ALL"], "security_opt": ["no-new-privileges:true"],
            "pull_policy": "never", "restart": "unless-stopped", "pids_limit": 256, "tmpfs": ["/tmp"],
        });
        let with = |own: Value| {
            let mut service = program.clone();
            if let (Some(service), Value::Object(own)) = (service.as_object_mut(), own) {
                service.extend(own);
            }
            service
        };
        let mount = |source: PathBuf, target: &str, read_only: bool| {
            // Compose replaces `$`.
            let source = source.to_str().ok_or(Error::Storage)?.replace('$', "$$");
            Ok::<_, Error>(json!({"type": "bind", "source": source, "target": target, "read_only": read_only, "bind": {"create_host_path": false}}))
        };
        let own = self.directory.join(FOLDERS).join(package.id.name());
        // Register 1 asks every configured product on restore. Only Finance can be present.
        let register_v1 = package.id == PackageId::Register && package.revision == 1;
        let config = if register_v1 && (!host.legacy_network || own.join("config-v1").try_exists().map_err(|_| Error::Storage)?) {
            "config-v1"
        } else {
            "config"
        };
        // Keep Draft's existing backup paths and lock across the switch from bundled to packaged.
        let config = if package.id == PackageId::Draft { self.directory.join("data/draft-config") } else { own.join(config) };
        let mut volumes = vec![mount(config, "/instance/config", true)?, mount(self.state_of(package.id), "/instance/state", false)?];
        if package.id == PackageId::Register && !register_v1 {
            volumes.push(mount(self.directory.join(MANIFESTS), "/instance/app-packages", true)?);
        }
        let mut project = json!({
            "name": format!("{}-{}", host.project, package.id.name()),
            "services": {
                // It holds the network, so that the gate and the app can restart separately.
                "net": with(json!({
                    "image": host.gate, "entrypoint": ["/bin/sleep", "infinity"], "mem_limit": "32m",
                    "networks": {"linchpin": {"ipv4_address": host.address(place(package.id)).to_string()}},
                })),
                "gate": with(json!({
                    "image": host.gate, "entrypoint": ["nginx", "-c", "/etc/gate.conf", "-g", "daemon off;"], "mem_limit": "128m",
                    "network_mode": "service:net", "volumes": [mount(folder.join(GATE), "/etc/gate.conf", true)?],
                })),
                "app": with(json!({
                    "image": package.service.image, "entrypoint": package.service.command, "command": [],
                    "mem_limit": format!("{}m", package.service.memory_mb), "network_mode": "service:net",
                    "environment": {"TZ": time_zone()},
                    "volumes": volumes,
                    "healthcheck": {"interval": "5s", "timeout": "3s", "retries": 12,
                        "test": ["CMD", "/bin/bash", "-c", format!("</dev/tcp/{LOOPBACK}/{}", package.id.port())]},
                })),
            },
            "networks": {"linchpin": {"external": true, "name": host.network}},
        });
        if package.id == PackageId::Assistant {
            let egress = egress::Egress::read(&self.directory)?;
            if egress.enabled() {
                let nginx = egress.nginx(host);
                let hosts = egress.hosts(host);
                let revision = linchpin_app_package::sha256_hex(nginx.as_bytes());
                project["networks"]["provider"] = json!({"driver": "bridge"});
                project["services"]["provider-relay"] = with(json!({
                    "image": host.gate, "entrypoint": ["nginx", "-c", "/etc/egress.conf", "-g", "daemon off;"],
                    "mem_limit": "64m", "pids_limit": 32,
                    "networks": {
                        "linchpin": {"ipv4_address": host.address(egress::RELAY_PLACE).to_string()},
                        "provider": {},
                    },
                    "labels": {"linchpin.assistant.egress": revision},
                    "volumes": [mount(folder.join(EGRESS_GATE), "/etc/egress.conf", true)?],
                    "healthcheck": {"test": ["CMD-SHELL", "kill -0 \"$$(cat /tmp/nginx.pid)\""], "interval": "5s", "timeout": "2s", "retries": 5},
                }));
                project["services"]["app"]["labels"] = json!({"linchpin.assistant.egress": revision});
                project["services"]["app"]["volumes"].as_array_mut().ok_or(Error::Storage)?.push(mount(
                    folder.join(EGRESS_HOSTS),
                    "/etc/hosts",
                    true,
                )?);
                replace(&folder.join(EGRESS_GATE), nginx.as_bytes())?;
                replace(&folder.join(EGRESS_HOSTS), hosts.as_bytes())?;
            } else {
                remove(&folder.join(EGRESS_GATE))?;
                remove(&folder.join(EGRESS_HOSTS))?;
            }
        }
        replace(&folder.join(GATE), host.gate_settings(package).as_bytes())?;
        replace(&folder.join(COMPOSE), &serde_json::to_vec_pretty(&project).map_err(|_| Error::Storage)?)
    }

    /// Give the signed app manifest to the plugin service. An administrator approves it in the staff app.
    fn write_manifest(&self, package: &Package) -> Result<(), Error> {
        let Some(app) = &package.app else { return Ok(()) };
        let folder = self.directory.join(MANIFESTS).join(package.id.name());
        make_folder(&folder)?;
        replace(&folder.join("manifest.sig"), app.signature.as_bytes())?;
        replace(&folder.join("manifest.json"), app.manifest.as_bytes())
    }

    fn remove_manifest(&self, app: PackageId) -> Result<(), Error> {
        let folder = self.directory.join(MANIFESTS).join(app.name());
        remove(&folder.join("manifest.json"))?;
        remove(&folder.join("manifest.sig"))
    }

    /// The data of an app and of each installed app that needs it.
    fn app_data(&self, host: &Host, app: PackageId) -> Result<Data, Error> {
        let folder = |app: PackageId| {
            // Through a symbolic link, the copy step would delete files in another folder.
            let state = self.state_of(app);
            let place = state.canonicalize().map_err(|_| Error::Package("run the guided setup again"))?;
            let place = place.to_str().filter(|place| Path::new(place) == state && !place.contains(','));
            Ok((app.name().to_owned(), place.ok_or(Error::Stack("the data of an app is not in its folder"))?.to_owned()))
        };
        let apps = self.installed_users(app)?.map(|user| user.id).chain([app]);
        Ok(Data { project: host.project.clone(), folders: apps.map(folder).collect::<Result<_, Error>>()? })
    }

    fn state_of(&self, app: PackageId) -> PathBuf {
        if app == PackageId::Draft {
            return self.directory.join("data/draft-state");
        }
        self.directory.join(FOLDERS).join(app.name()).join("state")
    }

    fn app_records(&self) -> PathBuf {
        self.records().join(RECORDS)
    }

    fn app_folder(&self, app: PackageId) -> PathBuf {
        self.app_records().join(app.name())
    }

    pub(super) fn record_of(&self, app: PackageId) -> PathBuf {
        self.app_folder(app).join(INSTALLED)
    }
}

impl Host {
    fn check_relay(&self, app: PackageId) -> Result<(), Error> {
        match app {
            PackageId::Assistant if !self.assistant_relay => {
                Err(Error::Package("the stack files have no Assistant relay. Run the guided setup with the new release first"))
            }
            PackageId::Draft if !self.draft_relay => Err(Error::Package("Draft requires the optional-app stack without a bundled Draft service")),
            PackageId::Time if !self.time_relay => {
                Err(Error::Package("the stack files have no Time relay. Run the guided setup with the new release first"))
            }
            _ => Ok(()),
        }
    }

    fn address(&self, place: u32) -> Ipv4Addr {
        Ipv4Addr::from(self.first.to_bits() + place)
    }

    /// The only ways in and out of an app. The app and the services that it calls use loopback addresses,
    /// and each gate joins one of them to one address in the network.
    fn gate_settings(&self, package: &Package) -> String {
        let (app, own) = (package.id, self.address(place(package.id)));
        let mut servers = String::new();
        let mut out =
            |port: u16, target: Ipv4Addr| servers.push_str(&format!("    server {{ listen {LOOPBACK}:{port}; proxy_pass {target}:{port}; }}\n"));
        for connection in &package.connections {
            match connection {
                Connection::Auth => out(8443, self.address(LINCHPIN)),
                Connection::Plugins => out(8784, self.address(LINCHPIN)),
                Connection::Register => out(PackageId::Register.port(), self.address(place(PackageId::Register))),
            }
        }
        // A legacy /29 has no address for Time.
        let peers = users(app).iter().copied().filter(|user| *user != PackageId::Time || (self.time_relay && package.revision >= 2));
        if app == PackageId::Register {
            for user in peers.clone() {
                out(user.port(), self.address(place(user)));
            }
        }
        // The staff app calls each app that it shows. The other callers are apps.
        let staff = package.app.is_some().then(|| self.address(LINCHPIN));
        let needed = package.connections.contains(&Connection::Register).then(|| self.address(place(PackageId::Register)));
        let callers = staff.into_iter().chain(needed).chain(peers.map(|user| self.address(place(user))));
        let allow: String = callers.map(|caller| format!("allow {caller}; ")).collect();
        let port = app.port();
        servers.push_str(&format!("    server {{ listen {own}:{port}; {allow}deny all; proxy_pass {LOOPBACK}:{port}; }}\n"));
        format!(
            "# linchpin-stack wrote this file. The only ways in and out of the app.\npid /tmp/nginx.pid;\nerror_log stderr warn;\nevents {{}}\nstream {{\n    \
             proxy_connect_timeout 5s;\n{servers}}}\n"
        )
    }
}

/// The time zone of this computer. The daily snapshot of an app uses the day of the office.
fn time_zone() -> String {
    let link = fs::read_link("/etc/localtime").unwrap_or_default();
    let name = link.to_str().and_then(|link| link.split_once("/zoneinfo/")).map(|(_, name)| name.to_owned()).unwrap_or_default();
    let known = !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"/_+-".contains(&byte));
    if known { name } else { "Etc/UTC".to_owned() }
}

fn read_package(path: &Path, verify: super::VerifyPackage) -> Result<(Vec<u8>, Package), Error> {
    let mut envelope = Vec::new();
    open_file(path)?.take(MAX_ENVELOPE_BYTES as u64 + 1).read_to_end(&mut envelope).map_err(|_| Error::Package("its file cannot be read"))?;
    let package = verify(&envelope).map_err(|_| Error::Package("its file is not a signed package"))?;
    Ok((envelope, package))
}

/// The copy step accepts only files and folders, and it must end in time.
fn check_data(data: &Data) -> Result<(), Error> {
    let refused = Error::Package("the state folder of an app has a link, a special file or too much data. Look in data/apps");
    let (mut folders, mut bytes): (Vec<PathBuf>, u64) = (data.folders.iter().map(|(_, folder)| folder.into()).collect(), 0);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).map_err(|_| Error::Storage)? {
            let entry = entry.map_err(|_| Error::Storage)?;
            let metadata = match entry.metadata() {
                // The app still runs, and it can delete its own file.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                found => found.map_err(|_| Error::Storage)?,
            };
            if metadata.is_dir() {
                folders.push(entry.path());
            } else if metadata.is_file() {
                bytes = bytes.saturating_add(metadata.len());
            } else {
                return Err(refused);
            }
            if bytes > MAX_DATA_BYTES || entry.file_name() == VAULT_KEY {
                return Err(refused);
            }
        }
    }
    Ok(())
}

/// Open a file in a folder that another program can change. A link or a pipe is refused, and does not block.
pub(super) fn open_file(path: &Path) -> Result<File, Error> {
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed();
    let file = OpenOptions::new().read(true).custom_flags(flags).open(path).map_err(|_| Error::Package("its file is absent"))?;
    if file.metadata().is_ok_and(|metadata| metadata.is_file()) { Ok(file) } else { Err(Error::Package("its file is absent")) }
}

/// Copy an image archive, and refuse one that is not the archive of the package.
fn copy_archive(from: &Path, to: &Path, archive: &Archive) -> Result<(), Error> {
    let mut from = open_file(from)?.take(archive.bytes + 1);
    let mut to = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(to).map_err(|_| Error::Storage)?;
    let (mut hash, mut bytes, mut part) = (Sha256::new(), 0, vec![0; 1024 * 1024]);
    loop {
        match from.read(&mut part) {
            Ok(0) => break,
            Ok(count) => {
                hash.update(&part[..count]);
                to.write_all(&part[..count]).map_err(|_| Error::Storage)?;
                bytes += count as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => (),
            Err(_) => return Err(Error::Archive),
        }
    }
    if bytes == archive.bytes && hex(&hash.finalize()) == archive.sha256 { Ok(()) } else { Err(Error::Archive) }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn make_folder(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::DirBuilderExt as _;
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(|_| Error::Storage)
}

/// Remove a file, also if it is already absent, and wait until the disk has the change.
fn remove(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Error::Storage),
        Ok(()) => path.parent().and_then(|folder| File::open(folder).ok()).and_then(|folder| folder.sync_all().ok()).ok_or(Error::Storage),
    }
}
