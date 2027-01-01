//! Draft app plugin: synthetic signing key only, never a production key.
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_plugins_service::receipt::ReceiptFile;
use ring::signature::{Ed25519KeyPair, KeyPair};

const DRAFT: &str = "linchpin.draft";
const CRED_HEX: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

fn sign(key: &Ed25519KeyPair, raw: &[u8]) -> [u8; 64] {
    let mut signed = b"linchpin-app-plugin-v1\0".to_vec();
    signed.extend_from_slice(raw);
    key.sign(&signed).as_ref().try_into().unwrap()
}

fn manifest(version: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema":2,"type":"app","id":DRAFT,"version":version,"label":"Draft","app":"draft"})).unwrap()
}

struct DraftFixture {
    app: Router,
    flags: Arc<Flags>,
    db: PathBuf,
    _dir: tempfile::TempDir,
    key: Ed25519KeyPair,
    digest: String,
}

fn draft_fixture() -> DraftFixture {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    flags.draft_receipt_mode.store(1, SeqCst);
    flags.draft_available.store(true, SeqCst);
    let key = Ed25519KeyPair::from_seed_unchecked(&[99; 32]).unwrap();
    let raw = manifest("1.0.0");
    let digest = linchpin_plugin_contract::sha256_hex(&raw);
    let mut cred = [0u8; 32];
    for (i, b) in cred.iter_mut().enumerate() {
        *b = u8::from_str_radix(&CRED_HEX[i * 2..i * 2 + 2], 16).unwrap();
    }
    *flags.draft_credential.lock().unwrap() = cred;
    *flags.draft_shipped.lock().unwrap() = Some((raw.clone(), sign(&key, &raw)));
    let public: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
    let app = routes(Arc::new(Service::open_with_app_keys(&db, Synthetic(flags.clone()), vec![public]).unwrap()));
    DraftFixture { app, flags, db, _dir: dir, key, digest }
}

impl DraftFixture {
    async fn call(&self, method: &str, path: &str, token: &str, data: &str) -> (u16, Value) {
        self.call_with_templates(method, path, token, data, false).await
    }
    async fn call_with_templates(&self, method: &str, path: &str, token: &str, data: &str, templates: bool) -> (u16, Value) {
        let mut request =
            Request::builder().method(method).uri(path).header("authorization", format!("Bearer {token}")).header("content-type", "application/json");
        if templates {
            request = request.header("x-linchpin-draft-templates", "1");
        }
        let req = request.body(Body::from(data.to_owned())).unwrap();
        let reply = self.app.clone().oneshot(req).await.unwrap();
        let status = reply.status().as_u16();
        let data = to_bytes(reply.into_body(), 2 * 1024 * 1024).await.unwrap();
        (status, if data.is_empty() { Value::Null } else { serde_json::from_slice(&data).unwrap() })
    }
    fn approval(&self) -> String {
        json!({"schema":1,"type":"app","package_id":DRAFT,"manifest_sha256":self.digest}).to_string()
    }
    async fn install(&self) {
        assert_eq!(self.call("PUT", &format!("/management/v1/packages/{DRAFT}/{}/approval", self.digest), ADMIN, &self.approval()).await.0, 204);
        assert_eq!(self.call("POST", &format!("/management/v1/packages/{DRAFT}/{}/enable", self.digest), ADMIN, "").await.0, 204);
        assert_eq!(self.call("PUT", &format!("/management/v1/packages/{DRAFT}/access/{STAFF}"), ADMIN, r#"{"allow":true}"#).await.0, 204);
    }
}

#[tokio::test]
async fn upload_refuses_app_manifests_unknown_apps_and_reserved_id() {
    let f = draft_fixture();
    // external_plugins is inactive, so first activate it for upload checks.
    f.flags.active.store(true, SeqCst);
    let app_manifest = manifest("1.0.0");
    let (status, body) = f.call("POST", MANAGE, ADMIN, &String::from_utf8(app_manifest).unwrap()).await;
    assert_eq!((status, body["error"]["code"].as_str()), (400, Some("app_plugin_not_allowed")));
    let unknown =
        serde_json::to_string(&json!({"schema":2,"type":"app","id":"linchpin.other","version":"1.0.0","label":"Other","app":"other"})).unwrap();
    assert_eq!(f.call("POST", MANAGE, ADMIN, &unknown).await.1["error"]["code"], "app_plugin_not_allowed");
    let reserved = serde_json::to_string(&json!({"schema":2,"id":DRAFT,"version":"1.0.0","label":"Draft","service":"x","apps":["draft"],"backend":{"type":"existing","secrets":[]},"link_hosts":[],"pane":[],"actions":[]})).unwrap();
    assert_eq!(f.call("POST", MANAGE, ADMIN, &reserved).await.1["error"]["code"], "app_plugin_not_allowed");
}

#[tokio::test]
async fn draft_works_without_external_plugins_and_staff_routes_hide_it() {
    let f = draft_fixture();
    assert!(!f.flags.active.load(SeqCst), "external_plugins inactive");
    let inventory = f.call("GET", MANAGE, ADMIN, "").await.1;
    assert_eq!(inventory["apps"], json!([{"package": DRAFT, "activation": "active"}]));
    // External upload is locked while draft management works.
    assert_eq!(f.call("POST", MANAGE, ADMIN, "{}").await.0, 503);
    f.install().await;
    let detail = f.call("GET", &format!("/management/v1/packages/{DRAFT}/{}", f.digest), ADMIN, "").await;
    assert_eq!(detail.0, 200);
    assert_eq!(detail.1["manifest"]["app"], "draft");
    assert_eq!(detail.1["approval_current"], true);
    assert_eq!(f.call("GET", DISCOVER, STAFF_TOKEN, "").await.0, 503, "other plugins locked without external_plugins");
    f.flags.active.store(true, SeqCst);
    assert_eq!(f.call("GET", DISCOVER, STAFF_TOKEN, "").await.1, json!({"packages": []}));
    assert_eq!(f.call("GET", &format!("{DISCOVER}/{DRAFT}"), STAFF_TOKEN, "").await.0, 403);
    // Access endpoint.
    let ok = f.call("POST", "/service/v1/apps/draft/access", CRED_HEX, &json!({"staff": STAFF}).to_string()).await;
    assert_eq!(ok.1, json!({"access": true, "licence": "active"}));
    assert_eq!(f.call("POST", "/service/v1/apps/draft/access", CRED_HEX, &json!({"staff": OTHER}).to_string()).await.1["access"], false);
    assert_eq!(f.call("POST", "/service/v1/apps/draft/access", CRED_HEX, &json!({"staff": STAFF, "extra": 1}).to_string()).await.0, 400);
    assert_eq!(f.call("POST", "/service/v1/apps/draft/access", ADMIN, &json!({"staff": STAFF}).to_string()).await.0, 403);
    assert_eq!(f.call("GET", MANAGE, CRED_HEX, "").await.0, 403, "draft credential not accepted elsewhere");
    // Expiry: access false with expired licence, but disable/uninstall still work.
    f.flags.draft_receipt_mode.store(2, SeqCst);
    assert_eq!(
        f.call("POST", "/service/v1/apps/draft/access", CRED_HEX, &json!({"staff": STAFF}).to_string()).await.1,
        json!({"access": true, "licence": "expired"})
    );
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/disable"), ADMIN, "").await.0, 204);
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/uninstall"), ADMIN, "").await.0, 204);
}

#[tokio::test]
async fn changed_shipped_manifest_makes_old_install_unusable() {
    let f = draft_fixture();
    f.install().await;
    let raw2 = manifest("2.0.0");
    *f.flags.draft_shipped.lock().unwrap() = Some((raw2.clone(), sign(&f.key, &raw2)));
    assert_eq!(f.call("POST", "/service/v1/apps/draft/access", CRED_HEX, &json!({"staff": STAFF}).to_string()).await.1["access"], false);
}

#[tokio::test]
async fn restart_records_shipped_package_once() {
    let f = draft_fixture();
    let public: [u8; 32] = f.key.public_key().as_ref().try_into().unwrap();
    let _again = Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![public]).unwrap();
    let audit = f.call("GET", "/management/v1/audit", ADMIN, "").await.1;
    assert_eq!(audit["events"].as_array().unwrap().iter().filter(|e| e["decision"] == "shipped" && e["actor"] == "release").count(), 1);
}

#[test]
fn draft_receipt_file_rejects_external_plugins_receipt_and_reverse() {
    let dir = tempfile::tempdir().unwrap();
    let key = Ed25519KeyPair::from_seed_unchecked(&[73; 32]).unwrap();
    let public: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
    let keys: std::collections::BTreeMap<String, [u8; 32]> = [("lm1-test".into(), public)].into();
    let token = |module: &str| {
        let now = chrono::Utc::now().timestamp();
        let payload = json!({"installation_id":"33333333-3333-4333-8333-333333333333","module":module,"revision":1,"issued_at":now-3600,"expires_at":now+86400});
        let signed = format!("LM1.lm1-test.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(key.sign(signed.as_bytes())))
    };
    let draft =
        ReceiptFile::with_module(dir.path().join("draft-receipt"), "33333333-3333-4333-8333-333333333333".into(), keys.clone(), ModuleId::Draft);
    assert!(draft.install(&token("external_plugins")).is_err());
    assert!(draft.install(&token("draft")).is_ok());
    let external = ReceiptFile::new(dir.path().join("external-receipt"), "33333333-3333-4333-8333-333333333333".into(), keys);
    assert!(external.install(&token("draft")).is_err());
    assert!(external.install(&token("external_plugins")).is_ok());
}

const ACCESS: &str = "/service/v1/apps/draft/access";
async fn ask(f: &DraftFixture, staff: &str) -> Value {
    f.call_with_templates("POST", ACCESS, CRED_HEX, &json!({"staff": staff}).to_string(), true).await.1
}

#[tokio::test]
async fn access_independent_of_licence_for_granted_and_ungranted() {
    let f = draft_fixture();
    f.install().await;
    for (mode, licence) in [(1, "active"), (2, "expired"), (3, "unverifiable"), (0, "unverifiable")] {
        f.flags.draft_receipt_mode.store(mode, SeqCst);
        assert_eq!(ask(&f, STAFF).await, json!({"access": true, "licence": licence}), "mode {mode}");
        assert_eq!(ask(&f, OTHER).await["access"], false, "mode {mode}");
    }
}

#[tokio::test]
async fn unfinished_uninstall_blocks_access_and_enable() {
    let f = draft_fixture();
    f.install().await;
    rusqlite::Connection::open(&f.db)
        .unwrap()
        .execute_batch("CREATE TRIGGER t BEFORE INSERT ON audit_events WHEN NEW.decision='removed' BEGIN SELECT RAISE(ABORT,'x'); END;")
        .unwrap();
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/uninstall"), ADMIN, "").await.0, 503);
    assert_eq!(ask(&f, STAFF).await["access"], false);
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/{}/enable", f.digest), ADMIN, "").await.0, 409);
    rusqlite::Connection::open(&f.db).unwrap().execute_batch("DROP TRIGGER t").unwrap();
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/uninstall"), ADMIN, "").await.0, 204);
    assert_eq!(ask(&f, STAFF).await["access"], false);
}

#[tokio::test]
async fn access_false_after_disable_uninstall_and_grant_removal() {
    let f = draft_fixture();
    f.install().await;
    assert_eq!(ask(&f, STAFF).await["access"], true);
    assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/access/{STAFF}"), ADMIN, r#"{"allow":false}"#).await.0, 204);
    assert_eq!(ask(&f, STAFF).await["access"], false);
    assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/access/{STAFF}"), ADMIN, r#"{"allow":true}"#).await.0, 204);
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/disable"), ADMIN, "").await.0, 204);
    assert_eq!(ask(&f, STAFF).await["access"], false);
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/{}/enable", f.digest), ADMIN, "").await.0, 204);
    assert_eq!(ask(&f, STAFF).await["access"], true);
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/uninstall"), ADMIN, "").await.0, 204);
    assert_eq!(ask(&f, STAFF).await["access"], false);
}

#[tokio::test]
async fn receipt_get_refused_when_unavailable() {
    let f = draft_fixture();
    assert_eq!(f.call("GET", "/management/v1/apps/draft/receipt", ADMIN, "").await.0, 204);
    f.flags.draft_available.store(false, SeqCst);
    assert_eq!(f.call("GET", "/management/v1/apps/draft/receipt", ADMIN, "").await.0, 503);
    assert_eq!(f.call("GET", MANAGE, ADMIN, "").await.1["apps"], json!([{"package": DRAFT, "activation": "unavailable"}]));
}

#[tokio::test]
async fn empty_app_keys_and_bad_signature_give_no_access() {
    let f = draft_fixture();
    f.install().await;
    let empty = Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![]).unwrap();
    let mut c = [0u8; 32];
    for i in 0..32 {
        c[i] = u8::from_str_radix(&CRED_HEX[i * 2..i * 2 + 2], 16).unwrap();
    }
    assert_eq!(empty.app_access(AppPlugin::Draft, &c, STAFF, false).unwrap()["access"], false);
    let raw = manifest("1.0.0");
    *f.flags.draft_shipped.lock().unwrap() = Some((raw, [7u8; 64]));
    assert_eq!(ask(&f, STAFF).await["access"], false);
}

#[tokio::test]
async fn expired_blocks_first_install_but_allows_upgrade_of_active_install() {
    let f = draft_fixture();
    f.flags.draft_receipt_mode.store(2, SeqCst);
    assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/{}/approval", f.digest), ADMIN, &f.approval()).await.0, 503);
    f.flags.draft_receipt_mode.store(1, SeqCst);
    f.install().await;
    let raw2 = manifest("2.0.0");
    let d2 = linchpin_plugin_contract::sha256_hex(&raw2);
    *f.flags.draft_shipped.lock().unwrap() = Some((raw2.clone(), sign(&f.key, &raw2)));
    let public: [u8; 32] = f.key.public_key().as_ref().try_into().unwrap();
    drop(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![public]).unwrap());
    f.flags.draft_receipt_mode.store(2, SeqCst);
    let a = json!({"schema":1,"type":"app","package_id":DRAFT,"manifest_sha256":d2}).to_string();
    assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/{d2}/approval"), ADMIN, &a).await.0, 204);
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/{d2}/enable"), ADMIN, "").await.0, 204);
}

#[tokio::test]
async fn first_shipped_record_clears_old_install_and_grants() {
    // Seed a stale install/grant for the shipped digest before any shipped record exists.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    flags.draft_receipt_mode.store(1, SeqCst);
    flags.draft_available.store(true, SeqCst);
    let key = Ed25519KeyPair::from_seed_unchecked(&[99; 32]).unwrap();
    let raw = manifest("1.0.0");
    let digest = linchpin_plugin_contract::sha256_hex(&raw);
    let mut cred = [0u8; 32];
    for (i, b) in cred.iter_mut().enumerate() {
        *b = u8::from_str_radix(&CRED_HEX[i * 2..i * 2 + 2], 16).unwrap();
    }
    *flags.draft_credential.lock().unwrap() = cred;
    *flags.draft_shipped.lock().unwrap() = Some((raw.clone(), sign(&key, &raw)));
    // Open once with empty keys: shipped not recorded (unverifiable), then seed, then open with keys.
    drop(Service::open_with_app_keys(&db, Synthetic(flags.clone()), vec![]).unwrap());
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO packages VALUES('{DRAFT}','{digest}',x'7b7d'); INSERT INTO approvals VALUES('{DRAFT}','{digest}',x'7b7d'); INSERT INTO installs VALUES('{DRAFT}','{digest}','ready',1); INSERT INTO access_grants VALUES('{DRAFT}','{STAFF}');"
        ))
        .unwrap();
    let public: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
    let svc = Service::open_with_app_keys(&db, Synthetic(flags.clone()), vec![public]).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM installs WHERE package=?1", [DRAFT], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM access_grants WHERE package=?1", [DRAFT], |r| r.get::<_, i64>(0)).unwrap(), 0);
    drop(svc);
    let _ = dir;
}

// ---- Re-review fixes ----

fn pubkey(k: &Ed25519KeyPair) -> [u8; 32] {
    k.public_key().as_ref().try_into().unwrap()
}

fn cred_bytes() -> [u8; 32] {
    let mut c = [0u8; 32];
    for i in 0..32 {
        c[i] = u8::from_str_radix(&CRED_HEX[i * 2..i * 2 + 2], 16).unwrap();
    }
    c
}

#[test]
fn operator_app_plugin_key_id_matches_public_key() {
    assert_eq!(linchpin_plugins_service::APP_PLUGIN_KEYS.len(), 1);
    let (id, key) = linchpin_plugins_service::APP_PLUGIN_KEYS[0];
    let digest = linchpin_plugin_contract::sha256_hex(&key);
    assert_eq!(id, format!("app-plugin-20261223-{}", &digest[..8]));
    // The verify path exercises Ed25519 point handling; a wrong signature is
    // refused, never a panic.
    let raw = manifest("1.0.0");
    assert!(linchpin_plugin_contract::app::AppManifest::verify(&raw, &[7u8; 64], &key).is_err());
}

#[test]
fn the_shipped_manifest_verifies_with_the_operator_key() {
    let raw = include_bytes!("../../draft-package/manifest.json");
    let signature: [u8; 64] = URL_SAFE_NO_PAD.decode(include_str!("../../draft-package/manifest.sig")).unwrap().try_into().unwrap();
    let (_, key) = linchpin_plugins_service::APP_PLUGIN_KEYS[0];
    assert!(linchpin_plugin_contract::app::AppManifest::verify(raw, &signature, &key).is_ok());
}

#[tokio::test]
async fn missing_receipt_blocks_first_install_but_allows_upgrade() {
    let f = draft_fixture();
    f.flags.draft_receipt_mode.store(0, SeqCst);
    assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/{}/approval", f.digest), ADMIN, &f.approval()).await.0, 503);
    f.flags.draft_receipt_mode.store(1, SeqCst);
    f.install().await;
    let raw2 = manifest("2.0.0");
    let d2 = linchpin_plugin_contract::sha256_hex(&raw2);
    *f.flags.draft_shipped.lock().unwrap() = Some((raw2.clone(), sign(&f.key, &raw2)));
    drop(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![pubkey(&f.key)]).unwrap());
    f.flags.draft_receipt_mode.store(0, SeqCst);
    let a = json!({"schema":1,"type":"app","package_id":DRAFT,"manifest_sha256":d2}).to_string();
    assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/{d2}/approval"), ADMIN, &a).await.0, 204);
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/{d2}/enable"), ADMIN, "").await.0, 204);
    assert_eq!(ask(&f, STAFF).await["access"], true);
}

#[tokio::test]
async fn enable_gate_refuses_without_current_receipt_or_active_install() {
    let en = |f: &DraftFixture| format!("/management/v1/packages/{DRAFT}/{}/enable", f.digest);
    // Approved but never enabled.
    for mode in [2, 3, 0] {
        let f = draft_fixture();
        assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/{}/approval", f.digest), ADMIN, &f.approval()).await.0, 204);
        f.flags.draft_receipt_mode.store(mode, SeqCst);
        assert_eq!(f.call("POST", &en(&f), ADMIN, "").await.0, 503, "mode {mode}");
    }
    // After disable, with an expired receipt.
    let f = draft_fixture();
    f.install().await;
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/disable"), ADMIN, "").await.0, 204);
    f.flags.draft_receipt_mode.store(2, SeqCst);
    assert_eq!(f.call("POST", &en(&f), ADMIN, "").await.0, 503);
    // After uninstall, with an expired receipt.
    let f = draft_fixture();
    f.install().await;
    assert_eq!(f.call("POST", &format!("/management/v1/packages/{DRAFT}/uninstall"), ADMIN, "").await.0, 204);
    f.flags.draft_receipt_mode.store(2, SeqCst);
    assert_eq!(f.call("POST", &en(&f), ADMIN, "").await.0, 503);
}

#[tokio::test]
async fn draft_available_requires_trusted_key_verified_manifest() {
    let f = draft_fixture();
    let check = async |app: &Router| {
        let req = Request::builder()
            .method("GET")
            .uri("/management/v1/apps/draft/receipt")
            .header("authorization", format!("Bearer {ADMIN}"))
            .body(Body::empty())
            .unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        let st = r.status().as_u16();
        let req = Request::builder().method("GET").uri(MANAGE).header("authorization", format!("Bearer {ADMIN}")).body(Body::empty()).unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        let body: Value = serde_json::from_slice(&to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap();
        (st, body["apps"][0]["activation"].clone())
    };
    // Empty key list.
    let app = routes(Arc::new(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![]).unwrap()));
    assert_eq!(check(&app).await, (503, json!("unavailable")));
    // Wrong signature.
    let raw = manifest("1.0.0");
    *f.flags.draft_shipped.lock().unwrap() = Some((raw, [7u8; 64]));
    let app = routes(Arc::new(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![pubkey(&f.key)]).unwrap()));
    assert_eq!(check(&app).await, (503, json!("unavailable")));
    // Junk manifest.
    *f.flags.draft_shipped.lock().unwrap() = Some((b"not json".to_vec(), sign(&f.key, b"not json")));
    let app = routes(Arc::new(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![pubkey(&f.key)]).unwrap()));
    assert_eq!(check(&app).await, (503, json!("unavailable")));
}

#[tokio::test]
async fn check_access_database_error_gives_503() {
    let f = draft_fixture();
    f.install().await;
    rusqlite::Connection::open(&f.db).unwrap().execute_batch("PRAGMA foreign_keys=OFF; ALTER TABLE access_grants RENAME TO gone").unwrap();
    let (status, _) = f.call("POST", ACCESS, CRED_HEX, &json!({"staff": STAFF}).to_string()).await;
    assert_eq!(status, 503);
}

#[test]
fn receipt_install_refuses_to_replace_other_modules_verified_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let key = Ed25519KeyPair::from_seed_unchecked(&[73; 32]).unwrap();
    let keys: std::collections::BTreeMap<String, [u8; 32]> = [("lm1-test".into(), pubkey(&key))].into();
    let token = |module: &str| {
        let now = chrono::Utc::now().timestamp();
        let payload = json!({"installation_id":"33333333-3333-4333-8333-333333333333","module":module,"revision":1,"issued_at":now-3600,"expires_at":now+86400});
        let signed = format!("LM1.lm1-test.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(key.sign(signed.as_bytes())))
    };
    let draft = ReceiptFile::with_module(dir.path().join("draft-receipt"), "33333333-3333-4333-8333-333333333333".into(), keys, ModuleId::Draft);
    assert!(draft.install(&token("draft")).is_ok());
    assert!(draft.install(&token("external_plugins")).is_err());
    assert_eq!(draft.state(), linchpin_plugins_service::receipt::ReceiptState::Current);
}

fn counts(db: &PathBuf) -> (i64, i64, i64, i64) {
    let c = rusqlite::Connection::open(db).unwrap();
    let q = |s: &str| c.query_row(s, [], |r| r.get::<_, i64>(0)).unwrap();
    (
        q("SELECT COUNT(*) FROM installs"),
        q("SELECT COUNT(*) FROM access_grants"),
        q("SELECT COUNT(*) FROM confirmations"),
        c.query_row("SELECT COUNT(*) FROM audit_events WHERE decision='shipped' AND actor='release'", [], |r| r.get(0)).unwrap(),
    )
}

#[tokio::test]
async fn record_shipped_keeps_valid_state_after_audit_prune_and_upgrade() {
    let f = draft_fixture();
    f.install().await;
    let open = || drop(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![pubkey(&f.key)]).unwrap());
    rusqlite::Connection::open(&f.db).unwrap().execute("DELETE FROM audit_events", []).unwrap();
    open();
    assert_eq!(counts(&f.db), (1, 1, 0, 0), "audit prune must not wipe install or grants");
    let raw2 = manifest("2.0.0");
    *f.flags.draft_shipped.lock().unwrap() = Some((raw2.clone(), sign(&f.key, &raw2)));
    open();
    assert_eq!(counts(&f.db), (1, 1, 0, 1), "upgrade between shipped versions keeps install and grants");
}

#[tokio::test]
async fn record_shipped_clears_old_external_package_including_grants_and_confirmations() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let flags = Arc::new(Flags::default());
    flags.healthy.store(true, SeqCst);
    flags.draft_receipt_mode.store(1, SeqCst);
    flags.draft_available.store(true, SeqCst);
    let key = Ed25519KeyPair::from_seed_unchecked(&[99; 32]).unwrap();
    let raw = manifest("1.0.0");
    *flags.draft_credential.lock().unwrap() = cred_bytes();
    *flags.draft_shipped.lock().unwrap() = Some((raw.clone(), sign(&key, &raw)));
    drop(Service::open_with_app_keys(&db, Synthetic(flags.clone()), vec![]).unwrap());
    rusqlite::Connection::open(&db).unwrap().execute_batch(&format!(
        "INSERT INTO packages VALUES('{DRAFT}','old',x'7b7d'); INSERT INTO approvals VALUES('{DRAFT}','old',x'7b7d'); INSERT INTO installs VALUES('{DRAFT}','old','ready',1); INSERT INTO access_grants VALUES('{DRAFT}','{STAFF}'); INSERT INTO confirmations VALUES('t','{STAFF}','{DRAFT}',1,'a','h',1);"
    )).unwrap();
    drop(Service::open_with_app_keys(&db, Synthetic(flags.clone()), vec![pubkey(&key)]).unwrap());
    assert_eq!(counts(&db), (0, 0, 0, 1));
}

struct Hook {
    inner: Synthetic,
    /// Set after the service is open. The first question about the app then runs `act`.
    armed: Arc<std::sync::atomic::AtomicBool>,
    act: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}
impl Boundary for Hook {
    fn authenticate(&self, b: &str, o: PluginOperation, p: Phase) -> Outcome<String> {
        self.inner.authenticate(b, o, p)
    }
    fn require_active_module(&self, m: ModuleId) -> Outcome<()> {
        self.inner.require_active_module(m)
    }
    fn install_receipt(&self, m: ModuleId, r: &str) -> Outcome<()> {
        self.inner.install_receipt(m, r)
    }
    fn destination(&self, p: &str) -> Option<&str> {
        self.inner.destination(p)
    }
    fn healthy(&self, p: &str) -> Outcome<()> {
        self.inner.healthy(p)
    }
    fn post(&self, p: &str, r: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        self.inner.post(p, r)
    }
    fn app(&self, app: AppPlugin) -> Option<AppState> {
        if self.armed.swap(false, SeqCst)
            && let Some(f) = self.act.lock().unwrap().take()
        {
            f();
        }
        self.inner.app(app)
    }
}

#[tokio::test]
async fn enable_refused_when_disable_lands_after_first_check() {
    let f = draft_fixture();
    f.install().await;
    f.flags.draft_receipt_mode.store(2, SeqCst);
    let other = routes(Arc::new(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![pubkey(&f.key)]).unwrap()));
    let act: Box<dyn FnOnce() + Send> = Box::new(move || {
        let req = Request::builder()
            .method("POST")
            .uri(format!("/management/v1/packages/{DRAFT}/disable"))
            .header("authorization", format!("Bearer {ADMIN}"))
            .body(Body::empty())
            .unwrap();
        let status = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(other.oneshot(req)).unwrap().status();
        assert_eq!(status, 204);
    });
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hook = Hook { inner: Synthetic(f.flags.clone()), armed: armed.clone(), act: Mutex::new(Some(act)) };
    let app = routes(Arc::new(Service::open_with_app_keys(&f.db, hook, vec![pubkey(&f.key)]).unwrap()));
    armed.store(true, SeqCst);
    let req = Request::builder()
        .method("POST")
        .uri(format!("/management/v1/packages/{DRAFT}/{}/enable", f.digest))
        .header("authorization", format!("Bearer {ADMIN}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), 503);
    assert!(!armed.load(SeqCst), "the disable happened during the request");
}

fn lm1_token(key: &Ed25519KeyPair, module: &str) -> String {
    let now = chrono::Utc::now().timestamp();
    let payload =
        json!({"installation_id":"33333333-3333-4333-8333-333333333333","module":module,"revision":1,"issued_at":now-3600,"expires_at":now+86400});
    let signed = format!("LM1.lm1-test.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(key.sign(signed.as_bytes())))
}

/// Draft state from the real runtime; sign-in from the synthetic Auth, so a 503 can come only from Draft.
struct RuntimeDraft(linchpin_plugins_service::runtime::Runtime, Synthetic);
impl Boundary for RuntimeDraft {
    fn authenticate(&self, b: &str, o: PluginOperation, p: Phase) -> Outcome<String> {
        self.1.authenticate(b, o, p)
    }
    fn require_active_module(&self, m: ModuleId) -> Outcome<()> {
        self.0.require_active_module(m)
    }
    fn install_receipt(&self, m: ModuleId, r: &str) -> Outcome<()> {
        self.0.install_receipt(m, r)
    }
    fn destination(&self, p: &str) -> Option<&str> {
        self.0.destination(p)
    }
    fn healthy(&self, p: &str) -> Outcome<()> {
        self.0.healthy(p)
    }
    fn post(&self, p: &str, r: &[u8]) -> Outcome<(u16, Vec<u8>)> {
        self.0.post(p, r)
    }
    fn app(&self, app: AppPlugin) -> Option<AppState> {
        self.0.app(app)
    }
}

/// A new stack has no public licence key. Its services start, and nothing can be activated.
#[test]
fn without_a_licence_key_the_service_starts_and_refuses_each_receipt() {
    use linchpin_plugins_service::runtime::{Config, Runtime};
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n).to_str().unwrap().to_owned();
    let receipt = lm1_token(&Ed25519KeyPair::from_seed_unchecked(&[73; 32]).unwrap(), "external_plugins");
    for (name, value) in [("m", "a".repeat(64)), ("s", "b".repeat(64)), ("r", receipt.clone())] {
        std::fs::write(p(name), value).unwrap();
    }
    let config = json!({"listen":"127.0.0.2:8784","database":p("db"),"auth_origin":"https://auth.example.test",
      "auth_installation_id":format!("lpa_{}","0".repeat(32)),"product_installation_id":format!("lps_{}","0".repeat(32)),
      "management_credential_file":p("m"),"staff_credential_file":p("s"),"deployment_id":"33333333-3333-4333-8333-333333333333",
      "receipt_file":p("r"),"receipt_keys":{},"backends":{}});
    std::fs::write(p("config"), config.to_string()).unwrap();
    let runtime = Config::read(&PathBuf::from(p("config"))).and_then(Runtime::new).unwrap();
    assert!(runtime.require_active_module(ModuleId::ExternalPlugins).is_err());
    assert!(runtime.install_receipt(ModuleId::ExternalPlugins, &receipt).is_err());
}

#[tokio::test]
async fn startup_draft_faults_keep_external_plugins_and_make_draft_unavailable() {
    use linchpin_plugins_service::runtime::{Config, Runtime};
    let auth = Arc::new(Flags::default());
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n).to_str().unwrap().to_owned();
    let w = |n: &str, v: &str| std::fs::write(p(n), v).unwrap();
    let lk = Ed25519KeyPair::from_seed_unchecked(&[73; 32]).unwrap();
    let ak = Ed25519KeyPair::from_seed_unchecked(&[99; 32]).unwrap();
    w("m", &"a".repeat(64));
    w("s", &"b".repeat(64));
    w("c", &"c".repeat(64));
    w("ok", CRED_HEX);
    w("bad", "junk");
    w("copy", &"a".repeat(64));
    let raw = manifest("1.0.0");
    std::fs::write(p("man"), &raw).unwrap();
    w("sig", &URL_SAFE_NO_PAD.encode(sign(&ak, &raw)));
    w("wrongsig", &URL_SAFE_NO_PAD.encode([7u8; 64]));
    w("shortsig", "abcd");
    std::fs::write(p("big"), vec![b'x'; 32 * 1024 + 1]).unwrap();
    w("junkman", "not json");
    std::fs::create_dir(p("sub")).unwrap();
    std::os::unix::fs::symlink(p("sub"), p("dirlink")).unwrap();
    std::fs::write(p("r"), lm1_token(&lk, "external_plugins")).unwrap();
    std::os::unix::fs::symlink(p("r"), p("rlink")).unwrap();
    let mut n = 0usize;
    let mut run = async |name: &str, ext: &str, rec: &str, man: &str, sig: &str, cred: &str, expect_available: bool| {
        n += 1;
        let cfg = json!({"listen":"127.0.0.1:0","database":p("db"),"auth_origin":"https://auth.example.test","auth_ca_file":null,
          "auth_installation_id":format!("lpa_{}","0".repeat(32)),"product_installation_id":format!("lps_{}","0".repeat(32)),
          "management_credential_file":p("m"),"staff_credential_file":p("s"),"deployment_id":"33333333-3333-4333-8333-333333333333",
          "receipt_file":ext,"receipt_keys":{"lm1-test":URL_SAFE_NO_PAD.encode(pubkey(&lk))},
          "backends":{"firm.canlii":{"destination":"https://x.example/v2/action","credential_file":p("c")}},
          "draft":{"receipt_file":rec,"manifest_file":p(man),"signature_file":p(sig),"access_credential_file":p(cred)}});
        std::fs::write(p("cfg"), cfg.to_string()).unwrap();
        let runtime = Config::read(&PathBuf::from(p("cfg"))).and_then(Runtime::new).unwrap_or_else(|e| panic!("{name}: startup failed: {e:?}"));
        // Some alias cases use a path with no file yet, so there is no receipt to stay active.
        if std::path::Path::new(ext).exists() {
            assert!(runtime.require_active_module(ModuleId::ExternalPlugins).is_ok(), "{name}: external receipt must stay active");
        }
        let svc = Service::open_with_app_keys(
            &PathBuf::from(format!("{}/db{n}.sqlite", d.path().display())),
            RuntimeDraft(runtime, Synthetic(auth.clone())),
            vec![pubkey(&ak)],
        )
        .unwrap();
        let app = routes(Arc::new(svc));
        let req = Request::builder()
            .method("GET")
            .uri("/management/v1/apps/draft/receipt")
            .header("authorization", format!("Bearer {ADMIN}"))
            .body(Body::empty())
            .unwrap();
        let st = app.clone().oneshot(req).await.unwrap().status().as_u16();
        let req = Request::builder().method("GET").uri(MANAGE).header("authorization", format!("Bearer {ADMIN}")).body(Body::empty()).unwrap();
        let body: Value = serde_json::from_slice(&to_bytes(app.oneshot(req).await.unwrap().into_body(), 1 << 20).await.unwrap()).unwrap();
        let activation = &body["apps"][0]["activation"];
        if expect_available {
            assert_eq!(st, 204, "{name}: receipt route");
            assert_ne!(activation, "unavailable", "{name}: inventory");
        } else {
            assert_eq!(st, 503, "{name}: receipt route");
            assert_eq!(activation, "unavailable", "{name}: inventory");
        }
    };
    let (r, dr) = (p("r"), p("dr"));
    run("good", &r, &dr, "man", "sig", "ok", true).await;
    run("missing cred", &r, &dr, "man", "sig", "nope", false).await;
    run("cred is directory", &r, &dr, "man", "sig", "sub", false).await;
    run("malformed cred", &r, &dr, "man", "sig", "bad", false).await;
    run("clash management", &r, &dr, "man", "sig", "m", false).await;
    run("same value as management in another file", &r, &dr, "man", "sig", "copy", false).await;
    run("clash staff", &r, &dr, "man", "sig", "s", false).await;
    run("clash backend", &r, &dr, "man", "sig", "c", false).await;
    run("same path", &r, &r, "man", "sig", "ok", false).await;
    run("alias sub/../r", &r, &p("sub/../r"), "man", "sig", "ok", false).await;
    run("alias dir symlink", &p("sub/q"), &p("dirlink/q"), "man", "sig", "ok", false).await;
    run("alias file symlink", &r, &p("rlink"), "man", "sig", "ok", false).await;
    run("missing manifest", &r, &dr, "nope", "sig", "ok", false).await;
    run("oversized manifest", &r, &dr, "big", "sig", "ok", false).await;
    run("junk manifest", &r, &dr, "junkman", "sig", "ok", false).await;
    run("missing sig", &r, &dr, "man", "nope", "ok", false).await;
    run("short sig", &r, &dr, "man", "shortsig", "ok", false).await;
    run("wrong sig", &r, &dr, "man", "wrongsig", "ok", false).await;
    run("relative x vs ./x", "zz-rel", "./zz-rel", "man", "sig", "ok", false).await;

    // Two apps must not share a receipt or a credential. Each one says so, and the service still starts.
    w("ok2", &"9".repeat(64));
    w("ok3", CRED_HEX);
    let mut config: Value = serde_json::from_slice(&std::fs::read(p("cfg")).unwrap()).unwrap();
    config["receipt_file"] = json!(r);
    config["draft"]["receipt_file"] = json!(dr);
    w("ok4", &"8".repeat(64));
    config["finance"] = config["draft"].clone();
    config["time"] = config["draft"].clone();
    config["time"]["receipt_file"] = json!(p("tr"));
    config["time"]["access_credential_file"] = json!(p("ok4"));
    for (receipt, credential, expected) in [("fr", "ok2", true), ("dr", "ok2", false), ("fr", "ok", false), ("fr", "ok3", false)] {
        config["finance"]["receipt_file"] = json!(p(receipt));
        config["finance"]["access_credential_file"] = json!(p(credential));
        std::fs::write(p("cfg"), config.to_string()).unwrap();
        let runtime = Runtime::new(Config::read(&PathBuf::from(p("cfg"))).unwrap()).unwrap();
        assert!(runtime.app(AppPlugin::Assistant).is_none(), "Assistant was not configured");
        for app in [AppPlugin::Draft, AppPlugin::Finance] {
            assert_eq!(runtime.app(app).unwrap().available, expected, "{app:?} {receipt} {credential}");
        }
        assert!(runtime.app(AppPlugin::Time).unwrap().available, "the fault of two apps does not stop another");
    }
    // The last app also finds what it shares with the second one.
    config["finance"]["access_credential_file"] = json!(p("ok4"));
    std::fs::write(p("cfg"), config.to_string()).unwrap();
    let runtime = Runtime::new(Config::read(&PathBuf::from(p("cfg"))).unwrap()).unwrap();
    assert_eq!([AppPlugin::Draft, AppPlugin::Finance, AppPlugin::Time].map(|app| runtime.app(app).unwrap().available), [true, false, false]);

    // The staff gateway calls Assistant without an access credential, but its Chat receipt must still be separate.
    config["finance"]["access_credential_file"] = json!(p("ok2"));
    config["assistant"] = json!({"manifest_file":p("assistant"), "signature_file":p("assistant.sig")});
    for (receipt, separate) in [("ar", true), ("tr", false)] {
        config["assistant"]["receipt_file"] = json!(p(receipt));
        std::fs::write(p("cfg"), config.to_string()).unwrap();
        let runtime = Runtime::new(Config::read(&PathBuf::from(p("cfg"))).unwrap()).unwrap();
        for app in [AppPlugin::Draft, AppPlugin::Finance] {
            assert!(runtime.app(app).unwrap().available);
        }
        let assistant = runtime.app(AppPlugin::Assistant).unwrap();
        let time = runtime.app(AppPlugin::Time).unwrap();
        assert!(assistant.credential.is_none());
        assert_eq!((assistant.available, time.available, time.credential.is_some()), (separate, separate, separate));
        if separate {
            let chat = lm1_token(&lk, "chat");
            let time = lm1_token(&lk, "time");
            assert!(runtime.install_receipt(ModuleId::Time, &chat).is_err());
            assert!(runtime.install_receipt(ModuleId::Chat, &time).is_err());
            runtime.install_receipt(ModuleId::Time, &time).unwrap();
            assert!(runtime.require_active_module(ModuleId::Chat).is_err());
            runtime.install_receipt(ModuleId::Chat, &chat).unwrap();
            assert!(runtime.require_active_module(ModuleId::Chat).is_ok());
            assert!(runtime.require_active_module(ModuleId::Time).is_ok());
        }
    }
}

/// The same rules for the second app. Its reply also has the last day of the licence, and a list of its staff.
#[tokio::test]
async fn finance_is_an_app_with_its_own_manifest_and_licence() {
    let f = draft_fixture();
    let (finance, access, list) = ("linchpin.finance", "/service/v1/apps/finance/access", "/service/v1/apps/finance/staff");
    let who = |staff: &str| json!({"staff": staff}).to_string();
    // Without Finance on this server, its routes give nothing. The signed Draft manifest does not stand in for it.
    assert_eq!(f.call("POST", access, CRED_HEX, &who(STAFF)).await.0, 503);
    f.flags.finance.store(true, SeqCst);
    assert_eq!(f.call("GET", "/management/v1/apps/finance/receipt", ADMIN, "").await.0, 503);
    assert_eq!(f.call("POST", access, CRED_HEX, &who(STAFF)).await.1["access"], false);

    let raw = json!({"schema":2,"type":"app","id":finance,"version":"1.0.0","label":"Finance","app":"finance"}).to_string().into_bytes();
    let digest = linchpin_plugin_contract::sha256_hex(&raw);
    *f.flags.draft_shipped.lock().unwrap() = Some((raw.clone(), sign(&f.key, &raw)));
    drop(Service::open_with_app_keys(&f.db, Synthetic(f.flags.clone()), vec![pubkey(&f.key)]).unwrap());
    assert_eq!(f.call("GET", MANAGE, ADMIN, "").await.1["apps"], json!([{"package": finance, "activation": "active"}]));
    assert_eq!(f.call("POST", list, CRED_HEX, "{}").await.1, json!({"staff": []}));
    let approval = json!({"schema":1,"type":"app","package_id":finance,"manifest_sha256":digest}).to_string();
    let package = format!("/management/v1/packages/{finance}");
    assert_eq!(f.call("PUT", &format!("{package}/{digest}/approval"), ADMIN, &approval).await.0, 204);
    assert_eq!(f.call("POST", &format!("{package}/{digest}/enable"), ADMIN, "").await.0, 204);
    assert_eq!(f.call("PUT", &format!("{package}/access/{STAFF}"), ADMIN, r#"{"allow":true}"#).await.0, 204);

    for (mode, licence, last_day) in
        [(1, "active", json!("2027-01-31")), (2, "expired", json!("2027-01-31")), (3, "unverifiable", Value::Null), (0, "missing", Value::Null)]
    {
        f.flags.draft_receipt_mode.store(mode, SeqCst);
        let expected = json!({"access": true, "licence": licence, "last_day": last_day});
        assert_eq!(f.call("POST", access, CRED_HEX, &who(STAFF)).await.1, expected);
        assert_eq!(f.call("POST", access, CRED_HEX, &who(OTHER)).await.1["access"], false);
    }
    assert_eq!(f.call("POST", list, CRED_HEX, "{}").await.1, json!({"staff": [STAFF]}));
    assert_eq!(f.call("POST", list, ADMIN, "{}").await.0, 403);
    assert_eq!(f.call("POST", "/service/v1/apps/draft/staff", CRED_HEX, "{}").await.0, 503);
    assert_eq!(f.call("POST", "/service/v1/apps/other/staff", CRED_HEX, "{}").await.0, 404);
    assert_eq!(f.call("POST", &format!("{package}/disable"), ADMIN, "").await.0, 204);
    assert_eq!(f.call("POST", list, CRED_HEX, "{}").await.1, json!({"staff": []}));
    f.flags.draft_receipt_mode.store(1, SeqCst);
    assert_eq!(f.call("POST", &format!("{package}/{digest}/enable"), ADMIN, "").await.0, 204);
    assert_eq!(f.call("POST", list, CRED_HEX, "{}").await.1, json!({"staff": [STAFF]}));
    // Without the approval, nobody can use this version or enable it again.
    let approved = format!("{package}/{digest}/approval");
    assert_eq!(f.call("DELETE", &format!("{package}/{}/approval", "0".repeat(64)), ADMIN, "").await.0, 404);
    assert_eq!(f.call("DELETE", &approved, ADMIN, "").await.0, 204);
    assert_eq!(f.call("POST", list, CRED_HEX, "{}").await.1, json!({"staff": []}));
    assert_ne!(f.call("POST", &format!("{package}/{digest}/enable"), ADMIN, "").await.0, 204);
}

/// Finance comes as a separate download. Its licence comes first, and its manifest while this service runs.
#[tokio::test]
async fn finance_takes_a_licence_before_its_package_and_opens_without_a_restart() {
    let f = draft_fixture();
    let finance = "linchpin.finance";
    let raw = json!({"schema":2,"type":"app","id":finance,"version":"1.0.0","label":"Finance","app":"finance"}).to_string().into_bytes();
    let digest = linchpin_plugin_contract::sha256_hex(&raw);
    *f.flags.draft_shipped.lock().unwrap() = Some((raw.clone(), sign(&f.key, &raw)));
    f.flags.finance.store(true, SeqCst);
    let absent = |absent: bool| f.flags.package_absent.store(absent, SeqCst);
    let inventory = async || f.call("GET", MANAGE, ADMIN, "").await.1;
    let receipt = "/management/v1/apps/finance/receipt";
    let access = async || f.call("POST", "/service/v1/apps/finance/access", CRED_HEX, &json!({"staff": STAFF}).to_string()).await.1["access"].clone();

    absent(true);
    f.flags.draft_receipt_mode.store(0, SeqCst);
    assert_eq!(f.call("GET", receipt, ADMIN, "").await.0, 204);
    assert_eq!(inventory().await["apps"], json!([{"package": finance, "activation": "not_activated", "absent": true}]));
    f.flags.draft_receipt_mode.store(1, SeqCst);
    assert_eq!(inventory().await["apps"], json!([{"package": finance, "activation": "active", "absent": true}]));
    let package = format!("/management/v1/packages/{finance}");
    let approval = json!({"schema":1,"type":"app","package_id":finance,"manifest_sha256":digest}).to_string();
    assert_eq!(f.call("PUT", &format!("{package}/{digest}/approval"), ADMIN, &approval).await.0, 404);
    // A wrong configuration is still refused.
    f.flags.draft_available.store(false, SeqCst);
    assert_eq!(f.call("GET", receipt, ADMIN, "").await.0, 503);
    f.flags.draft_available.store(true, SeqCst);

    absent(false);
    assert_eq!(f.call("PUT", &format!("{package}/{digest}/approval"), ADMIN, &approval).await.0, 204);
    assert_eq!(f.call("POST", &format!("{package}/{digest}/enable"), ADMIN, "").await.0, 204);
    assert_eq!(f.call("PUT", &format!("{package}/access/{STAFF}"), ADMIN, r#"{"allow":true}"#).await.0, 204);
    assert_eq!(access().await, true);
    assert_eq!(inventory().await["apps"], json!([{"package": finance, "activation": "active"}]));

    // A removal and a second installation of the same version keep the approval and the access.
    absent(true);
    assert_eq!(access().await, false);
    absent(false);
    assert_eq!(access().await, true);
    let shipped = inventory().await["packages"].as_array().unwrap().iter().filter(|entry| entry["package"] == finance).count();
    assert_eq!(shipped, 1);

    // Draft comes with Linchpin, so it has no licence without its package.
    f.flags.finance.store(false, SeqCst);
    absent(true);
    assert_eq!(f.call("GET", "/management/v1/apps/draft/receipt", ADMIN, "").await.0, 503);
    assert_eq!(inventory().await["apps"], json!([{"package": DRAFT, "activation": "unavailable"}]));
}

#[tokio::test]
async fn publishing_templates_needs_its_own_grant_and_ends_with_access() {
    let f = draft_fixture();
    f.install().await;
    let publisher = format!("/management/v1/packages/{DRAFT}/publishers/{STAFF}");
    let access = format!("/management/v1/packages/{DRAFT}/access/{STAFF}");
    assert_eq!(ask(&f, STAFF).await.get("templates"), None);
    // Only a person with access can get the grant.
    assert_eq!(f.call("PUT", &format!("/management/v1/packages/{DRAFT}/publishers/{OTHER}"), ADMIN, r#"{"allow":true}"#).await.0, 409);
    assert_eq!(f.call("PUT", &publisher, ADMIN, r#"{"allow":true}"#).await.0, 204);
    assert_eq!(ask(&f, STAFF).await["templates"], true);
    let legacy = f.call("POST", ACCESS, CRED_HEX, &json!({"staff": STAFF}).to_string()).await;
    assert_eq!(legacy, (200, json!({"access": true, "licence": "active"})));
    assert_eq!(f.call("GET", &format!("/management/v1/packages/{DRAFT}/access"), ADMIN, "").await.1["publishers"], json!([STAFF]));
    // Access given again later does not bring the grant back.
    assert_eq!(f.call("PUT", &access, ADMIN, r#"{"allow":false}"#).await.0, 204);
    assert_eq!(ask(&f, STAFF).await.get("templates"), None);
    assert_eq!(f.call("PUT", &access, ADMIN, r#"{"allow":true}"#).await.0, 204);
    assert_eq!(ask(&f, STAFF).await, json!({"access": true, "licence": "active"}));
}

#[tokio::test]
async fn new_access_does_not_bring_back_an_old_publisher_grant() {
    let f = draft_fixture();
    f.install().await;
    let access = format!("/management/v1/packages/{DRAFT}/access/{STAFF}");
    let publisher = format!("/management/v1/packages/{DRAFT}/publishers/{STAFF}");
    assert_eq!(f.call("PUT", &access, ADMIN, r#"{"allow":true}"#).await.0, 204);
    assert_eq!(f.call("PUT", &publisher, ADMIN, r#"{"allow":true}"#).await.0, 204);
    // Simulate a rolled-back service revoking and restoring access directly.
    rusqlite::Connection::open(&f.db).unwrap().execute("DELETE FROM access_grants WHERE staff=?1", [STAFF]).unwrap();
    rusqlite::Connection::open(&f.db).unwrap().execute("INSERT INTO access_grants VALUES (?1, ?2)", [DRAFT, STAFF]).unwrap();
    assert_eq!(ask(&f, STAFF).await.get("templates"), None);
}

#[tokio::test]
async fn optional_draft_accepts_a_receipt_before_install_but_never_grants_access() {
    let f = draft_fixture();
    f.flags.package_absent.store(true, SeqCst);
    f.flags.packaged_draft.store(true, SeqCst);
    f.flags.draft_receipt_mode.store(1, SeqCst);
    assert_eq!(f.call("GET", "/management/v1/apps/draft/receipt", ADMIN, "").await.0, 204);
    let inventory = f.call("GET", MANAGE, ADMIN, "").await.1;
    assert_eq!(inventory["apps"], json!([{"package": DRAFT,"activation":"active","separate":true,"absent":true}]));
    let access = f.call("POST", ACCESS, CRED_HEX, &json!({"staff": STAFF}).to_string()).await;
    assert_ne!(access.1["access"], true);
}
