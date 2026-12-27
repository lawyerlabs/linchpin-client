use linchpin_canlii_plugin::{Admission, AdmissionGate, CanliiService, MANIFEST};
use linchpin_plugin_contract::{
    Manifest, ResultKind,
    wire::{Response, parse_response},
};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

/// Serves `routes` (path-substring -> (status, body)) for every request,
/// recording request lines. Runs until `n` requests served.
fn fake_api(routes: Vec<(&str, u16, &str)>, n: usize) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let routes: Vec<(String, u16, String)> = routes.into_iter().map(|(a, s, b)| (a.to_string(), s, b.to_string())).collect();
    let handle = thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..n {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let nread = stream.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..nread]);
            let request_line = String::from_utf8_lossy(&buf).lines().next().unwrap_or("").to_string();
            seen.push(request_line.clone());
            let (status, body) = routes
                .iter()
                .find(|(needle, _, _)| request_line.contains(needle.as_str()))
                .map(|(_, s, b)| (*s, b.clone()))
                .unwrap_or((500, "{}".to_string()));
            let reason = if status == 200 { "OK" } else { "Error" };
            write!(
                stream,
                "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        seen
    });
    (format!("http://{addr}/v1"), handle)
}

struct AllowAll;
impl AdmissionGate for AllowAll {
    fn check(&self, _agent: &str, _staff: &str) -> Admission {
        Admission::Allowed
    }
}

struct DenyAll;
impl AdmissionGate for DenyAll {
    fn check(&self, _agent: &str, _staff: &str) -> Admission {
        Admission::Denied
    }
}

fn service(base: String, key: Option<&str>, gate: impl AdmissionGate) -> CanliiService<impl AdmissionGate> {
    CanliiService::new(gate, base, key.map(str::to_string), Duration::from_secs(5))
}

fn call(svc: &CanliiService<impl AdmissionGate>, request: &Value, agent: &str, staff: &str) -> (u16, Value) {
    let (status, body) = svc.handle(&serde_json::to_vec(request).unwrap(), agent, staff);
    let manifest = Manifest::parse(MANIFEST.as_bytes()).unwrap();
    let response = parse_response(
        status,
        &serde_json::to_vec(&body).unwrap(),
        ResultKind::CardV1,
        request["operation"].as_str().unwrap(),
        manifest.link_hosts(),
    )
    .unwrap();
    assert_eq!(matches!(response, Response::Success(_)), status == 200);
    (status, body)
}

#[test]
fn manifest_has_no_endpoint_or_credential() {
    Manifest::parse(MANIFEST.as_bytes()).unwrap();
    let m: Value = serde_json::from_str(MANIFEST).unwrap();
    assert_eq!(m["id"], json!("firm.canlii"));
    assert_eq!(m["actions"].as_array().unwrap().len(), 3);
    let text = MANIFEST.to_lowercase();
    for forbidden in ["api.canlii", "apikey", "token", "bearer"] {
        assert!(!text.contains(forbidden), "manifest contains {forbidden}");
    }
}

#[test]
fn research_case_returns_provenanced_metadata() {
    let (base, handle) = fake_api(
        vec![(
            "caseBrowse/en/onsc/2024onsc1",
            200,
            r#"{"url":"https://www.canlii.org/en/on/onsc/doc/2024/2024onsc1/2024onsc1.html","citation":"2024 ONSC 1 (CanLII)"}"#,
        )],
        1,
    );
    let svc = service(base, Some("synthetic-key"), AllowAll);
    let (status, body) = call(
        &svc,
        &json!({"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"2024onsc1"}}),
        "agent-1",
        "staff-1",
    );
    assert_eq!(status, 200);
    assert_eq!(body["result"]["type"], json!("card/v1"));
    assert_eq!(body["result"]["source"]["operation"], json!("canlii.research_case"));
    assert!(body["result"]["source"]["fetched_at"].is_string());
    assert_eq!(
        body["result"]["sections"][0]["items"][0]["url"].as_str().unwrap(),
        "https://www.canlii.org/en/on/onsc/doc/2024/2024onsc1/2024onsc1.html"
    );
    let seen = handle.join().unwrap();
    assert!(seen[0].contains("api_key=synthetic-key"), "{}", seen[0]);
}

#[test]
fn graph_case_fans_out_to_four_paths() {
    let cited_cases = json!({"citedCases": (0..13).map(|i| json!({"title": format!("Synthetic citation {i}")})).collect::<Vec<_>>()}).to_string();
    let (base, handle) = fake_api(
        vec![
            ("caseBrowse", 200, r#"{"url":"https://www.canlii.org/en/on/onsc/doc/2024/2024onsc1/2024onsc1.html","title":"Synthetic case"}"#),
            ("citedCases", 200, &cited_cases),
            ("citingCases", 200, r#"{"citingCases":[]}"#),
            ("citedLegislations", 200, r#"{"citedLegislations":[]}"#),
        ],
        4,
    );
    let svc = service(base, Some("k"), AllowAll);
    let (status, body) =
        call(&svc, &json!({"version":2,"operation":"canlii.graph_case","inputs":{"database_id":"onsc","case_id":"2024onsc1"}}), "a", "s");
    assert_eq!(status, 200);
    assert_eq!(body["result"]["sections"][1]["items"].as_array().unwrap().len(), 12);
    assert_eq!(body["result"]["sections"][1]["truncated"], true);
    assert_eq!(handle.join().unwrap().len(), 4);
}

#[test]
fn research_statute_uses_legislation_browse() {
    let (base, handle) =
        fake_api(vec![("legislationBrowse/en/ons/rso-1990-c-a1", 200, r#"{"title":"synthetic","url":"http://canlii.ca/t/fixture"}"#)], 1);
    let svc = service(base, Some("k"), AllowAll);
    let (status, body) =
        call(&svc, &json!({"version":2,"operation":"canlii.research_statute","inputs":{"database_id":"ons","statute_id":"rso-1990-c-a1"}}), "a", "s");
    assert_eq!(status, 200);
    assert_eq!(body["result"]["source"]["operation"], json!("canlii.research_statute"));
    assert_eq!(body["result"]["sections"][0]["items"][0]["url"], "https://canlii.ca/t/fixture");
    assert!(handle.join().unwrap()[0].contains("legislationBrowse"));
}

#[test]
fn installation_key_is_shared_and_rotation_and_removal_take_effect_on_next_call() {
    use std::sync::{Arc, Mutex};

    let (base, server) = fake_api(vec![("legislationBrowse", 200, r#"{"title":"Fixture","url":"http://canlii.ca/t/fixture"}"#)], 3);
    let key = Arc::new(Mutex::new(Some("first-fixture".to_owned())));
    let source = Arc::clone(&key);
    let svc = CanliiService::with_key_source(AllowAll, base, move || source.lock().unwrap().clone(), Duration::from_secs(5));
    let request = json!({"version":2,"operation":"canlii.research_statute","inputs":{"database_id":"ons","statute_id":"fixture"}});
    assert_eq!(call(&svc, &request, "agent", "staff-a").0, 200);
    assert_eq!(call(&svc, &request, "agent", "staff-b").0, 200);
    *key.lock().unwrap() = Some("second-fixture".into());
    assert_eq!(call(&svc, &request, "agent", "staff-b").0, 200);
    *key.lock().unwrap() = None;
    assert_eq!(call(&svc, &request, "agent", "staff-a").0, 503);
    let seen = server.join().unwrap();
    assert!(seen[0].contains("api_key=first-fixture"));
    assert!(seen[1].contains("api_key=first-fixture"));
    assert!(seen[2].contains("api_key=second-fixture"));
}

#[test]
fn denied_call_does_not_read_installation_key() {
    let svc = CanliiService::with_key_source(
        DenyAll,
        "http://127.0.0.1:1/v1".into(),
        || panic!("denied calls must not read credentials"),
        Duration::from_secs(5),
    );
    let request = json!({"version":2,"operation":"canlii.research_statute","inputs":{"database_id":"ons","statute_id":"fixture"}});
    assert_eq!(call(&svc, &request, "agent", "staff").0, 403);
}

#[test]
fn mounted_secret_is_read_again_after_replacement_and_removal() {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("canlii-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("canlii");
    let replacement = dir.join("replacement");
    let (base, server) = fake_api(vec![("legislationBrowse", 200, r#"{"title":"Fixture","url":"http://canlii.ca/t/fixture"}"#)], 2);
    let svc = CanliiService::with_secret_file(AllowAll, base, path.clone(), Duration::from_secs(5));
    let request = json!({"version":2,"operation":"canlii.research_statute","inputs":{"database_id":"ons","statute_id":"fixture"}});
    assert_eq!(call(&svc, &request, "agent", "staff").0, 503);
    std::fs::write(&path, "fixture&one\n").unwrap();
    assert_eq!(call(&svc, &request, "agent", "staff").0, 200);
    std::fs::write(&replacement, "fixture-two\r\n").unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    assert_eq!(call(&svc, &request, "agent", "staff").0, 200);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(call(&svc, &request, "agent", "staff").0, 503);
    let seen = server.join().unwrap();
    assert!(seen[0].contains("api_key=fixture%26one"));
    assert!(seen[1].contains("api_key=fixture-two"));
}

#[test]
fn missing_installation_key_requires_setup() {
    let svc = service("http://127.0.0.1:1/v1".into(), None, AllowAll);
    let (status, body) =
        call(&svc, &json!({"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"2024onsc1"}}), "a", "s");
    assert_eq!(status, 503);
    assert_eq!(body["error"]["code"], json!("setup_required"));
}

#[test]
fn unadmitted_agent_makes_no_http_call() {
    // Point at a dead port: if admission leaked, we'd get a 503, not 403.
    let svc = service("http://127.0.0.1:1/v1".into(), Some("k"), DenyAll);
    let (status, _) =
        call(&svc, &json!({"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"2024onsc1"}}), "a", "s");
    assert_eq!(status, 403);
}

#[test]
fn bad_slug_rejected_before_network() {
    let svc = service("http://127.0.0.1:1/v1".into(), Some("k"), AllowAll);
    let (status, body) =
        call(&svc, &json!({"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"../etc/passwd"}}), "a", "s");
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], json!("invalid_input"));
}

#[test]
fn upstream_404_is_not_a_fabricated_result() {
    let (base, handle) = fake_api(vec![("caseBrowse", 404, "{}")], 1);
    let svc = service(base, Some("k"), AllowAll);
    let (status, body) =
        call(&svc, &json!({"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"nope1"}}), "a", "s");
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], json!("not_found"));
    let _ = handle.join().unwrap();
}

#[test]
fn unknown_operation_and_duplicate_inputs_do_not_read_key() {
    let svc = CanliiService::with_key_source(
        AllowAll,
        "http://127.0.0.1:1/v1".into(),
        || panic!("invalid requests must not read credentials"),
        Duration::from_secs(5),
    );
    let (_, unknown) = call(&svc, &json!({"version":2,"operation":"canlii.unknown","inputs":{}}), "a", "s");
    assert_eq!(unknown["error"]["code"], "operation_unavailable");
    let (status, duplicate) = svc.handle(
        br#"{"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"first","case_id":"second"}}"#,
        "a",
        "s",
    );
    assert_eq!(status, 400);
    assert_eq!(duplicate["error"]["code"], "invalid_input");
    let (status, _) =
        call(&svc, &json!({"version":2,"operation":"canlii.research_case","inputs":{"database_id":"..","case_id":"synthetic"}}), "a", "s");
    assert_eq!(status, 400);
}

#[test]
fn upstream_rejects_key_without_disclosing_response() {
    let (base, handle) = fake_api(vec![("caseBrowse", 401, r#"{"error":"synthetic-upstream-key"}"#)], 1);
    let svc = service(base, Some("synthetic-upstream-key"), AllowAll);
    let (status, body) =
        call(&svc, &json!({"version":2,"operation":"canlii.research_case","inputs":{"database_id":"onsc","case_id":"synthetic"}}), "a", "s");
    assert_eq!(status, 503);
    assert_eq!(body, json!({"version":2,"error":{"code":"unavailable"}}));
    assert_eq!(handle.join().unwrap().len(), 1);
}
