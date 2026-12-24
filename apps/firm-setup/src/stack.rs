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
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use serde::Deserialize;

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

#[cfg(test)]
mod tests;

/// The folder in the stack that holds the records of this module.
const RECORDS: &str = ".release";
const INSTALLED: &str = "installed-release.json";
const LOCK: &str = "stack.lock";
const ROLLBACK: &str = "rollback";
/// In the rollback folder: the signed release that the copied data belongs to. It exists only
/// while the copy is complete.
const COPIED: &str = "copied-release.json";
const VARIABLE_PREFIX: &str = "LINCHPIN_RELEASE_";
const START: Duration = Duration::from_secs(300);
const HEALTH: Duration = Duration::from_secs(10);
/// The time that a killed command has to end.
const END: Duration = Duration::from_secs(30);
const REMOVE: Duration = Duration::from_secs(60);
const COPY: Duration = Duration::from_secs(1800);

/// The Compose services that run each image role. The other roles have no service yet.
const SERVICES: [(&str, &[&str]); 4] =
    [("app", &["app"]), ("auth", &["auth", "init", "admin-link"]), ("share", &["share"]), ("plugins", &["plugins"])];
/// These must be in the stack, and Compose must report them as healthy.
const REQUIRED: [&str; 3] = ["app", "auth", "plugins"];
/// The data that a rollback restores.
const DATA: [(&str, &str); 4] =
    [("app", "/instance/app-state"), ("auth", "/instance/state"), ("plugins", "/instance/state"), ("share", "/instance/share-state")];
/// Writable, but never copied: the vault key must not be beside the keys that it opens, and the
/// other folder holds a plain-text key in memory.
const NOT_COPIED: [(&str, &str); 2] = [("plugins", "/instance/vault-key"), ("plugins", "/instance/canlii-key")];

// `cp`, `find` and `diff` are in the release images. Every step checks all folders before it changes one.
// `sync -f` waits only for the disk of that folder. A plain `sync` also waits for each other disk.
const SAVE: &str = "set -eu; rm -rf /rollback/data; mkdir -m 700 /rollback/data
for live in /live/*; do test ! -e \"$live/plugin-vault.key\"; done
for live in /live/*; do copy=/rollback/data/${live##*/}; mkdir \"$copy\"; cp -a \"$live/.\" \"$copy/\"; diff -r --no-dereference \"$live/\" \"$copy/\" >/dev/null; done
sync -f /rollback/data";
const RESTORE: &str = "set -eu
for live in /live/*; do test -d \"/rollback/data/${live##*/}\"; done
for live in /live/*; do copy=/rollback/data/${live##*/}; find \"$live/\" -mindepth 1 -delete; cp -a \"$copy/.\" \"$live/\"; diff -r --no-dereference \"$copy/\" \"$live/\" >/dev/null; done
for live in /live/*; do sync -f \"$live/\"; done";
const DISCARD: &str = "set -eu; rm -rf /rollback/data";

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The release file is absent, not valid, withdrawn, or not newer.
    Release,
    /// The operator named another release than the one in the file.
    NotApproved,
    /// The stack folder or its Compose configuration does not fit this release.
    Stack(&'static str),
    AlreadyInstalled,
    NotInstalled,
    Busy,
    /// Docker did not confirm that a copy step of an earlier command has ended.
    CopyActive,
    /// An earlier change did not finish. A person must look at it.
    Interrupted,
    /// The images could not be downloaded and checked. The stack did not change.
    Images,
    /// The installed release is not healthy, so a rollback would have no safe target.
    Unhealthy,
    /// The first start failed. The data from before the installation is back.
    Start,
    /// The data could not be copied before the first start.
    Copy,
    Storage,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Release => "The release file is absent, not valid, withdrawn, or not newer than the last accepted release. Nothing changed.",
            Self::NotApproved => "The approved release name is not the name in the release file. Nothing changed.",
            Self::Stack(reason) => return write!(f, "The stack folder does not fit this release: {reason}. Nothing changed."),
            Self::AlreadyInstalled => "A release is already installed. Use update.",
            Self::NotInstalled => "No release is installed in this folder. Use install.",
            Self::Busy => "Another install or update is active in this folder.",
            Self::CopyActive => "Docker could not confirm that an earlier copy step has ended. Make sure that Docker runs, then try again.",
            Self::Interrupted => "An earlier install or update did not finish. Run recover.",
            Self::Images => "The images could not be downloaded and checked. The running services did not change.",
            Self::Unhealthy => "The installed release is not healthy. Repair it before an update.",
            Self::Start => "The release did not start correctly. The services are stopped, and the data from before the installation is back.",
            Self::Copy => "The data could not be copied before the installation. The services are stopped. The data did not change.",
            Self::Storage => "A file in the stack folder could not be read or written.",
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
        Self::with(directory, Path::new("docker"), verify_configured)
    }

    fn with(directory: &Path, docker: &Path, verify: Verify) -> Result<Self, Error> {
        let directory = directory.canonicalize().map_err(|_| Error::Storage)?;
        if !directory.join(".env").is_file() {
            return Err(Error::Stack("it has no .env file"));
        }
        Ok(Self { directory, docker: docker.to_owned(), verify, fence: RefCell::new(None), stuck: Cell::new(false) })
    }

    pub fn installed(&self) -> Result<Option<VerifiedRelease>, Error> {
        let path = self.records().join(INSTALLED);
        match path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Error::Storage),
            Ok(_) => published(&read_bounded(&path)?, self.verify).map(Some),
        }
    }

    /// Install the first release in a stack that setup prepared and that holds no release yet.
    pub fn install(&self, release: &Path, approved: &str, engine: &mut impl ImageEngine) -> Result<(), Error> {
        let _lock = self.lock()?;
        if self.installed()?.is_some() {
            return Err(Error::AlreadyInstalled);
        }
        if self.copy_is_complete()? {
            return Err(Error::Interrupted);
        }
        let (envelope, release) = self.approve(release, approved)?;
        self.project(&release)?;
        self.prepare(&envelope, &release, engine)?;
        let project = self.project(&release)?;
        let (live, image) = (project.data()?, image(&release, "auth").ok_or(Error::Release)?);
        self.pin(&release)?;
        // Setup already made data in this stack. A release that fails must not change it.
        if self.compose(&["stop"], START).is_err() || self.save(&envelope, &live, image).is_err() {
            self.forget_copy()?;
            self.unpin()?;
            return Err(Error::Copy);
        }
        if self.start().is_ok() && self.healthy(&release, Instant::now() + HEALTH) == Ok(true) && self.record(&envelope).is_ok() {
            // With a recorded release, the copy is no longer used, also if it cannot be deleted now.
            let _ = self.forget_copy();
            let _ = self.copy(DISCARD, &live, image);
            return Ok(());
        }
        self.undo_install(&live, image)?;
        Err(Error::Start)
    }

    /// Put back the data from before the first installation. The services stay stopped.
    fn undo_install(&self, live: &[(String, Volume)], image: &str) -> Result<(), Error> {
        // With a record of the release, `recover` would start it on data that is not fully restored.
        // Thus the record must be gone from the disk first.
        match fs::remove_file(self.records().join(INSTALLED)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(Error::Interrupted),
            _ => File::open(self.records()).and_then(|records| records.sync_all()).map_err(|_| Error::Interrupted)?,
        }
        self.compose(&["stop"], START).map_err(|_| Error::Interrupted)?;
        self.copy(RESTORE, live, image).map_err(|_| Error::Interrupted)?;
        self.forget_copy()?;
        self.unpin()?;
        let _ = self.copy(DISCARD, live, image);
        Ok(())
    }

    /// Replace the installed release with a newer one, or return to the installed release.
    pub fn update(&self, release: &Path, approved: &str, engine: &mut impl ImageEngine) -> Result<Updated, Error> {
        let _lock = self.lock()?;
        let previous = self.installed()?.ok_or(Error::NotInstalled)?;
        let previous_envelope = read_bounded(&self.records().join(INSTALLED))?;
        let generation = match journal::status(&self.records()).map_err(|_| Error::Interrupted)? {
            Status::Empty => 1,
            Status::Terminal { outcome: journal::Terminal::Succeeded | journal::Terminal::VerifiedRollback, binding, .. } => binding.generation + 1,
            _ => return Err(Error::Interrupted),
        };
        let (envelope, candidate) = self.approve(release, approved)?;
        if candidate.manifest().revision <= previous.manifest().revision {
            return Err(Error::Release);
        }
        if self.healthy(&previous, Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        let project = self.project(&candidate)?;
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
        // Only a stopped service has data that is safe to copy.
        let saved = self.compose(&["stop"], START).is_ok() && self.save(&previous_envelope, &live, &image).is_ok();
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
            _ if effects.applied => return Ok(Updated::ManualRecovery),
            // The data and the pinned images did not change, so the previous release can start. Its
            // data then changes, so the copy must not replace it later.
            _ if self.forget_copy().is_ok() && self.start().is_ok() && self.healthy(&previous, Instant::now() + HEALTH) == Ok(true) => {
                Updated::NotStarted
            }
            _ => return Ok(Updated::ManualRecovery),
        };
        // The next update also removes an old copy, so a failure here does not change the result.
        let _ = self.forget_copy();
        let _ = self.copy(DISCARD, &live, &image);
        Ok(result)
    }

    /// Return to the data and the release from before an install or update that was interrupted.
    pub fn recover(&self) -> Result<Recovered, Error> {
        let _lock = self.lock()?;
        outcome::clear(&self.records()).map_err(|_| Error::Storage)?;
        let copied = self.copy_is_complete()?;
        let Some(installed) = self.installed()? else {
            if copied {
                let (_, release) = self.copied_release()?;
                let project = self.project(&release)?;
                self.undo_install(&project.data()?, image(&release, "auth").ok_or(Error::Release)?)?;
            } else {
                self.unpin()?;
            }
            return Ok(Recovered::NotInstalled);
        };
        // After a completed update, the copy is old and must not replace newer data.
        let restore = copied && self.settled().is_err();
        let release = if restore { self.copied_release()? } else { (read_bounded(&self.records().join(INSTALLED))?, installed) };
        let (envelope, release) = release;
        let project = self.project(&release)?;
        let (live, image) = (project.data()?, image(&release, "auth").ok_or(Error::Release)?);
        if restore {
            self.record(&envelope)?;
            self.restore(&release, &live, image).map_err(|_| Error::Unhealthy)?;
        } else {
            // The update did not change the data or the pinned images.
            self.start().map_err(|_| Error::Unhealthy)?;
        }
        if self.healthy(&release, Instant::now() + HEALTH) != Ok(true) {
            return Err(Error::Unhealthy);
        }
        self.forget_copy()?;
        journal::clear(&self.records()).map_err(|_| Error::Storage)?;
        let _ = self.copy(DISCARD, &live, image);
        Ok(Recovered::Installed)
    }

    /// Copy the data of the stopped services, then record that the copy is complete and which
    /// release can use it.
    fn save(&self, release: &[u8], live: &[(String, Volume)], image: &str) -> Result<(), PullError> {
        self.forget_copy().map_err(|_| PullError)?;
        self.copy(SAVE, live, image)?;
        replace(&self.records().join(ROLLBACK).join(COPIED), release).map_err(|_| PullError)
    }

    fn copy_is_complete(&self) -> Result<bool, Error> {
        self.records().join(ROLLBACK).join(COPIED).try_exists().map_err(|_| Error::Storage)
    }

    fn copied_release(&self) -> Result<(Vec<u8>, VerifiedRelease), Error> {
        let envelope = read_bounded(&self.records().join(ROLLBACK).join(COPIED))?;
        let release = published(&envelope, self.verify)?;
        Ok((envelope, release))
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
    fn restore(&self, release: &VerifiedRelease, live: &[(String, Volume)], image: &str) -> Result<(), PullError> {
        self.compose(&["stop"], START)?;
        self.copy(RESTORE, live, image)?;
        self.pin(release).map_err(|_| PullError)?;
        self.start()
    }

    /// Start the installed release and check it.
    pub fn start_installed(&self) -> Result<(), Error> {
        let _lock = self.lock()?;
        let release = self.settled()?;
        self.project(&release)?;
        if self.start().is_ok() && self.healthy(&release, Instant::now() + HEALTH) == Ok(true) { Ok(()) } else { Err(Error::Unhealthy) }
    }

    pub fn stop(&self) -> Result<(), Error> {
        let _lock = self.lock()?;
        self.settled()?;
        self.compose(&["stop"], START).map(drop).map_err(|_| Error::Stack("Docker could not stop the services"))
    }

    /// Check that the installed release runs, is healthy and has the signed images.
    pub fn check(&self) -> Result<VerifiedRelease, Error> {
        let release = self.settled()?;
        if self.healthy(&release, Instant::now() + HEALTH) == Ok(true) { Ok(release) } else { Err(Error::Unhealthy) }
    }

    /// The installed release, if no update is active or interrupted.
    fn settled(&self) -> Result<VerifiedRelease, Error> {
        let release = self.installed()?.ok_or(Error::NotInstalled)?;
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
        // A copy step continues in Docker if its tool was stopped. It must end before anything else.
        self.remove_copy_container().map_err(|_| Error::CopyActive)?;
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

    /// Read the Compose project as it would be with this release, and refuse a project that
    /// would not run the signed images or that has data outside the rollback copy.
    fn project(&self, release: &VerifiedRelease) -> Result<Project, Error> {
        let mut command = self.command();
        command.envs(variables(release)).args(["--profile", "*", "config", "--format", "json"]);
        let output = self.run(command, HEALTH).map_err(|_| Error::Stack("Docker Compose cannot read it with these images"))?;
        let project: Project = serde_json::from_slice(&output).map_err(|_| Error::Stack("its Compose configuration is not supported"))?;
        for (role, services) in SERVICES {
            for name in services {
                match (project.services.get(*name), image(release, role)) {
                    (Some(service), Some(image)) if service.image.as_deref() == Some(image) => (),
                    (Some(_), _) => return Err(Error::Stack("a Linchpin service does not use the signed image")),
                    (None, _) if REQUIRED.contains(name) => return Err(Error::Stack("a Linchpin service is absent")),
                    (None, _) => (),
                }
            }
        }
        // The signature does not cover the other services, for example the edge. The stack files must pin them.
        if project.services.values().any(|service| service.image.as_deref().is_none_or(|image| !image.contains("@sha256:"))) {
            return Err(Error::Stack("each other service must have an image with a sha256 digest"));
        }
        project.data()?;
        project.check_key_places()?;
        Ok(project)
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
        let mut lines: Vec<String> = text.lines().filter(|line| !line.trim_start().starts_with(VARIABLE_PREFIX)).map(str::to_owned).collect();
        lines.extend(images.into_iter().map(|(name, image)| format!("{name}={image}")));
        replace(&path, (lines.join("\n") + "\n").as_bytes())
    }

    fn record(&self, envelope: &[u8]) -> Result<(), Error> {
        replace(&self.records().join(INSTALLED), envelope)
    }

    fn start(&self) -> Result<(), PullError> {
        self.compose(&["up", "--detach", "--no-build", "--pull", "missing", "--wait", "--wait-timeout", "180"], START).map(drop)
    }

    /// Every service must run. The required services must also be healthy and have the signed image.
    fn healthy(&self, release: &VerifiedRelease, deadline: Instant) -> Result<bool, PullError> {
        let limit = |deadline: Instant| deadline.checked_duration_since(Instant::now()).ok_or(PullError);
        let expected = self.compose(&["config", "--services"], limit(deadline)?)?;
        let output = self.compose(&["ps", "--all", "--format", "json"], limit(deadline)?)?;
        let running: Vec<Container> = serde_json::Deserializer::from_slice(&output).into_iter().collect::<Result<_, _>>().map_err(|_| PullError)?;
        let expected = String::from_utf8(expected).map_err(|_| PullError)?;
        Ok(REQUIRED.iter().all(|name| expected.lines().any(|line| line == *name))
            && expected.lines().all(|name| {
                let signed = SERVICES.iter().find(|(_, services)| services.contains(&name)).map(|(role, _)| image(release, role));
                running.iter().any(|container| {
                    container.service == name
                        && container.state == "running"
                        && (container.health == "healthy" || (container.health.is_empty() && !REQUIRED.contains(&name)))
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

    /// Run one copy step as root in a container with no network, because the services own their files.
    fn copy(&self, script: &str, live: &[(String, Volume)], image: &str) -> Result<(), PullError> {
        let rollback = self.records().join(ROLLBACK);
        match fs::DirBuilder::new().mode(0o700).create(&rollback) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(PullError),
            _ => (),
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
        for (name, volume) in live {
            command.arg("--mount").arg(format!("type={},source={},target=/live/{name}", volume.kind, volume.source));
        }
        command.args(["--entrypoint", "/bin/sh", image, "-c", script]);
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

    fn compose(&self, arguments: &[&str], timeout: Duration) -> Result<Vec<u8>, PullError> {
        let mut command = self.command();
        command.args(arguments);
        self.run(command, timeout)
    }

    /// `docker compose` for this folder. A variable of the caller must not replace a value in `.env`.
    fn command(&self) -> Command {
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

struct Cutover<'a> {
    stack: &'a Stack,
    candidate: &'a VerifiedRelease,
    candidate_envelope: &'a [u8],
    previous: &'a VerifiedRelease,
    previous_envelope: &'a [u8],
    live: &'a [(String, Volume)],
    image: &'a str,
    /// The new release may have changed the data.
    applied: bool,
}

impl Effects for Cutover<'_> {
    type Error = PullError;

    fn apply(&mut self, _: &Binding, _: &Intent) -> Result<(), PullError> {
        self.applied = true;
        self.stack.pin(self.candidate).map_err(|_| PullError)?;
        self.stack.start()
    }

    fn new_health(&mut self, _: &Binding, _: &Intent, deadline: Instant) -> Result<bool, PullError> {
        // The record is part of the check: a release that is not recorded is rolled back.
        Ok(self.stack.healthy(self.candidate, deadline)? && self.stack.record(self.candidate_envelope).is_ok())
    }

    fn rollback(&mut self, _: &Binding, _: &Intent) -> Result<(), PullError> {
        self.stack.record(self.previous_envelope).map_err(|_| PullError)?;
        self.stack.restore(self.previous, self.live, self.image)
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
    name: String,
    services: BTreeMap<String, Service>,
    #[serde(default)]
    volumes: BTreeMap<String, NamedVolume>,
}

#[derive(Deserialize)]
struct Service {
    image: Option<String>,
    entrypoint: Option<Vec<String>>,
    command: Option<Vec<String>>,
    #[serde(default)]
    volumes: Vec<Volume>,
}

/// The part of the plugin service configuration that says where the keys are.
#[derive(Deserialize)]
struct KeyPlaces {
    vault_key_file: Option<PathBuf>,
    canlii_key_mount: Option<PathBuf>,
}

#[derive(Deserialize)]
struct NamedVolume {
    name: String,
    #[serde(default)]
    external: bool,
    #[serde(default)]
    driver_opts: BTreeMap<String, String>,
    driver: Option<String>,
}

impl NamedVolume {
    /// Docker keeps the volume in its own folder, so it cannot share files with another mount.
    fn is_separate(&self) -> bool {
        let options: Vec<_> = self.driver_opts.iter().filter(|(name, _)| *name != "o").map(|(name, value)| (name.as_str(), value.as_str())).collect();
        // A new memory disk is separate also. The options are in the order of their names.
        !self.external
            && self.driver.as_deref().is_none_or(|driver| driver == "local")
            && (self.driver_opts.is_empty() || options == [("device", "tmpfs"), ("type", "tmpfs")])
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct VolumeOptions {
    subpath: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct Volume {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    source: String,
    target: String,
    #[serde(default)]
    read_only: bool,
    volume: Option<VolumeOptions>,
}

impl Volume {
    /// The mount is a part of a volume. The copy step would use the full volume.
    fn is_partial(&self) -> bool {
        self.volume.as_ref().is_some_and(|options| options.subpath.as_deref().is_some_and(|path| !path.is_empty()))
    }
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
    /// The writable data of the Linchpin services. Unknown writable data is refused, because a
    /// rollback would not restore it.
    fn data(&self) -> Result<Vec<(String, Volume)>, Error> {
        let mut found = Vec::new();
        for name in ["app", "auth", "plugins", "share"] {
            for volume in self.services.get(name).map(|service| service.volumes.as_slice()).unwrap_or_default() {
                let place = (name, volume.target.as_str());
                if volume.read_only || volume.kind == "tmpfs" || NOT_COPIED.contains(&place) {
                    continue;
                }
                let mut volume = volume.clone();
                match volume.kind.as_str() {
                    "volume" => {
                        let named = self.volumes.get(&volume.source).ok_or(Error::Stack("a data volume has no name"))?;
                        if volume.is_partial() || !named.is_separate() || !named.driver_opts.is_empty() {
                            return Err(Error::Stack("a data volume must be a complete, local Docker volume with no options"));
                        }
                        volume.source = named.name.clone();
                    }
                    "bind" => (),
                    _ => return Err(Error::Stack("a data folder has an unknown type")),
                }
                if !DATA.contains(&place) || volume.source.is_empty() || volume.source.contains(',') {
                    return Err(Error::Stack("a service has writable data that a rollback cannot restore"));
                }
                found.push((name.to_owned(), volume));
            }
        }
        for name in ["auth", "plugins"] {
            if !found.iter().any(|(service, _)| service == name) {
                return Err(Error::Stack("the data of a service was not found"));
            }
        }
        Ok(found)
    }

    /// The vault key and the plain-text CanLII key must be outside the copied data, also when the
    /// configuration gives them another place.
    fn check_key_places(&self) -> Result<(), Error> {
        let plugins = self.services.get("plugins").ok_or(Error::Stack("a Linchpin service is absent"))?;
        let read = || -> Option<KeyPlaces> {
            // The service reads its first argument. With one argument, there is no doubt.
            let (None, Some([path])) = (&plugins.entrypoint, plugins.command.as_deref()) else { return None };
            match plugins.place(Path::new(path))? {
                (_, Place::Folder(file)) => serde_json::from_slice(&fs::read(file).ok()?).ok(),
                _ => None,
            }
        };
        let places = read().ok_or(Error::Stack("the plugin service configuration cannot be read"))?;
        // Without a value, the vault key is beside the database.
        let vault = places.vault_key_file.ok_or(Error::Stack("vault_key_file is not set, so the vault key is in the plugin data"))?;
        let data = self.data()?;
        let separate = |path: &Path| {
            plugins.place(path).is_some_and(|(target, place)| {
                NOT_COPIED.contains(&("plugins", target))
                    && match &place {
                        Place::Folder(_) => true,
                        Place::Volume(name) => self.volumes.get(*name).is_some_and(NamedVolume::is_separate),
                    }
                    && data.iter().all(|(_, volume)| match (&place, volume.kind.as_str()) {
                        (Place::Folder(key), "bind") => Path::new(&volume.source).canonicalize().is_ok_and(|copied| !key.starts_with(copied)),
                        (Place::Volume(name), "volume") => self.volumes.get(*name).is_some_and(|key| key.name != volume.source),
                        // `is_separate` is true for both, so a folder and a volume share nothing.
                        _ => true,
                    })
            })
        };
        if separate(&vault) && places.canlii_key_mount.as_deref().is_none_or(separate) {
            Ok(())
        } else {
            Err(Error::Stack("a plugin key is in the data that an update copies"))
        }
    }
}

/// Where a path in a container is on this computer.
enum Place<'a> {
    Folder(PathBuf),
    Volume(&'a str),
}

impl Service {
    /// The mount that a container path uses, and its place. A symbolic link or `..` is refused,
    /// because it can have another meaning inside the container.
    fn place(&self, path: &Path) -> Option<(&str, Place<'_>)> {
        if !path.is_absolute() || !path.components().all(|part| matches!(part, Component::RootDir | Component::Normal(_))) {
            return None;
        }
        // Docker uses the most specific mount.
        let volume = self.volumes.iter().filter(|volume| path.starts_with(&volume.target)).max_by_key(|volume| volume.target.len())?;
        let place = match volume.kind.as_str() {
            "volume" => Place::Volume(&volume.source),
            "bind" => {
                let mut place = Path::new(&volume.source).canonicalize().ok()?;
                for part in path.strip_prefix(&volume.target).ok()? {
                    place.push(part);
                    if place.is_symlink() {
                        return None;
                    }
                }
                Place::Folder(place)
            }
            _ => return None,
        };
        Some((&volume.target, place))
    }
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
