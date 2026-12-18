//! The access log: it records the route template and nothing that identifies a share or a caller.

use super::*;
use std::sync::OnceLock;

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static INIT: OnceLock<()> = OnceLock::new();

use std::sync::Mutex;

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if let Ok(mut lines) = LINES.lock() {
            lines.push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

static CAPTURE: Capture = Capture;

/// Installs the capturing logger once for the whole test binary.
pub fn init() {
    INIT.get_or_init(|| {
        let _ = log::set_logger(&CAPTURE);
        log::set_max_level(log::LevelFilter::Trace);
    });
}

fn captured() -> Vec<String> {
    LINES.lock().map(|l| l.clone()).unwrap_or_default()
}

/// A run of 22 or more URL-safe base64 characters: the shape of a share ID, a token or a proof.
fn has_secret_shape(line: &str) -> bool {
    let mut run = 0;
    for c in line.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            run += 1;
            if run >= 22 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

#[tokio::test]
async fn no_log_line_holds_an_id_a_token_a_proof_or_a_code() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    assert_eq!(create(&h, &d, &s).await.status, StatusCode::CREATED);
    upload_all(&h, &d, &s).await;
    commit(&h, &d, &s).await;
    // The public surface: a wrong password, a claim, a read and completion.
    let claim_body = |open: &str| serde_json::to_vec(&json!({"link_proof": s.create.link_proof, "open_proof": open})).unwrap();
    let json_h = [("content-type", "application/json".to_owned())];
    let wrong = "A".repeat(43);
    call(&h.app, "POST", &route::claim(&s.id), &json_h, claim_body(&wrong)).await;
    let claim = call(&h.app, "POST", &route::claim(&s.id), &json_h, claim_body(&s.create.open_proof)).await.json();
    let claim_token = claim["claim_token"].as_str().unwrap().to_owned();
    let auth = [("authorization", format!("Claim {claim_token}")), ("referer", format!("https://share.example.test/s/{}#1.secret", s.id.encode()))];
    call(&h.app, "GET", &route::object(&s.id, 0), &auth, Vec::new()).await;
    call(&h.app, "POST", &route::complete(&s.id), &auth, Vec::new()).await;
    // Failing requests log too.
    put_part(&h, &Device { access: "x".repeat(43), ..d.clone() }, &s, 0, 0).await;
    call(&h.app, "GET", &format!("/api/v1/shares/{}/nothing", s.id.encode()), &bearer(&d.access), Vec::new()).await;
    refresh(&h, &d.refresh).await;
    delete(&h, &d, &s).await;

    let lines = captured();
    assert!(lines.iter().any(|l| l.contains("/api/v1/shares/{id}/commit")), "requests are logged by route template");
    assert!(lines.iter().any(|l| l.contains("/v1/shares/{id}/claim")), "public requests are logged by route template");
    let secrets = [
        s.id.encode(),
        d.access.clone(),
        d.refresh.clone(),
        s.create.link_proof.clone(),
        s.create.open_proof.clone(),
        s.key.clone(),
        claim_token,
        "192.0.2.10".to_owned(),
        "share.example.test".to_owned(),
    ];
    for line in &lines {
        assert!(!has_secret_shape(line), "a log line holds an identifier-shaped value: {line}");
        for secret in &secrets {
            assert!(!line.contains(secret.as_str()), "a log line holds a secret: {line}");
        }
    }
}
