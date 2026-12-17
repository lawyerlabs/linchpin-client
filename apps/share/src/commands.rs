//! Registered sender actions. The controller owns the draft; one bounded worker owns
//! each IO/hash/encryption job until it returns that exact draft. Edits cannot race it.

use crate::composition::{Composition, PasswordMode};
use linchpin_share_client::{Client, CredentialFile, DeviceStatus, Shared};
use linchpin_share_workflow::manifest::{MAX_FILES, MAX_TOTAL};
use linchpin_share_workflow::wire::ShareSummary;
use linchpin_share_workflow::workflow::{Review, SourceFile, Stage};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use zeroize::Zeroizing;

pub enum Command {
    SetNote(String),
    AddFile(PathBuf),
    RemoveFile(usize),
    SetExpiry(u64),
    SetReadOnce(bool),
    GeneratePassword,
    DisablePassword,
    CustomPassword { first: Zeroizing<String>, second: Zeroizing<String> },
    Review,
    Upload,
    Retry,
    CopyLink,
    CopyPassword,
    List,
    Delete(String),
    Enrol { server: String, code: Zeroizing<String>, name: String },
    Status,
    Forget,
    NewDraft { discard: bool },
}

impl Command {
    pub fn id(&self) -> &'static str {
        match self {
            Self::SetNote(_) => "share.compose.set_note",
            Self::AddFile(_) => "share.compose.add_file",
            Self::RemoveFile(_) => "share.compose.remove_file",
            Self::SetExpiry(_) | Self::SetReadOnce(_) | Self::GeneratePassword | Self::DisablePassword | Self::CustomPassword { .. } => {
                "share.options.set"
            }
            Self::Review => "share.review",
            Self::Upload => "share.upload",
            Self::Retry => "share.retry",
            Self::CopyLink => "share.copy_link",
            Self::CopyPassword => "share.copy_password",
            Self::List => "share.list",
            Self::Delete(_) => "share.delete",
            Self::Enrol { .. } => "share.device.enrol",
            Self::Status => "share.device.status",
            Self::Forget => "share.device.forget",
            Self::NewDraft { .. } => "share.compose.new",
        }
    }
}

/// A presentation snapshot. It contains no credential, link key or password text.
pub struct View {
    pub note: String,
    pub files: Vec<(String, u64)>,
    pub expiry: u64,
    pub read_once: bool,
    pub password_mode: PasswordMode,
    pub review: Option<Review>,
    pub failed: bool,
    pub ready: bool,
}

impl View {
    fn of(composition: &Composition) -> Self {
        let workflow = composition.workflow();
        Self {
            note: workflow.note().to_owned(),
            files: workflow.files().iter().map(|f| (f.name.clone(), f.bytes.len() as u64)).collect(),
            expiry: workflow.options().expires_in_secs,
            read_once: workflow.options().read_once,
            password_mode: composition.password_mode(),
            review: match workflow.stage() {
                Stage::Reviewed(r) => Some(r.clone()),
                _ => None,
            },
            failed: matches!(workflow.stage(), Stage::Failed(_)),
            ready: matches!(workflow.stage(), Stage::Ready(_)),
        }
    }
}

enum Work {
    AddFile(PathBuf),
    Review,
    Upload,
    List,
    Delete(String),
    Enrol(String, Zeroizing<String>, String),
    Status,
    Forget,
}
struct Job {
    draft: Composition,
    work: Work,
}
struct Update {
    draft: Composition,
    result: Result<Change, String>,
}
enum Change {
    Draft(&'static str),
    Shared(Shared),
    Shares(Vec<ShareSummary>),
    Device(DeviceStatus),
}

pub struct Controller {
    draft: Option<Composition>,
    pub view: View,
    pub shares: Vec<ShareSummary>,
    pub device: DeviceStatus,
    pub status: String,
    pub error: bool,
    pub busy: bool,
    pub stopped: bool,
    password_pending: bool,
    link_copied: bool,
    shared: Option<Shared>,
    send: SyncSender<Job>,
    receive: Receiver<Update>,
}

impl Controller {
    pub fn new(credentials: PathBuf) -> Result<Self, String> {
        let draft = Composition::new(&mut linchpin_share_workflow::os_random).map_err(|e| e.to_string())?;
        let view = View::of(&draft);
        let (send, jobs) = mpsc::sync_channel::<Job>(1);
        let (updates, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("share-worker".into())
            .spawn(move || {
                let client = Client::new(CredentialFile::new(credentials));
                while let Ok(mut job) = jobs.recv() {
                    let result = work(&client, &mut job.draft, job.work);
                    if updates.send(Update { draft: job.draft, result }).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| "The Share worker could not start.")?;
        Ok(Self {
            draft: Some(draft),
            view,
            shares: Vec::new(),
            device: DeviceStatus::NotEnrolled,
            status: "Ready to compose. Nothing uploaded.".into(),
            error: false,
            busy: false,
            stopped: false,
            password_pending: false,
            link_copied: false,
            shared: None,
            send,
            receive,
        })
    }

    pub fn has_unsent(&self) -> bool {
        !self.view.ready && (!self.view.note.is_empty() || !self.view.files.is_empty())
    }
    pub fn requires_confirmation(&self) -> bool {
        self.has_unsent() || (self.view.ready && !self.link_copied)
    }
    pub fn password_pending(&self) -> bool {
        self.password_pending
    }

    /// Clipboard output is returned only for explicit copy commands; the host owns the clipboard.
    pub fn dispatch(&mut self, command: Command) -> Result<Option<Zeroizing<String>>, String> {
        if self.busy {
            self.status = "A task is in progress. Wait for it to finish.".into();
            self.error = true;
            return Err(self.status.clone());
        }
        if self.stopped {
            self.status =
                "The worker stopped. Preserve the visible draft contents and restart this window; check My shares before sending again.".into();
            self.error = true;
            return Err(self.status.clone());
        }
        self.error = false;
        let result = self.apply(command);
        if let Some(draft) = &self.draft {
            self.view = View::of(draft);
        }
        if let Err(error) = &result {
            self.status = error.clone();
            self.error = true;
        }
        result
    }

    fn apply(&mut self, command: Command) -> Result<Option<Zeroizing<String>>, String> {
        let draft = self.draft.as_mut().ok_or("The worker stopped. Close this window after preserving the draft contents.")?;
        match command {
            Command::SetNote(note) => draft.set_note(&note).map_err(|e| e.to_string())?,
            Command::RemoveFile(index) => draft.remove_file(index).map_err(|e| e.to_string())?,
            Command::SetExpiry(expiry) => draft.set_expiry(expiry).map_err(|e| e.to_string())?,
            Command::SetReadOnce(read_once) => draft.set_read_once(read_once, &mut linchpin_share_workflow::os_random).map_err(|e| e.to_string())?,
            Command::GeneratePassword => {
                draft.use_generated_password(&mut linchpin_share_workflow::os_random).map_err(|e| e.to_string())?;
                self.password_pending = false;
            }
            Command::DisablePassword => {
                draft.turn_password_off().map_err(|e| e.to_string())?;
                self.password_pending = false;
            }
            Command::CustomPassword { first, second } => {
                // Even an unfinished password edit invalidates the old review.
                let note = draft.workflow().note().to_owned();
                draft.set_note(&note).map_err(|e| e.to_string())?;
                self.password_pending = true;
                draft.set_custom_password(&first, &second).map_err(|e| e.to_string())?;
                self.password_pending = false;
            }
            Command::CopyLink => {
                let shared = self.shared.as_ref().ok_or("Upload a reviewed share before copying its link.")?;
                self.status = "Link copied. Send the password through another channel.".into();
                self.link_copied = true;
                return Ok(Some(Zeroizing::new(shared.link().to_owned())));
            }
            Command::CopyPassword => {
                let password = draft.workflow().options().password.as_ref().ok_or("This share has no password.")?;
                self.status = "Password copied. Send it by text or phone.".into();
                return Ok(Some(Zeroizing::new(password.expose().to_owned())));
            }
            Command::NewDraft { discard } => {
                if self.requires_confirmation() && !discard {
                    return Err("Confirm before discarding the draft or its uncopied link.".into());
                }
                self.draft = Some(Composition::new(&mut linchpin_share_workflow::os_random).map_err(|e| e.to_string())?);
                self.shared = None;
                self.link_copied = false;
                self.password_pending = false;
                self.status = "New draft. Nothing uploaded.".into();
                return Ok(None);
            }
            command => {
                let work = match command {
                    Command::AddFile(path) => Work::AddFile(path),
                    Command::Review if !self.password_pending => Work::Review,
                    Command::Review => {
                        return Err("Finish the matching password entries or choose Generated password / No password before review.".into());
                    }
                    Command::Upload if self.view.review.is_some() => Work::Upload,
                    Command::Retry if self.view.failed => Work::Upload,
                    Command::Upload | Command::Retry => return Err("Review the current content before uploading.".into()),
                    Command::List => Work::List,
                    Command::Delete(id) => Work::Delete(id),
                    Command::Enrol { server, code, name } => Work::Enrol(server, code, name),
                    Command::Status => Work::Status,
                    Command::Forget => Work::Forget,
                    _ => return Err("This command cannot run in the current state.".into()),
                };
                let draft = self.draft.take().ok_or("The draft is not available.")?;
                if let Err(error) = self.send.send(Job { draft, work }) {
                    self.draft = Some(error.0.draft);
                    return Err("The worker stopped. The draft is still in memory; nothing was retried.".into());
                }
                self.busy = true;
                self.status = "Working on the selected task. Keep this window open…".into();
                return Ok(None);
            }
        }
        self.status = "Draft changed. Review again before uploading.".into();
        Ok(None)
    }

    pub fn poll(&mut self) -> bool {
        if !self.busy {
            return false;
        }
        match self.receive.try_recv() {
            Ok(update) => {
                self.accept(update);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.status = "The worker stopped. Upload status is unknown. Do not create another share until you check My shares.".into();
                self.error = true;
                self.busy = false;
                self.stopped = true;
                self.view.review = None;
                // The worker did not return its snapshot. Block further edits/uploads,
                // but permit an explicit discard/close so this is not a window trap.
                true
            }
        }
    }

    /// Blocking counterpart for headless callers/tests; never used by the GUI.
    pub fn finish(&mut self) -> Result<(), String> {
        if self.busy {
            let update = self.receive.recv().map_err(|_| "The Share worker stopped.")?;
            self.accept(update);
        }
        if self.error { Err(self.status.clone()) } else { Ok(()) }
    }

    fn accept(&mut self, update: Update) {
        self.busy = false;
        self.view = View::of(&update.draft);
        self.draft = Some(update.draft);
        self.error = update.result.is_err();
        match update.result {
            Ok(Change::Draft(status)) => self.status = status.into(),
            Ok(Change::Shared(shared)) => {
                self.shared = Some(shared);
                self.link_copied = false;
                self.status = "Share uploaded. Copy the link and password separately.".into();
            }
            Ok(Change::Shares(shares)) => {
                self.shares = shares;
                self.status = "My shares refreshed.".into();
            }
            Ok(Change::Device(device)) => {
                self.device = device;
                self.status = "Device status updated.".into();
            }
            Err(error) => self.status = error,
        }
    }
}

fn work(client: &Client, draft: &mut Composition, work: Work) -> Result<Change, String> {
    match work {
        Work::AddFile(path) => {
            let files = draft.workflow().files();
            if files.len() >= MAX_FILES {
                return Err("A share holds at most 20 files.".into());
            }
            let used: u64 = files.iter().map(|f| f.bytes.len() as u64).sum();
            let limit = MAX_TOTAL.saturating_sub(used);
            let file = std::fs::File::open(&path).map_err(|_| "The selected file could not be opened.")?;
            let metadata = file.metadata().map_err(|_| "The selected file could not be inspected.")?;
            if !metadata.is_file() || metadata.len() > limit {
                return Err("Choose a regular file within the 100 MiB share limit.".into());
            }
            let mut bytes = Vec::new();
            file.take(limit + 1).read_to_end(&mut bytes).map_err(|_| "The selected file could not be read.")?;
            if bytes.len() as u64 > limit {
                return Err("The file grew beyond the share size limit.".into());
            }
            let name = path.file_name().ok_or("The selected path needs a file name.")?.to_string_lossy().into_owned();
            draft.add_file(SourceFile { name, media_type: "application/octet-stream".into(), bytes }).map_err(|e| e.to_string())?;
            Ok(Change::Draft("File snapshot added. Review again before uploading."))
        }
        Work::Review => {
            draft.review(MAX_TOTAL).map_err(|e| e.to_string())?;
            Ok(Change::Draft("Review ready. Check the exact content and options, then choose Upload."))
        }
        Work::Upload => {
            let result = client.upload(draft.workflow_mut(), &mut linchpin_share_workflow::os_random);
            result.map(Change::Shared).map_err(|error| {
                if matches!(draft.workflow().stage(), Stage::Failed(_)) {
                    format!("{error}. Upload was not confirmed. Retry this draft to reuse the same share.")
                } else {
                    format!("Upload did not start: {error}. The review is retained.")
                }
            })
        }
        Work::List => client.list().map(|list| Change::Shares(list.shares)).map_err(|e| e.to_string()),
        Work::Delete(id) => {
            client.delete(&id).map_err(|e| e.to_string())?;
            client
                .list()
                .map(|list| Change::Shares(list.shares))
                .map_err(|e| format!("Deletion was acknowledged, but the list could not refresh: {e}"))
        }
        Work::Enrol(server, code, name) => client.enrol(&server, &code, &name).map(Change::Device).map_err(|e| e.to_string()),
        Work::Status => client.status().map(Change::Device).map_err(|e| e.to_string()),
        Work::Forget => {
            client.forget_device().map_err(|e| e.to_string())?;
            Ok(Change::Device(DeviceStatus::NotEnrolled))
        }
    }
}
