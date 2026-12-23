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
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(data.to_owned()))
            .unwrap();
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
        json!({"access": false, "licence": "expired"})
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
