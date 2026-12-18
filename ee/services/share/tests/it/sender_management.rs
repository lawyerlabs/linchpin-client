//! Staff sender routes on the private management listener. Admission points at an unreachable
//! Auth origin, so every check fails closed. These tests prove the public surface has no staff
//! routes and that an unavailable admission writes nothing.

use super::*;
use linchpin_share_server::admission::{AdmissionClient, AdmissionConfig};

/// The private sender router. Its admission client targets a closed port, so checks fail closed.
fn management(h: &Harness) -> Router {
    let cred = h.dir.path().join("credential");
    std::fs::write(&cred, "a".repeat(64)).unwrap();
    let config = AdmissionConfig::new(
        "lpa_00000000000000000000000000000001".to_owned(),
        "https://127.0.0.1:1/",
        None,
        cred,
        "lps_00000000000000000000000000000001".to_owned(),
        "firm-test".to_owned(),
    )
    .unwrap();
    let client = AdmissionClient::new(&config).unwrap();
    linchpin_share_server::sender_management::routes(h.store.clone(), client)
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[tokio::test]
async fn sender_routes_are_absent_from_the_public_router() {
    let h = harness();
    assert_eq!(call(&h.app, "GET", "/manage/v1/senders", &[], Vec::new()).await.status, StatusCode::NOT_FOUND);
    assert_eq!(call(&h.app, "POST", "/manage/v1/senders", &[], Vec::new()).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        call(&h.app, "POST", "/manage/v2/installations/lps_00000000000000000000000000000001/verification/synthetic", &[], Vec::new()).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&h.app, "GET", "/manage/v2/installations/lps_00000000000000000000000000000001/verification/context", &[], Vec::new()).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&h.app, "GET", "/manage/v2/installations/lps_00000000000000000000000000000001/senders", &[], Vec::new()).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn missing_or_malformed_bearer_is_refused_before_admission() {
    let h = harness();
    let private = management(&h);
    let list = call(&private, "GET", "/manage/v1/senders", &[], Vec::new()).await;
    assert_eq!(list.status, StatusCode::UNAUTHORIZED);
    assert_eq!(list.error(), "staff_auth_required");
    assert_eq!(list.headers["cache-control"], "no-store");
    let bad = call(&private, "GET", "/manage/v1/senders", &bearer("not-hex"), Vec::new()).await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn unavailable_admission_denies_add_with_zero_writes() {
    let h = harness();
    let sender_count = || h.store.senders(None).unwrap().senders.len();
    let before = sender_count();
    let private = management(&h);
    let body = json!({"auth_user_id": "usr_synthetic", "display_name": "Synthetic"});
    let res = call(&private, "POST", "/manage/v1/senders", &json_headers(Some(TOKEN)), serde_json::to_vec(&body).unwrap()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.error(), "admission_unavailable");
    assert_eq!(sender_count(), before, "a denied or unavailable admission must not write");
}

#[tokio::test]
async fn unavailable_admission_denies_list_without_reading_senders() {
    let h = harness();
    h.store.add_sender("Existing", "existing@example.test").unwrap();
    let private = management(&h);
    let res = call(&private, "GET", "/manage/v1/senders", &bearer(TOKEN), Vec::new()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(res.json()["senders"].is_null(), "no sender data before admission");
}

#[tokio::test]
async fn add_rejects_unknown_fields_before_admission() {
    let h = harness();
    let private = management(&h);
    let body = json!({"auth_user_id": "usr_synthetic", "display_name": "Synthetic", "extra": 1});
    let res = call(&private, "POST", "/manage/v1/senders", &json_headers(Some(TOKEN)), serde_json::to_vec(&body).unwrap()).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert_eq!(res.error(), "invalid_request");
    assert!(h.store.senders(None).unwrap().senders.is_empty());
}

#[tokio::test]
async fn unavailable_admission_denies_disable_with_no_change() {
    let h = harness();
    let id = h.store.add_sender("Existing", "existing@example.test").unwrap();
    let private = management(&h);
    let res = call(&private, "POST", &format!("/manage/v1/senders/{id}/disable"), &bearer(TOKEN), Vec::new()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.error(), "admission_unavailable");
    let row = h.store.senders(None).unwrap().senders.into_iter().find(|s| s.sender_id == id).unwrap();
    assert!(row.disabled_at.is_none(), "a denied disable must not change the sender");
}

#[tokio::test]
async fn unavailable_admission_denies_issue_with_no_code() {
    let h = harness();
    let id = h.store.add_sender("Existing", "existing@example.test").unwrap();
    let private = management(&h);
    let res = call(&private, "POST", &format!("/manage/v1/senders/{id}/enrolment-code"), &bearer(TOKEN), Vec::new()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.error(), "admission_unavailable");
    assert!(res.json()["code"].is_null(), "no enrolment code before admission");
}

#[tokio::test]
async fn unavailable_admission_denies_device_list_without_rows() {
    let h = harness();
    let private = management(&h);
    let res = call(&private, "GET", "/manage/v1/devices", &bearer(TOKEN), Vec::new()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(res.json()["devices"].is_null(), "no device rows before admission");
}

#[tokio::test]
async fn unavailable_admission_denies_revoke_with_no_change() {
    let h = harness();
    let private = management(&h);
    let res = call(&private, "POST", "/manage/v1/devices/dev_synthetic/revoke", &bearer(TOKEN), Vec::new()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.error(), "admission_unavailable");
}

// Store-level invariants the route relies on. A linked code is issued only for the exact checked
// link, a disabled sender gets no code, and a superseded code is no longer pending.

#[test]
fn linked_issue_refuses_a_moved_or_unlinked_sender() {
    let h = harness();
    let sender = h.store.add_linked_sender("lpa_synthetic", "usr_one", "Synthetic").unwrap();
    assert!(h.store.issue_linked_code(&sender, "lpa_synthetic", "usr_other").is_err(), "a moved link must not issue");
    assert!(h.store.issue_linked_code(&sender, "lpa_other", "usr_one").is_err(), "a foreign installation must not issue");
    let unlinked = h.store.add_sender("Legacy", "legacy@example.test").unwrap();
    assert!(h.store.issue_linked_code(&unlinked, "lpa_synthetic", "usr_one").is_err(), "an unlinked sender must not issue");
}

#[test]
fn a_disabled_sender_gets_no_code_and_its_pending_code_is_not_pending() {
    let h = harness();
    let sender = h.store.add_linked_sender("lpa_synthetic", "usr_one", "Synthetic").unwrap();
    let issued = h.store.issue_linked_code(&sender, "lpa_synthetic", "usr_one").unwrap();
    assert!(h.store.code_still_pending(&sender, &issued.hash).unwrap());
    h.store.disable_sender(&sender).unwrap();
    assert!(!h.store.code_still_pending(&sender, &issued.hash).unwrap(), "disabled sender must not release a code");
    assert!(h.store.issue_linked_code(&sender, "lpa_synthetic", "usr_one").is_err(), "disabled sender must not issue");
}

#[test]
fn reissue_supersedes_the_earlier_pending_code() {
    let h = harness();
    let sender = h.store.add_linked_sender("lpa_synthetic", "usr_one", "Synthetic").unwrap();
    let first = h.store.issue_linked_code(&sender, "lpa_synthetic", "usr_one").unwrap();
    let second = h.store.issue_linked_code(&sender, "lpa_synthetic", "usr_one").unwrap();
    assert!(!h.store.code_still_pending(&sender, &first.hash).unwrap(), "a superseded code must not be released");
    assert!(h.store.code_still_pending(&sender, &second.hash).unwrap());
}

#[test]
fn a_second_linked_sender_for_one_user_is_refused() {
    let h = harness();
    h.store.add_linked_sender("lpa_synthetic", "usr_one", "Synthetic").unwrap();
    assert!(h.store.add_linked_sender("lpa_synthetic", "usr_one", "Again").is_err());
    assert!(h.store.sender_for_user("lpa_synthetic", "usr_one").unwrap().is_some());
}

#[test]
fn sender_list_reports_link_state() {
    let h = harness();
    let linked_id = h.store.add_linked_sender("lpa_synthetic", "usr_one", "Linked").unwrap();
    let legacy_id = h.store.add_sender("Legacy", "legacy@example.test").unwrap();
    let page = h.store.senders(None).unwrap();
    let linked = page.senders.iter().find(|sender| sender.sender_id == linked_id).unwrap();
    assert!(linked.linked);
    assert_eq!(linked.auth_user_id.as_deref(), Some("usr_one"));
    let legacy = page.senders.iter().find(|sender| sender.sender_id == legacy_id).unwrap();
    assert!(!legacy.linked);
    assert!(legacy.auth_user_id.is_none(), "a legacy sender must not acquire an identity");
}

#[test]
fn checked_disable_refuses_a_stale_prepared_link() {
    let h = harness();
    let sender = h.store.add_linked_sender("lpa_synthetic", "usr_one", "Synthetic").unwrap();
    // A prepared link that no longer matches the stored one must not disable the sender.
    let stale = linchpin_share_server::store::SenderLink {
        auth_installation_id: Some("lpa_synthetic".into()),
        auth_user_id: Some("usr_other".into()),
        disabled: false,
    };
    assert!(h.store.disable_sender_checked(&sender, &stale).is_err(), "a stale prepared link must refuse");
    assert!(!h.store.sender_link(&sender).unwrap().unwrap().disabled, "a refused disable must not change the sender");
}

#[test]
fn checked_disable_is_idempotent_and_keeps_the_original_time() {
    let h = harness();
    let sender = h.store.add_linked_sender("lpa_synthetic", "usr_one", "Synthetic").unwrap();
    let prepared = h.store.sender_link(&sender).unwrap().unwrap();
    h.store.disable_sender_checked(&sender, &prepared).unwrap();
    let first = h.store.senders(None).unwrap().senders[0].disabled_at;
    h.clock.advance(10);
    assert!(h.store.disable_sender_checked(&sender, &prepared).is_ok());
    assert_eq!(h.store.senders(None).unwrap().senders[0].disabled_at, first);
}

#[test]
fn sender_devices_refuses_a_missing_sender() {
    let h = harness();
    assert!(h.store.sender_devices("snd_missing").unwrap().is_none());
    let sender = h.store.add_sender("Legacy", "legacy@example.test").unwrap();
    assert_eq!(h.store.sender_devices(&sender).unwrap(), Some(Vec::new()));
}
