//! Draft (ADR 0026): the connection to the Draft service, and the editor files.
//!
//! The Draft service keeps every document and makes every decision about access. This process keeps
//! no Draft data and no delegated token after a request.

use crate::share::ShareForward;
use axum::body::Bytes;
use linchpin_auth_client::{Result as AuthResult, Secret, session_bridge::SessionBridge};
use linchpin_draft_contract::{Contract, Release};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const AUDIENCE: &str = "linchpin:draft:staff";
/// A 10 MB document in base64, with the values of its form.
pub const MAX_REPLY: u64 = 20 * 1024 * 1024;
/// The largest request that the Draft service accepts: a 10 MB document in base64.
pub const MAX_DOCUMENT_REQUEST: usize = (10 * 1024 * 1024_usize).div_ceil(3) * 4 + 512 * 1024 + 1024;

/// Session exchange for `linchpin:draft:staff`.
pub trait DraftExchange: Send + Sync + 'static {
    /// The delegated token for one request, and the Auth user ID of the person.
    fn delegate(&self, session: Secret) -> AuthResult<(Secret, String)>;
}

impl DraftExchange for SessionBridge {
    fn delegate(&self, session: Secret) -> AuthResult<(Secret, String)> {
        self.exchange_with_user(session).map(|(delegated, user)| (delegated.token, user))
    }
}

/// Browser Draft wiring.
pub struct DraftState {
    pub exchange: Arc<dyn DraftExchange>,
    pub forward: Arc<dyn ShareForward>,
    /// `None` when the editor files are missing or changed. Staff can still get their Word files.
    pub editor: Option<EditorFiles>,
    pub contract: Contract,
    pub release: Release,
    /// Create requests that were already done.
    pub once: Once,
    pub menu: Menu,
}

impl DraftState {
    pub fn new(exchange: Arc<dyn DraftExchange>, forward: Arc<dyn ShareForward>, editor: Option<EditorFiles>) -> Result<Self, String> {
        let contract = Contract::load().map_err(|e| format!("draft contract: {e}"))?;
        let release = Release::embedded(&contract).map_err(|e| format!("draft release: {e}"))?;
        Ok(Self { exchange, forward, editor, contract, release, once: Once::default(), menu: Menu::default() })
    }
}

/// Which sessions show an app, such as Draft, in the menu. It is for the menu only: the service of
/// the app checks each request again.
#[derive(Default)]
pub struct Menu(Mutex<HashMap<String, (bool, Instant)>>);

impl Menu {
    const KNOWN: Duration = Duration::from_secs(60);
    /// After a failed check, a page must not wait for the app again at once.
    const FAILED: Duration = Duration::from_secs(10);
    const SESSIONS: usize = 4096;

    /// Whether the menu shows the app for this session, or `None` when that is not known.
    pub fn get(&self, session_tag: &str) -> Option<bool> {
        self.get_at(session_tag, Instant::now())
    }

    pub fn set(&self, session_tag: &str, shown: Option<bool>) {
        self.set_at(session_tag, shown, Instant::now());
    }

    fn get_at(&self, tag: &str, now: Instant) -> Option<bool> {
        let menu = self.0.lock().unwrap_or_else(|e| e.into_inner());
        menu.get(tag).filter(|(_, until)| *until > now).map(|(shown, _)| *shown)
    }

    fn set_at(&self, tag: &str, shown: Option<bool>, now: Instant) {
        let mut menu = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if menu.len() >= Self::SESSIONS {
            menu.retain(|_, (_, until)| *until > now);
            if menu.len() >= Self::SESSIONS {
                menu.clear();
            }
        }
        menu.insert(tag.to_owned(), (shown.unwrap_or(false), now + if shown.is_some() { Self::KNOWN } else { Self::FAILED }));
    }
}

/// Lets a browser send a create form only once, so a page reload does not make a second document.
/// It also keeps which document the form made, so the reload opens that document again.
#[derive(Default)]
pub struct Once(Mutex<HashMap<String, (Instant, Option<String>)>>);

impl Once {
    const KEPT: Duration = Duration::from_secs(24 * 60 * 60);
    const MOST: usize = 65_536;

    /// A new token for a form, or `None` when there is no randomness.
    pub fn issue(&self) -> Option<String> {
        let mut raw = [0u8; 16];
        getrandom::fill(&mut raw).ok()?;
        Some(raw.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// True the first time.
    pub fn spend(&self, token: &str) -> bool {
        if token.len() != 32 {
            return false;
        }
        let mut spent = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if spent.len() >= Self::MOST {
            spent.retain(|_, (at, _)| at.elapsed() < Self::KEPT);
            if spent.len() >= Self::MOST {
                return false;
            }
        }
        if spent.contains_key(token) {
            return false;
        }
        spent.insert(token.to_owned(), (Instant::now(), None));
        true
    }

    /// The form with this token made this document.
    pub fn made(&self, token: &str, id: &str) {
        if let Some((_, made)) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get_mut(token) {
            *made = Some(id.to_owned());
        }
    }

    pub fn made_by(&self, token: &str) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(token)?.1.clone()
    }

    /// The request did nothing, so the same form can be sent again.
    pub fn give_back(&self, token: &str) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(token);
    }
}

/// The editor bundle (`linchpin/web/bundle.sh` in linchpin-draft), checked once at start.
pub struct EditorFiles {
    pub js: String,
    pub wasm: String,
    /// The Brotli copy of each program file, by its path. Every browser that can run the editor
    /// accepts Brotli on HTTPS, so the other copies stay on the disk.
    files: BTreeMap<String, Bytes>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Assets {
    format: String,
    #[serde(rename = "commit")]
    _commit: String,
    js: String,
    wasm: String,
    files: Vec<Asset>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    path: String,
    bytes: u64,
    sha256: String,
}

impl EditorFiles {
    const MAX_FILE: u64 = 256 * 1024 * 1024;

    /// Reads `assets.json` and checks the size and SHA-256 of every file that it names.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let list = std::fs::read(dir.join("assets.json")).map_err(|e| format!("cannot read assets.json: {}", e.kind()))?;
        let assets: Assets = serde_json::from_slice(&list).map_err(|_| "assets.json is not a list of editor files".to_owned())?;
        if assets.format != "linchpin-editor/v1" {
            return Err("assets.json has an unknown format".to_owned());
        }
        let mut files = BTreeMap::new();
        for asset in assets.files {
            let plain =
                |part: &str| !part.is_empty() && !part.starts_with('.') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
            if !asset.path.split('/').all(plain) || asset.bytes > Self::MAX_FILE {
                return Err("assets.json names a file that is not allowed".to_owned());
            }
            let bytes = std::fs::read(dir.join(&asset.path)).map_err(|e| format!("cannot read {}: {}", asset.path, e.kind()))?;
            let digest: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            if bytes.len() as u64 != asset.bytes || digest != asset.sha256 {
                return Err(format!("{} is not the file that assets.json names", asset.path));
            }
            if let Some(name) = asset.path.strip_suffix(".br") {
                files.insert(name.to_owned(), bytes.into());
            }
        }
        if !files.contains_key(&assets.js) || !files.contains_key(&assets.wasm) {
            return Err("assets.json does not name the program files".to_owned());
        }
        Ok(Self { js: assets.js, wasm: assets.wasm, files })
    }

    /// The media type and Brotli copy of one program file.
    pub fn get(&self, path: &str) -> Option<(&'static str, Bytes)> {
        let kind = match path.rsplit_once('.')?.1 {
            "js" => "text/javascript; charset=utf-8",
            "wasm" => "application/wasm",
            _ => return None,
        };
        self.files.get(path).map(|bytes| (kind, bytes.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_forgets_an_answer() {
        let menu = Menu::default();
        let now = Instant::now();
        menu.set_at("a", Some(true), now);
        menu.set_at("b", None, now);
        assert_eq!((menu.get_at("a", now), menu.get_at("b", now), menu.get_at("c", now)), (Some(true), Some(false), None));
        assert_eq!(menu.get_at("b", now + Menu::FAILED), None);
        assert_eq!(menu.get_at("a", now + Menu::FAILED), Some(true));
        assert_eq!(menu.get_at("a", now + Menu::KNOWN), None);
    }

    #[test]
    fn a_form_is_done_once() {
        let once = Once::default();
        let token = once.issue().unwrap();
        assert!(once.spend(&token) && !once.spend(&token));
        assert_eq!(once.made_by(&token), None);
        once.made(&token, "a");
        assert_eq!((once.spend(&token), once.made_by(&token).as_deref()), (false, Some("a")));
        once.give_back(&token);
        assert!(once.spend(&token));
        assert!(!once.spend(""));
    }

    fn bundle(dir: &Path) {
        let mut files = vec![];
        for name in ["editor-1.js", "editor-1_bg.wasm", "snippets/x-1/inline0.js"] {
            for path in [name.to_owned(), format!("{name}.br"), format!("{name}.gz")] {
                let file = dir.join(&path);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, &path).unwrap();
                let sha256: String = Sha256::digest(path.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
                files.push(serde_json::json!({"path": path, "bytes": path.len(), "sha256": sha256}));
            }
        }
        let list =
            serde_json::json!({"format": "linchpin-editor/v1", "commit": "c", "js": "editor-1.js", "wasm": "editor-1_bg.wasm", "files": files});
        std::fs::write(dir.join("assets.json"), list.to_string()).unwrap();
    }

    #[test]
    fn a_changed_or_missing_editor_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        bundle(dir.path());
        let files = EditorFiles::load(dir.path()).unwrap();
        assert_eq!(files.get("snippets/x-1/inline0.js").unwrap().1, Bytes::from_static(b"snippets/x-1/inline0.js.br"));
        assert!(files.get("assets.json").is_none() && files.get("editor-1.js.br").is_none());
        for (path, change) in [("editor-1.js.gz", Some("editor-1.js.gy")), ("editor-1_bg.wasm", Some("")), ("editor-1.js.br", None)] {
            let file = dir.path().join(path);
            match change {
                Some(text) => std::fs::write(&file, text).unwrap(),
                None => std::fs::remove_file(&file).unwrap(),
            }
            assert!(EditorFiles::load(dir.path()).is_err(), "{path}");
            std::fs::write(&file, path).unwrap();
        }
        assert!(EditorFiles::load(dir.path()).is_ok());
        let list = std::fs::read_to_string(dir.path().join("assets.json")).unwrap();
        std::fs::write(dir.path().join("assets.json"), list.replacen("editor-1.js.gz", "../secret", 1)).unwrap();
        assert!(EditorFiles::load(dir.path()).is_err());
    }
}
