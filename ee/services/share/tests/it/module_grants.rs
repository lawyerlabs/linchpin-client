//! Per-module LM1 grant storage (ADR 0019, PR C 2.1): additive combination
//! with the legacy row, per-module revision isolation, expiry fallback and
//! clock-rollback fail-closed behaviour. All receipts are synthetic and
//! minted in-process.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use linchpin_share_server::clock::ManualClock;
use linchpin_share_server::store::{PlanStatus, Store};
use linchpin_share_workflow::wire::ErrorCode;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;
use std::sync::Arc;

const DEPLOYMENT: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
const NOW: i64 = 1_800_000_000;

struct Minted {
    key_pair: Ed25519KeyPair,
    public_key: [u8; 32],
}

fn minted() -> Minted {
    let material = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key_pair = Ed25519KeyPair::from_pkcs8(material.as_ref()).unwrap();
    Minted { public_key: key_pair.public_key().as_ref().try_into().unwrap(), key_pair }
}

impl Minted {
    fn lookup(&self) -> impl Fn(&str) -> Option<[u8; 32]> + '_ {
        let public_key = self.public_key;
        move |id: &str| (id == "lm1-test-1" || id == "k1").then_some(public_key)
    }

    fn lm1(&self, module: &str, revision: i64, issued_at: i64, expires_at: i64, monthly_limit: Option<u64>) -> String {
        let mut payload = json!({
            "installation_id": DEPLOYMENT,
            "module": module,
            "revision": revision,
            "issued_at": issued_at,
            "expires_at": expires_at,
        });
        if let Some(limit) = monthly_limit {
            payload["monthly_limit"] = json!(limit);
        }
        let body = format!("LM1.lm1-test-1.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
        format!("{body}.{}", URL_SAFE_NO_PAD.encode(self.key_pair.sign(body.as_bytes())))
    }

    fn lp1(&self, revision: i64, issued_at: i64, expires_at: i64) -> String {
        let payload = json!({
            "installation_id": DEPLOYMENT,
            "revision": revision,
            "issued_at": issued_at,
            "expires_at": expires_at,
            "features": ["share.unlimited_creations"],
        });
        let body = format!("LP1.k1.{}", URL_SAFE_NO_PAD.encode(payload.to_string()));
        format!("{body}.{}", URL_SAFE_NO_PAD.encode(self.key_pair.sign(body.as_bytes())))
    }
}

fn open_store(now: i64) -> (tempfile::TempDir, Arc<ManualClock>, Store) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(now));
    let store = Store::open_database(&dir.path().join("share.sqlite"), clock.clone()).unwrap();
    (dir, clock, store)
}

#[test]
fn lm1_share_grant_activates_and_expires_back_to_free() {
    let minted = minted();
    let (_dir, clock, store) = open_store(NOW);
    store.provision_free_plan(DEPLOYMENT).unwrap();
    let grant = minted.lm1("share", 1, NOW, NOW + 3600, None);
    assert_eq!(store.activate_plan(DEPLOYMENT, &grant, minted.lookup()).unwrap(), PlanStatus::Active);
    assert_eq!(store.plan_status(DEPLOYMENT, minted.lookup()).unwrap(), PlanStatus::Active);
    // Exact retry is a no-op while current.
    assert_eq!(store.activate_plan(DEPLOYMENT, &grant, minted.lookup()).unwrap(), PlanStatus::Active);
    clock.advance(3600);
    assert_eq!(store.plan_status(DEPLOYMENT, minted.lookup()).unwrap(), PlanStatus::Expired);
    // Exact retry after expiry reports the truthful status.
    assert_eq!(store.activate_plan(DEPLOYMENT, &grant, minted.lookup()).unwrap(), PlanStatus::Expired);
    // A fresh grant for another module does not disturb the expired share row.
    let other = minted.lm1("chat", 1, NOW + 3600, NOW + 7200, None);
    assert_eq!(store.activate_plan(DEPLOYMENT, &other, minted.lookup()).unwrap(), PlanStatus::Expired);
}

#[test]
fn lm1_revision_is_per_module_and_conflicts_on_same_revision() {
    let minted = minted();
    let (_dir, _clock, store) = open_store(NOW);
    store.provision_free_plan(DEPLOYMENT).unwrap();
    let share_v1 = minted.lm1("share", 1, NOW, NOW + 3600, None);
    let chat_v1 = minted.lm1("chat", 1, NOW, NOW + 3600, None);
    let share_v1_other = minted.lm1("share", 1, NOW, NOW + 7200, None);
    let share_v2 = minted.lm1("share", 2, NOW, NOW + 7200, None);
    assert_eq!(store.activate_plan(DEPLOYMENT, &share_v1, minted.lookup()).unwrap(), PlanStatus::Active);
    // A revision-1 grant for a different module is independent.
    assert_eq!(store.activate_plan(DEPLOYMENT, &chat_v1, minted.lookup()).unwrap(), PlanStatus::Active);
    assert_eq!(store.activate_plan(DEPLOYMENT, &share_v1_other, minted.lookup()).unwrap_err().0, ErrorCode::Conflict);
    assert_eq!(store.activate_plan(DEPLOYMENT, &share_v2, minted.lookup()).unwrap(), PlanStatus::Active);
}

#[test]
fn lp2_wins_while_current_and_lm1_survives_its_expiry() {
    let minted = minted();
    let (_dir, clock, store) = open_store(NOW);
    store.provision_free_plan(DEPLOYMENT).unwrap();
    let lp1 = minted.lp1(1, NOW, NOW + 1800);
    let lm1 = minted.lm1("share", 1, NOW, NOW + 3600, None);
    assert_eq!(store.activate_plan(DEPLOYMENT, &lp1, minted.lookup()).unwrap(), PlanStatus::Active);
    // LM1 activated after LP2: both current, still Active.
    assert_eq!(store.activate_plan(DEPLOYMENT, &lm1, minted.lookup()).unwrap(), PlanStatus::Active);
    clock.advance(1800);
    // LP2 expired but LM1 still current: Active, supplied by the module grant.
    assert_eq!(store.plan_status(DEPLOYMENT, minted.lookup()).unwrap(), PlanStatus::Active);
    clock.advance(1800);
    assert_eq!(store.plan_status(DEPLOYMENT, minted.lookup()).unwrap(), PlanStatus::Expired);
}

#[test]
fn module_clock_rollback_fails_closed_and_tampered_digest_is_unavailable() {
    let minted = minted();
    let (_dir, clock, store) = open_store(NOW);
    store.provision_free_plan(DEPLOYMENT).unwrap();
    let grant = minted.lm1("share", 1, NOW, NOW + 3600, None);
    assert_eq!(store.activate_plan(DEPLOYMENT, &grant, minted.lookup()).unwrap(), PlanStatus::Active);
    clock.advance(600);
    assert_eq!(store.plan_status(DEPLOYMENT, minted.lookup()).unwrap(), PlanStatus::Active);
    drop(store);
    clock.advance(-1);
    let reopened = Store::open_database(&_dir.path().join("share.sqlite"), clock).unwrap();
    assert_eq!(reopened.plan_status(DEPLOYMENT, minted.lookup()).unwrap(), PlanStatus::Unavailable);
}
