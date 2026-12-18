use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_share_server::clock::ManualClock;
use linchpin_share_server::store::{PlanStatus, Store};
use serde_json::Value;
use std::sync::Arc;

#[test]
fn observed_expiry_survives_restart_and_clock_rollback() -> Result<(), Box<dyn std::error::Error>> {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-v1.json"))?;
    let key: [u8; 32] = URL_SAFE_NO_PAD
        .decode(fixture["keys"]["k1"].as_str().ok_or("missing synthetic key")?)?
        .try_into()
        .map_err(|_| "invalid synthetic key length")?;
    let vector = fixture["vectors"]
        .as_array()
        .and_then(|vectors| vectors.iter().find(|vector| vector["name"] == "both_features_valid"))
        .ok_or("missing current synthetic receipt")?;
    let deployment = vector["installation_id"].as_str().ok_or("missing installation ID")?;
    let receipt = vector["token"].as_str().ok_or("missing synthetic receipt")?;
    let now = vector["now"].as_i64().ok_or("missing observation time")?;
    let expiry = vector["receipt"]["expires_at"].as_i64().ok_or("missing expiry time")?;
    let lookup = |id: &str| (id == "k1").then_some(key);

    let storage = tempfile::tempdir()?;
    let db = storage.path().join("share.sqlite");
    let clock = Arc::new(ManualClock::new(now));
    let store = Store::open_database(&db, clock.clone()).unwrap();
    store.provision_free_plan(deployment).unwrap();
    assert_eq!(store.activate_plan(deployment, receipt, lookup).unwrap(), PlanStatus::Active);

    clock.advance(expiry - now);
    assert_eq!(store.plan_status(deployment, lookup).unwrap(), PlanStatus::Expired);
    drop(store);

    clock.advance(-1);
    let reopened = Store::open_database(&db, clock).unwrap();
    assert_eq!(reopened.plan_status(deployment, lookup).unwrap(), PlanStatus::Unavailable);
    Ok(())
}

#[test]
fn activation_preserves_deployment_binding_and_monotonic_revision() {
    use linchpin_share_workflow::wire::ErrorCode;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;

    let deployment = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    let other = "3f2504e0-4f89-41d3-9a0c-0305e82c3302";
    let now = 1_765_000_000;
    let key_material = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key_pair = Ed25519KeyPair::from_pkcs8(key_material.as_ref()).unwrap();
    let public_key = key_pair.public_key().as_ref().try_into().unwrap();
    let lookup = |id: &str| (id == "k1").then_some(public_key);
    let sign = |installation_id: &str, revision: i64, expires_at: i64, feature: &str| {
        let payload = json!({"installation_id":installation_id,"revision":revision,"issued_at":now,"expires_at":expires_at,"features":[feature]});
        let body = format!("LP1.k1.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
        format!("{body}.{}", URL_SAFE_NO_PAD.encode(key_pair.sign(body.as_bytes())))
    };
    let share = "share.unlimited_creations";
    let first = sign(deployment, 2, now + 60, share);
    let replacement = sign(deployment, 3, now + 120, share);
    let alternative = sign(deployment, 2, now + 120, share);
    let wrong = sign(other, 3, now + 120, share);
    let sign_only = sign(deployment, 3, now + 120, "sign.unlimited_sends");

    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("share.sqlite");
    let clock = Arc::new(ManualClock::new(now));
    let store = Store::open_database(&path, clock.clone()).unwrap();
    assert_eq!(store.plan_status(deployment, lookup).unwrap(), PlanStatus::Unavailable);
    assert_eq!(store.activate_plan(deployment, &first, lookup).unwrap_err().0, ErrorCode::ServiceUnavailable);

    store.provision_free_plan(deployment).unwrap();
    store.provision_free_plan(deployment).unwrap();
    assert_eq!(store.plan_status(deployment, lookup).unwrap(), PlanStatus::Free);
    assert_eq!(store.provision_free_plan(other).unwrap_err().0, ErrorCode::Conflict);
    assert_eq!(store.activate_plan(deployment, &first, lookup).unwrap(), PlanStatus::Active);

    assert_eq!(store.activate_plan(deployment, &alternative, lookup).unwrap_err().0, ErrorCode::Conflict);
    for invalid in [&wrong, &sign_only, &String::from("tampered")] {
        assert_eq!(store.activate_plan(deployment, invalid, lookup).unwrap_err().0, ErrorCode::InvalidRequest);
    }
    assert_eq!(store.plan_status(deployment, |_| None).unwrap(), PlanStatus::Unavailable);
    assert_eq!(store.plan_status(other, lookup).unwrap(), PlanStatus::Unavailable);
    assert_eq!(store.activate_plan(deployment, &first, lookup).unwrap(), PlanStatus::Active);
    assert_eq!(store.activate_plan(deployment, &replacement, lookup).unwrap(), PlanStatus::Active);
    assert_eq!(store.activate_plan(deployment, &first, lookup).unwrap_err().0, ErrorCode::Conflict);
    drop(store);

    clock.advance(120);
    let reopened = Store::open_database(&path, clock).unwrap();
    assert_eq!(reopened.activate_plan(deployment, &replacement, lookup).unwrap(), PlanStatus::Expired);
    assert_eq!(reopened.plan_status(deployment, lookup).unwrap(), PlanStatus::Expired);
}

#[test]
fn annual_bundle_activation_survives_restart_and_expires() -> Result<(), Box<dyn std::error::Error>> {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../../linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-v2.json"))?;
    let key: [u8; 32] = URL_SAFE_NO_PAD.decode(fixture["keys"]["lp2-k1"].as_str().ok_or("missing key")?)?.try_into().map_err(|_| "invalid key")?;
    let vector = &fixture["vectors"][0];
    let deployment = vector["installation_id"].as_str().ok_or("missing deployment")?;
    let receipt = vector["token"].as_str().ok_or("missing receipt")?;
    let now = vector["now"].as_i64().ok_or("missing time")?;
    let expiry = vector["receipt"]["expires_at"].as_i64().ok_or("missing expiry")?;
    let lookup = |id: &str| (id == "lp2-k1").then_some(key);
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("share.sqlite");
    let clock = Arc::new(ManualClock::new(now));
    let store = Store::open_database(&db, clock.clone()).expect("open synthetic store");
    store.provision_free_plan(deployment).expect("provision");
    assert_eq!(store.activate_plan(deployment, receipt, lookup).expect("activate"), PlanStatus::Active);
    drop(store);
    let store = Store::open_database(&db, clock.clone()).expect("open synthetic store");
    assert_eq!(store.plan_status(deployment, lookup).expect("observe"), PlanStatus::Active);
    clock.advance(expiry - now);
    assert_eq!(store.plan_status(deployment, lookup).expect("observe"), PlanStatus::Expired);
    Ok(())
}
