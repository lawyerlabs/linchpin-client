//! Synthetic LM1 signatures; exercises the exact file code used by Runtime.
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_plugins_service::receipt::ReceiptFile;
use ring::signature::{Ed25519KeyPair, KeyPair};

const DEPLOYMENT: &str = "33333333-3333-4333-8333-333333333333";
const ROUTE: &str = "/management/v1/receipt";

struct Receipts {
    dir: tempfile::TempDir,
    path: PathBuf,
    key: Ed25519KeyPair,
    file: Arc<ReceiptFile>,
}
impl Receipts {
    /// Another service process that is configured with the same receipt file.
    fn other_process(&self) -> ReceiptFile {
        let public = self.key.public_key().as_ref().try_into().unwrap();
        ReceiptFile::new(self.path.clone(), DEPLOYMENT.into(), [("lm1-test".into(), public)].into())
    }
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("module-receipt");
        let key = Ed25519KeyPair::from_seed_unchecked(&[73; 32]).unwrap();
        let public = key.public_key().as_ref().try_into().unwrap();
        let file = Arc::new(ReceiptFile::new(path.clone(), DEPLOYMENT.into(), [("lm1-test".into(), public)].into()));
        Self { dir, path, key, file }
    }
    fn token(&self, revision: i64, module: &str, deployment: &str, expired: bool) -> String {
        let now = chrono::Utc::now().timestamp();
        let payload = json!({"installation_id": deployment, "module": module, "revision": revision,
            "issued_at": now - 3600, "expires_at": if expired { now - 60 } else { now + 86400 }});
        self.sign(payload)
    }
    fn sign(&self, payload: Value) -> String {
        let signed = format!("LM1.lm1-test.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(self.key.sign(signed.as_bytes())))
    }
    fn current(&self, revision: i64) -> String {
        self.token(revision, "external_plugins", DEPLOYMENT, false)
    }
    fn service(&self) -> Fixture {
        let flags = Arc::new(Flags::default());
        let db = self.dir.path().join("plugins.sqlite");
        let boundary = ReceiptBoundary { synthetic: Synthetic(flags.clone()), receipt: self.file.clone() };
        Fixture { app: routes(Arc::new(Service::open(&db, boundary).unwrap())), flags, db, _dir: tempfile::tempdir().unwrap() }
    }
    fn refused_unchanged(&self, token: &str) {
        let before = std::fs::read(&self.path).unwrap();
        assert!(self.file.install(token).is_err());
        assert_eq!(std::fs::read(&self.path).unwrap(), before);
    }
}
struct ReceiptBoundary {
    synthetic: Synthetic,
    receipt: Arc<ReceiptFile>,
}
impl Boundary for ReceiptBoundary {
    fn authenticate(&self, bearer: &str, op: PluginOperation, phase: Phase) -> Outcome<String> {
        self.synthetic.authenticate(bearer, op, phase)
    }
    fn require_active_module(&self, module: linchpin_auth_client::entitlement::ModuleId) -> Outcome<()> {
        let _ = module;
        self.receipt.require_active()
    }
    fn install_receipt(&self, _module: linchpin_auth_client::entitlement::ModuleId, raw: &str) -> Outcome<()> {
        self.receipt.install(raw)
    }
    fn destination(&self, package: &str) -> Option<&str> {
        self.synthetic.destination(package)
    }
    fn healthy(&self, package: &str) -> Outcome<()> {
        self.synthetic.healthy(package)
    }
    fn post(&self, package: &str, raw: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        self.synthetic.post(package, raw)
    }
}

#[test]
fn chat_receipt_accepts_only_current_issued_unmetered_chat() {
    let f = Receipts::new();
    let public = f.key.public_key().as_ref().try_into().unwrap();
    let chat = ReceiptFile::with_module(f.path.clone(), DEPLOYMENT.into(), [("lm1-test".into(), public)].into(), ModuleId::Chat);
    assert_eq!(chat.require_active(), Err(Failure::NotActivated));
    assert_eq!(chat.install(&f.current(1)), Err(Failure::Invalid));
    assert_eq!(chat.install(&f.token(1, "chat", DEPLOYMENT, true)), Err(Failure::Invalid));
    let now = chrono::Utc::now().timestamp();
    let metered = f.sign(json!({
        "installation_id": DEPLOYMENT, "module": "chat", "revision": 1,
        "issued_at": now - 60, "expires_at": now + 86400, "monthly_limit": 1
    }));
    assert_eq!(chat.install(&metered), Err(Failure::Invalid));
    assert_eq!(chat.require_active(), Err(Failure::NotActivated));
    let active = f.token(2, "chat", DEPLOYMENT, false);
    chat.install(&active).unwrap();
    assert_eq!(chat.require_active(), Ok(()));
    std::fs::write(&f.path, f.token(2, "chat", DEPLOYMENT, true)).unwrap();
    assert_eq!(chat.require_active(), Err(Failure::Inactive));
}

#[test]
fn installs_from_nothing_and_repeat_does_not_replace_the_file() {
    let f = Receipts::new();
    assert_eq!(f.file.require_active(), Err(Failure::NotActivated));
    let raw = f.current(2);
    f.file.install(&raw).unwrap();
    assert_eq!(std::fs::read_to_string(&f.path).unwrap(), raw);
    let before = std::fs::metadata(&f.path).unwrap();
    f.file.install(&raw).unwrap();
    assert_eq!(std::fs::metadata(&f.path).unwrap().modified().unwrap(), before.modified().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(std::fs::metadata(&f.path).unwrap().ino(), before.ino());
        assert_eq!(before.mode() & 0o777, 0o600);
    }
    assert_eq!(f.file.require_active(), Ok(()));
}

#[test]
fn an_operator_file_with_a_final_newline_is_the_same_receipt() {
    let f = Receipts::new();
    let raw = f.current(2);
    std::fs::write(&f.path, format!("{raw}\n")).unwrap();
    assert_eq!(f.file.require_active(), Ok(()));
    f.file.install(&raw).unwrap();
    f.refused_unchanged(&f.current(1));
}
#[cfg(unix)]
#[test]
fn the_same_receipt_replaces_a_readable_file_or_a_link() {
    use std::os::unix::fs::PermissionsExt;
    let f = Receipts::new();
    let raw = f.current(2);
    let owner_only = || {
        let file = std::fs::symlink_metadata(&f.path).unwrap();
        file.is_file() && file.permissions().mode() & 0o777 == 0o600
    };
    std::fs::write(&f.path, &raw).unwrap();
    std::fs::set_permissions(&f.path, std::fs::Permissions::from_mode(0o644)).unwrap();
    f.file.install(&raw).unwrap();
    assert!(owner_only());
    let target = f.dir.path().join("operator-file");
    std::fs::rename(&f.path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &f.path).unwrap();
    f.file.install(&raw).unwrap();
    assert!(owner_only());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), raw);
}
#[test]
fn altered_signature_keeps_the_installed_bytes() {
    let f = Receipts::new();
    f.file.install(&f.current(2)).unwrap();
    let raw = f.current(3);
    let (signed, signature) = raw.rsplit_once('.').unwrap();
    let mut signature = URL_SAFE_NO_PAD.decode(signature).unwrap();
    signature[0] ^= 1;
    f.refused_unchanged(&format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)));
}
#[test]
fn expired_receipt_keeps_the_installed_bytes() {
    let f = Receipts::new();
    f.file.install(&f.current(2)).unwrap();
    f.refused_unchanged(&f.token(3, "external_plugins", DEPLOYMENT, true));
}
#[test]
fn older_revision_keeps_the_installed_bytes_even_after_expiry() {
    let f = Receipts::new();
    let expired = f.token(4, "external_plugins", DEPLOYMENT, true);
    std::fs::write(&f.path, &expired).unwrap();
    assert_eq!(f.file.require_active(), Err(Failure::Inactive));
    f.refused_unchanged(&f.current(3));
    f.file.install(&f.current(5)).unwrap();
    assert_eq!(f.file.require_active(), Ok(()));
}
#[test]
fn same_revision_different_signed_text_keeps_the_installed_bytes() {
    let f = Receipts::new();
    f.file.install(&f.current(2)).unwrap();
    let raw = f.current(2);
    let (signed, _) = raw.rsplit_once('.').unwrap();
    let prefix = signed.rsplit_once('.').unwrap().0;
    let payload = URL_SAFE_NO_PAD.decode(signed.rsplit_once('.').unwrap().1).unwrap();
    let signed = format!("{prefix}.{}", URL_SAFE_NO_PAD.encode([payload, b" ".to_vec()].concat()));
    f.refused_unchanged(&format!("{signed}.{}", URL_SAFE_NO_PAD.encode(f.key.sign(signed.as_bytes()))));
}
#[test]
fn another_module_keeps_the_installed_bytes() {
    let f = Receipts::new();
    f.file.install(&f.current(2)).unwrap();
    f.refused_unchanged(&f.token(3, "draft", DEPLOYMENT, false));
}
#[test]
fn another_deployment_keeps_the_installed_bytes() {
    let f = Receipts::new();
    f.file.install(&f.current(2)).unwrap();
    f.refused_unchanged(&f.token(3, "external_plugins", "44444444-4444-4444-8444-444444444444", false));
}
#[test]
fn unknown_key_keeps_the_installed_bytes() {
    let f = Receipts::new();
    f.file.install(&f.current(2)).unwrap();
    let unknown = ReceiptFile::new(f.path.clone(), DEPLOYMENT.into(), Default::default());
    let before = std::fs::read(&f.path).unwrap();
    assert_eq!(unknown.install(&f.current(3)), Err(Failure::Invalid));
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
}
#[test]
fn unverifiable_installed_bytes_can_be_replaced() {
    let f = Receipts::new();
    for invalid in [b"unverifiable".as_slice(), &[0xff, 0xfe]] {
        std::fs::write(&f.path, invalid).unwrap();
        assert_eq!(f.file.require_active(), Err(Failure::Unavailable));
        f.file.install(&f.current(1)).unwrap();
        assert_eq!(f.file.require_active(), Ok(()));
    }
}
#[test]
fn an_installed_file_read_error_blocks_replacement() {
    let f = Receipts::new();
    std::fs::create_dir(&f.path).unwrap();
    std::fs::write(f.path.join("sentinel"), "keep").unwrap();
    assert_eq!(f.file.install(&f.current(1)), Err(Failure::Unavailable));
    assert_eq!(f.file.require_active(), Err(Failure::Unavailable));
    assert_eq!(std::fs::read_to_string(f.path.join("sentinel")).unwrap(), "keep");
}
#[test]
fn a_leftover_temporary_file_does_not_block_install() {
    let f = Receipts::new();
    let leftover = f.dir.path().join(format!("module-receipt.install-{}", "a".repeat(32)));
    std::fs::write(&leftover, "old partial write").unwrap();
    f.file.install(&f.current(1)).unwrap();
    assert_eq!(f.file.require_active(), Ok(()));
    assert!(!leftover.exists());
    assert_eq!(std::fs::read_dir(f.dir.path()).unwrap().count(), 1);
}
#[test]
fn concurrent_installs_never_roll_back_a_revision() {
    let f = Receipts::new();
    std::thread::scope(|scope| {
        for revision in 1..=12 {
            let raw = f.current(revision);
            let file = f.other_process();
            scope.spawn(move || {
                let _ = file.install(&raw);
            });
        }
    });
    let raw = std::fs::read_to_string(&f.path).unwrap();
    let grant = linchpin_auth_client::entitlement::verify_module(&raw, DEPLOYMENT, chrono::Utc::now().timestamp(), |_| {
        Some(f.key.public_key().as_ref().try_into().unwrap())
    })
    .unwrap();
    assert_eq!(grant.revision, 12);
}

#[tokio::test]
async fn receipt_route_checks_manage_first_and_audits_each_result_without_secrets() {
    let receipts = Receipts::new();
    let f = receipts.service();
    let raw = receipts.current(1);
    let body = json!({"receipt": raw}).to_string();
    assert_eq!(f.call("PUT", ROUTE, STAFF_TOKEN, "not json", None).await.0, 403);
    assert_eq!(f.call("GET", ROUTE, STAFF_TOKEN, "", None).await.0, 403);
    assert_eq!(f.call("GET", ROUTE, ADMIN, "", None).await, (204, Value::Null));
    assert_eq!(f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1["events"], json!([]));
    assert_eq!(f.call("GET", MANAGE, ADMIN, "", None).await.1["activation"], "not_activated");
    let missing = f.call("GET", DISCOVER, STAFF_TOKEN, "", None).await;
    assert_eq!((missing.0, missing.1["error"]["code"].as_str()), (503, Some("module_not_activated")));
    for invalid in ["not json".to_owned(), json!({"receipt": raw, "code": "private-code"}).to_string(), "x".repeat(65_537)] {
        let reply = f.call("PUT", ROUTE, ADMIN, &invalid, None).await;
        assert_eq!(reply.0, 400);
        assert!(!receipts.path.exists());
    }
    assert_eq!(f.call("PUT", ROUTE, ADMIN, &body, None).await, (204, Value::Null));
    f.flags.healthy.store(true, SeqCst);
    assert!(!f.stage(false, false).await.0.is_empty(), "next call reads the new receipt");
    assert_eq!(f.call("PUT", ROUTE, ADMIN, &body, None).await.0, 204);
    assert_eq!(f.call("PUT", ROUTE, ADMIN, &json!({"receipt":"private-receipt"}).to_string(), None).await.0, 400);
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "", None).await.1;
    for secret in [&raw, "private-code", "private-receipt", ADMIN, STAFF_TOKEN] {
        assert!(!audit.to_string().contains(secret));
    }
    let events = audit["events"].as_array().unwrap();
    assert_eq!(events.iter().filter(|e| e["decision"] == "receipt_installed").count(), 2);
    assert_eq!(events.iter().filter(|e| e["decision"] == "receipt_install_refused").count(), 4);
    assert!(events.iter().filter(|e| e["package"] == "external_plugins").all(|e| e["actor"] == "administrator" && e["digest"].is_null()));
}

#[cfg(unix)]
#[test]
fn temporary_cleanup_unlinks_only_reserved_names_and_keeps_link_targets() {
    let f = Receipts::new();
    let target = f.dir.path().join("operator-file");
    std::fs::write(&target, "keep").unwrap();
    let link = f.dir.path().join(format!("module-receipt.install-{}", "b".repeat(32)));
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let other = f.dir.path().join("module-receipt.install-other");
    std::fs::write(&other, "also keep").unwrap();
    f.file.install(&f.current(1)).unwrap();
    assert!(!link.exists());
    assert_eq!(std::fs::read_to_string(target).unwrap(), "keep");
    assert_eq!(std::fs::read_to_string(other).unwrap(), "also keep");
}

#[tokio::test]
async fn failed_receipt_intent_audit_leaves_the_file_untouched() {
    let receipts = Receipts::new();
    let f = receipts.service();
    receipts.file.install(&receipts.current(1)).unwrap();
    let before = std::fs::read(&receipts.path).unwrap();
    rusqlite::Connection::open(&f.db).unwrap().execute_batch(
        "CREATE TRIGGER block_receipt_audit BEFORE INSERT ON audit_events WHEN NEW.decision='receipt_install_requested' BEGIN SELECT RAISE(FAIL, 'blocked'); END;"
    ).unwrap();
    let body = json!({"receipt": receipts.current(2)}).to_string();
    assert_eq!(f.call("PUT", ROUTE, ADMIN, &body, None).await.0, 503);
    assert_eq!(std::fs::read(&receipts.path).unwrap(), before);
}
