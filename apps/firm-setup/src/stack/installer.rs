//! The installer behind the **Approve and install** button. It runs on the server of the firm as the
//! owner of the stack folder, because the staff app is in a container and must not control Docker.
//!
//! It has no network. The staff app downloads the signed packages and leaves a request in a folder. The
//! installer checks the signature, the revision and each image itself, as for a command of a person.
//! So a staff app that somebody took over can only install a package that Linchpin signed.

use std::{
    convert::Infallible,
    fs,
    io::Read as _,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use linchpin_app_package::{
    PackageId,
    request::{Installed, REQUEST_FILE, Request, SEEN_EVERY, STATUS_FILE, State, Status},
    sha256_hex,
};

use super::{
    Error, Stack,
    apps::{Approved, open_file},
    replace,
};

#[cfg(test)]
mod tests;

/// In the stack folder: the packages and the request of the staff app.
const DOWNLOADS: &str = "data/app-downloads";
/// In the stack folder: the answer. The staff app can only read it.
const ANSWERS: &str = "data/app-status";
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// After a restart of the computer, Docker needs time.
const RECOVERIES: u32 = 30;
const RECOVER_EVERY: Duration = Duration::from_secs(10);
/// An older request waited for an installer that did not run. Nobody expects it now.
const OLDEST: Duration = Duration::from_secs(300);
const STOPPED: &str = "The server or the installer stopped during the installation. The version and the data from before are in place.";
const RECOVER: &str = "The installation did not finish. The person who installed Linchpin must run recover.";

/// Do each request of the staff app. This ends only with an error in the stack folder.
pub fn serve(folder: &Path) -> Result<Infallible, Error> {
    let stack = Stack::open(folder)?;
    let mut installer = Installer::new(&stack)?;
    installer.finish_earlier(RECOVER_EVERY)?;
    loop {
        installer.look()?;
        if stack.stuck.get() {
            // A Docker command did not end, and it keeps the lock. The end of this process also ends it.
            return Err(Error::Busy);
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// The systemd unit of the installer for this stack folder.
pub fn unit(folder: &Path) -> Result<String, Error> {
    use std::os::unix::fs::MetadataExt as _;
    let stack = Stack::open(folder)?;
    let program = std::env::current_exe().and_then(fs::canonicalize).map_err(|_| Error::Storage)?;
    let owner = fs::metadata(&stack.directory).map_err(|_| Error::Storage)?.uid();
    let safe = |path: &Path| {
        // systemd gives `%`, `$`, quotes and spaces a meaning.
        let text = path.to_str().filter(|text| text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte)));
        text.map(str::to_owned).ok_or(Error::Stack("its path or the path of this tool has a space or a special character"))
    };
    let (program, folder) = (safe(&program)?, safe(&stack.directory)?);
    Ok(format!(
        "[Unit]
Description=Linchpin app installer
Wants=docker.service
After=docker.service

[Service]
User={owner}
ExecStart={program} serve {folder}
Restart=always
RestartSec=10
# No network, in or out. It speaks only to Docker on this computer.
PrivateNetwork=yes
RestrictAddressFamilies=AF_UNIX
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths={folder}
PrivateTmp=yes
NoNewPrivileges=yes
CapabilityBoundingSet=

[Install]
WantedBy=multi-user.target"
    ))
}

struct Installer<'a> {
    stack: &'a Stack,
    downloads: PathBuf,
    answer: PathBuf,
    status: Status,
}

impl<'a> Installer<'a> {
    fn new(stack: &'a Stack) -> Result<Self, Error> {
        let (downloads, answers) = (stack.directory.join(DOWNLOADS), stack.directory.join(ANSWERS));
        if !downloads.is_dir() || !answers.is_dir() {
            return Err(Error::Stack("it has no folders for the installer. Run the guided setup again"));
        }
        let answer = answers.join(STATUS_FILE);
        let status = fs::read(&answer).ok().and_then(|raw| Status::read(&raw)).unwrap_or_default();
        Ok(Self { stack, downloads, answer, status })
    }

    /// Return the apps to a good state if this computer stopped during an installation.
    fn finish_earlier(&mut self, pause: Duration) -> Result<(), Error> {
        let own = self.status.state == State::Installing;
        if !own && !self.stack.app_change_is_pending() {
            return Ok(());
        }
        for attempt in 1..=RECOVERIES {
            if !self.stack.app_change_is_pending() || self.stack.recover().is_ok() {
                if !own {
                    return self.write();
                }
                // The change can be complete, although its answer was not written.
                let asked = self.request().filter(|(_, request, _)| self.status.request.as_ref() == Some(&request.id));
                let complete = asked.is_some_and(|(app, request, _)| self.has(app, &request.package));
                return self.answer(if complete { Ok(()) } else { Err(STOPPED.to_owned()) });
            }
            if attempt < RECOVERIES {
                std::thread::sleep(pause);
            }
        }
        if own { self.answer(Err(RECOVER.to_owned())) } else { Ok(()) }
    }

    /// Do a new request, and say regularly that the installer runs.
    fn look(&mut self) -> Result<(), Error> {
        let new = |(_, request, age): &(PackageId, Request, Duration)| *age < OLDEST && self.status.request.as_ref() != Some(&request.id);
        if let Some((app, request, _)) = self.request().filter(new) {
            self.status.request = Some(request.id);
            self.status.state = State::Installing;
            self.write()?;
            // The same request can come again after a restart of the staff app.
            let result = if self.has(app, &request.package) {
                Ok(())
            } else {
                let approved = Approved::Files { app: &request.package, needs: &request.needs };
                self.stack.install_app(&self.downloads, app, approved).map_err(|error| error.to_string())
            };
            return self.answer(result);
        }
        if now().saturating_sub(self.status.seen) >= SEEN_EVERY { self.write() } else { Ok(()) }
    }

    fn answer(&mut self, result: Result<(), String>) -> Result<(), Error> {
        (self.status.state, self.status.reason) = match result {
            Ok(()) => (State::Installed, String::new()),
            Err(reason) => (State::Failed, reason),
        };
        self.write()
    }

    /// The request and its age. It comes from a container, so it can have any content.
    fn request(&self) -> Option<(PackageId, Request, Duration)> {
        let mut raw = Vec::new();
        let file = open_file(&self.downloads.join(REQUEST_FILE)).ok()?;
        // A clock that moved back makes the file look new.
        let age = file.metadata().ok()?.modified().ok()?.elapsed().unwrap_or_default();
        file.take(64 * 1024).read_to_end(&mut raw).ok()?;
        Request::read(&raw).map(|(app, request)| (app, request, age))
    }

    fn has(&self, app: PackageId, package: &str) -> bool {
        fs::read(self.stack.record_of(app)).is_ok_and(|envelope| sha256_hex(&envelope) == package)
    }

    fn write(&mut self) -> Result<(), Error> {
        self.status.seen = now();
        // A person can also install or remove an app with a command.
        self.status.installed = self.stack.apps()?.iter().map(Installed::from).collect();
        replace(&self.answer, &serde_json::to_vec(&self.status).map_err(|_| Error::Storage)?)
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}
