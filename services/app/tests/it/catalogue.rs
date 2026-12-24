//! The signed plugin catalogue. No network; the key is the public test seed.

use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_app::catalogue::{Catalogue, CatalogueSource, HttpSource, Index, KEEP, Keys, RETRY, Unavailable, parse_keys};
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::collections::BTreeMap;
use std::time::Duration;

const ENVELOPE: &str = include_str!("../../../../linchpin/contracts/firm-apps/fixtures/external-plugins/catalogue-envelope.json");
const KEY_ID: &str = "synthetic-catalogue-b600306c";
const DOMAIN: &str = "linchpin-plugin-catalogue-v1\0";
const AVAILABLE: &str = "/app/admin/plugins/available";
const ADD: &str = "/app/admin/plugins/catalogue/add";
const DOWN: &str = "The Linchpin catalogue is not available now. Installed plugins and private uploads continue to work.";

fn signer() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap()
}

fn keys() -> Keys {
    Keys::from([(KEY_ID.to_owned(), signer().public_key().as_ref().try_into().unwrap())])
}

/// Signs any text, so that a test reaches the checks after the signature.
fn seal(domain: &str, catalogue: &str) -> String {
    let signature = STANDARD.encode(signer().sign(format!("{domain}{catalogue}").as_bytes()));
    format!(r#"{{"key_id":"{KEY_ID}","catalogue":{catalogue},"signature":"{signature}"}}"#)
}

fn body(revision: u64, manifests: &[String]) -> String {
    json!({"schema": 1, "revision": revision, "manifests": manifests}).to_string()
}

fn index(revision: u64, manifests: &[String]) -> String {
    seal(DOMAIN, &body(revision, manifests))
}

/// Answers in order. The last answer repeats.
#[derive(Clone, Default)]
struct Source(Arc<Mutex<(usize, Vec<Option<String>>)>>);

impl Source {
    fn new(answers: &[Option<&str>]) -> Self {
        Self(Arc::new(Mutex::new((0, answers.iter().map(|answer| answer.map(str::to_owned)).collect()))))
    }
    fn fetches(&self) -> usize {
        self.0.lock().unwrap().0
    }
    fn catalogue(&self, keep: Duration, retry: Duration) -> Catalogue {
        Catalogue::new(Box::new(self.clone()), keys(), keep, retry)
    }
}

impl CatalogueSource for Source {
    fn fetch(&self) -> Result<Vec<u8>, &'static str> {
        let mut state = self.0.lock().unwrap();
        let answer = state.1[state.0.min(state.1.len() - 1)].clone();
        state.0 += 1;
        answer.map(String::into_bytes).ok_or("synthetic failure")
    }
}

fn with(service: &Arc<Service>, source: &Source) -> AppState {
    let mut state = app(service.clone());
    state.plugins = Some(Arc::new(PluginState {
        draft_seen: Default::default(),
        catalogue: Some(Arc::new(source.catalogue(KEEP, RETRY))),
        not_activated: Default::default(),
        exchange: Arc::new(Exchange),
        staff: Some(Arc::new(Exchange)),
        forward: service.clone(),
    }));
    state
}

async fn read(state: &AppState, uri: &str) -> Seen {
    send(state.clone(), "GET", uri, "", None).await
}

async fn post(state: &AppState, uri: &str, body: &str) -> Seen {
    send(state.clone(), "POST", uri, body, Some(&format!("https://{HOST}"))).await
}

/// Each envelope that a reader must refuse, with a name for the failure message.
fn refused() -> Vec<(&'static str, String)> {
    let text = body(1, &[raw("existing_read")]);
    let good = seal(DOMAIN, &text);
    let signature = serde_json::from_str::<Value>(&good).unwrap()["signature"].as_str().unwrap().to_owned();
    let without = |member: &str| {
        let mut value: Value = serde_json::from_str(&text).unwrap();
        value.as_object_mut().unwrap().remove(member);
        seal(DOMAIN, &value.to_string())
    };
    let edit = |from: &str, to: &str| {
        assert!(text.contains(from), "{from}");
        seal(DOMAIN, &text.replacen(from, to, 1))
    };
    let other = |id: &str| {
        let mut value = manifest();
        value["id"] = json!(id);
        value.to_string()
    };
    let many: Vec<_> = (0..65).map(|n| other(&format!("firm.p{n}"))).collect();
    assert!(Index::verify(index(1, &many[..64]).as_bytes(), &keys()).is_ok());
    vec![
        ("altered catalogue", good.replacen("CanLII", "CanLIX", 1)),
        ("added space", good.replacen(r#""revision":1"#, r#""revision": 1"#, 1)),
        ("altered signature", good.replace(&signature, &STANDARD.encode([7; 64]))),
        ("empty signature", good.replace(&signature, "")),
        ("missing signature", good.replace(&format!(r#","signature":"{signature}""#), "")),
        ("null signature", good.replace(&format!(r#""{signature}""#), "null")),
        ("unknown key", good.replace(KEY_ID, "synthetic-catalogue-00000000")),
        ("release domain", seal("linchpin-release-v3\0", &text)),
        ("no domain", seal("", &text)),
        ("unknown envelope member", good.replacen('{', r#"{"extra":1,"#, 1)),
        ("repeated envelope member", good.replacen('{', &format!(r#"{{"key_id":"{KEY_ID}","#), 1)),
        ("trailing data", format!("{good}{{}}")),
        ("envelope array", format!(r#"["{KEY_ID}",{text},"{signature}"]"#)),
        ("too large", format!("{good}{}", " ".repeat(256 * 1024))),
        ("not JSON", "<html>".into()),
        ("empty", String::new()),
        ("unknown member", edit("{", r#"{"extra":1,"#)),
        ("repeated member", edit("{", r#"{"revision":1,"#)),
        ("missing schema", without("schema")),
        ("missing revision", without("revision")),
        ("missing manifests", without("manifests")),
        ("index array", seal(DOMAIN, "[1,1,[]]")),
        ("schema 2", edit(r#""schema":1"#, r#""schema":2"#)),
        ("revision 0", index(0, &[raw("existing_read")])),
        ("revision 2^53", index(1 << 53, &[raw("existing_read")])),
        ("65 manifests", index(1, &many)),
        ("invalid manifest", index(1, &[raw("existing_read"), "{}".into()])),
        ("package twice", index(1, &[raw("existing_read"), format!("{} ", raw("existing_read"))])),
    ]
}

#[test]
fn the_shared_fixture_verifies_and_keeps_the_exact_text() {
    let index = Index::verify(ENVELOPE.as_bytes(), &keys()).unwrap();
    let [entry] = index.entries() else { panic!("one entry") };
    assert_eq!(entry.text, raw("existing_read"));
    assert_eq!(entry.digest, sha256_hex(raw("existing_read").as_bytes()));
    assert_eq!(entry.manifest.id(), PACKAGE);
    assert!(Index::verify(ENVELOPE.as_bytes(), &Keys::new()).is_err());
}

#[tokio::test]
async fn an_altered_or_unsigned_index_is_refused_and_shows_nothing() {
    for (name, envelope) in refused() {
        assert!(Index::verify(envelope.as_bytes(), &keys()).is_err(), "{name}");
        let service = Service::new(Fake { versions: vec![], ..Fake::default() });
        let state = with(&service, &Source::new(&[Some(&envelope)]));
        let seen = read(&state, AVAILABLE).await;
        assert_eq!(seen.status, StatusCode::OK, "{name}");
        assert!(seen.body.contains(DOWN) && seen.body.contains("Upload a plugin"), "{name}");
        assert!(!seen.body.contains(PACKAGE) && !seen.body.contains("Add for review"), "{name}");
        let digest = sha256_hex(raw("existing_read").as_bytes());
        assert_eq!(post(&state, ADD, &format!("digest={digest}")).await.status, StatusCode::SERVICE_UNAVAILABLE, "{name}");
        assert!(service.changes().is_empty(), "{name}");
    }
}

#[tokio::test]
async fn installed_plugins_and_uploads_work_without_the_catalogue() {
    let altered = ENVELOPE.replacen("CanLII", "CanLIX", 1);
    for answer in [None, Some(altered.as_str())] {
        let service = Service::new(Fake { versions: vec![(low(), "ready"), (high(), "uploaded")], ..Fake::default() });
        let source = Source::new(&[answer]);
        let state = with(&service, &source);

        // Only the Available and review pages read the catalogue.
        for uri in ["/app/admin/plugins/upload", BASE] {
            assert_eq!(read(&state, uri).await.status, StatusCode::OK, "{uri}");
        }
        let staff = read(&state, "/app/plugins").await;
        assert!(staff.status == StatusCode::OK && staff.body.contains("Synthetic staff plugin"));
        let installed = read(&state, "/app/admin/plugins").await;
        assert!(installed.status == StatusCode::OK && installed.body.contains(&low()));
        let uploaded = post(&state, "/app/admin/plugins/upload", &format!("manifest={}", encode(&raw("existing_read")))).await;
        assert!(uploaded.status == StatusCode::OK && uploaded.body.contains("Uploaded firm.canlii"));
        assert_eq!(post(&state, &format!("{}/enable", version(&low())), "").await.status, StatusCode::OK);
        assert_eq!(post(&state, &format!("{BASE}/disable"), "").await.status, StatusCode::OK);
        assert_eq!(service.changes().len(), 3);
        assert_eq!(source.fetches(), 0);

        let seen = read(&state, AVAILABLE).await;
        assert_eq!(seen.status, StatusCode::OK);
        assert!(seen.body.contains(DOWN) && seen.body.contains("Upload a plugin") && seen.body.contains(&high()));
        let seen = read(&state, &version(&high())).await;
        assert_eq!(seen.status, StatusCode::OK);
        assert!(seen.body.contains("Source: not known. The Linchpin catalogue could not be checked."));
        assert!(!seen.body.contains("signed Linchpin catalogue"));
        // The failure is kept for a short time, so the second page did not wait again.
        assert_eq!(source.fetches(), 1);
    }
}

#[tokio::test]
async fn add_for_review_uploads_the_exact_manifest_and_nothing_else() {
    // Unusual spacing and line ends must stay as they are.
    let text = format!("\r\n{}\n ", raw("existing_read"));
    let digest = sha256_hex(text.as_bytes());
    let service = Service::new(Fake { versions: vec![], ..Fake::default() });
    let source = Source::new(&[Some(&index(3, std::slice::from_ref(&text)))]);
    let state = with(&service, &source);

    let page = read(&state, AVAILABLE).await;
    assert_eq!(hidden(&page.body, "digest"), digest);
    assert!(page.body.contains("A catalogue entry is not an approval. Review each version before you approve it."));
    assert!(service.changes().is_empty());

    let seen = post(&state, ADD, &format!("digest={digest}")).await;
    assert_eq!(seen.status, StatusCode::OK);
    assert!(seen.body.contains(&format!("href=\"{}\"", version(&digest))));
    assert!(seen.body.contains("Uploading does not approve or install a version."));
    assert_eq!(service.changes(), [(Method::Post, "/management/v1/packages".to_owned(), text)]);

    // The page then links to the review instead.
    service.fake.lock().unwrap().versions = vec![(digest.clone(), "uploaded")];
    let page = read(&state, AVAILABLE).await;
    assert!(!page.body.contains("Add for review") && page.body.contains("Review this version"));
    let review = read(&state, &version(&digest)).await;
    assert!(review.body.contains("Source: signed Linchpin catalogue. This is not an approval."));
    assert!(!review.body.contains("private upload"));
    assert_eq!(source.fetches(), 1);
}

#[tokio::test]
async fn add_for_review_refuses_every_other_request() {
    let service = Service::new(Fake::default());
    let source = Source::new(&[Some(ENVELOPE)]);
    let state = with(&service, &source);
    let digest = sha256_hex(raw("existing_read").as_bytes());
    let good = format!("digest={digest}");

    for (body, status) in [
        (format!("digest={}", high()), StatusCode::NOT_FOUND),
        ("digest=bad".into(), StatusCode::BAD_REQUEST),
        (String::new(), StatusCode::BAD_REQUEST),
        (format!("{good}&manifest={}", encode(&raw("existing_read"))), StatusCode::BAD_REQUEST),
        (format!("{good}{}", " ".repeat(4096)), StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        assert_eq!(post(&state, ADD, &body).await.status, status, "{:.90}", body);
    }
    for origin in [None, Some("https://other.example")] {
        assert_eq!(send(state.clone(), "POST", ADD, &good, origin).await.status, StatusCode::FORBIDDEN);
    }
    let mut staff = make_staff_state();
    staff.plugins = state.plugins.clone();
    assert_eq!(post(&staff, ADD, &good).await.status, StatusCode::FORBIDDEN);
    // Not configured.
    assert_eq!(submit(&service, ADD, &good).await.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(service.calls(), 0);

    // The service must store what the catalogue names.
    let renamed = {
        let mut value = manifest();
        value["id"] = json!("firm.other");
        value.to_string()
    };
    let state = with(&service, &Source::new(&[Some(&index(1, std::slice::from_ref(&renamed)))]));
    assert_eq!(post(&state, ADD, &format!("digest={}", sha256_hex(renamed.as_bytes()))).await.status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn the_available_page_names_each_catalogue_state_and_escapes_text() {
    let service = Service::new(Fake { versions: vec![], ..Fake::default() });
    let seen = get_page(&service, AVAILABLE).await;
    assert!(seen.body.contains("The Linchpin catalogue is not configured. You can upload a private plugin."));

    let state = with(&service, &Source::new(&[Some(&index(1, &[]))]));
    assert!(read(&state, AVAILABLE).await.body.contains("The catalogue has no plugins."));

    let mut value = manifest();
    value["label"] = json!("<script>\"x\"");
    let state = with(&service, &Source::new(&[Some(&index(1, &[value.to_string()]))]));
    let seen = read(&state, AVAILABLE).await;
    assert!(seen.body.contains("&lt;script&gt;") && !seen.body.contains("<script>\"x"));

    // Without an active module there is a list, but nothing to add.
    service.fake.lock().unwrap().activation = "expired";
    let seen = read(&state, AVAILABLE).await;
    assert!(seen.body.contains("&lt;script&gt;") && !seen.body.contains("Add for review"));
}

#[test]
fn a_lower_revision_is_refused_and_answers_are_cached() {
    let (five, four) = (index(5, &[]), index(4, &[]));
    let source = Source::new(&[Some(&five), Some(&four), None, Some(&five)]);
    let catalogue = source.catalogue(Duration::ZERO, Duration::ZERO);
    assert!(catalogue.current().is_ok());
    assert_eq!(catalogue.current().err(), Some(Unavailable), "revision 4 after 5");
    assert_eq!(catalogue.current().err(), Some(Unavailable), "not reachable");
    assert!(catalogue.current().is_ok(), "the same revision again");
    assert_eq!(source.fetches(), 4);

    for answer in [Some(five.as_str()), None] {
        let source = Source::new(&[answer]);
        let catalogue = source.catalogue(KEEP, RETRY);
        assert_eq!(catalogue.current().is_ok(), catalogue.current().is_ok());
        assert_eq!(source.fetches(), 1);
    }
}

/// Requests that arrive together share one fetch, so a late answer cannot replace a newer one.
#[test]
fn requests_that_arrive_together_share_one_fetch() {
    struct Slow(Source);
    impl CatalogueSource for Slow {
        fn fetch(&self) -> Result<Vec<u8>, &'static str> {
            let answer = self.0.fetch();
            std::thread::sleep(Duration::from_millis(100));
            answer
        }
    }
    let source = Source::new(&[Some(&index(6, &[])), Some(&index(5, &[]))]);
    let catalogue = Catalogue::new(Box::new(Slow(source.clone())), keys(), KEEP, RETRY);
    std::thread::scope(|scope| {
        let requests: Vec<_> = (0..4).map(|_| scope.spawn(|| catalogue.current().is_ok())).collect();
        assert!(requests.into_iter().all(|request| request.join().unwrap()));
    });
    assert_eq!(source.fetches(), 1);
}

#[test]
fn the_configuration_is_checked() {
    assert!(HttpSource::new("https://licensing.example.invalid/v1/plugins/catalogue").is_ok());
    for url in ["http://a.example/x", "https://u@a.example/x", "https://u:p@a.example/x", "https://a.example/x?q", "https://a.example/x#f", "x", ""] {
        assert!(HttpSource::new(url).is_err(), "{url}");
    }
    let good = STANDARD.encode(signer().public_key().as_ref());
    let one = |id: &str, key: &str| parse_keys(&BTreeMap::from([(id.to_owned(), key.to_owned())]));
    assert_eq!(one(KEY_ID, &good), Ok(keys()));
    assert!(parse_keys(&BTreeMap::new()).is_err());
    for (id, key) in [("", good.as_str()), ("-a", &good), ("A", &good), (&"a".repeat(65), &good), ("a", ""), ("a", "AAAA"), ("a", "*")] {
        assert!(one(id, key).is_err(), "{id} {key}");
    }
}
