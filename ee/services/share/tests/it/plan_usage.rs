use super::*;
use std::collections::BTreeMap;
use std::path::Path;

const DEPLOYMENT: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";

fn open_store(dir: &Path, clock: &ManualClock, keys: BTreeMap<String, [u8; 32]>) -> Store {
    Store::open(&dir.join("share.sqlite"), &dir.join("blobs"), Arc::new(clock.clone()), Limits::default())
        .unwrap()
        .with_plan_authority(DEPLOYMENT.to_owned(), keys)
        .unwrap()
}

fn open_harness(now: i64, keys: BTreeMap<String, [u8; 32]>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(now);
    let store = open_store(dir.path(), &clock, keys);
    Harness { app: router_with(store.clone(), Network::default()), store, clock, dir }
}

async fn upload(h: &Harness, device: &Device) -> Sample {
    let sample = Sample::small();
    assert_eq!(create(h, device, &sample).await.status, StatusCode::CREATED);
    upload_all(h, device, &sample).await;
    sample
}

#[tokio::test]
async fn ordinary_clients_cannot_mark_a_share_as_exempt_verification() {
    let h = open_harness(T0, BTreeMap::new());
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    let device = new_device(&h).await;
    let sample = Sample::small();
    let mut request = serde_json::to_value(&sample.create).unwrap();
    request["synthetic"] = json!(true);
    let result = post_json(&h.app, route::SHARES, Some(&device.access), &request).await;
    assert_eq!(result.error(), "invalid_request");
    assert_eq!(create(&h, &device, &sample).await.status, StatusCode::CREATED);
    upload_all(&h, &device, &sample).await;
    let result =
        post_json(&h.app, &route::commit(&sample.id), Some(&device.access), &json!({"idempotency_key": sample.key, "synthetic": true})).await;
    assert_eq!(result.error(), "invalid_request");
    assert_eq!(commit(&h, &device, &sample).await.status, StatusCode::OK);
    assert_eq!(h.store.plan_usage().unwrap().used, 1);
}

#[tokio::test]
async fn free_publications_pass_the_old_cap_and_count_across_callers_and_connections() {
    let h = open_harness(T0, BTreeMap::new());
    let first = new_device(&h).await;
    let second = new_device(&h).await;
    let uncommitted = upload(&h, &first).await;
    assert_eq!(commit(&h, &first, &uncommitted).await.error(), "service_unavailable");
    let unbound = Store::open(&h.dir.path().join("share.sqlite"), &h.dir.path().join("blobs"), Arc::new(h.clock.clone()), Limits::default()).unwrap();
    let unbound_app = router_with(unbound, Network::default());
    assert_eq!(
        post_json(&unbound_app, &route::commit(&uncommitted.id), Some(&first.access), &json!({"idempotency_key": uncommitted.key})).await.error(),
        "service_unavailable",
        "a fresh database does not admit an unbound publication",
    );
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    assert_eq!(h.store.plan_usage().unwrap().used, 0);
    let committed = commit(&h, &first, &uncommitted).await;
    assert_eq!(committed.status, StatusCode::OK);
    assert_eq!(commit(&h, &first, &uncommitted).await.json(), committed.json());
    for _ in 0..3 {
        let share = upload(&h, &second).await;
        assert_eq!(commit(&h, &second, &share).await.status, StatusCode::OK);
    }

    let last_a = upload(&h, &first).await;
    let last_b = Sample::note();
    assert_eq!(create(&h, &second, &last_b).await.status, StatusCode::CREATED);
    upload_all(&h, &second, &last_b).await;
    let other_store = open_store(h.dir.path(), &h.clock, BTreeMap::new());
    let other_app = router_with(other_store.clone(), Network::default());
    let other_route = route::commit(&last_b.id);
    let other_body = json!({"idempotency_key": last_b.key});
    let (a, b) = tokio::join!(commit(&h, &first, &last_a), post_json(&other_app, &other_route, Some(&second.access), &other_body),);
    assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK));
    let usage = other_store.plan_usage_modules().unwrap();
    assert_eq!((usage.usage.used, usage.usage.limit, usage.usage.remaining), (6, None, None));
    assert_eq!(usage.modules[0].state, linchpin_auth_client::entitlement::ModuleState::Free);
    assert!(usage.modules[0].validate(usage.usage.observed_at));
    let note_info = post_json(&h.app, &route::info(&last_b.id), None, &json!({"link_proof": last_b.create.link_proof})).await;
    assert_eq!(note_info.status, StatusCode::OK);

    let unbound = Store::open(&h.dir.path().join("share.sqlite"), &h.dir.path().join("blobs"), Arc::new(h.clock.clone()), Limits::default()).unwrap();
    let unbound_app = router_with(unbound, Network::default());
    let pending = upload(&h, &first).await;
    assert_eq!(
        post_json(&unbound_app, &route::commit(&pending.id), Some(&first.access), &json!({"idempotency_key": pending.key})).await.error(),
        "service_unavailable",
    );

    let removed = call(&h.app, "DELETE", &route::share(&uncommitted.id), &bearer(&first.access), Vec::new()).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let reset = open_store(h.dir.path(), &h.clock, BTreeMap::new()).plan_usage().unwrap();
    assert_eq!(reset.used, 6);
    assert_eq!(reset.remaining, None);
    let boundary = chrono::DateTime::parse_from_rfc3339("2027-02-01T00:00:00Z").unwrap().timestamp();
    assert_eq!(reset.resets_at, boundary);
    h.clock.advance(boundary - h.store.now());
    let next_device = enrol_for(&h, &first.sender).await;
    assert_eq!(h.store.plan_usage().unwrap().used, 0);
    let next = upload(&h, &next_device).await;
    assert_eq!(commit(&h, &next_device, &next).await.status, StatusCode::OK);
    assert_eq!(h.store.plan_usage().unwrap().used, 1);
}

#[tokio::test]
async fn paid_publications_are_counted_and_expiry_preserves_the_month() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use linchpin_share_server::store::PlanStatus;

    let fixture: Value =
        serde_json::from_str(include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-v1.json")).unwrap();
    let key = URL_SAFE_NO_PAD.decode(fixture["keys"]["k1"].as_str().unwrap()).unwrap().try_into().unwrap();
    let receipt = fixture["vectors"].as_array().unwrap().iter().find(|vector| vector["name"] == "both_features_valid").unwrap();
    let now = receipt["now"].as_i64().unwrap();
    let expires = receipt["receipt"]["expires_at"].as_i64().unwrap();
    let h = open_harness(now, BTreeMap::from([("k1".to_owned(), key)]));
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    let receipt = receipt["token"].as_str().unwrap();
    assert!(h.store.activate_bound_plan_before(receipt, std::time::Instant::now()).is_err());
    assert_eq!(h.store.plan_usage().unwrap().plan, PlanStatus::Free);
    assert_eq!(
        h.store.activate_bound_plan_before(receipt, std::time::Instant::now() + std::time::Duration::from_secs(2)).unwrap(),
        PlanStatus::Active
    );
    assert_eq!(h.store.plan_usage().unwrap().entitlement_expires_at, Some(expires));
    let device = new_device(&h).await;
    for _ in 0..6 {
        let sample = upload(&h, &device).await;
        assert_eq!(commit(&h, &device, &sample).await.status, StatusCode::OK);
    }
    let status = h.store.plan_usage().unwrap();
    assert_eq!(status.used, 6);
    assert_eq!(status.limit, None);
    assert!(status.resets_at > expires);
    h.clock.advance(expires - now);
    let after_expiry = h.store.plan_usage().unwrap();
    assert_eq!((after_expiry.plan, after_expiry.used, after_expiry.remaining), (PlanStatus::Expired, 6, None));
    let current = enrol_for(&h, &device.sender).await;
    let sample = upload(&h, &current).await;
    assert_eq!(commit(&h, &current, &sample).await.status, StatusCode::OK);
    assert_eq!(h.store.plan_usage().unwrap().used, 7);
}

#[tokio::test]
async fn publication_failure_rolls_the_count_back() {
    let h = open_harness(T0, BTreeMap::new());
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    let device = new_device(&h).await;
    let sample = upload(&h, &device).await;
    let conn = rusqlite::Connection::open(h.dir.path().join("share.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER reject_test_publication BEFORE UPDATE OF state ON shares
           WHEN NEW.state = 'ready' BEGIN SELECT RAISE(ABORT, 'synthetic publication failure'); END;",
    )
    .unwrap();

    assert_eq!(commit(&h, &device, &sample).await.error(), "service_unavailable");
    assert_eq!(h.store.plan_usage().unwrap().used, 0);
    assert_eq!(create(&h, &device, &sample).await.json()["state"], "uploading");

    conn.execute_batch("DROP TRIGGER reject_test_publication;").unwrap();
    assert_eq!(commit(&h, &device, &sample).await.status, StatusCode::OK);
    assert_eq!(h.store.plan_usage().unwrap().used, 1);
}

#[test]
fn local_usage_command_checks_bound_configuration() {
    use linchpin_share_server::cli::{AdminCommand, run_admin};

    let ledger = tempfile::tempdir().unwrap();
    let config = ledger.path().join("plan.json");
    let clock = Arc::new(ManualClock::new(T0));
    let store = Store::open_database(&ledger.path().join("share.sqlite"), clock).unwrap();
    let mut output = Vec::new();
    let provision = AdminCommand::PlanProvision { deployment_id: DEPLOYMENT.to_owned() };
    let usage = AdminCommand::PlanUsage { config: config.clone() };
    std::fs::write(&config, json!({"deployment_id": DEPLOYMENT, "keys": {}}).to_string()).unwrap();
    assert!(run_admin(&store, &usage, &mut output).is_err());
    assert!(output.is_empty());
    run_admin(&store, &provision, &mut std::io::sink()).unwrap();
    run_admin(&store, &usage, &mut output).unwrap();
    let status: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(status["plan"], "free");
    assert_eq!(status["used"], 0);
    assert_eq!(status["remaining"], status["limit"]);
    assert_eq!(status["observed_at"], T0);
}

#[tokio::test]
async fn qualified_snapshot_preserves_published_shares_and_usage() {
    let source = open_harness(T0, BTreeMap::new());
    source.store.provision_free_plan(DEPLOYMENT).unwrap();
    let device = new_device(&source).await;
    let first = upload(&source, &device).await;
    assert_eq!(commit(&source, &device, &first).await.status, StatusCode::OK);
    for _ in 0..4 {
        let share = upload(&source, &device).await;
        assert_eq!(commit(&source, &device, &share).await.status, StatusCode::OK);
    }

    let restored_dir = tempfile::tempdir().unwrap();
    // All synthetic writers are quiescent between the database snapshot and
    // copying ciphertext. Capturing a live, uncoordinated backup is unsupported.
    let db = rusqlite::Connection::open(source.dir.path().join("share.sqlite")).unwrap();
    db.execute("VACUUM INTO ?1", [restored_dir.path().join("share.sqlite").to_str().unwrap()]).unwrap();
    drop(db);
    for path in blob_files(&source) {
        let relative = path.strip_prefix(source.dir.path()).unwrap();
        if relative.starts_with("blobs") {
            let destination = restored_dir.path().join(relative);
            std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
            std::fs::copy(path, destination).unwrap();
        }
    }
    let clock = source.clock.clone();
    drop(source);
    let store = open_store(restored_dir.path(), &clock, BTreeMap::new());
    let restored = Harness { app: router_with(store.clone(), Network::default()), store, clock, dir: restored_dir };
    assert_eq!(restored.store.plan_usage().unwrap().used, 5);
    assert_eq!(post_json(&restored.app, &route::info(&first.id), None, &json!({"link_proof": first.create.link_proof})).await.status, StatusCode::OK);
    let next = upload(&restored, &device).await;
    assert_eq!(commit(&restored, &device, &next).await.status, StatusCode::OK);
    assert_eq!(restored.store.plan_usage().unwrap().used, 6);
}

#[tokio::test]
async fn plan_routes_are_private_and_reject_missing_identity_before_reading_activation() {
    use linchpin_auth_client::{
        Secret, Server, Trust,
        admission::{PlanAdmission, PlanProduct},
    };

    let h = open_harness(T0, BTreeMap::new());
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    let read = "/manage/v1/plan";
    let activate = "/manage/v1/plan/activation";
    assert_eq!(call(&h.app, "GET", read, &[], Vec::new()).await.status, StatusCode::NOT_FOUND);
    assert_eq!(call(&h.app, "POST", activate, &[], Vec::new()).await.status, StatusCode::NOT_FOUND);

    let auth = PlanAdmission::new(
        Server::parse("https://127.0.0.1:1/").unwrap(),
        &Trust::Platform,
        serde_json::from_value::<Secret>(json!("a".repeat(64))).unwrap(),
        "lpa_00000000000000000000000000000001".to_owned(),
        "lps_00000000000000000000000000000001".to_owned(),
        PlanProduct::Share,
    )
    .unwrap();
    let private = linchpin_share_server::plan_management::routes(h.store.clone(), auth);
    assert_eq!(call(&private, "GET", read, &[], Vec::new()).await.status, StatusCode::UNAUTHORIZED);
    let rejected = call(&private, "POST", activate, &bearer("not-an-auth-bearer"), b"not json".to_vec()).await;
    assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
    assert_eq!(rejected.headers["cache-control"], "no-store");
    assert_eq!(h.store.plan_usage().unwrap().plan, linchpin_share_server::store::PlanStatus::Free);
}

fn mint_lm1_share(key_pair: &ring::signature::Ed25519KeyPair, revision: i64, issued_at: i64, expires_at: i64, monthly_limit: Option<u64>) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let mut payload = json!({
        "installation_id": DEPLOYMENT,
        "module": "share",
        "revision": revision,
        "issued_at": issued_at,
        "expires_at": expires_at,
    });
    if let Some(limit) = monthly_limit {
        payload["monthly_limit"] = json!(limit);
    }
    let body = format!("LM1.lm1-test-1.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
    format!("{body}.{}", URL_SAFE_NO_PAD.encode(key_pair.sign(body.as_bytes())))
}

#[tokio::test]
async fn capped_lm1_grant_enforces_monthly_limit_and_recovers_next_month() {
    use linchpin_auth_client::entitlement::ModuleState;
    use linchpin_share_server::store::PlanStatus;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    let material = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key_pair = Ed25519KeyPair::from_pkcs8(material.as_ref()).unwrap();
    let public_key: [u8; 32] = key_pair.public_key().as_ref().try_into().unwrap();
    let h = open_harness(T0, BTreeMap::from([("lm1-test-1".to_owned(), public_key)]));
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    let receipt = mint_lm1_share(&key_pair, 1, T0, T0 + 31_536_000, Some(2));
    assert_eq!(
        h.store.activate_bound_plan_before(&receipt, std::time::Instant::now() + std::time::Duration::from_secs(2)).unwrap(),
        PlanStatus::Active
    );

    // Legacy snapshot keeps legacy semantics: Active with no limit.
    let legacy = h.store.plan_usage().unwrap();
    assert_eq!((legacy.plan, legacy.limit, legacy.remaining), (PlanStatus::Active, None, None));
    assert!(!serde_json::to_string(&legacy).unwrap().contains("modules"));

    let modules = h.store.plan_usage_modules().unwrap();
    assert_eq!(modules.modules.len(), 1);
    let row = &modules.modules[0];
    assert_eq!((row.state, row.used, row.limit, row.remaining), (ModuleState::Free, Some(0), Some(2), Some(2)));

    let device = new_device(&h).await;
    for _ in 0..2 {
        let sample = upload(&h, &device).await;
        assert_eq!(commit(&h, &device, &sample).await.status, StatusCode::OK);
    }
    let exhausted = upload(&h, &device).await;
    assert_eq!(commit(&h, &device, &exhausted).await.error(), "allowance_exceeded");
    let row = &h.store.plan_usage_modules().unwrap().modules[0];
    assert_eq!((row.state, row.used, row.remaining), (ModuleState::AllowanceUsed, Some(2), Some(0)));

    let lower_cap = mint_lm1_share(&key_pair, 2, T0, T0 + 31_536_000, Some(1));
    h.store.activate_bound_plan_before(&lower_cap, std::time::Instant::now() + std::time::Duration::from_secs(2)).unwrap();
    let usage = h.store.plan_usage_modules().unwrap();
    let row = &usage.modules[0];
    assert_eq!((row.state, row.used, row.limit, row.remaining), (ModuleState::AllowanceUsed, Some(2), Some(1), Some(0)));
    assert!(row.validate(usage.usage.observed_at));
    assert_eq!(commit(&h, &device, &exhausted).await.error(), "allowance_exceeded");

    // Activation or renewal does not reset the ledger; the next UTC month does.
    let boundary = chrono::DateTime::parse_from_rfc3339("2027-02-01T00:00:00Z").unwrap().timestamp();
    assert_eq!(h.store.plan_usage_modules().unwrap().modules[0].resets_at, Some(boundary));
    h.clock.advance(boundary - h.store.now());
    let next_device = enrol_for(&h, &device.sender).await;
    let next = upload(&h, &next_device).await;
    assert_eq!(commit(&h, &next_device, &next).await.status, StatusCode::OK);
}

#[tokio::test]
async fn unlimited_lm1_grant_reports_included_not_free() {
    use linchpin_auth_client::entitlement::ModuleState;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    let material = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key_pair = Ed25519KeyPair::from_pkcs8(material.as_ref()).unwrap();
    let public_key: [u8; 32] = key_pair.public_key().as_ref().try_into().unwrap();
    let h = open_harness(T0, BTreeMap::from([("lm1-test-1".to_owned(), public_key)]));
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    let receipt = mint_lm1_share(&key_pair, 1, T0, T0 + 31_536_000, None);
    h.store.activate_bound_plan_before(&receipt, std::time::Instant::now() + std::time::Duration::from_secs(2)).unwrap();
    let row = &h.store.plan_usage_modules().unwrap().modules[0];
    assert_eq!(row.state, ModuleState::Included);
    assert_eq!((row.used, row.limit, row.remaining, row.resets_at), (None, None, None, None));
    assert_eq!(row.expires_at, Some(T0 + 31_536_000));
}

#[tokio::test]
async fn chat_lm1_grant_surfaces_as_module_row_without_touching_share_row() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use linchpin_auth_client::entitlement::{ModuleId, ModuleState};
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    let material = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key_pair = Ed25519KeyPair::from_pkcs8(material.as_ref()).unwrap();
    let public_key: [u8; 32] = key_pair.public_key().as_ref().try_into().unwrap();
    let h = open_harness(T0, BTreeMap::from([("lm1-test-1".to_owned(), public_key)]));
    h.store.provision_free_plan(DEPLOYMENT).unwrap();
    let payload = json!({
        "installation_id": DEPLOYMENT,
        "module": "chat",
        "revision": 1,
        "issued_at": T0,
        "expires_at": T0 + 31_536_000,
    });
    let body = format!("LM1.lm1-test-1.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
    let receipt = format!("{body}.{}", URL_SAFE_NO_PAD.encode(key_pair.sign(body.as_bytes())));
    h.store.activate_bound_plan_before(&receipt, std::time::Instant::now() + std::time::Duration::from_secs(2)).unwrap();

    let modules = h.store.plan_usage_modules().unwrap();
    assert_eq!(modules.modules.len(), 2, "share row plus the chat grant");
    assert_eq!(modules.modules[0].module, ModuleId::Share);
    let chat = modules.modules.iter().find(|row| row.module == ModuleId::Chat).expect("chat row");
    assert_eq!(chat.state, ModuleState::Included);
    assert_eq!(chat.expires_at, Some(T0 + 31_536_000));
    assert_eq!((chat.used, chat.limit, chat.remaining, chat.resets_at), (None, None, None, None));

    // Legacy snapshot is unchanged by a chat grant.
    let legacy = h.store.plan_usage().unwrap();
    assert_eq!(legacy.plan, linchpin_share_server::store::PlanStatus::Free);
}
