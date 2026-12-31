use super::*;
use linchpin_plugin_contract::app::SIGNATURE_DOMAIN;
use linchpin_plugins_service::ASSISTANT_PACKAGE;
use ring::signature::{Ed25519KeyPair, KeyPair};

async fn call(app: &Router, method: &str, path: &str, session: &str, data: Vec<u8>) -> (u16, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {session}"))
        .header("content-type", "application/json")
        .body(Body::from(data))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    (response.status().as_u16(), to_bytes(response.into_body(), 64 * 1024).await.unwrap().to_vec())
}

#[tokio::test]
async fn assistant_requires_a_signed_enabled_version_and_current_individual_access() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plugins.sqlite");
    let flags = Arc::new(Flags::default());
    flags.assistant_configured.store(true, SeqCst);
    flags.assistant_licensed.store(true, SeqCst);
    let key = Ed25519KeyPair::from_seed_unchecked(&[97; 32]).unwrap();
    let public = key.public_key().as_ref().try_into().unwrap();
    let service = Service::open_with_app_keys(&db, Synthetic(Arc::clone(&flags)), vec![public]).unwrap();
    let app = routes(Arc::new(service));
    let access = "/staff/v1/apps/assistant";
    let raw = serde_json::to_vec(&json!({
        "schema": 2,"type":"app","id":ASSISTANT_PACKAGE,"version":"1.0.0","label":"Assistant","app":"assistant"
    }))
    .unwrap();
    let digest = linchpin_plugin_contract::sha256_hex(&raw);
    let package = format!("{MANAGE}/{ASSISTANT_PACKAGE}");
    let approval = format!("{package}/{digest}/approval");
    let enable = format!("{package}/{digest}/enable");
    let individual = format!("{package}/access/{STAFF}");
    let claim = json!({"schema":1,"type":"app","package_id":ASSISTANT_PACKAGE,"manifest_sha256":digest}).to_string().into_bytes();

    assert_eq!(call(&app, "GET", access, ADMIN, vec![]).await.0, 403);
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await.0, 404);
    *flags.assistant_shipped.lock().unwrap() = Some((raw.clone(), [0; 64]));
    assert_eq!(call(&app, "PUT", &approval, ADMIN, claim.clone()).await.0, 404);

    // The installer can publish the signed manifest without restarting the plugin service.
    let signed = [SIGNATURE_DOMAIN, raw.as_slice()].concat();
    *flags.assistant_shipped.lock().unwrap() = Some((raw, key.sign(&signed).as_ref().try_into().unwrap()));
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await.0, 404);
    assert_eq!(call(&app, "PUT", &approval, ADMIN, claim).await.0, 204);
    assert_eq!(call(&app, "POST", &enable, ADMIN, vec![]).await.0, 204);
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await.0, 403);
    assert_eq!(call(&app, "PUT", &individual, ADMIN, br#"{"allow":true}"#.to_vec()).await.0, 204);
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await, (204, vec![]));
    *flags.before_disclosure.lock().unwrap() = Some(Box::new(|flags| {
        flags.assistant_licensed.store(false, SeqCst);
        Ok(())
    }));
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await.0, 503);
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await.0, 503);
    flags.assistant_licensed.store(true, SeqCst);
    assert_eq!(call(&app, "GET", access, OTHER_TOKEN, vec![]).await.0, 403);
    assert_eq!(call(&app, "PUT", &individual, ADMIN, br#"{"allow":false}"#.to_vec()).await.0, 204);
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await.0, 403);
    assert_eq!(call(&app, "POST", &format!("{package}/disable"), ADMIN, vec![]).await.0, 204);
    assert_eq!(call(&app, "GET", access, STAFF_TOKEN, vec![]).await.0, 404);
}
