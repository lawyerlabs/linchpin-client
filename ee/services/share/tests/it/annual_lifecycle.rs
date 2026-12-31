//! TestAnnualBundleLifecycle for Share: exercises the same 7 assertions as the
//! Go counterpart using the Store + activate_plan seams, driven by the fixture
//! JSON written by rehearse-annual-lifecycle.sh.
//!
//! The test skips cleanly when LINCHPIN_ANNUAL_LIFECYCLE_FIXTURE is absent, so
//! normal CI is unaffected.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_share_server::clock::ManualClock;
use linchpin_share_server::store::{PlanStatus, Store};
use linchpin_share_workflow::wire::ErrorCode;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Deserialize)]
struct AnnualLifecycleFixture {
    key_id: String,
    public_key: String,
    deployment: String,
    receipt_1: String,
    expires_at_1: i64,
    issued_at_1: i64,
    receipt_2: String,
    expires_at_2: i64,
    deployment_2: String,
    receipt_move: String,
}

fn open_store_with(deployment: &str, keys: &BTreeMap<String, [u8; 32]>, now: i64) -> (Store, Arc<ManualClock>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(now));
    let store = Store::open_database(&dir.path().join("share.sqlite"), clock.clone())
        .expect("open store")
        .with_plan_authority(deployment.to_owned(), keys.clone())
        .expect("bind authority");
    (store, clock, dir)
}

/// `ApiError` is not a `std::error::Error`; name its code instead.
fn api<T>(result: Result<T, linchpin_share_server::ApiError>) -> Result<T, String> {
    result.map_err(|error| format!("{:?}", error.0))
}

#[test]
fn annual_bundle_lifecycle() -> Result<(), Box<dyn std::error::Error>> {
    let fixture_path = std::env::var("LINCHPIN_ANNUAL_LIFECYCLE_FIXTURE").unwrap_or_default();
    if fixture_path.is_empty() {
        eprintln!("SKIP annual_bundle_lifecycle: LINCHPIN_ANNUAL_LIFECYCLE_FIXTURE not set");
        return Ok(());
    }
    let raw = std::fs::read_to_string(&fixture_path)?;
    let fix: AnnualLifecycleFixture = serde_json::from_str(&raw)?;

    let pub_bytes: [u8; 32] = URL_SAFE_NO_PAD.decode(&fix.public_key)?.try_into().map_err(|_| "invalid public key length")?;
    let keys: BTreeMap<String, [u8; 32]> = BTreeMap::from([(fix.key_id.clone(), pub_bytes)]);
    let lookup = |id: &str| keys.get(id).copied();

    let now = fix.issued_at_1 + 1;

    // --- assertion 1: first activation gives Active and the authority's expiry ---
    let (store, clock, _dir) = open_store_with(&fix.deployment, &keys, now);
    api(store.provision_free_plan(&fix.deployment))?;
    assert_eq!(api(store.activate_plan(&fix.deployment, &fix.receipt_1, lookup))?, PlanStatus::Active, "assertion 1: activate gives Active");
    let usage = api(store.plan_usage())?;
    assert_eq!(usage.entitlement_expires_at, Some(fix.expires_at_1), "assertion 1: expiry matches authority");

    // --- assertion 2: exact retry is accepted without change ---
    assert_eq!(api(store.activate_plan(&fix.deployment, &fix.receipt_1, lookup))?, PlanStatus::Active, "assertion 2: retry accepted");
    assert_eq!(api(store.plan_usage())?.entitlement_expires_at, Some(fix.expires_at_1), "assertion 2: expiry unchanged after retry");

    // --- assertion 3: renewal receipt raises revision and extends expiry ---
    assert_eq!(api(store.activate_plan(&fix.deployment, &fix.receipt_2, lookup))?, PlanStatus::Active, "assertion 3: renewal accepted");
    let usage3 = api(store.plan_usage())?;
    assert_eq!(usage3.entitlement_expires_at, Some(fix.expires_at_2), "assertion 3: expiry extended");
    assert!(fix.expires_at_2 > fix.expires_at_1, "assertion 3: new expiry is later");

    // --- assertion 4: older receipt is now refused (Conflict) ---
    let err4 = store.activate_plan(&fix.deployment, &fix.receipt_1, lookup).unwrap_err();
    assert_eq!(err4.0, ErrorCode::Conflict, "assertion 4: stale receipt refused with Conflict");

    // --- assertion 5: past expiry the plan falls back to Expired with unlimited free publishing ---
    clock.advance(fix.expires_at_2 - now);
    let usage5 = api(store.plan_usage())?;
    assert_eq!(usage5.plan, PlanStatus::Expired, "assertion 5: past expiry plan is Expired");

    assert_eq!((usage5.limit, usage5.remaining), (None, None));

    // --- assertion 6: receipt refused for a different deployment ID (clone) ---
    let (clone_store, _, _clone_dir) = open_store_with("9f2504e0-4f89-41d3-9a0c-0305e82c3301", &keys, now);
    api(clone_store.provision_free_plan("9f2504e0-4f89-41d3-9a0c-0305e82c3301"))?;
    // receipt_1 is bound to fix.deployment; must be InvalidRequest for a different deployment.
    let err6 = clone_store.activate_plan("9f2504e0-4f89-41d3-9a0c-0305e82c3301", &fix.receipt_1, lookup).unwrap_err();
    assert_eq!(err6.0, ErrorCode::InvalidRequest, "assertion 6: clone rejected with InvalidRequest");

    // --- assertion 7: moved receipt works for new deployment, refused for original ---
    let (move_store, _, _move_dir) = open_store_with(&fix.deployment_2, &keys, now);
    api(move_store.provision_free_plan(&fix.deployment_2))?;
    assert_eq!(
        api(move_store.activate_plan(&fix.deployment_2, &fix.receipt_move, lookup))?,
        PlanStatus::Active,
        "assertion 7: moved receipt activates new deployment"
    );
    // The moved receipt must not work for the original deployment.
    let (orig_store, _, _orig_dir) = open_store_with(&fix.deployment, &keys, now);
    api(orig_store.provision_free_plan(&fix.deployment))?;
    let err7 = orig_store.activate_plan(&fix.deployment, &fix.receipt_move, lookup).unwrap_err();
    assert_eq!(err7.0, ErrorCode::InvalidRequest, "assertion 7: moved receipt refused by original deployment");

    eprintln!("all 7 annual lifecycle assertions passed");
    Ok(())
}
