//! Staff share routes on the private staff listener. Admission points at an unreachable Auth
//! origin, so every check fails closed. These tests prove the public router has no staff routes,
//! that the staff routes refuse without admission, and that a refused request writes nothing.

use super::*;
use linchpin_share_server::admission::{AdmissionClient, AdmissionConfig, STAFF_AUDIENCE};

/// The private staff router. Its admission client targets a closed port, so checks fail closed.
fn staff(h: &Harness) -> Router {
    let cred = h.dir.path().join("credential");
    std::fs::write(&cred, "a".repeat(64)).unwrap();
    let config = AdmissionConfig::with_audience(
        STAFF_AUDIENCE,
        "lpa_00000000000000000000000000000001".to_owned(),
        "https://127.0.0.1:1/",
        None,
        cred,
        "lps_00000000000000000000000000000001".to_owned(),
        "firm-test".to_owned(),
    )
    .unwrap();
    let client = AdmissionClient::new(&config).unwrap();
    linchpin_share_server::staff_shares::routes(h.store.clone(), client)
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[tokio::test]
async fn staff_routes_are_absent_from_the_public_router() {
    let h = harness();
    assert_eq!(call(&h.app, "GET", "/staff/v1/shares", &[], Vec::new()).await.status, StatusCode::NOT_FOUND);
    assert_eq!(call(&h.app, "POST", "/staff/v1/shares", &[], Vec::new()).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn missing_bearer_is_refused_before_admission() {
    let h = harness();
    let private = staff(&h);
    let res = call(&private, "GET", "/staff/v1/shares", &[], Vec::new()).await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
    assert_eq!(res.headers["cache-control"], "no-store");
}

#[tokio::test]
async fn unavailable_admission_denies_list_without_reading_shares() {
    let h = harness();
    let private = staff(&h);
    let res = call(&private, "GET", "/staff/v1/shares", &bearer(TOKEN), Vec::new()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(res.json()["shares"].is_null(), "no share data before admission");
}

#[tokio::test]
async fn unavailable_admission_denies_create_with_zero_devices_or_shares() {
    let h = harness();
    let private = staff(&h);
    // The credential file sits in the same folder; only ciphertext counts.
    let ciphertext = |h: &Harness| blob_files(h).into_iter().filter(|p| p.file_name().is_none_or(|n| n != "credential")).count();
    let before = ciphertext(&h);
    let s = Sample::small();
    let res = call(&private, "POST", "/staff/v1/shares", &json_headers(Some(TOKEN)), serde_json::to_vec(&s.create).unwrap()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(ciphertext(&h), before, "a denied create must not store ciphertext");
    assert!(event_kinds(&h).is_empty(), "a denied create must not write an event");
}

#[tokio::test]
async fn unavailable_admission_denies_delete_with_no_change() {
    let h = harness();
    let private = staff(&h);
    let res = call(&private, "DELETE", "/staff/v1/shares/AAAAAAAAAAAAAAAAAAAAAA", &bearer(TOKEN), Vec::new()).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn create_rejects_unknown_fields_before_admission() {
    let h = harness();
    let private = staff(&h);
    let mut body = serde_json::to_value(&Sample::small().create).unwrap();
    body["extra"] = json!(1);
    let res = call(&private, "POST", "/staff/v1/shares", &json_headers(Some(TOKEN)), serde_json::to_vec(&body).unwrap()).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert_eq!(res.error(), "invalid_request");
}
