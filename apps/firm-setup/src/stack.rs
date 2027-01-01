//! Install and update of a firm stack from a signed release, on Linux or inside WSL.
//!
//! The stack is a Compose project in one folder. This module pins its images to the digests of
//! a verified release, and nothing else in the project changes. An update stops the services,
//! copies their data, starts the new release and checks it. If a step fails, it restores the
//! data and starts the previous release again.
//!
//! The data copy is for this rollback only. It stays on the same disk and is deleted after the
//! update, so it is not a backup.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};

use linchpin_app_package::Package;

use crate::{
    cutover::{
        Inputs, Intent,
        driver::{ApplyDecision, BackupCapability, Driver, Effects, Outcome, VerifiedIdentity},
        journal::{self, Binding, Status},
    },
    locked::Locked,
    prepare::{
        ImageEngine, PullError, Verify,
        docker::command,
        feed::{FeedError, ReleaseFeed},
        operation::{self, Choice, Completion},
        outcome,
    },
    release::{MAX_ENVELOPE_BYTES, VerifiedRelease, verify_configured},
};

pub mod apps;
pub mod installer;
#[cfg(test)]
mod tests;

/// The folder in the stack that holds the records of this module.
const RECORDS: &str = ".release";
const INSTALLED: &str = "installed-release.json";
const LOCK: &str = "stack.lock";
const ROLLBACK: &str = "rollback";
/// The data copy of a change to an app. It is separate, so that the copy of a release stays usable.
const APP_ROLLBACK: &str = "app-rollback";
/// In the rollback folder: the signed release that the copied data belongs to. It exists only
/// while the copy is complete.
const COPIED: &str = "copied-release.json";
const RESTORED: &str = "restored-release.json";
const COPIED_FROM: &str = "copied-from.json";
const VARIABLE_PREFIX: &str = "LINCHPIN_RELEASE_";
const START: Duration = Duration::from_secs(300);
const BACKUP: Duration = Duration::from_secs(1800);
const HEALTH: Duration = Duration::from_secs(10);
/// The time that a killed command has to end.
const END: Duration = Duration::from_secs(30);
const REMOVE: Duration = Duration::from_secs(60);
const COPY: Duration = Duration::from_secs(1800);

/// The Compose services that run each image role. The Tailscale image has no service yet.
const SERVICES: [(&str, &[&str]); 8] = [
    ("app", &["app"]),
    ("auth", &["auth", "admin-link"]),
    ("share", &["share"]),
    (INIT, &[INIT]),
    ("backup", &["backup", "restore", GUARD_INIT]),
    ("plugins", &["plugins"]),
    ("draft", &["draft"]),
    ("canlii", &["canlii"]),
];
/// The guided setup has its own image. In the test stack, this service uses the image of `auth`.
const INIT: &str = "init";
const GUARD_INIT: &str = "guard-init";
const GUARD_COMMAND: &str = "watch-guard";
/// These must be in the stack, and Compose must report them as healthy.
const REQUIRED: [&str; 5] = ["app", "auth", "plugins", "draft", "canlii"];
/// A firm can have a stack without Share. If the service is in the stack, it must also be healthy.
const SHARE: &str = "share";
/// The mail setting, which only `auth` can change. Its copy is separate from the copy of the auth data.
const MAIL: (&str, &str) = ("auth", "/instance/mail");
/// The data that a rollback restores. The Draft data includes the key of the documents, because
/// they cannot be read without it.
const DATA: [(&str, &str); 6] = [
    ("app", "/instance/app-state"),
    ("auth", "/instance/state"),
    MAIL,
    (SHARE, "/instance/share-state"),
    ("plugins", "/instance/state"),
    ("draft", "/instance/state"),
];
/// The arguments of `auth` and `app` in the stack files. `CONFIG` is the path of the configuration.
const CONFIG: &str = "CONFIG";
const ADMIN_LINK: [&str; 4] = ["/opt/linchpin/bin/auth-server", "bootstrap-link", "--config", "/instance/config/auth.json"];
const AUTH: [&str; 5] = ["/opt/linchpin/bin/auth-server", "serve", "--config", CONFIG, "--admission"];
const APP: [&str; 3] = ["/opt/linchpin/bin/linchpin-app", "--config", CONFIG];
/// The start commands of `plugins` and `draft`. The program can also come from the signed image.
const PLUGINS: [&str; 2] = ["/opt/linchpin/bin/linchpin-plugins-service", CONFIG];
const DRAFT: [&str; 2] = ["/opt/linchpin/bin/linchpin-draft-service", CONFIG];
/// The start command of `share` in `compose.desktop.yaml`. The places of its data are only in this
/// text, so each other text is refused.
const SHARE_START: &str = r#"until [ -s /instance/config/public-url ]; do sleep 2; done
exec /opt/linchpin/bin/share-server serve \
  --db /instance/share-state/share.sqlite --blobs /instance/share-state/blobs \
  --listen 127.0.0.2:8081 --recipient-listen "$RECIPIENT_ADDRESS:8082" \
  --trusted-proxy "$PUBLIC_DEVICE_ADDRESS" --public-url "$(cat /instance/config/public-url)" \
  --viewer-dir /opt/linchpin/share-viewer --plan-config /instance/config/plan.json \
  --plan-management-config /instance/config/plan-management.json \
  --sender-management-config /instance/config/senders.json \
  --staff-config /instance/config/staff.json
"#;
/// Only this wrapper from the guided setup may precede a checked service command.
const RESTORE_GUARD: &str = r#"if [ ! -x /instance/restore-guard ]; then
  echo "Cannot read the Linchpin restore status." >&2
  exit 1
fi
exec 9</instance/restore-guard
if ! flock -sn 9; then
  echo "Linchpin recovery or offline backup is running. Wait for it to finish." >&2
  exit 1
fi
if [ -e /instance/restore-guard/.restore-incomplete ] || [ -L /instance/restore-guard/.restore-incomplete ]; then
  echo "A restore or a move of data did not finish. Run that command again." >&2
  exit 1
fi
previous=
if [ -r /instance/restore-guard/ready ]; then
  read -r previous </instance/restore-guard/ready || previous=
fi
for attempt in 1 2 3 4 5 6 7 8; do
  if [ -e /instance/restore-guard/.restore-incomplete ] || [ -L /instance/restore-guard/.restore-incomplete ]; then
    break
  fi
  if [ -r /instance/restore-guard/ready ] &&
     read -r current </instance/restore-guard/ready &&
     [ -n "$current" ] && [ "$current" != "$previous" ]; then
    case "$1" in
      /opt/linchpin/bin/linchpin-app|/opt/linchpin/bin/auth-server)
        executable=$1
        shift
        exec "$executable" --recovery-guard /instance/restore-guard "$@" 9<&-
        ;;
    esac
    exec "$@"
  fi
  sleep 1
done
echo "Linchpin could not verify that recovery is complete. Check docker compose logs guard-init." >&2
exit 1
"#;
/// Writable, but never copied: the vault key must not be beside the keys that it opens, and the
/// other folders each hold the plain-text key of one plugin in memory.
const NOT_COPIED: [(&str, &str); 4] = [
    ("plugins", "/instance/vault-key"),
    ("plugins", "/instance/canlii-key"),
    ("plugins", "/instance/legalx-key"),
    // The signed packages that the staff app downloaded. It can download them again.
    ("app", "/instance/app-downloads"),
];

type VerifyPackage = fn(&[u8]) -> Result<Package, linchpin_app_package::Error>;

/// Whose data a copy step reads or restores.
#[derive(Clone, Copy)]
enum Place {
    Release,
    GuardedRelease,
    Apps,
}

/// The other Compose fields that a service can have. They change neither its program nor the place
/// of its files. Each other field is refused, because it could do that.
const HARMLESS: [&str; 15] = [
    "cpus",
    "environment",
    "extra_hosts",
    "healthcheck",
    "hostname",
    "init",
    "logging",
    "mem_limit",
    "networks",
    "pids_limit",
    "ports",
    "profiles",
    "pull_policy",
    "restart",
    "security_opt",
];

/// The rights that `init`, `backup` and `restore` of the guided setup need, because the files of the
/// stack have more than one owner. With other rights, a service could mount or change other files.
const OWNER_RIGHTS: [&str; 5] = ["CHOWN", "DAC_OVERRIDE", "FOWNER", "SETGID", "SETUID"];

// SPACE refuses a disk that cannot hold the copy, with 1 % and 10 MiB to spare. It first removes an
// old copy, which SAVE also does.
const SPACE: &str = "set -eu; rm -rf /rollback/data
used=$(du -skc /live/*/); need=$(printf '%s\\n' \"$used\" | tail -n 1 | cut -f 1)
free=$(df --output=avail -k /rollback); free=$(printf '%s\\n' \"$free\" | tail -n 1 | tr -d ' ')
test \"$free\" -gt $((need + need / 100 + 10240))";
// `cp`, `df`, `du`, `find` and `diff` are in the release images. Every step checks all folders before it changes one.
// SAVE refuses a symbolic link in the data, because the files behind it are not copied.
// `sync -f` waits only for the disk of that folder. A plain `sync` also waits for each other disk.
const SAVE: &str = "set -eu; rm -rf /rollback/data; mkdir -m 700 /rollback/data
for live in /live/*; do test ! -e \"$live/plugin-vault.key\"; links=$(find \"$live/\" -type l); test -z \"$links\"; done
for live in /live/*; do copy=/rollback/data/${live##*/}; mkdir \"$copy\"; cp -a \"$live/.\" \"$copy/\"; diff -r --no-dereference \"$live/\" \"$copy/\" >/dev/null; done
sync -f /rollback/data";
const RESTORE: &str = "set -eu
for live in /live/*; do test -d \"/rollback/data/${live##*/}\"; done
for live in /live/*; do copy=/rollback/data/${live##*/}; find \"$live/\" -mindepth 1 -delete; cp -a \"$copy/.\" \"$live/\"; diff -r --no-dereference \"$copy/\" \"$live/\" >/dev/null; done
for live in /live/*; do sync -f \"$live/\"; done";
// Hold the same directory lock as the service entrypoints and archive operations. The lock lives
// in the container so a disconnected or killed installer cannot release it mid-copy.
const COPY_GUARD_LOCK: &str = r#"set -eu
guard=/restore-guard
exec 9<"$guard"
flock -xn 9
legacy=/setup-data/.restore-incomplete
test ! -e "$legacy" && test ! -L "$legacy" || exit 1
marker="$guard/.restore-incomplete"
"#;
const COPY_GUARD_OWNER: &str = r#"release=/rollback/copied-release.json
if [ -f /rollback/restored-release.json ]; then release=/rollback/restored-release.json; fi
release_hash=$(sha256sum <"$release")
binding_hash=$(sha256sum </rollback/copied-from.json)
digest=$(printf '%s\n' "$release_hash" "$binding_hash" | sha256sum)
operation="linchpin-stack-rollback ${digest%% *}"
"#;
const COPY_GUARD_RESTORE: &str = r#"if [ -e "$marker" ] || [ -L "$marker" ]; then
    test ! -L "$marker" && test -f "$marker" && test "$(cat -- "$marker")" = "$operation" || exit 1
else
    temporary=$(mktemp "$guard/.rollback.XXXXXXXX")
    printf '%s\n' "$operation" >"$temporary"
    mv -T -- "$temporary" "$marker"
fi
sync -f "$guard"
"#;
const CLEAR_GUARD: &str = r#"if [ -e "$marker" ] || [ -L "$marker" ]; then
    test ! -L "$marker" && test -f "$marker" && test "$(cat -- "$marker")" = "$operation" || exit 1
    rm -- "$marker"
fi
sync -f "$guard"
"#;
const DISCARD: &str = "set -eu; rm -rf /rollback/data";
const BACKUP_CONTAINER: &str = "linchpin-stack-backup";

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The release file is absent, not valid, withdrawn, or not newer.
    Release,
    /// The operator named another release than the one in the file.
    NotApproved,
    /// The stack folder or its Compose configuration does not fit this release.
    Stack(&'static str),
    GuardRequired,
    AlreadyInstalled,
    NotInstalled,
    Busy,
    /// Docker did not confirm that a backup or copy step of an earlier command has ended.
    CopyActive,
    /// An earlier change did not finish. A person must look at it.
    Interrupted,
    /// The images could not be downloaded and checked. The stack did not change.
    Images,
    /// The encrypted pre-update backup could not be created and verified.
    Backup,
    /// The rollback copy does not fit on the disk, or the space could not be checked.
    Space,
    /// The installed release is not healthy, so a rollback would have no safe target.
    Unhealthy,
    /// The first start failed. The data from before the installation is back.
    Start,
    /// The data could not be copied before the first start.
    Copy,
    Storage,
    /// The package of an app cannot be used.
    Package(&'static str),
    /// The image archive of an app is absent, or is not the archive of the package.
    Archive,
    /// A new version of an app did not start. The version from before runs again.
    App,
    /// An installed app is not healthy.
    AppUnhealthy,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Release => "The release file is absent, not valid, withdrawn, or not newer than the last accepted release. Nothing changed.",
            Self::NotApproved => "The approved release name is not the name in the release file. Nothing changed.",
            Self::Stack(reason) => return write!(f, "The stack folder does not fit this release: {reason}. Nothing changed."),
            Self::GuardRequired => "The release and this folder must both use the same signed recovery guard. Use the matching signed bundle and its Compose files. Nothing changed.",
            Self::AlreadyInstalled => "A release is already installed. Use update.",
            Self::NotInstalled => "No release is installed in this folder. Use install.",
            Self::Busy => "Another install or update is active in this folder.",
            Self::CopyActive => "Docker could not confirm that an earlier backup or copy step has ended. Make sure that Docker runs, then try again.",
            Self::Interrupted => "An earlier install or update did not finish. Run recover.",
            Self::Images => "The images could not be downloaded and checked. The running services did not change.",
            Self::Backup => "The encrypted pre-update backup could not be created and verified. Check the saved backup key and free space in backups/. The previous release and its data are in service.",
            Self::Space => "There is not enough free disk space for the rollback copy of the data, or it could not be checked. Free space on the disk of the stack folder, then update again. The new backup is in backups/. The previous release and its data are in service.",
            Self::Unhealthy => "The installed release is not healthy. Repair it before an update.",
            Self::Start => "The release did not start correctly. The services are stopped, and the data from before the installation is back.",
            Self::Copy => "The data could not be copied before the installation. The services are stopped. The data did not change.",
            Self::Storage => "A file in the stack folder could not be read or written.",
            Self::Package(reason) => return write!(f, "The app package cannot be used: {reason}. Nothing changed."),
            Self::Archive => "The image of the app is absent, or it is not the image of the package. Download the app again. Nothing changed.",
            Self::App => "The app did not start correctly. The version and the data from before are in place.",
            Self::AppUnhealthy => "An installed app is not healthy. Linchpin itself works.",
        })
    }
}

/// What `recover` brought back.
#[derive(Debug, PartialEq, Eq)]
pub enum Recovered {
    Installed,
    /// The first installation was interrupted. The stack is as setup made it, and is stopped.
    NotInstalled,
}

/// The end of an update that changed the stack.
#[derive(Debug, PartialEq, Eq)]
pub enum Updated {
    Succeeded,
    /// The new release failed. The previous release and its data are in service again.
    RolledBack,
    /// The update stopped before the new release started. The previous release is in service.
    NotStarted,
    /// The rollback also failed. The data copy stays in the stack folder.
    ManualRecovery,
}

/// Read a release file without any change, so that a person can approve it.
pub fn preview(path: &Path) -> Result<VerifiedRelease, Error> {
    published(&read_bounded(path)?, verify_configured)
}

pub struct Stack {
    directory: PathBuf,
    docker: PathBuf,
    verify: Verify,
    verify_package: VerifyPackage,
    /// The open lock file, for the commands that this process starts.
    fence: RefCell<Option<File>>,
    /// A command could not be ended. It can still change the services, so nothing else may run.
    stuck: Cell<bool>,
}

/// The lock of the stack folder. If a command did not end, the lock stays until that command ends.
struct Active<'a> {
    stack: &'a Stack,
    lock: Option<Locked>,
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        if self.stack.stuck.get() {
            std::mem::forget(self.lock.take());
        }
    }
}

impl Stack {
    pub fn open(directory: &Path) -> Result<Self, Error> {
        Self::with(directory, Path::new("docker"), verify_configured, linchpin_app_package::verify)
    }

    fn with(directory: &Path, docker: &Path, verify: Verify, verify_package: VerifyPackage) -> Result<Self, Error> {
        let directory = directory.canonicalize().map_err(|_| Error::Storage)?;
        if !directory.join(".env").is_file() {
            return Err(Error::Stack("it has no .env file"));
        }
        Ok(Self { directory, docker: docker.to_owned(), verify, verify_package, fence: RefCell::new(None), stuck: Cell::new(false) })
    }

    pub fn installed(&self) -> Result<Option<VerifiedRelease>, Error> {
        let path = self.records().join(INSTALLED);
        match path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Error::Storage),
            Ok(_) => published(&read_bounded(&path)?, self.verify).map(Some),
        }
    }

    /// Download and check the images of a release, and pin them in a stack that has no release yet.
    /// Then the guided setup, or a restore, runs from the signed images.
    pub fn prepare_setup(&self, release: &Path, approved: &str, engine: &mut impl ImageEngine) -> Result<(), Error> {
        let (envelope, release) = self.approve(release, approved)?;
        if release.manifest().recovery_guard {
            self.signed_project(&release)?;
        }
        let _lock = self.lock()?;
        if self.installed()?.is_some() {
            return Err(Error::AlreadyInstalled);
        }
        if self.copy_is_complete()? || self.rollback_ready()? {
            return Err(Error::Interrupted);
        }
        self.signed_project(&release)?;
        self.prepare(&envelope, &release, engine)?;
        self.pin(&release)
    }

    /// Install the first release in a stack that setup prepared and that holds no release yet.
    pub fn install(&self, release: &Path, approved: &str, engine: &mut impl ImageEngine) -> Result<(), Error> {
        let (envelope, release) = self.approve(release, approved)?;
        if release.manifest().recovery_guard {
            self.signed_project(&release)?;
        }
        let _lock = self.lock()?;
        if self.installed()?.is_some() {
            return Err(Error::AlreadyInstalled);
        }
        if self.copy_is_complete()? || self.rollback_ready()? {
            return Err(Error::Interrupted);
        }
        self.project(&release)?;
        self.prepare(&envelope, &release, engine)?;
        let project = self.project(&release)?;
        let (live, image) = (project.data()?, image(&release, "auth").ok_or(Error::Release)?);
        self.pin(&release)?;
        // Setup already made data in this stack. A release that fails must not change it.
        if self.stop_services(&release).is_err() || self.save(&envelope, &live, image, release_copy_place(&release)).is_err() {
            self.forget_copy()?;
            self.unpin()?;
            return Err(Error::Copy);
        }
        if self.start(&release).is_ok() && self.healthy(&release, Instant::now() + HEALTH) == Ok(true) && self.record(&envelope).is_ok() {
            // With a recorded release, the copy is no longer used, also if it cannot be deleted now.
            let _ = self.forget_copy();
            let _ = self.copy(DISCARD, &live, image, Place::Release);
            return Ok(());
        }
        self.undo_install(&release, &live)?;
        Err(Error::Start)
    }

    /// Put back the data from before the first installation. The services stay stopped.
    fn undo_install(&self, release: &VerifiedRelease, live: &Data) -> Result<(), Error> {
        let image = image(release, "auth").ok_or(Error::Release)?;
        // With a record of the release, `recover` would start it on data that is not fully restored.
        // Thus the record must be gone from the disk first.
        match fs::remove_file(self.records().join(INSTALLED)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(Error::Interrupted),
            _ => File::open(self.records()).and_then(|records| records.sync_all()).map_err(|_| Error::Interrupted)?,
        }
        self.stop_services(release).map_err(|_| Error::Interrupted)?;
        self.copy(RESTORE, live, image, release_copy_place(release)).map_err(|_| Error::Interrupted)?;
        self.unpin()?;
        if release.manifest().recovery_guard {
            self.commit_rollback()?;
            self.finish_rollback(release, live)?;
        }
        self.forget_copy()?;
        let _ = self.copy(DISCARD, live, image, Place::Release);
        Ok(())
    }

    /// Replace the installed release with a newer one, or return to the installed release.
    pub fn update(&self, release: &Path, approved: &str, engine: &mut impl ImageEngine) -> Result<Updated, Error> {
        let (envelope, candidate) = self.approve(release, approved)?;
        let guarded = candidate.manifest().recovery_guard;
        if self.installed()?.ok_or(Error::NotInstalled)?.manifest().recovery_guard != guarded {
            return Err(Error::GuardRequired);
        }
        if guarded {
            self.signed_project(&candidate)?;
        }
        let _lock = self.lock()?;
        let previous = self.installed()?.ok_or(Error::NotInstalled)?;
        if previous.manifest().recovery_guard != guarded {
            return Err(Error::GuardRequired);
        }
        let previous_envelope = read_bounded(&self.records().join(INSTALLED))?;
        let generation = match journal::status(&self.records()).map_err(|_| Error::Interrupted)? {
            _ if self.app_change_is_pending() || self.rollback_ready()? => return Err(Error::Interrupted),
            Status::Empty => 1,
            Status::Terminal { outcome: journal::Terminal::Succeeded | journal::Terminal::VerifiedRollback, binding, .. } => binding.generation + 1,
            _ => return Err(Error::Interrupted),
        };
        self.apps_fit()?;
        if candidate.manifest().revision <= previous.manifest().revision {
            return Err(Error::Release);
        }
        if self.healthy(&previous, Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        let previous_project = self.project(&previous)?;
        let project = self.project(&candidate)?;
        if !previous_project.services.contains_key("backup") || !project.services.contains_key("backup") {
            return Err(Error::Stack("it has no signed encrypted backup service"));
        }
        // A rollback must stop the services that the candidate started, and find the same data folders.
        if previous_project.fixed != project.fixed {
            return Err(Error::Stack("it changes more than the Linchpin images with the release"));
        }
        self.prepare(&envelope, &candidate, engine)?;

        let image = image(&previous, "auth").ok_or(Error::Release)?.to_owned();
        let live = project.data()?;
        let binding = Binding { target: project.name.clone(), generation };
        let intent = Intent {
            inputs: Inputs { approved_prepared_release: identity(&candidate), previous_verified_identity: identity(&previous) },
            verified_backup: format!("rollback-{generation}"),
        };
        let mut effects = Cutover {
            stack: self,
            candidate: &candidate,
            candidate_envelope: &envelope,
            previous: &previous,
            previous_envelope: &previous_envelope,
            live: &live,
            image: &image,
            applied: false,
        };
        // Only a stopped service has data that is safe to copy. Keep an encrypted, independently
        // recoverable snapshot before making the local rollback copy or changing the release.
        if self.stop_apps(&previous).is_err() || self.stop_services(&previous).is_err() {
            return if self.start(&previous).is_ok() && self.healthy(&previous, Instant::now() + HEALTH) == Ok(true) {
                self.start_apps(&previous)?;
                Ok(Updated::NotStarted)
            } else {
                Ok(Updated::ManualRecovery)
            };
        }
        if self.create_verified_backup(&previous).is_err() {
            return if self.start(&previous).is_ok() && self.healthy(&previous, Instant::now() + HEALTH) == Ok(true) {
                self.start_apps(&previous)?;
                Err(Error::Backup)
            } else {
                Ok(Updated::ManualRecovery)
            };
        }
        // The backup can be on the same disk, so look at the space after it is written.
        if self.check_space(&live, &image).is_err() {
            return if self.start(&previous).is_ok() && self.healthy(&previous, Instant::now() + HEALTH) == Ok(true) {
                Err(Error::Space)
            } else {
                Ok(Updated::ManualRecovery)
            };
        }
        let saved = self.save(&previous_envelope, &live, &image, release_copy_place(&previous)).is_ok();
        let outcome = if saved {
            let verified = |reference: &str| VerifiedIdentity { binding: binding.clone(), reference: reference.to_owned(), verified: true };
            Driver::new(self.records(), project.name.clone()).apply(
                ApplyDecision { binding: binding.clone(), approved: intent.clone(), affirmative: true },
                verified(&intent.inputs.approved_prepared_release),
                verified(&intent.inputs.previous_verified_identity),
                BackupCapability {
                    binding: binding.clone(),
                    previous: intent.inputs.previous_verified_identity.clone(),
                    reference: intent.verified_backup.clone(),
                    available: true,
                    // SAVE compared each copied file with its source. RESTORE compares them again.
                    restore_verified: true,
                },
                &mut effects,
            )
        } else {
            Outcome::Aborted
        };
        let result = match outcome {
            Outcome::Succeeded => Updated::Succeeded,
            Outcome::RolledBack => Updated::RolledBack,
            Outcome::RollbackReady => {
                if self.open_rollback(&previous, &live).is_err()
                    || self.start(&previous).is_err()
                    || self.healthy(&previous, Instant::now() + HEALTH) != Ok(true)
                    || journal::verify_rollback(&self.records()).is_err()
                {
                    return Ok(Updated::ManualRecovery);
                }
                self.drop_rollback_receipt()?;
                Updated::RolledBack
            }
            _ if effects.applied => return Ok(Updated::ManualRecovery),
            // The data and the pinned images did not change, so the previous release can start. Its
            // data then changes, so the copy must not replace it later.
            _ if self.forget_copy().is_ok() && self.start(&previous).is_ok() && self.healthy(&previous, Instant::now() + HEALTH) == Ok(true) => {
                Updated::NotStarted
            }
            _ => return Ok(Updated::ManualRecovery),
        };
        // The next update also removes an old copy, so a failure here does not change the result.
        let _ = self.forget_copy();
        let _ = self.copy(DISCARD, &live, &image, Place::Release);
        self.start_apps(if result == Updated::Succeeded { &candidate } else { &previous })?;
        Ok(result)
    }

    /// Return to the data and the release from before an install or update that was interrupted.
    pub fn recover(&self) -> Result<Recovered, Error> {
        let _lock = self.lock()?;
        outcome::clear(&self.records()).map_err(|_| Error::Storage)?;
        if self.rollback_ready()? {
            let release = published(&read_bounded(&self.records().join(ROLLBACK).join(RESTORED))?, self.verify)?;
            let live = self.copied_data(&self.project(&release)?)?;
            return self.recover_committed_rollback(&release, &live);
        }
        let copied = self.copy_is_complete()?;
        let Some(installed) = self.installed()? else {
            if copied {
                let (_, release) = self.copied_release()?;
                let project = self.project(&release)?;
                self.remove_stopped(&release).map_err(|_| Error::Interrupted)?;
                self.undo_install(&release, &self.copied_data(&project)?)?;
            } else {
                self.unpin()?;
            }
            return Ok(Recovered::NotInstalled);
        };
        // After a completed update, the copy is old and must not replace newer data.
        let restore = copied && self.settled_release().is_err();
        let release = if restore { self.copied_release()? } else { (read_bounded(&self.records().join(INSTALLED))?, installed) };
        let (envelope, release) = release;
        let project = self.project(&release)?;
        let live = if restore { self.copied_data(&project)? } else { project.data()? };
        let image = image(&release, "auth").ok_or(Error::Release)?;
        if restore {
            self.record(&envelope)?;
            self.restore(&release, &live, image).map_err(|_| Error::Unhealthy)?;
            if release.manifest().recovery_guard {
                return self.recover_committed_rollback(&release, &live);
            }
        } else {
            // The update did not change the data.
            self.remove_stopped(&release).and_then(|()| self.start(&release)).map_err(|_| Error::Unhealthy)?;
        }
        if self.healthy(&release, Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        self.forget_copy()?;
        journal::clear(&self.records()).map_err(|_| Error::Storage)?;
        let _ = self.copy(DISCARD, &live, image, Place::Release);
        self.recover_apps(&release)?;
        self.start_apps(&release)?;
        Ok(Recovered::Installed)
    }

    fn rollback_ready(&self) -> Result<bool, Error> {
        self.records().join(ROLLBACK).join(RESTORED).try_exists().map_err(|_| Error::Storage)
    }

    /// Persist that the old data and pins are back. Recovery must never replay the copy after this.
    fn commit_rollback(&self) -> Result<(), Error> {
        let rollback = self.records().join(ROLLBACK);
        fs::rename(rollback.join(COPIED), rollback.join(RESTORED)).and_then(|()| File::open(&rollback)?.sync_all()).map_err(|_| Error::Storage)
    }

    fn drop_rollback_receipt(&self) -> Result<(), Error> {
        let rollback = self.records().join(ROLLBACK);
        fs::remove_file(rollback.join(RESTORED)).and_then(|()| File::open(&rollback)?.sync_all()).map_err(|_| Error::Storage)
    }

    fn open_rollback(&self, release: &VerifiedRelease, live: &Data) -> Result<(), Error> {
        let guard = self.directory.join("data/restore-guard");
        if !guard.symlink_metadata().is_ok_and(|entry| entry.is_dir()) {
            return Err(Error::Interrupted);
        }
        match guard.join(".restore-incomplete").symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return File::open(&guard).and_then(|directory| directory.sync_all()).map_err(|_| Error::Interrupted);
            }
            Ok(metadata) if metadata.is_file() => (),
            _ => return Err(Error::Interrupted),
        }
        self.copy(CLEAR_GUARD, live, image(release, "auth").ok_or(Error::Release)?, Place::GuardedRelease).map_err(|_| Error::Interrupted)
    }

    fn finish_rollback(&self, release: &VerifiedRelease, live: &Data) -> Result<(), Error> {
        self.open_rollback(release, live)?;
        self.drop_rollback_receipt()
    }

    fn recover_committed_rollback(&self, release: &VerifiedRelease, live: &Data) -> Result<Recovered, Error> {
        let Some(installed) = self.installed()? else {
            self.unpin()?;
            self.finish_rollback(release, live)?;
            return Ok(Recovered::NotInstalled);
        };
        if identity(&installed) != identity(release) {
            return Err(Error::Interrupted);
        }
        self.pin(release)?;
        journal::clear(&self.records()).map_err(|_| Error::Storage)?;
        self.open_rollback(release, live)?;
        self.start(release).map_err(|_| Error::Unhealthy)?;
        if self.healthy(release, Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        self.drop_rollback_receipt()?;
        let _ = self.copy(DISCARD, live, image(release, "auth").ok_or(Error::Release)?, Place::Release);
        self.recover_apps(release)?;
        self.start_apps(release)?;
        Ok(Recovered::Installed)
    }

    /// Copy the data of the stopped services, then record that the copy is complete and which
    /// release can use it.
    fn save(&self, release: &[u8], live: &Data, image: &str, place: Place) -> Result<(), PullError> {
        self.forget_copy().map_err(|_| PullError)?;
        self.copy(SAVE, live, image, place)?;
        let from = serde_json::to_vec(live).map_err(|_| PullError)?;
        replace(&self.records().join(ROLLBACK).join(COPIED_FROM), &from).map_err(|_| PullError)?;
        replace(&self.records().join(ROLLBACK).join(COPIED), release).map_err(|_| PullError)
    }

    /// Whether the disk of the stack folder can hold the rollback copy.
    fn check_space(&self, live: &Data, image: &str) -> Result<(), PullError> {
        self.forget_copy().map_err(|_| PullError)?;
        self.copy(SPACE, live, image, Place::Release)
    }

    /// Create an encrypted archive through the stack's existing backup service. The command
    /// publishes only after its own read-back verification succeeds.
    fn create_verified_backup(&self, release: &VerifiedRelease) -> Result<(), PullError> {
        let result = self.compose(release, &["run", "--rm", "--name", &self.backup_container()?, "backup"], BACKUP).map(drop);
        if result.is_err() {
            self.remove_backup_container()?;
        }
        result
    }

    fn copy_is_complete(&self) -> Result<bool, Error> {
        self.records().join(ROLLBACK).join(COPIED).try_exists().map_err(|_| Error::Storage)
    }

    fn copied_release(&self) -> Result<(Vec<u8>, VerifiedRelease), Error> {
        let envelope = read_bounded(&self.records().join(ROLLBACK).join(COPIED))?;
        let release = published(&envelope, self.verify)?;
        Ok((envelope, release))
    }

    /// The data folders now, if they are the folders of the copy. RESTORE deletes the content of each
    /// folder first, so a changed stack file must not send it to another one.
    fn copied_data(&self, project: &Project) -> Result<Data, Error> {
        let from = read_bounded(&self.records().join(ROLLBACK).join(COPIED_FROM)).ok().and_then(|from| serde_json::from_slice(&from).ok());
        let live = project.data()?;
        if from.as_ref() == Some(&live) { Ok(live) } else { Err(Error::Stack("its name or data folders are not the same as when the copy was made")) }
    }

    /// Make the copy unusable, before a part of it is deleted or replaced.
    fn forget_copy(&self) -> Result<(), Error> {
        let rollback = self.records().join(ROLLBACK);
        match fs::remove_file(rollback.join(COPIED)) {
            Ok(()) => File::open(&rollback).and_then(|directory| directory.sync_all()).map_err(|_| Error::Storage),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(Error::Storage),
        }
    }

    /// Put back the copied data and the pinned images of a release, then start it.
    fn restore(&self, release: &VerifiedRelease, live: &Data, image: &str) -> Result<(), PullError> {
        self.stop_services(release)?;
        self.remove_stopped(release)?;
        self.copy(RESTORE, live, image, release_copy_place(release))?;
        if release.manifest().recovery_guard {
            self.pin(release).and_then(|()| self.commit_rollback()).map_err(|_| PullError)
        } else {
            self.start(release)
        }
    }

    /// Start the installed release and check it.
    pub fn start_installed(&self) -> Result<(), Error> {
        let _lock = self.lock()?;
        let release = self.settled()?;
        self.project(&release)?;
        if self.start(&release).is_err() || self.healthy(&release, Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        self.start_apps(&release)
    }

    pub fn stop(&self) -> Result<(), Error> {
        let _lock = self.lock()?;
        let release = self.settled()?;
        self.stop_apps(&release)?;
        self.stop_services(&release).map_err(|_| Error::Stack("Docker could not stop the services"))
    }

    /// Check that the installed release runs, is healthy and has the signed images.
    pub fn check(&self) -> Result<VerifiedRelease, Error> {
        let release = self.settled()?;
        if self.healthy(&release, Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        self.check_apps()?;
        Ok(release)
    }

    /// The installed release, if no update of it or of an app is active or interrupted.
    fn settled(&self) -> Result<VerifiedRelease, Error> {
        if self.app_change_is_pending() { Err(Error::Interrupted) } else { self.settled_release() }
    }

    fn settled_release(&self) -> Result<VerifiedRelease, Error> {
        let release = self.installed()?.ok_or(Error::NotInstalled)?;
        if self.rollback_ready()? {
            return Err(Error::Interrupted);
        }
        match journal::status(&self.records()) {
            Ok(Status::Empty | Status::Terminal { outcome: journal::Terminal::Succeeded | journal::Terminal::VerifiedRollback, .. }) => Ok(release),
            _ => Err(Error::Interrupted),
        }
    }

    fn records(&self) -> PathBuf {
        self.directory.join(RECORDS)
    }

    fn environment(&self) -> PathBuf {
        self.directory.join(".env")
    }

    fn lock(&self) -> Result<Active<'_>, Error> {
        match fs::DirBuilder::new().mode(0o700).create(self.records()) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(Error::Storage),
            _ => (),
        }
        let file =
            OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(self.records().join(LOCK)).map_err(|_| Error::Storage)?;
        let lock =
            Locked::exclusive(file).map_err(|error| if matches!(error, fs::TryLockError::WouldBlock) { Error::Busy } else { Error::Storage })?;
        *self.fence.borrow_mut() = Some(lock.try_clone().map_err(|_| Error::Storage)?);
        let lock = Active { stack: self, lock: Some(lock) };
        // A backup or copy continues in Docker if its tool was stopped. It must end before anything else.
        self.remove_copy_container().map_err(|_| Error::CopyActive)?;
        self.remove_backup_container().map_err(|_| Error::CopyActive)?;
        Ok(lock)
    }

    fn approve(&self, path: &Path, approved: &str) -> Result<(Vec<u8>, VerifiedRelease), Error> {
        let envelope = read_bounded(path)?;
        let release = published(&envelope, self.verify)?;
        if release.manifest().release_id == approved { Ok((envelope, release)) } else { Err(Error::NotApproved) }
    }

    /// Accept the release, then download and check each image. The services do not change.
    fn prepare(&self, envelope: &[u8], release: &VerifiedRelease, engine: &mut impl ImageEngine) -> Result<(), Error> {
        let feed = Envelope(envelope);
        let candidate = operation::preview_with(&feed, self.verify).map_err(|_| Error::Release)?;
        match operation::execute_with(candidate, Choice::Confirm, &feed, &self.records(), engine, self.verify) {
            Ok(Completion::Attempted(Ok(prepared))) if prepared.verified_roles.len() == release.manifest().images.len() => Ok(()),
            Ok(_) => Err(Error::Images),
            Err(operation::Error::JournalUncertain { .. }) => Err(Error::Interrupted),
            Err(_) => Err(Error::Release),
        }
    }

    /// Read the Compose project as it would be with this release, and refuse a project that would not
    /// run the signed images.
    fn signed_project(&self, release: &VerifiedRelease) -> Result<Project, Error> {
        other_lines(&fs::read_to_string(self.environment()).map_err(|_| Error::Storage)?)?;
        let output = self
            .compose(release, &["--profile", "*", "config", "--format", "json"], HEALTH)
            .map_err(|_| Error::Stack("Docker Compose cannot read it with these images"))?;
        let mut project: Project = serde_json::from_slice(&output).map_err(|_| Error::Stack("its Compose configuration is not supported"))?;
        project.fixed = fixed_part(&output).ok_or(Error::Stack("its Compose configuration is not supported"))?;
        if release.manifest().recovery_guard != project.services.contains_key(GUARD_INIT) {
            return Err(Error::GuardRequired);
        }
        for (role, services) in SERVICES {
            for name in services {
                match (project.services.get(*name), image(release, role)) {
                    (Some(service), Some(image)) if service.image.as_deref() == Some(image) => (),
                    (Some(service), Some(_))
                        if *name == INIT
                            && !project.services.contains_key(GUARD_INIT)
                            && service.image.as_deref() == self::image(release, "auth") => {}
                    (Some(_), _) => return Err(Error::Stack("a Linchpin service does not use the signed image")),
                    (None, image) if REQUIRED.contains(name) && (*name != "draft" || image.is_some()) => {
                        return Err(Error::Stack("a Linchpin service is absent"));
                    }
                    (None, _) => (),
                }
            }
        }
        match project.services.get(GUARD_INIT) {
            Some(guard)
                if guard.entrypoint.as_deref().is_none_or(|entrypoint| entrypoint != ["/opt/linchpin/bin/linchpin-backup"])
                    || guard.command.as_deref().is_none_or(|command| command != [GUARD_COMMAND]) =>
            {
                return Err(Error::Stack("the restore guard does not have the command of the guided setup"));
            }
            Some(guard) if !guard.has_guard_permissions(&self.directory) => {
                return Err(Error::Stack("the restore guard does not have the restricted permissions of the guided setup"));
            }
            None if project.services.values().any(Service::has_restore_guard) => {
                return Err(Error::Stack("the restore guard service is absent"));
            }
            Some(_)
                if ["app", "auth", "admin-link", SHARE, "plugins", INIT]
                    .iter()
                    .filter_map(|name| project.services.get(*name))
                    .any(|service| !service.has_restore_guard()) =>
            {
                return Err(Error::Stack("a Linchpin service does not use the restore guard of the guided setup"));
            }
            Some(_)
                if project.services.get(INIT).is_some_and(|init| {
                    init.command.as_deref().is_none_or(|command| command != ["/usr/bin/python3", "/instance/desktop-setup.py"])
                }) =>
            {
                return Err(Error::Stack("the installer does not have the command of the guided setup"));
            }
            Some(_) if project.services.get("admin-link").is_some_and(|link| link.command.as_deref().is_none_or(|command| command != ADMIN_LINK)) => {
                return Err(Error::Stack("the admin link does not have the command of the guided setup"));
            }
            _ => (),
        }
        if release.manifest().recovery_guard {
            let guard = self.directory.join("data/restore-guard");
            for name in ["app", "auth", "admin-link", SHARE, "plugins", "edge", "share-edge", INIT] {
                let service = project.services.get(name).ok_or(Error::Stack("a guarded desktop service is absent"))?;
                let starts_after_guard =
                    if name == INIT { service.starts_after("edge") && service.starts_after("share-edge") } else { service.starts_after(GUARD_INIT) };
                if !service.has_restore_guard() || !starts_after_guard || !service.guard_bind(&guard, "/instance/restore-guard", true) {
                    return Err(Error::Stack("a desktop service does not wait for and read the shared recovery guard"));
                }
            }
            for name in ["backup", "restore"] {
                let service = project.services.get(name).ok_or(Error::Stack("a guarded backup or restore service is absent"))?;
                if service.network_mode.as_deref() != Some("service:net")
                    || !service.starts_after("net")
                    || service.depends_on.as_object().is_none_or(|dependencies| dependencies.len() != 1)
                    || !service.guard_bind(&guard, "/data/restore-guard", false)
                    || match name {
                        "backup" => {
                            service.entrypoint.as_deref().is_none_or(|entrypoint| entrypoint != ["/opt/linchpin/bin/linchpin-backup"])
                                || service.command.as_deref().is_none_or(|command| command != ["create"])
                        }
                        _ => {
                            service.entrypoint.as_deref().is_none_or(|entrypoint| entrypoint != ["/opt/linchpin/bin/linchpin-backup", "restore"])
                                || service.command.is_some()
                        }
                    }
                {
                    return Err(Error::Stack("backup and restore must use the shared recovery guard without starting staff services"));
                }
            }
        }
        // The signature does not cover the other services, for example the edge. The stack files must pin them.
        if project.services.values().any(|service| service.image.as_deref().is_none_or(|image| !image.contains("@sha256:"))) {
            return Err(Error::Stack("each other service must have an image with a sha256 digest"));
        }
        Ok(project)
    }

    /// The project of `signed_project`. It also refuses a project that has data outside the rollback copy.
    fn project(&self, release: &VerifiedRelease) -> Result<Project, Error> {
        let project = self.signed_project(release)?;
        // A copy step deletes the previous copy or the live data first. Thus nothing that the stack
        // uses may be in the folder of the copy, and no data folder may be in another one.
        let records = self.records().canonicalize().map_err(|_| Error::Storage)?;
        let separate = Error::Stack("the data folders and .release must be separate folders");
        if records.join(ROLLBACK).is_symlink() {
            return Err(separate);
        }
        for source in project.sources() {
            // Compose can make an absent folder later, and then it can be anywhere.
            let source = source.canonicalize().map_err(|_| Error::Stack("a file or folder that a service uses does not exist"))?;
            if source.starts_with(&records) {
                return Err(separate);
            }
        }
        let data = project.data()?;
        let folders: Vec<_> = data.folders.iter().map(|(_, folder)| Path::new(folder)).chain([records.as_path()]).collect();
        if folders.iter().enumerate().any(|(index, one)| folders[..index].iter().any(|other| one.starts_with(other) || other.starts_with(one))) {
            return Err(separate);
        }
        project.check_data_places()?;
        project.check_key_places(&records)?;
        let memory = project.check_mounts()?;
        // A service could also use a file in the copy through a folder that contains .release.
        if project.sources().any(|source| source.canonicalize().is_ok_and(|source| records.starts_with(source))) {
            return Err(separate);
        }
        self.check_memory(&memory)?;
        Ok(project)
    }

    /// Compose uses an existing volume again, also if its options are not the options in the stack files.
    fn check_memory(&self, names: &BTreeSet<String>) -> Result<(), Error> {
        if names.is_empty() {
            return Ok(());
        }
        let volume = |arguments: &[&str]| {
            let mut command = Command::new(&self.docker);
            command.current_dir(&self.directory).arg("volume").args(arguments);
            self.run(command, HEALTH).map_err(|_| Error::Stack("Docker cannot read its volumes"))
        };
        let existing = volume(&["ls", "--quiet"])?;
        for name in String::from_utf8_lossy(&existing).lines().filter(|line| names.contains(*line)) {
            let found: Vec<ExistingVolume> = serde_json::from_slice(&volume(&["inspect", name])?).unwrap_or_default();
            if !matches!(found.as_slice(), [volume] if in_memory(Some(&volume.driver), volume.options.as_ref())) {
                return Err(Error::Stack("a Docker volume of the stack is not in memory"));
            }
        }
        Ok(())
    }

    fn pin(&self, release: &VerifiedRelease) -> Result<(), Error> {
        self.write_images(variables(release))
    }

    fn unpin(&self) -> Result<(), Error> {
        self.write_images(Vec::new())
    }

    fn write_images(&self, images: Vec<(String, String)>) -> Result<(), Error> {
        let path = self.environment();
        let text = fs::read_to_string(&path).map_err(|_| Error::Storage)?;
        let mut lines = other_lines(&text)?;
        lines.extend(images.into_iter().map(|(name, image)| format!("{name}={image}")));
        replace(&path, (lines.join("\n") + "\n").as_bytes())
    }

    fn record(&self, envelope: &[u8]) -> Result<(), Error> {
        replace(&self.records().join(INSTALLED), envelope)
    }

    /// Pin the images of the release, then start its services.
    fn start(&self, release: &VerifiedRelease) -> Result<(), PullError> {
        self.pin(release).map_err(|_| PullError)?;
        self.compose(release, &["up", "--detach", "--no-build", "--pull", "missing", "--wait", "--wait-timeout", "180"], START).map(drop)
    }

    /// Stop each service of the project, also one that a person started from a profile.
    fn stop_services(&self, release: &VerifiedRelease) -> Result<(), PullError> {
        self.compose(release, &["--profile", "*", "stop"], START).map(drop)
    }

    /// Remove the containers that do not run. If Compose stops while it replaces a container, two
    /// containers of one service exist, and the next start fails. All data is in folders.
    fn remove_stopped(&self, release: &VerifiedRelease) -> Result<(), PullError> {
        self.compose(release, &["--profile", "*", "rm", "--force"], START).map(drop)
    }

    /// Every service must run. The required services must also be healthy and have the signed image.
    fn healthy(&self, release: &VerifiedRelease, deadline: Instant) -> Result<bool, PullError> {
        let limit = |deadline: Instant| deadline.checked_duration_since(Instant::now()).ok_or(PullError);
        let expected = self.compose(release, &["config", "--services"], limit(deadline)?)?;
        let output = self.compose(release, &["ps", "--all", "--format", "json"], limit(deadline)?)?;
        let running: Vec<Container> = serde_json::Deserializer::from_slice(&output).into_iter().collect::<Result<_, _>>().map_err(|_| PullError)?;
        let expected = String::from_utf8(expected).map_err(|_| PullError)?;
        Ok(REQUIRED
            .iter()
            .filter(|name| **name != "draft" || image(release, "draft").is_some())
            .all(|name| expected.lines().any(|line| line == *name))
            && expected.lines().all(|name| {
                let signed = SERVICES.iter().find(|(_, services)| services.contains(&name)).map(|(role, _)| image(release, role));
                running.iter().any(|container| {
                    container.service == name
                        && container.state == "running"
                        && (container.health == "healthy" || (container.health.is_empty() && !REQUIRED.contains(&name) && name != SHARE))
                        && signed.is_none_or(|image| image == Some(container.image.as_str()))
                })
            }))
    }

    /// The same name for each copy step in this folder, so that two steps can never run together.
    fn copy_container(&self) -> Result<String, PullError> {
        let metadata = fs::metadata(self.records()).map_err(|_| PullError)?;
        Ok(format!("linchpin-stack-copy-{}-{}", metadata.dev(), metadata.ino()))
    }

    /// Docker reports success if there is no such container.
    fn remove_copy_container(&self) -> Result<(), PullError> {
        let mut command = Command::new(&self.docker);
        command.args(["rm", "--force", &self.copy_container()?]);
        self.run(command, REMOVE).map(drop)
    }

    fn backup_container(&self) -> Result<String, PullError> {
        let metadata = fs::metadata(self.records()).map_err(|_| PullError)?;
        Ok(format!("{BACKUP_CONTAINER}-{}-{}", metadata.dev(), metadata.ino()))
    }

    fn remove_backup_container(&self) -> Result<(), PullError> {
        let mut command = Command::new(&self.docker);
        command.args(["rm", "--force", &self.backup_container()?]);
        self.run(command, REMOVE).map(drop)
    }

    /// Run one copy step as root in a container with no network, because the services own their files.
    fn copy(&self, script: &str, live: &Data, image: &str, place: Place) -> Result<(), PullError> {
        let rollback = self.records().join(match place {
            Place::Release | Place::GuardedRelease => ROLLBACK,
            Place::Apps => APP_ROLLBACK,
        });
        match fs::DirBuilder::new().mode(0o700).create(&rollback) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(PullError),
            _ => (),
        }
        // Through a symbolic link, the copy step would delete files in another folder.
        if !rollback.symlink_metadata().is_ok_and(|rollback| rollback.is_dir()) {
            return Err(PullError);
        }
        let rollback = rollback.to_str().filter(|path| !path.contains(',')).ok_or(PullError)?;
        let mut command = Command::new(&self.docker);
        command.args([
            "run",
            "--rm",
            "--name",
            &self.copy_container()?,
            "--pull",
            "never",
            "--network",
            "none",
            "--read-only",
            "--user",
            "0:0",
            "--cap-drop",
            "ALL",
        ]);
        command.args(["--cap-add", "CHOWN", "--cap-add", "DAC_OVERRIDE", "--cap-add", "FOWNER", "--security-opt", "no-new-privileges"]);
        command.arg("--mount").arg(format!("type=bind,source={rollback},target=/rollback"));
        for (name, folder) in &live.folders {
            command.arg("--mount").arg(format!("type=bind,source={folder},target=/live/{name}"));
        }
        let guarded = match place {
            Place::GuardedRelease => {
                let guard = self.directory.join("data/restore-guard");
                if !guard.symlink_metadata().is_ok_and(|entry| entry.is_dir()) {
                    return Err(PullError);
                }
                let guard = guard.to_str().filter(|path| !path.contains(',')).ok_or(PullError)?;
                command.arg("--mount").arg(format!("type=bind,source={guard},target=/restore-guard"));
                let setup = self.directory.join("data/setup-data");
                if !setup.symlink_metadata().is_ok_and(|entry| entry.is_dir()) {
                    return Err(PullError);
                }
                let setup = setup.to_str().filter(|path| !path.contains(',')).ok_or(PullError)?;
                command.arg("--mount").arg(format!("type=bind,source={setup},target=/setup-data,readonly"));
                Some(if script == RESTORE {
                    format!("{COPY_GUARD_LOCK}{COPY_GUARD_OWNER}{COPY_GUARD_RESTORE}{script}")
                } else if script == CLEAR_GUARD {
                    format!("{COPY_GUARD_LOCK}{COPY_GUARD_OWNER}{script}")
                } else {
                    format!("{COPY_GUARD_LOCK}test ! -e \"$marker\" && test ! -L \"$marker\" || exit 1\n{script}")
                })
            }
            _ => None,
        };
        command.args(["--entrypoint", "/bin/sh", image, "-c", guarded.as_deref().unwrap_or(script)]);
        let result = self.run(command, COPY).map(drop);
        if result.is_err() {
            // After a timeout, only the Docker command has ended. If this also fails, the next copy
            // step cannot start, because the name is in use.
            self.remove_copy_container()?;
        }
        result
    }

    fn run(&self, command: Command, timeout: Duration) -> Result<Vec<u8>, PullError> {
        if self.stuck.get() {
            return Err(PullError);
        }
        // Without the lock, a command only reads.
        let fence = self.fence.borrow().as_ref().map(File::try_clone).transpose().map_err(|_| PullError)?;
        let Some(fence) = fence else { return command::capture(command, timeout) };
        command::capture_fenced(command, timeout, fence, END).map_err(|failed| {
            self.stuck.set(!failed.ended);
            PullError
        })
    }

    /// Run `docker compose` for this folder. A variable of the caller must not replace a value in
    /// `.env`. Each command gets the images of the release in the same way. Thus the project that was
    /// checked is also the project that starts, stops and reports its health.
    fn compose(&self, release: &VerifiedRelease, arguments: &[&str], timeout: Duration) -> Result<Vec<u8>, PullError> {
        let mut command = self.compose_command();
        command.envs(variables(release)).args(arguments);
        self.run(command, timeout)
    }

    /// `docker compose` without the variables of the caller.
    fn compose_command(&self) -> Command {
        let mut command = Command::new(&self.docker);
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(|name| name.starts_with("COMPOSE_") || name.starts_with(VARIABLE_PREFIX)) {
                command.env_remove(name);
            }
        }
        command.current_dir(&self.directory).arg("compose");
        command
    }
}

/// The lines of `.env` that the tool keeps. It refuses a file in which a change of the image lines
/// could change another value, because the project would not be the one that was checked.
fn other_lines(environment: &str) -> Result<Vec<String>, Error> {
    let lines: Vec<_> = environment.lines().filter(|line| !is_image_line(line)).map(str::to_owned).collect();
    if lines.iter().any(|line| line.contains(VARIABLE_PREFIX)) {
        return Err(Error::Stack("a line in .env uses a LINCHPIN_RELEASE_ variable"));
    }
    if lines.iter().all(|line| ends_on_its_line(line)) { Ok(lines) } else { Err(Error::Stack("a quoted value in .env does not end on its line")) }
}

/// Compose continues a value on the next line only if it starts with a quote that is still open. A
/// quote after an odd number of backslashes does not close it. Only a comment can follow the closing quote.
fn ends_on_its_line(line: &str) -> bool {
    let Some((name, value)) = line.split_once(['=', ':']) else { return true };
    let value = value.trim_start();
    let Some(quote) = value.chars().next().filter(|first| ['"', '\''].contains(first)) else { return true };
    if name.trim_start().starts_with('#') {
        return true;
    }
    let text = &value[1..];
    let end = text
        .match_indices(quote)
        .map(|(index, _)| index)
        .find(|index| text[..*index].bytes().rev().take_while(|byte| *byte == b'\\').count() % 2 == 0);
    end.is_some_and(|end| {
        let rest = text[end + 1..].trim_start();
        rest.is_empty() || rest.starts_with('#')
    })
}

/// A line in `.env` that this tool writes and replaces: the image of one role, without quotes or
/// other variables. The tool must not delete another line, because the stack files can use it.
fn is_image_line(line: &str) -> bool {
    let Some((name, image)) = line.split_once('=') else { return false };
    let role = name.strip_prefix(VARIABLE_PREFIX).and_then(|name| name.strip_suffix("_IMAGE"));
    // Schema 5's roles are a subset of schema 4's, so this also recognises every
    // schema-5 line; the legacy `draft` line stays recognised so an update from
    // schema 4 strips it instead of leaving a stale image line behind.
    role.is_some_and(|role| crate::release::IMAGE_ROLES_V4.iter().any(|known| known.to_uppercase() == role))
        && image.chars().all(|character| character.is_ascii_alphanumeric() || "./:@_-".contains(character))
}

/// A Compose project without the images of the Linchpin services and without the `x-` fields, which
/// Compose does not use.
fn fixed_part(project: &[u8]) -> Option<serde_json::Value> {
    let mut project: serde_json::Value = serde_json::from_slice(project).ok()?;
    project.as_object_mut()?.retain(|name, _| !name.starts_with("x-"));
    let services = project.get_mut("services")?.as_object_mut()?;
    for name in SERVICES.iter().flat_map(|(_, services)| *services) {
        if let Some(service) = services.get_mut(*name) {
            service.as_object_mut()?.remove("image");
        }
    }
    Some(project)
}

struct Cutover<'a> {
    stack: &'a Stack,
    candidate: &'a VerifiedRelease,
    candidate_envelope: &'a [u8],
    previous: &'a VerifiedRelease,
    previous_envelope: &'a [u8],
    live: &'a Data,
    image: &'a str,
    /// The new release may have changed the data.
    applied: bool,
}

impl Effects for Cutover<'_> {
    type Error = PullError;

    fn apply(&mut self, _: &Binding, _: &Intent) -> Result<(), PullError> {
        self.applied = true;
        self.stack.start(self.candidate)
    }

    fn new_health(&mut self, _: &Binding, _: &Intent, deadline: Instant) -> Result<bool, PullError> {
        // The record is part of the check: a release that is not recorded is rolled back.
        Ok(self.stack.healthy(self.candidate, deadline)? && self.stack.record(self.candidate_envelope).is_ok())
    }

    fn rollback(&mut self, _: &Binding, _: &Intent) -> Result<(), PullError> {
        self.stack.record(self.previous_envelope).map_err(|_| PullError)?;
        self.stack.restore(self.previous, self.live, self.image)
    }

    fn rollback_needs_restart(&self) -> bool {
        self.previous.manifest().recovery_guard
    }

    fn previous_health(&mut self, _: &Binding, _: &Intent, deadline: Instant) -> Result<bool, PullError> {
        self.stack.healthy(self.previous, deadline)
    }
}

/// The already approved bytes, in the form that the preparation step reads twice.
struct Envelope<'a>(&'a [u8]);

impl ReleaseFeed for Envelope<'_> {
    fn fetch_current(&self) -> Result<Vec<u8>, FeedError> {
        Ok(self.0.to_vec())
    }
}

#[derive(Deserialize)]
struct Project {
    /// All that must be the same for each release.
    #[serde(skip)]
    fixed: serde_json::Value,
    name: String,
    services: BTreeMap<String, Service>,
    #[serde(default)]
    volumes: BTreeMap<String, NamedVolume>,
    #[serde(default)]
    secrets: BTreeMap<String, IgnoredAny>,
    #[serde(default)]
    configs: BTreeMap<String, IgnoredAny>,
}

#[derive(Deserialize)]
struct Service {
    image: Option<String>,
    entrypoint: Option<Vec<String>>,
    command: Option<Vec<String>>,
    #[serde(default)]
    volumes: Vec<Volume>,
    #[serde(default)]
    tmpfs: Vec<String>,
    #[serde(default)]
    cap_add: Vec<String>,
    #[serde(default)]
    cap_drop: Vec<String>,
    #[serde(default)]
    read_only: bool,
    network_mode: Option<String>,
    user: Option<String>,
    #[serde(default)]
    depends_on: serde_json::Value,
    #[serde(flatten)]
    other: BTreeMap<String, IgnoredAny>,
}

/// The parts of the auth and app configurations that say where the services write.
#[derive(Deserialize)]
struct AuthPlaces {
    data_directory: PathBuf,
}

#[derive(Deserialize)]
struct AppPlaces {
    sign: Option<StatePlace>,
    firm_settings: Option<StatePlace>,
    capture: Option<CapturePlace>,
}

#[derive(Deserialize)]
struct StatePlace {
    state_dir: PathBuf,
}

#[derive(Deserialize)]
struct CapturePlace {
    data_dir: PathBuf,
}

/// The part of the plugin service configuration that says where the data and the keys are.
#[derive(Deserialize)]
struct KeyPlaces {
    database: PathBuf,
    receipt_file: PathBuf,
    draft: Option<ReceiptPlace>,
    finance: Option<ReceiptPlace>,
    time: Option<ReceiptPlace>,
    assistant: Option<ReceiptPlace>,
    vault_key_file: Option<PathBuf>,
    canlii_key_mount: Option<PathBuf>,
    #[serde(default)]
    key_mounts: BTreeMap<String, PathBuf>,
}

/// The part of the Draft service configuration that says where the documents and their key are.
#[derive(Deserialize)]
struct DraftState {
    state_dir: PathBuf,
}

/// The data that a rollback restores, as names in the copy and folders on this computer. The name is
/// the service, or `mail` for the mail setting.
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Data {
    project: String,
    folders: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct ReceiptPlace {
    receipt_file: PathBuf,
}

#[derive(Deserialize)]
struct NamedVolume {
    name: String,
    #[serde(default)]
    external: bool,
    driver_opts: Option<BTreeMap<String, String>>,
    driver: Option<String>,
}

#[derive(Deserialize)]
struct ExistingVolume {
    #[serde(rename = "Driver")]
    driver: String,
    #[serde(rename = "Options")]
    options: Option<BTreeMap<String, String>>,
}

/// These options give a new, empty memory disk, which shares no files with another mount.
fn in_memory(driver: Option<&str>, options: Option<&BTreeMap<String, String>>) -> bool {
    driver.is_none_or(|driver| driver == "local")
        && options.is_some_and(|options| {
            ["type", "device"].iter().all(|name| options.get(*name).is_some_and(|value| value == "tmpfs"))
                && options.iter().all(|(name, value)| match name.as_str() {
                    "type" | "device" => true,
                    "o" => value.split(',').all(|option| ["size=", "mode=", "uid=", "gid="].iter().any(|known| option.starts_with(known))),
                    _ => false,
                })
        })
}

#[derive(Deserialize)]
struct Volume {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    source: String,
    target: String,
    #[serde(default)]
    read_only: bool,
}

#[derive(Deserialize)]
struct Container {
    #[serde(rename = "Service")]
    service: String,
    #[serde(rename = "State")]
    state: String,
    #[serde(rename = "Health", default)]
    health: String,
    #[serde(rename = "Image")]
    image: String,
}

impl Project {
    /// Each file and folder on this computer that a service uses.
    fn sources(&self) -> impl Iterator<Item = &Path> {
        self.services.values().flat_map(|service| &service.volumes).filter(|volume| volume.kind == "bind").map(|volume| Path::new(&volume.source))
    }

    /// Only mounts with a known place are safe. A secret, a configuration or a mount of another
    /// container can replace a checked file, and each other volume can be a second name of a folder.
    /// The result is the Docker volumes in memory.
    fn check_mounts(&self) -> Result<BTreeSet<String>, Error> {
        let mut memory = BTreeSet::new();
        for volume in self.services.values().flat_map(|service| &service.volumes) {
            match (volume.kind.as_str(), self.volumes.get(&volume.source)) {
                ("bind" | "tmpfs", _) => (),
                ("volume", Some(volume)) if volume.is_memory() => _ = memory.insert(volume.name.clone()),
                _ => return Err(Error::Stack("services can use only folders, tmpfs and Docker volumes in memory")),
            }
        }
        if !self.secrets.is_empty() || !self.configs.is_empty() {
            return Err(Error::Stack("services can use only folders, tmpfs and Docker volumes in memory"));
        }
        // The restore guard's narrower permissions were checked in signed_project.
        if self.services.iter().filter(|(name, _)| name.as_str() != GUARD_INIT).any(|(name, service)| {
            !service.cap_add.iter().all(|right| [INIT, "backup", "restore"].contains(&name.as_str()) && OWNER_RIGHTS.contains(&right.as_str()))
        }) {
            return Err(Error::Stack("a service has rights that the tool does not support"));
        }
        if self.services.values().flat_map(|service| service.other.keys()).any(|field| !HARMLESS.contains(&field.as_str())) {
            return Err(Error::Stack("a service has a Compose field that the tool does not support"));
        }
        // A memory disk in a mounted folder hides a part of the data, which is lost at each stop.
        let visible = |service: &Service| {
            let normal = |path: &Path| path.is_absolute() && path.components().all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
            let (memory, mounts): (Vec<_>, Vec<_>) = service.volumes.iter().partition(|volume| volume.kind == "tmpfs");
            let options = service.tmpfs.iter().map(|entry| entry.split(':').next().unwrap_or_default());
            mounts.iter().all(|mount| normal(Path::new(&mount.target)))
                && options
                    .chain(memory.iter().map(|volume| volume.target.as_str()))
                    .map(Path::new)
                    .all(|memory| normal(memory) && !mounts.iter().any(|mount| memory.starts_with(&mount.target)))
        };
        if !self.services.values().all(visible) {
            return Err(Error::Stack("a tmpfs is in a mounted folder, or a mount path is not absolute"));
        }
        Ok(memory)
    }

    /// The writable data of the Linchpin services. Unknown writable data is refused, because a
    /// rollback would not restore it.
    fn data(&self) -> Result<Data, Error> {
        let mut folders = Vec::new();
        // `auth` has two of these folders.
        for (name, _) in DATA.into_iter().filter(|place| *place != MAIL) {
            for volume in self.services.get(name).map(|service| service.volumes.as_slice()).unwrap_or_default() {
                let place = (name, volume.target.as_str());
                // The service reads this mount in place of the file or folder that is copied.
                let inside = |(service, data): &(&str, &str)| *service == name && Path::new(&volume.target).starts_with(data);
                if volume.read_only && !DATA.contains(&place) && DATA.iter().any(inside) {
                    return Err(Error::Stack("a mount is inside a data folder, so an update does not copy it"));
                }
                if volume.read_only || volume.kind == "tmpfs" || NOT_COPIED.contains(&place) {
                    continue;
                }
                if !DATA.contains(&place) {
                    return Err(Error::Stack("a service has writable data that a rollback cannot restore"));
                }
                // A Docker volume can be a part or a second name of other data.
                let folder = if volume.kind == "bind" { Path::new(&volume.source).canonicalize().ok() } else { None };
                let folder = folder.as_deref().and_then(Path::to_str).filter(|folder| !folder.contains(','));
                let copy = if place == MAIL { "mail" } else { name };
                folders.push((copy.to_owned(), folder.ok_or(Error::Stack("the data of a service is not in a folder"))?.to_owned()));
            }
        }
        let share = self.services.contains_key(SHARE).then_some(SHARE);
        if ["auth", "plugins"]
            .into_iter()
            .chain(self.services.contains_key("draft").then_some("draft"))
            .chain(share)
            .all(|name| folders.iter().any(|(service, _)| service == name))
        {
            Ok(Data { project: self.name.clone(), folders })
        } else {
            Err(Error::Stack("the data of a service was not found"))
        }
    }

    /// `auth`, `app`, `share` and `draft` must keep their data in the folders that an update copies.
    fn check_data_places(&self) -> Result<(), Error> {
        let (Some(auth), Some(app)) = (self.services.get("auth"), self.services.get("app")) else {
            return Err(Error::Stack("a Linchpin service is absent"));
        };
        let auth_places: AuthPlaces = auth.configuration(&AUTH).ok_or(Error::Stack("the auth service configuration cannot be read"))?;
        let app_places: AppPlaces = app.configuration(&APP).ok_or(Error::Stack("the app service configuration cannot be read"))?;
        let copied = |name, service: &Service, path: &Path| service.place(path).is_some_and(|(target, _)| DATA.contains(&(name, target)));
        if !copied("auth", auth, &auth_places.data_directory) {
            return Err(Error::Stack("the auth data is not in the data that an update copies"));
        }
        let state = [app_places.sign, app_places.firm_settings].into_iter().flatten().map(|place| place.state_dir);
        if state.chain(app_places.capture.map(|place| place.data_dir)).any(|path| !copied("app", app, &path)) {
            return Err(Error::Stack("the app data is not in the data that an update copies"));
        }
        if self.services.get(SHARE).is_some_and(|share| !share.starts_share()) {
            return Err(Error::Stack("the share service does not have the start command of the guided setup"));
        }
        let Some(draft) = self.services.get("draft") else { return Ok(()) };
        let draft_state: DraftState = draft
            .configuration(if draft.entrypoint.is_none() { &DRAFT[1..] } else { &DRAFT })
            .ok_or(Error::Stack("the Draft service configuration cannot be read"))?;
        if !copied("draft", draft, &draft_state.state_dir) {
            return Err(Error::Stack("the Draft data is not in the data that an update copies"));
        }
        Ok(())
    }

    /// The vault key and each plain-text plugin key must be outside the copied data, also when the
    /// configuration gives them another place.
    fn check_key_places(&self, records: &Path) -> Result<(), Error> {
        let plugins = self.services.get("plugins").ok_or(Error::Stack("a Linchpin service is absent"))?;
        let places: KeyPlaces = plugins
            .configuration(if plugins.entrypoint.is_none() { &PLUGINS[1..] } else { &PLUGINS })
            .ok_or(Error::Stack("the plugin service configuration cannot be read"))?;
        // The encrypted keys are beside the database.
        let target = |path: &Path| plugins.place(path).map(|(target, _)| target);
        if !target(&places.database).is_some_and(|target| DATA.contains(&("plugins", target))) {
            return Err(Error::Stack("the plugin database is not in the data that an update copies"));
        }
        let receipts = [
            Some(&places.receipt_file),
            places.draft.as_ref().map(|app| &app.receipt_file),
            places.finance.as_ref().map(|app| &app.receipt_file),
            places.time.as_ref().map(|app| &app.receipt_file),
            places.assistant.as_ref().map(|app| &app.receipt_file),
        ];
        if receipts.into_iter().flatten().any(|path| target(path).is_none_or(|target| NOT_COPIED.contains(&("plugins", target)))) {
            return Err(Error::Stack("a plugin receipt is not in the data that an update copies"));
        }
        // Without a value, the vault key is beside the database.
        let vault = places.vault_key_file.ok_or(Error::Stack("vault_key_file is not set, so the vault key is in the plugin data"))?;
        let data = self.data()?;
        let separate = |path: &Path| {
            plugins.place(path).is_some_and(|(target, key)| {
                NOT_COPIED.contains(&("plugins", target))
                    && !key.starts_with(records)
                    && data.folders.iter().all(|(_, copied)| !key.starts_with(copied))
            })
        };
        let inside = Error::Stack("a plugin key is in the data that an update copies");
        if !separate(&vault) {
            return Err(inside);
        }
        let in_memory = |path: &Path| plugins.memory(path).and_then(|source| self.volumes.get(source)).is_some_and(NamedVolume::is_memory);
        if places.canlii_key_mount.iter().chain(places.key_mounts.values()).all(|path| separate(path) || in_memory(path)) {
            Ok(())
        } else {
            Err(inside)
        }
    }
}

impl NamedVolume {
    fn is_memory(&self) -> bool {
        !self.external && in_memory(self.driver.as_deref(), self.driver_opts.as_ref())
    }
}

impl Service {
    fn starts_after(&self, dependency: &str) -> bool {
        self.depends_on.get(dependency).is_some_and(|value| {
            value.get("condition").and_then(serde_json::Value::as_str) == Some("service_started")
                && value.get("required").is_none_or(|required| required.as_bool() == Some(true))
        })
    }

    fn guard_bind(&self, source: &Path, target: &str, read_only: bool) -> bool {
        let mut mounts = self.volumes.iter().filter(|volume| Path::new(&volume.target).starts_with(target));
        matches!(mounts.next(), Some(volume)
            if volume.target == target && volume.kind == "bind" && Path::new(&volume.source) == source && volume.read_only == read_only)
            && mounts.next().is_none()
    }

    fn has_guard_permissions(&self, directory: &Path) -> bool {
        self.cap_add == ["DAC_OVERRIDE"]
            && self.cap_drop == ["ALL"]
            && self.read_only
            && self.network_mode.as_deref() == Some("none")
            && self.user.as_deref() == Some("0:0")
            && self.tmpfs.is_empty()
            && self.volumes.len() == 3
            && [
                ("compose.yaml", "/stack.yaml", true),
                ("data/setup-data", "/data/setup-data", true),
                ("data/restore-guard", "/data/restore-guard", false),
            ]
            .iter()
            .all(|(source, target, read_only)| {
                let source = directory.join(source);
                self.volumes.iter().any(|volume| {
                    volume.kind == "bind" && Path::new(&volume.source) == source && volume.target == *target && volume.read_only == *read_only
                })
            })
    }

    fn has_restore_guard(&self) -> bool {
        matches!(self.entrypoint.as_deref(), Some([shell, option, script, name])
            if shell == "/bin/sh" && option == "-ec" && name == "restore-guard" && script.replace("$$", "$") == RESTORE_GUARD)
    }

    /// A guided restore guard runs the command unchanged after checking recovery.
    fn startup_command(&self) -> Vec<&String> {
        self.entrypoint.iter().filter(|_| !self.has_restore_guard()).chain(&self.command).flatten().collect()
    }

    /// Read the configuration that the service uses. The command must be exactly `expected`, so that
    /// there is no doubt which file that is.
    fn configuration<T: DeserializeOwned>(&self, expected: &[&str]) -> Option<T> {
        let command = self.startup_command();
        if command.len() != expected.len() || !command.iter().zip(expected).all(|(part, expected)| *expected == CONFIG || part == expected) {
            return None;
        }
        let path = command[expected.iter().position(|part| *part == CONFIG)?];
        serde_json::from_slice(&fs::read(self.place(Path::new(path))?.1).ok()?).ok()
    }

    fn starts_share(&self) -> bool {
        let command = self.startup_command();
        // Compose writes each `$` of the text as `$$`.
        matches!(command.as_slice(), [shell, option, text] if *shell == "/bin/sh" && *option == "-c" && text.replace("$$", "$") == SHARE_START)
    }

    /// The mount that a container path uses. Docker uses the most specific mount.
    fn mount(&self, path: &Path) -> Option<&Volume> {
        self.volumes.iter().filter(|volume| path.starts_with(&volume.target)).max_by_key(|volume| volume.target.len())
    }

    /// The volume that is mounted at this path. A path below it could go through a symbolic link.
    fn memory(&self, path: &Path) -> Option<&str> {
        let volume = self.mount(path)?;
        (volume.kind == "volume" && path == Path::new(&volume.target) && NOT_COPIED.contains(&("plugins", &volume.target))).then_some(&volume.source)
    }

    /// The mount and the place on this computer of a path in a mounted folder. A symbolic link or
    /// `..` is refused, because it can have another meaning inside the container.
    fn place(&self, path: &Path) -> Option<(&str, PathBuf)> {
        if !path.is_absolute() || !path.components().all(|part| matches!(part, Component::RootDir | Component::Normal(_))) {
            return None;
        }
        let volume = self.mount(path).filter(|volume| volume.kind == "bind")?;
        let mut place = Path::new(&volume.source).canonicalize().ok()?;
        for part in path.strip_prefix(&volume.target).ok()? {
            place.push(part);
            if place.is_symlink() {
                return None;
            }
        }
        Some((&volume.target, place))
    }
}

fn release_copy_place(release: &VerifiedRelease) -> Place {
    if release.manifest().recovery_guard { Place::GuardedRelease } else { Place::Release }
}

fn image<'a>(release: &'a VerifiedRelease, role: &str) -> Option<&'a str> {
    release.manifest().images.iter().find(|image| image.role == role).map(|image| image.reference.as_str())
}

fn variables(release: &VerifiedRelease) -> Vec<(String, String)> {
    release.manifest().images.iter().map(|image| (format!("{VARIABLE_PREFIX}{}_IMAGE", image.role.to_uppercase()), image.reference.clone())).collect()
}

fn identity(release: &VerifiedRelease) -> String {
    let hash: String = release.manifest_hash().iter().take(16).map(|byte| format!("{byte:02x}")).collect();
    format!("{}-{hash}", release.manifest().revision)
}

fn published(envelope: &[u8], verify: Verify) -> Result<VerifiedRelease, Error> {
    verify(envelope).ok().filter(VerifiedRelease::is_published).ok_or(Error::Release)
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, Error> {
    let file = File::open(path).map_err(|_| Error::Release)?;
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(Error::Release);
    }
    let mut bytes = Vec::new();
    file.take(MAX_ENVELOPE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|_| Error::Release)?;
    if bytes.len() > MAX_ENVELOPE_BYTES { Err(Error::Release) } else { Ok(bytes) }
}

/// Replace a file so that a crash leaves the old or the new content. The file is owner-only.
fn replace(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let write = || -> io::Result<()> {
        let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let mut pending = tempfile::NamedTempFile::new_in(directory)?;
        pending.as_file().set_permissions(fs::Permissions::from_mode(0o600))?;
        pending.write_all(bytes)?;
        pending.as_file().sync_all()?;
        pending.persist(path)?;
        File::open(directory)?.sync_all()
    };
    write().map_err(|_| Error::Storage)
}
