//! The installation of an app from the staff app (ADR 0015, amendment for lawyerlabs/linchpin-ops#137).
//!
//! This program has the licence connection, so it downloads the signed packages. It cannot control
//! Docker. It leaves the packages and a request in a folder, and the installer on the firm's server does
//! the rest. The installer has no network, and it checks each package again.

use crate::licence::Credential;
use linchpin_app_package::{
    Key, PackageId,
    download::{Licence, Offer, Refused, agent, fetch, offer_with, write},
    request::{REQUEST_FILE, Request, STATUS_FILE, State, Status},
    sha256_hex,
};
use std::{
    fs,
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// The installer looks for a request every two seconds.
const ACCEPTED_WITHIN: Duration = Duration::from_secs(60);
/// The start of two apps, the copy of their data, and a return to the earlier version.
const FINISHED_WITHIN: Duration = Duration::from_secs(1800);

pub struct Installer {
    downloads: PathBuf,
    /// The folder that the installer writes.
    answers: PathBuf,
    origin: String,
    deployment_id: String,
    credential: Credential,
    keys: &'static [Key],
    job: Mutex<Option<Job>>,
}

/// The installation that an administrator started last. After a restart of this program, only the status
/// of the installer is known.
#[derive(Clone)]
pub struct Job {
    pub app: PackageId,
    pub version: String,
    pub step: Step,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Downloading {
        done: u64,
        total: u64,
    },
    Installing,
    /// The app runs. The plugin service gets the approval of the administrator.
    Enabling,
    Ready,
    /// The app runs, but an administrator must approve it on its review page.
    NeedsApproval,
    Failed(String),
}

impl Step {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Installing | Self::Enabling)
    }
}

impl Installer {
    pub fn new(downloads: PathBuf, answers: PathBuf, origin: String, deployment_id: String, credential: Credential, keys: &'static [Key]) -> Self {
        // The administrator of an earlier request does not wait for it now.
        let _ = fs::remove_file(downloads.join(REQUEST_FILE));
        Self { downloads, answers, origin, deployment_id, credential, keys, job: Mutex::default() }
    }

    fn state(&self) -> MutexGuard<'_, Option<Job>> {
        self.job.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn job(&self, app: PackageId) -> Option<Job> {
        self.state().clone().filter(|job| job.app == app)
    }

    /// Only one installation runs at a time. False: another one runs.
    pub fn start(&self, app: PackageId, version: String) -> bool {
        let mut job = self.state();
        if job.as_ref().is_some_and(|job| job.step.is_running()) {
            return false;
        }
        *job = Some(Job { app, version, step: Step::Downloading { done: 0, total: 0 } });
        true
    }

    pub fn set(&self, step: Step) {
        if let Some(job) = self.state().as_mut() {
            job.step = step;
        }
    }

    /// The status of the installer. `None`: it does not run.
    pub fn status(&self) -> Option<Status> {
        let status = fs::read(self.answers.join(STATUS_FILE)).ok().and_then(|raw| Status::read(&raw))?;
        status.is_alive(crate::router::now_secs()).then_some(status)
    }

    /// What the licensing service has for this firm now.
    pub fn offer(&self, app: PackageId) -> Result<Offer, Refused> {
        let licence = Licence { origin: &self.origin, deployment: &self.deployment_id, credential: self.credential.b64() };
        offer_with(&agent(), &licence, app, self.keys)
    }

    /// Download the approved package and wait until the installer has installed it. The result is the SHA-256
    /// of the app manifest. An error is a message for the administrator.
    pub fn install(&self, app: PackageId, approved: &str) -> Result<String, String> {
        let offer = self.offer(app).map_err(|refused| refused_message(refused).to_owned())?;
        let manifest = offer.app().and_then(|package| package.app.as_ref()).map(|app| sha256_hex(app.manifest.as_bytes()));
        let (Some(manifest), true) = (manifest, approval_digest(&offer) == approved) else {
            return Err("Linchpin released another version after you opened the review. Nothing was installed.".to_owned());
        };
        let total = offer.bytes();
        self.set(Step::Downloading { done: 0, total });
        fetch(&agent(), &self.origin, &offer, &self.downloads, |done| self.set(Step::Downloading { done, total }))
            .map_err(|refused| refused_message(refused).to_owned())?;
        self.set(Step::Installing);
        let id = self.ask(app, &offer).ok_or_else(|| refused_message(Refused::Storage).to_owned())?;
        let result = self.wait(&id);
        // The installer must not do it later, when nobody expects it.
        let _ = fs::remove_file(self.downloads.join(REQUEST_FILE));
        result?;
        // The installer has the images. The next download starts again if it needs an old one.
        for file in fs::read_dir(&self.downloads).into_iter().flatten().flatten() {
            if file.path().extension().is_some_and(|extension| extension == "tar") {
                let _ = fs::remove_file(file.path());
            }
        }
        Ok(manifest)
    }

    fn ask(&self, app: PackageId, offer: &Offer) -> Option<String> {
        // The app is the last package.
        let mut needs = digests(offer);
        let package = needs.pop()?;
        let mut raw = [0; 32];
        getrandom::fill(&mut raw).ok()?;
        let request = Request { id: linchpin_app_package::hex(&raw), app: app.name().to_owned(), package, needs };
        write(&self.downloads, REQUEST_FILE, &serde_json::to_vec(&request).ok()?).ok()?;
        Some(request.id)
    }

    fn wait(&self, id: &str) -> Result<(), String> {
        let start = Instant::now();
        loop {
            let status = self.status().filter(|status| status.request.as_deref() == Some(id));
            match status {
                Some(Status { state: State::Installed, .. }) => return Ok(()),
                Some(Status { state: State::Failed, reason, .. }) => return Err(reason),
                Some(_) if start.elapsed() > FINISHED_WITHIN => {
                    return Err("The installer did not finish. Ask the person who installed Linchpin to check it on the server.".to_owned());
                }
                None if start.elapsed() > ACCEPTED_WITHIN => {
                    return Err("The installer on the server did not answer. Nothing was installed.".to_owned());
                }
                _ => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }
}

/// The SHA-256 of each signed package file.
fn digests(offer: &Offer) -> Vec<String> {
    offer.packages.iter().map(|(envelope, _)| sha256_hex(envelope.as_bytes())).collect()
}

/// One value for all packages of the offer. An approval names it, so it also covers the Register.
pub fn approval_digest(offer: &Offer) -> String {
    sha256_hex(digests(offer).join(" ").as_bytes())
}

pub fn refused_message(refused: Refused) -> &'static str {
    match refused {
        Refused::Licence => "The licensing service has no active licence for this app. Nothing was installed.",
        Refused::Absent => "The licensing service has no version of this app now. Nothing was installed.",
        Refused::RateLimited => "The licensing service had too many requests. Nothing was installed. Wait one minute, and then try again.",
        Refused::Unavailable => "The licensing service did not answer, or the download stopped. Nothing was installed. Try again later.",
        Refused::Package => "The download is not a correct Linchpin package for this version. Nothing was installed.",
        Refused::Storage => "The download could not be saved on the server. Nothing was installed. Check the free disk space.",
    }
}
