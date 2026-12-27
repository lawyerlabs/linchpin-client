//! The public surface (spec §6.4, §6.5): info, claim, read-once, the wrong-password lock, object
//! reads with `Range`, completion, the sweeper, the client address and the rate limit.

use super::*;
use linchpin_share_server::http::{ByteRange, CSP, byte_range};
use linchpin_share_server::net::IpNet;
use linchpin_share_server::store::{CLAIM_TTL, UNCOMMITTED_TTL};
use linchpin_share_workflow::wire::Token;

fn random_proof() -> String {
    Token::random(&mut os_random).unwrap().encode()
}

async fn info(h: &Harness, s: &Sample, link: &str) -> Reply {
    post_json(&h.app, &route::info(&s.id), None, &json!({"link_proof": link})).await
}

async fn claim_from(h: &Harness, peer: &str, headers: &[(&str, String)], s: &Sample, link: &str, open: &str) -> Reply {
    let mut all = vec![("content-type", "application/json".to_owned())];
    all.extend(headers.iter().cloned());
    let body = serde_json::to_vec(&json!({"link_proof": link, "open_proof": open})).unwrap();
    call_from(&h.app, peer, "POST", &route::claim(&s.id), &all, body).await
}

async fn claim(h: &Harness, s: &Sample) -> Reply {
    claim_from(h, PEER, &[], s, &s.create.link_proof, &s.create.open_proof).await
}

/// Claims and returns the claim token.
async fn claimed(h: &Harness, s: &Sample) -> String {
    let res = claim(h, s).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.error());
    res.json()["claim_token"].as_str().unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&res.body))).to_owned()
}

fn claim_auth(token: &str) -> Vec<(&'static str, String)> {
    vec![("authorization", format!("Claim {token}"))]
}

async fn get_object(h: &Harness, s: &Sample, token: &str, object: u32, range: Option<&str>) -> Reply {
    let mut headers = claim_auth(token);
    if let Some(range) = range {
        headers.push(("range", range.to_owned()));
    }
    call(&h.app, "GET", &route::object(&s.id, object), &headers, Vec::new()).await
}

async fn complete(h: &Harness, s: &Sample, token: &str) -> Reply {
    call(&h.app, "POST", &route::complete(&s.id), &claim_auth(token), Vec::new()).await
}

fn share_state(list: &Value, s: &Sample) -> String {
    let id = s.id.encode();
    list["shares"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["share_id"] == id.as_str())
        .map(|x| x["state"].as_str().unwrap().to_owned())
        .unwrap_or_default()
}

#[tokio::test]
async fn the_viewer_page_and_info_leave_a_share_unopened() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;

    let page = call(&h.app, "GET", &route::viewer(&s.id), &[], Vec::new()).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.headers["content-type"].to_str().unwrap().starts_with("text/html"));
    assert!(String::from_utf8_lossy(&page.body).contains("not installed"), "the placeholder page says the viewer is missing");

    for _ in 0..3 {
        let res = info(&h, &s, &s.create.link_proof).await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(res.json()["header"], serde_json::to_value(&s.create.header).unwrap());
        assert_eq!(res.json()["read_once"], true);
    }
    assert_eq!(share_state(&list(&h, &d).await.json(), &s), "ready");
    assert!(!event_kinds(&h).contains(&"share_claimed".to_owned()), "info is not an open");
    // The page and info never change state: a claim still works.
    claimed(&h, &s).await;
}

#[tokio::test]
async fn a_read_once_share_opens_once_and_is_purged_on_completion() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;
    let token = claimed(&h, &s).await;

    assert_eq!(claim(&h, &s).await.error(), "not_available", "a second claim loses");
    assert_eq!(info(&h, &s, &s.create.link_proof).await.error(), "not_available");

    // A failed download can be retried with the same claim until completion.
    for _ in 0..2 {
        let res = get_object(&h, &s, &token, 0, None).await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(res.body, object_bytes(&s, 0));
    }
    assert_eq!(complete(&h, &s, &token).await.status, StatusCode::NO_CONTENT);
    assert!(blob_files(&h).is_empty(), "completion purges the ciphertext");
    assert_eq!(get_object(&h, &s, &token, 0, None).await.error(), "not_available");
    assert_eq!(complete(&h, &s, &token).await.status, StatusCode::NO_CONTENT, "completion is idempotent");

    let shares = list(&h, &d).await.json();
    assert_eq!(share_state(&shares, &s), "consumed");
    let opens = &shares["shares"][0]["opens"];
    assert_eq!(opens.as_array().unwrap().len(), 1);
    assert_eq!(opens[0]["completed"], true);
    assert_eq!(opens[0]["ip"], "192.0.2.10");
    assert_eq!(create(&h, &d, &s).await.error(), "conflict", "a purged share ID is never used again");
}

#[tokio::test]
async fn parallel_claims_of_a_read_once_share_have_one_winner() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Arc::new(Sample::small());
    publish(&h, &d, &s).await;
    let h = Arc::new(h);
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let (h, s) = (Arc::clone(&h), Arc::clone(&s));
            tokio::spawn(async move { claim(&h, &s).await.status })
        })
        .collect();
    let mut winners = 0;
    for task in tasks {
        if task.await.unwrap() == StatusCode::OK {
            winners += 1;
        }
    }
    assert_eq!(winners, 1);
}

#[tokio::test]
async fn reusable_shares_stay_ready_and_record_every_open() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::reusable(&[10]);
    publish(&h, &d, &s).await;
    let first = claimed(&h, &s).await;
    let second = claimed(&h, &s).await;
    assert_ne!(first, second, "each claim has its own token");
    assert_eq!(complete(&h, &s, &first).await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_object(&h, &s, &second, 0, None).await.body, object_bytes(&s, 0), "completion of a reusable share keeps it");
    let shares = list(&h, &d).await.json();
    assert_eq!(share_state(&shares, &s), "ready");
    let completed: Vec<bool> = shares["shares"][0]["opens"].as_array().unwrap().iter().map(|o| o["completed"].as_bool().unwrap()).collect();
    assert_eq!(completed, [true, false]);
}

#[tokio::test]
async fn a_wrong_link_proof_or_an_unknown_id_says_nothing_and_never_locks() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;
    let unknown = Sample::small();
    let wrong = random_proof();

    let a = info(&h, &s, &wrong).await;
    let b = info(&h, &unknown, &unknown.create.link_proof).await;
    assert_eq!((a.status, a.body.clone()), (b.status, b.body.clone()), "a wrong proof and an unknown ID look the same");
    assert_eq!(a.error(), "not_available");

    for _ in 0..25 {
        let res = claim_from(&h, PEER, &[], &s, &wrong, &s.create.open_proof).await;
        assert_eq!(res.error(), "not_available");
        let res = claim_from(&h, PEER, &[], &s, &wrong, &wrong).await;
        assert_eq!(res.error(), "not_available");
    }
    claimed(&h, &s).await;
}

#[tokio::test]
async fn wrong_passwords_count_down_and_then_lock_the_share() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;
    let mut remaining = Vec::new();
    for _ in 0..10 {
        let res = claim_from(&h, PEER, &[], &s, &s.create.link_proof, &random_proof()).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN);
        assert_eq!(res.error(), "wrong_proof");
        remaining.push(res.json()["attempts_remaining"].as_u64().unwrap());
    }
    assert!(remaining.windows(2).all(|w| w[1] < w[0]), "the count goes down: {remaining:?}");
    assert_eq!(remaining.last(), Some(&0));
    let eleventh = claim_from(&h, PEER, &[], &s, &s.create.link_proof, &random_proof()).await;
    assert_eq!(eleventh.error(), "not_available", "the 11th wrong password finds the share locked");
    assert_eq!(claim(&h, &s).await.error(), "not_available", "the right password no longer opens it");
    assert!(blob_files(&h).is_empty(), "locking purges the ciphertext");
    assert_eq!(share_state(&list(&h, &d).await.json(), &s), "locked");
    assert!(event_kinds(&h).contains(&"share_locked".to_owned()));
}

#[tokio::test]
async fn parallel_wrong_passwords_cannot_pass_the_limit() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Arc::new(Sample::small());
    publish(&h, &d, &s).await;
    let h = Arc::new(h);
    let tasks: Vec<_> = (0..30)
        .map(|_| {
            let (h, s) = (Arc::clone(&h), Arc::clone(&s));
            tokio::spawn(async move { claim_from(&h, PEER, &[], &s, &s.create.link_proof, &random_proof()).await.error() })
        })
        .collect();
    let mut wrong = 0;
    for task in tasks {
        if task.await.unwrap() == "wrong_proof" {
            wrong += 1;
        }
    }
    assert_eq!(wrong, 10, "exactly the allowed attempts are counted; the rest find the share locked");
}

#[tokio::test]
async fn claims_check_their_share_and_their_window() {
    let h = harness();
    let d = new_device(&h).await;
    let (s, other) = (Sample::reusable(&[10]), Sample::reusable(&[20]));
    publish(&h, &d, &s).await;
    publish(&h, &d, &other).await;
    let token = claimed(&h, &s).await;
    assert_eq!(get_object(&h, &other, &token, 0, None).await.error(), "unauthorized", "a claim opens only its own share");
    assert_eq!(get_object(&h, &s, &random_proof(), 0, None).await.error(), "unauthorized");
    assert_eq!(call(&h.app, "GET", &route::object(&s.id, 0), &bearer(&token), Vec::new()).await.error(), "unauthorized", "the scheme is Claim");
    assert_eq!(get_object(&h, &s, &token, 5, None).await.error(), "invalid_request", "no such object");
    h.clock.advance(CLAIM_TTL - 1);
    assert_eq!(get_object(&h, &s, &token, 0, None).await.status, StatusCode::OK);
    h.clock.advance(1);
    assert_eq!(get_object(&h, &s, &token, 0, None).await.error(), "unauthorized", "the window has ended");
    assert_eq!(complete(&h, &s, &token).await.error(), "unauthorized");
}

#[tokio::test]
async fn a_claim_made_before_expiry_lasts_its_full_window() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::reusable(&[10]);
    publish(&h, &d, &s).await;
    let expires_at = list(&h, &d).await.json()["shares"][0]["expires_at"].as_str().unwrap().to_owned();
    let expires = linchpin_share_workflow::wire::Timestamp::parse(&expires_at).unwrap().unix();
    h.clock.advance(expires - h.store.now() - 60);
    let token = claimed(&h, &s).await;
    h.clock.advance(120);
    h.store.sweep().unwrap();
    assert_eq!(claim(&h, &s).await.error(), "not_available", "no new claim after expiry");
    assert_eq!(get_object(&h, &s, &token, 0, None).await.body, object_bytes(&s, 0), "the sweeper spares a share with a live claim");
    h.clock.advance(CLAIM_TTL);
    h.store.sweep().unwrap();
    assert!(blob_files(&h).is_empty());
    let d = renew(&h, &d).await;
    assert_eq!(share_state(&list(&h, &d).await.json(), &s), "expired");
}

#[tokio::test]
async fn the_sweeper_purges_uncommitted_shares_and_unfinished_read_once_claims() {
    let h = harness();
    let d = new_device(&h).await;
    let (pending, opened) = (Sample::small(), Sample::small());
    assert_eq!(create(&h, &d, &pending).await.status, StatusCode::CREATED);
    put_part(&h, &d, &pending, 0, 0).await;
    publish(&h, &d, &opened).await;
    claimed(&h, &opened).await;

    h.clock.advance(CLAIM_TTL - 1);
    h.store.sweep().unwrap();
    assert!(!blob_files(&h).is_empty(), "nothing is purged early");

    h.clock.advance(UNCOMMITTED_TTL);
    h.store.sweep().unwrap();
    assert!(blob_files(&h).is_empty());
    let d = renew(&h, &d).await;
    let shares = list(&h, &d).await.json();
    assert_eq!(share_state(&shares, &opened), "consumed", "a claim window that ends without completion consumes the share");
    assert_eq!(share_state(&shares, &pending), "", "an uncommitted share is gone");
    assert_eq!(create(&h, &d, &pending).await.error(), "conflict", "its ID is never used again");
}

#[tokio::test]
async fn ranges_read_across_parts() {
    let h = harness();
    let d = new_device(&h).await;
    // Two parts: the object is just over one part long.
    let s = Sample::reusable(&[(linchpin_share_workflow::wire::PART_BYTES as usize) + 1000]);
    let o = s.parts.iter().position(|p| p.len() == 2).expect("an object of two parts");
    publish(&h, &d, &s).await;
    let token = claimed(&h, &s).await;
    let all = object_bytes(&s, o);
    let size = all.len() as u64;
    let boundary = s.parts[o][0].len() as u64;
    let o = o as u32;

    let res = get_object(&h, &s, &token, o, Some(&format!("bytes={}-{}", boundary - 10, boundary + 9))).await;
    assert_eq!(res.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(res.body, &all[(boundary - 10) as usize..(boundary + 10) as usize]);
    assert_eq!(res.headers["content-range"], format!("bytes {}-{}/{size}", boundary - 10, boundary + 9).as_str());

    let tail = get_object(&h, &s, &token, o, Some("bytes=-5")).await;
    assert_eq!(tail.body, &all[all.len() - 5..]);
    let rest = get_object(&h, &s, &token, o, Some(&format!("bytes={boundary}-"))).await;
    assert_eq!(rest.body, &all[boundary as usize..]);

    let outside = get_object(&h, &s, &token, o, Some(&format!("bytes={size}-"))).await;
    assert_eq!(outside.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(outside.headers["content-range"], format!("bytes */{size}").as_str());
    // Ranges the service does not serve are ignored: the whole object comes back.
    for ignored in ["bytes=0-1,4-5", "items=0-5", "bytes=9-3", "bytes=x-", "bytes=--1"] {
        let res = get_object(&h, &s, &token, o, Some(ignored)).await;
        assert_eq!((res.status, res.body.len()), (StatusCode::OK, all.len()), "{ignored}");
    }
}

#[test]
fn byte_range_stays_inside_the_object() {
    let headers = |v: &str| {
        let mut h = HeaderMap::new();
        h.insert("range", v.parse().unwrap());
        h
    };
    for (value, size) in [("bytes=0-", 10), ("bytes=5-100", 10), ("bytes=-100", 10), ("bytes=9-9", 10), ("bytes=-1", 1)] {
        match byte_range(&headers(value), size) {
            ByteRange::Part { start, end } => assert!(start <= end && end < size, "{value}"),
            other => panic!("{value}: {other:?}"),
        }
    }
    for (value, size) in [("bytes=10-", 10), ("bytes=-0", 10), ("bytes=-5", 0), ("bytes=10-20", 10)] {
        assert_eq!(byte_range(&headers(value), size), ByteRange::Unsatisfiable, "{value}");
    }
}

#[tokio::test]
async fn public_responses_carry_the_fixed_headers() {
    let h = harness();
    let s = Sample::small();
    for res in [
        call(&h.app, "GET", &route::viewer(&s.id), &[], Vec::new()).await,
        info(&h, &s, &s.create.link_proof).await,
        get_object(&h, &s, &random_proof(), 0, None).await,
        call(&h.app, "GET", "/assets/viewer.js", &[], Vec::new()).await,
    ] {
        let headers = &res.headers;
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["cross-origin-opener-policy"], "same-origin");
        assert_eq!(headers["content-security-policy"], CSP);
        assert!(headers.keys().all(|k| !k.as_str().starts_with("access-control-")), "no CORS headers");
    }
}

#[tokio::test]
async fn the_audit_address_comes_from_trusted_proxies_only() {
    let h = harness_net(Limits::default(), Network { trusted_proxies: vec![IpNet::parse("10.0.0.0/8").unwrap()], viewer: None });
    let d = new_device(&h).await;
    let s = Sample::reusable(&[10]);
    publish(&h, &d, &s).await;
    let forwarded = [("x-forwarded-for", "198.51.100.1, 203.0.113.7, 10.9.9.9".to_owned())];
    // Through the proxy: the first address that is not a proxy, read from the right.
    claim_from(&h, "10.0.0.2:5000", &forwarded, &s, &s.create.link_proof, &s.create.open_proof).await;
    // Straight from a caller: the forged header is ignored.
    claim_from(&h, "192.0.2.77:5000", &forwarded, &s, &s.create.link_proof, &s.create.open_proof).await;
    let ips: Vec<String> =
        list(&h, &d).await.json()["shares"][0]["opens"].as_array().unwrap().iter().map(|o| o["ip"].as_str().unwrap().to_owned()).collect();
    assert_eq!(ips, ["203.0.113.7", "192.0.2.77"]);
    for e in h.store.events(None, None).unwrap() {
        assert_eq!(e.client_ip.is_some(), ["share_claimed", "share_completed"].contains(&e.kind.as_str()), "{}", e.kind);
    }
}

#[tokio::test]
async fn public_requests_are_rate_limited_per_address() {
    let h = harness_with(Limits { public_requests_per_minute: 3, ..Limits::default() });
    let s = Sample::small();
    let page = |peer: &'static str| {
        let (app, path) = (h.app.clone(), route::viewer(&s.id));
        async move { call_from(&app, peer, "GET", &path, &[], Vec::new()).await.status }
    };
    for _ in 0..3 {
        assert_eq!(page("[2001:db8:1:1::1]:1").await, StatusCode::OK);
    }
    assert_eq!(page("[2001:db8:1:1::2]:1").await, StatusCode::TOO_MANY_REQUESTS, "an IPv6 /64 shares one limit");
    assert_eq!(page("[2001:db8:1:2::1]:1").await, StatusCode::OK);
    assert_eq!(page("192.0.2.1:1").await, StatusCode::OK);
    // The sender API is not limited this way.
    let d = new_device(&h).await;
    for _ in 0..5 {
        assert_eq!(list(&h, &d).await.status, StatusCode::OK);
    }
    h.clock.advance(60);
    assert_eq!(page("[2001:db8:1:1::1]:1").await, StatusCode::OK, "the limit resets each minute");
}

#[tokio::test]
async fn hostile_public_requests_are_refused_and_change_nothing() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;
    let token = random_proof();
    let id = s.id.encode();
    let json_h = vec![("content-type", "application/json".to_owned())];
    let cases: Vec<(&str, String, Vec<(&str, String)>, Vec<u8>)> = vec![
        ("POST", format!("/v1/shares/{id}/info"), json_h.clone(), b"{".to_vec()),
        ("POST", format!("/v1/shares/{id}/info"), json_h.clone(), br#"{"link_proof":"x"}"#.to_vec()),
        ("POST", format!("/v1/shares/{id}/info"), vec![], serde_json::to_vec(&json!({"link_proof": s.create.link_proof})).unwrap()),
        ("POST", "/v1/shares/short/info".into(), json_h.clone(), serde_json::to_vec(&json!({"link_proof": s.create.link_proof})).unwrap()),
        ("POST", format!("/v1/shares/{id}/claim"), json_h.clone(), serde_json::to_vec(&json!({"link_proof": s.create.link_proof})).unwrap()),
        (
            "POST",
            format!("/v1/shares/{id}/claim"),
            json_h.clone(),
            format!(r#"{{"link_proof":"{0}","open_proof":"{0}","open_proof":"{0}"}}"#, s.create.link_proof).into_bytes(),
        ),
        ("POST", format!("/v1/shares/{id}/claim"), json_h.clone(), vec![b' '; 70_000]),
        ("GET", format!("/v1/shares/{id}/objects/0"), vec![], vec![]),
        ("GET", format!("/v1/shares/{id}/objects/0"), vec![("authorization", format!("Claim  {token}"))], vec![]),
        ("GET", format!("/v1/shares/{id}/objects/0"), vec![("authorization", format!("claim {token}"))], vec![]),
        ("GET", format!("/v1/shares/{id}/objects/x"), claim_auth(&token), vec![]),
        ("GET", format!("/v1/shares/{id}/objects/99999999999"), claim_auth(&token), vec![]),
        ("GET", format!("/v1/shares/{id}/objects/0"), vec![("authorization", format!("Claim {token}")), ("range", "bytes=0-1-2".into())], vec![]),
        ("POST", format!("/v1/shares/{id}/complete"), vec![], vec![]),
        ("POST", format!("/v1/shares/{id}/complete"), claim_auth("not-a-token"), vec![]),
        ("PUT", format!("/v1/shares/{id}/claim"), json_h.clone(), vec![]),
        ("DELETE", format!("/s/{id}"), vec![], vec![]),
        ("GET", "/s/".into(), vec![], vec![]),
    ];
    for (method, path, headers, body) in cases {
        let res = call(&h.app, method, &path, &headers, body).await;
        assert!(res.status.is_client_error(), "{method} {path}: {}", res.status);
        assert!(!res.error().is_empty() || res.status == StatusCode::RANGE_NOT_SATISFIABLE, "{method} {path}: a JSON error body");
    }
    assert_eq!(event_kinds(&h), ["enrolled", "share_created", "share_committed"], "nothing changed");
    claimed(&h, &s).await;
}

#[tokio::test]
async fn many_opens_of_one_share_keep_the_list_short() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::reusable(&[10]);
    create(&h, &d, &s).await;
    upload_all(&h, &d, &s).await;
    commit(&h, &d, &s).await;
    for _ in 0..59 {
        claimed(&h, &s).await;
    }
    let newest = claimed(&h, &s).await;
    assert_eq!(complete(&h, &s, &newest).await.status, StatusCode::NO_CONTENT);
    let shares = list(&h, &d).await.json();
    let opens = shares["shares"][0]["opens"].as_array().unwrap().clone();
    assert_eq!(opens.len(), 50);
    assert_eq!(opens[49]["completed"], true, "the newest open stays, in time order");
    assert_eq!(event_kinds(&h).iter().filter(|kind| *kind == "share_claimed").count(), 60, "the history keeps every open");
}
