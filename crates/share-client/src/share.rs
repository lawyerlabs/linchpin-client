//! The sender's upload and the recipient's open (spec §8.2). The manifest comes from whoever
//! made the share, so its file names are hostile input: they are sanitised by `share-workflow`
//! before anything is written, and no file is ever overwritten (spec §9.2).

use crate::DeviceStatus;
use crate::device::Client;
use crate::error::{ClientError, Result};
use crate::server::ServerUrl;
use crate::transport::{Method, Transport};
use cap_std::fs::{Dir, OpenOptions};
use linchpin_share_workflow::RandomSource;
use linchpin_share_workflow::keys::Password;
use linchpin_share_workflow::link::Link;
use linchpin_share_workflow::wire::{
    ClaimRequest, ClaimResponse, CommitRequest, CommitResponse, CreateShareResponse, ErrorCode, InfoRequest, InfoResponse, Scheme, ShareState, Token,
    authorization, route,
};
use linchpin_share_workflow::workflow::{Recipient, Stage, UploadPlan, Workflow};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// A finished upload: the share's ID, when it expires, and the link to give the recipient. The
/// link exists only in memory (spec §8.1).
pub struct Shared {
    pub share_id: String,
    /// Unix seconds.
    pub expires_at: i64,
    link: Zeroizing<String>,
}

impl Shared {
    /// The link to give the recipient. It never appears in `Debug`.
    pub fn link(&self) -> &str {
        self.link.as_str()
    }
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared").field("share_id", &self.share_id).field("expires_at", &self.expires_at).finish()
    }
}

/// What a recipient's open produced. The files are already written to the output folder.
pub struct Opened {
    pub note: String,
    pub files: Vec<PathBuf>,
    /// The service confirmed the open (`complete`). When false, the files are saved but the
    /// message may stay on the server until it expires.
    pub completed: bool,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("note_len", &self.note.len())
            .field("file_count", &self.files.len())
            .field("completed", &self.completed)
            .finish()
    }
}

/// What a successful upload reported, before the workflow records the link.
struct Uploaded {
    share_id: String,
    origin: String,
    expires_at: i64,
}

impl Client {
    /// Uploads a reviewed share, or repeats a failed one. On any failure the workflow keeps the
    /// plan, so a retry repeats it exactly (spec §8.1).
    pub fn upload(&self, workflow: &mut Workflow, rng: RandomSource<'_>) -> Result<Shared> {
        let retry = matches!(workflow.stage(), Stage::Failed(_));
        match workflow.stage() {
            Stage::Reviewed(_) => workflow.prepare_upload(rng)?,
            Stage::Failed(_) => workflow.retry()?,
            _ => return Err(ClientError::InvalidInput),
        };
        // The plan borrows the workflow; the calls end before failed() or committed() needs it.
        let uploaded = match workflow.stage() {
            Stage::Uploading(plan) => self.put_share(plan, retry),
            _ => return Err(ClientError::Protocol),
        };
        match uploaded {
            Ok(uploaded) => {
                let link = workflow.committed(&uploaded.origin).map_err(|_| ClientError::Protocol)?.format();
                Ok(Shared { share_id: uploaded.share_id, expires_at: uploaded.expires_at, link: Zeroizing::new(link) })
            }
            Err(error) => {
                let _ = workflow.failed();
                Err(error)
            }
        }
    }

    /// Creates the share, uploads every part and commits it, each call with the sender's
    /// authorization so a 401 refresh is retried.
    fn put_share(&self, plan: &UploadPlan, retry: bool) -> Result<Uploaded> {
        let id = plan.id.encode();
        let request = plan.create_request();
        request.validate().map_err(|_| ClientError::InvalidInput)?;
        let origin = self.origin()?;
        let created: CreateShareResponse = self.authorized(|t, auth| t.json(Method::Post, route::SHARES, Some(auth), Some(&request), &[201, 200]))?;
        created.validate().map_err(|_| ClientError::Protocol)?;
        if created.share_id != id {
            return Err(ClientError::Protocol);
        }
        match created.state {
            ShareState::Uploading => {
                for object in 0..plan.object_count() {
                    for (part, bytes) in plan.parts(object).enumerate() {
                        let path = route::part(&plan.id, object as u32, part as u32);
                        match self.authorized(|t, auth| t.put_bytes(&path, auth, bytes)) {
                            // An identical create has confirmed the sender, envelope and
                            // idempotency key. On an explicit retry a write-once part may
                            // already exist after a lost response; it must not be replaced.
                            Err(ClientError::Service { code: ErrorCode::Conflict, .. }) if retry => {}
                            result => result?,
                        }
                    }
                }
            }
            // A lost commit response leaves the client Failed while the service is Ready.
            // Reconfirm the idempotent commit instead of trying to PUT after commit.
            ShareState::Ready if retry => {}
            _ => return Err(ClientError::Protocol),
        }
        let commit = CommitRequest { idempotency_key: plan.idempotency_key_text() };
        let committed: CommitResponse =
            self.authorized(|t, auth| t.json(Method::Post, &route::commit(&plan.id), Some(auth), Some(&commit), &[200]))?;
        committed.validate().map_err(|_| ClientError::Protocol)?;
        if committed.share_id != id || committed.state != ShareState::Ready {
            return Err(ClientError::Protocol);
        }
        Ok(Uploaded { share_id: id, origin, expires_at: committed.expires_at.unix() })
    }

    /// The enrolled server's URL, the origin of the recipient's link.
    fn origin(&self) -> Result<String> {
        match self.status()? {
            DeviceStatus::Enrolled { server, .. } => Ok(server),
            DeviceStatus::NotEnrolled => Err(ClientError::NotEnrolled),
        }
    }
}

/// Opens a link as the recipient: claims the share, decrypts and verifies every file in
/// memory, and only then writes them into `out_dir` under sanitised names (spec §9.2, §10.3).
/// An existing file is never overwritten.
pub fn open(link: &str, password: Option<&Password>, out_dir: &Path) -> Result<Opened> {
    let dir = Dir::open_ambient_dir(out_dir, cap_std::ambient_authority()).map_err(output)?;
    let mut opened = open_to(link, password, &dir)?;
    opened.files = opened.files.into_iter().map(|name| out_dir.join(name)).collect();
    Ok(opened)
}

/// A held directory capability for automation downloads. All subsequent operations
/// resolve beneath this handle, including after the original path is replaced.
pub struct OutputRoot {
    dir: Dir,
}

impl OutputRoot {
    pub fn new(root: &Path) -> Result<Self> {
        Ok(Self { dir: Dir::open_ambient_dir(root, cap_std::ambient_authority()).map_err(output)? })
    }

    /// Open to a relative directory beneath this root. Absolute paths, parent
    /// components and symlink traversal outside the root are refused before claim.
    pub fn open(&self, link: &str, password: Option<&Password>, relative: &Path) -> Result<Opened> {
        if relative.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
            return Err(ClientError::InvalidInput);
        }
        let relative = if relative.as_os_str().is_empty() { Path::new(".") } else { relative };
        self.dir.create_dir_all(relative).map_err(output)?;
        let dir = self.dir.open_dir(relative).map_err(output)?;
        let mut opened = open_to(link, password, &dir)?;
        opened.files = opened.files.into_iter().map(|name| relative.join(name)).collect();
        Ok(opened)
    }
}

fn open_to(link: &str, password: Option<&Password>, dir: &Dir) -> Result<Opened> {
    let link = Link::parse(link)?;
    let transport = Transport::new(ServerUrl::parse(&link.origin)?);
    // The link proof alone gets the header, so the password is asked for only when `info` says so.
    let request = InfoRequest { link_proof: Recipient::link_proof(&link)?.encode() };
    request.validate().map_err(|_| ClientError::InvalidInput)?;
    let info: InfoResponse = transport.json(Method::Post, &route::info(&link.id), None, Some(&request), &[200])?;
    info.validate().map_err(|_| ClientError::Protocol)?;
    if info.has_password && password.is_none() {
        return Err(ClientError::PasswordRequired);
    }
    let recipient = Recipient::new(&link, &info.header, password)?;
    let request = ClaimRequest { link_proof: recipient.link_proof.encode(), open_proof: recipient.open_proof.encode() };
    request.validate().map_err(|_| ClientError::InvalidInput)?;
    let claim: ClaimResponse = transport.json(Method::Post, &route::claim(&link.id), None, Some(&request), &[200])?;
    claim.validate().map_err(|_| ClientError::Protocol)?;
    let token = Token::parse(&claim.claim_token).map_err(|_| ClientError::Protocol)?;
    let auth = authorization(Scheme::Claim, &token);

    // Object 0 is the manifest, decrypted and checked against the header.
    let size = info.header.objects.first().map(|o| o.size).ok_or(ClientError::Protocol)?;
    let sealed = transport.get_bytes(&route::object(&link.id, 0), &auth, size)?;
    let manifest = recipient.manifest(&info.header, &sealed)?;
    // Everything is decrypted and verified before one byte is written.
    let names = manifest.safe_names();
    let mut plain: Vec<Zeroizing<Vec<u8>>> = Vec::new();
    for k in 0..names.len() {
        let index = k + 1;
        let size = info.header.objects.get(index).map(|o| o.size).ok_or(ClientError::Protocol)?;
        let sealed = transport.get_bytes(&route::object(&link.id, index as u32), &auth, size)?;
        plain.push(Zeroizing::new(recipient.file(&manifest, index as u32, &sealed)?));
    }
    let files = write_all(dir, &names, &plain)?;
    // The files are saved; a failed `complete` must not hide that from the caller.
    let completed = transport.empty(Method::Post, &route::complete(&link.id), Some(&auth), None::<&()>).is_ok();
    Ok(Opened { note: manifest.note.clone(), files, completed })
}

/// Writes every decrypted file into `out_dir`: a temporary file first, then a hard link to the
/// final name, which never overwrites (spec §9.2). Either every file is written or none is:
/// names that already exist are refused before anything is written, and if a later file fails,
/// the files this call already wrote are removed.
fn write_all(out_dir: &Dir, names: &[String], plain: &[Zeroizing<Vec<u8>>]) -> Result<Vec<PathBuf>> {
    let finals: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
    if finals.iter().any(|path| out_dir.symlink_metadata(path).is_ok()) {
        return Err(ClientError::Output(std::io::ErrorKind::AlreadyExists));
    }
    for (k, ((name, path), bytes)) in names.iter().zip(&finals).zip(plain).enumerate() {
        if let Err(error) = write_one(out_dir, name, path, k, bytes) {
            for written in &finals[..k] {
                let _ = out_dir.remove_file(written);
            }
            return Err(error);
        }
    }
    Ok(finals)
}

fn write_one(out_dir: &Dir, name: &str, path: &Path, k: usize, bytes: &[u8]) -> Result<()> {
    let temp = format!(".{name}.{k}.part");
    // A temporary name that is already taken is not ours: fail without touching it.
    let mut file = out_dir.open_with(&temp, OpenOptions::new().write(true).create_new(true)).map_err(output)?;
    let linked = file.write_all(bytes).and_then(|()| file.sync_all()).and_then(|()| {
        drop(file);
        out_dir.hard_link(&temp, out_dir, path)
    });
    // The temporary file is ours; remove it whether or not the link worked.
    let removed = out_dir.remove_file(&temp);
    linked.map_err(output)?;
    if let Err(error) = removed {
        let _ = out_dir.remove_file(path);
        return Err(output(error));
    }
    Ok(())
}

/// An io failure while writing the output folder, as its kind only.
fn output(e: std::io::Error) -> ClientError {
    ClientError::Output(e.kind())
}
