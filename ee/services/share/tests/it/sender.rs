//! The sender API: create, upload, commit, list and delete.

use super::*;
use linchpin_share_workflow::wire::PART_BYTES;

#[tokio::test]
async fn create_and_commit_are_idempotent() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();

    let first = create(&h, &d, &s).await;
    assert_eq!((first.status, first.json()["state"].as_str()), (StatusCode::CREATED, Some("uploading")));
    let repeat = create(&h, &d, &s).await;
    assert_eq!((repeat.status, repeat.json()["state"].as_str()), (StatusCode::OK, Some("uploading")));

    let mut changed = Sample { create: s.create.clone(), ..Sample::small() };
    changed.create.share_id = s.create.share_id.clone();
    changed.create.expires_in_secs = 3600;
    let conflict = post_json(&h.app, route::SHARES, Some(&d.access), &serde_json::to_value(&changed.create).unwrap()).await;
    assert_eq!((conflict.status, conflict.error().as_str()), (StatusCode::CONFLICT, "conflict"));
    let other_key = CreateShareRequest { idempotency_key: Sample::small().key, ..s.create.clone() };
    assert_eq!(post_json(&h.app, route::SHARES, Some(&d.access), &serde_json::to_value(&other_key).unwrap()).await.error(), "conflict");

    let early = commit(&h, &d, &s).await;
    assert_eq!(early.error(), "conflict", "commit before every object is complete");
    upload_all(&h, &d, &s).await;
    let done = commit(&h, &d, &s).await;
    assert_eq!((done.status, done.json()["state"].as_str()), (StatusCode::OK, Some("ready")));
    h.clock.advance(5);
    let again = commit(&h, &d, &s).await;
    assert_eq!(again.json(), done.json(), "a repeated commit changes nothing, not even the expiry");
    let wrong_key = post_json(&h.app, &route::commit(&s.id), Some(&d.access), &json!({"idempotency_key": Sample::small().key})).await;
    assert_eq!(wrong_key.error(), "conflict");

    let after = create(&h, &d, &s).await;
    assert_eq!((after.status, after.json()["state"].as_str()), (StatusCode::OK, Some("ready")), "a retry after commit finds the share");
    assert_eq!(put_part(&h, &d, &s, 0, 0).await.error(), "conflict", "no PUT after commit");
    let kinds = event_kinds(&h);
    assert_eq!(kinds.iter().filter(|k| *k == "share_created").count(), 1, "a repeat is not a new share");
    assert_eq!(kinds.iter().filter(|k| *k == "share_committed").count(), 1);
}

#[tokio::test]
async fn parts_are_write_once_and_the_part_rules_hold() {
    let h = harness();
    let d = new_device(&h).await;
    // Object 1 is large enough for two parts: one full, one shorter.
    let s = Sample::new(&[(PART_BYTES as usize / 65_552) * 65_536 + 70_000]);
    assert_eq!(s.parts[1].len(), 2, "the test needs a two-part object");
    assert_eq!(create(&h, &d, &s).await.status, StatusCode::CREATED);

    assert_eq!(put_part(&h, &d, &s, 1, 0).await.status, StatusCode::NO_CONTENT);
    let again = put_part(&h, &d, &s, 1, 0).await;
    assert_eq!((again.status, again.error().as_str()), (StatusCode::CONFLICT, "conflict"), "write-once");
    assert_eq!(commit(&h, &d, &s).await.error(), "conflict", "part 1 and the manifest are missing");

    // The last part may be shorter, but not any other. A part cannot be longer than its place.
    let last = s.parts[1][1].clone();
    let short = call(&h.app, "PUT", &route::part(&s.id, 1, 1), &put_headers(&d.access, last.len() - 1), last[..last.len() - 1].to_vec()).await;
    assert_eq!((short.status, short.error().as_str()), (StatusCode::BAD_REQUEST, "invalid_request"));
    let mut long = last.clone();
    long.push(0);
    let long_reply = call(&h.app, "PUT", &route::part(&s.id, 1, 1), &put_headers(&d.access, long.len()), long).await;
    assert_eq!((long_reply.status, long_reply.error().as_str()), (StatusCode::PAYLOAD_TOO_LARGE, "too_large"));
    for (object, part) in [(1, 2), (9, 0)] {
        let res = call(&h.app, "PUT", &route::part(&s.id, object, part), &put_headers(&d.access, 1), vec![0]).await;
        assert_eq!(res.error(), "invalid_request", "object {object} part {part} does not exist");
    }

    assert_eq!(put_part(&h, &d, &s, 1, 1).await.status, StatusCode::NO_CONTENT);
    assert_eq!(put_part(&h, &d, &s, 0, 0).await.status, StatusCode::NO_CONTENT);
    assert_eq!(commit(&h, &d, &s).await.status, StatusCode::OK);
    let names: Vec<String> = blob_files(&h).iter().filter_map(|p| p.file_name()?.to_str().map(str::to_owned)).collect();
    assert!(names.iter().all(|n| !n.starts_with(".tmp-")), "no temporary files stay behind: {names:?}");
    assert_eq!(names.len(), 3);
}

#[tokio::test]
async fn a_device_holds_at_most_three_uncommitted_shares() {
    let h = harness();
    let d = new_device(&h).await;
    let samples: Vec<Sample> = (0..4).map(|_| Sample::small()).collect();
    for s in &samples[..3] {
        assert_eq!(create(&h, &d, s).await.status, StatusCode::CREATED);
    }
    let over = create(&h, &d, &samples[3]).await;
    assert_eq!((over.status, over.error().as_str()), (StatusCode::TOO_MANY_REQUESTS, "too_many_uploads"));
    // Cancelling one makes room, so a failed publish does not hold its place.
    assert_eq!(call(&h.app, "DELETE", &route::share(&samples[1].id), &bearer(&d.access), Vec::new()).await.status, StatusCode::NO_CONTENT);
    assert_eq!(create(&h, &d, &Sample::small()).await.status, StatusCode::CREATED);
    assert_eq!(create(&h, &d, &samples[3]).await.error(), "too_many_uploads");
    // Committing one makes room.
    upload_all(&h, &d, &samples[0]).await;
    commit(&h, &d, &samples[0]).await;
    assert_eq!(create(&h, &d, &samples[3]).await.status, StatusCode::CREATED);
    // The count is per device, not per sender.
    let other = enrol_for(&h, &d.sender).await;
    assert_eq!(create(&h, &other, &Sample::small()).await.status, StatusCode::CREATED);
}

#[tokio::test]
async fn uncommitted_bytes_are_limited_per_device() {
    let s = Sample::new(&[1000]);
    // Room for the manifest object, not for the file object.
    let room = s.create.header.objects[0].size + 50;
    assert!(s.create.header.objects[1].size > room);
    let h = harness_with(Limits { max_uncommitted_bytes: room, ..Limits::default() });
    let d = new_device(&h).await;
    assert_eq!(create(&h, &d, &s).await.status, StatusCode::CREATED);
    let res = put_part(&h, &d, &s, 1, 0).await;
    assert_eq!((res.status, res.error().as_str()), (StatusCode::TOO_MANY_REQUESTS, "too_many_uploads"));
    assert!(blob_files(&h).is_empty(), "a refused part leaves nothing on disk: {:?}", blob_files(&h));
    assert_eq!(put_part(&h, &d, &s, 0, 0).await.status, StatusCode::NO_CONTENT, "a smaller part still fits");
}

#[tokio::test]
async fn limits_on_size_and_expiry_are_enforced() {
    let size = harness_with(Limits { max_share_bytes: 1000, ..Limits::default() });
    let d = new_device(&size).await;
    assert_eq!(create(&size, &d, &Sample::new(&[5000])).await.error(), "too_large");
    assert_eq!(create(&size, &d, &Sample::small()).await.status, StatusCode::CREATED);

    let expiry = harness_with(Limits { max_expiry_secs: 86_400, ..Limits::default() });
    let d = new_device(&expiry).await;
    let s = Sample::small();
    assert_eq!(create(&expiry, &d, &s).await.error(), "invalid_request", "the default 7 days is over the firm's maximum");
    let day = CreateShareRequest { expires_in_secs: 86_400, ..s.create.clone() };
    assert_eq!(post_json(&expiry.app, route::SHARES, Some(&d.access), &serde_json::to_value(&day).unwrap()).await.status, StatusCode::CREATED);
}

#[tokio::test]
async fn a_purged_share_id_can_never_be_created_again() {
    let h = harness();
    let (a, b) = (new_device(&h).await, new_device(&h).await);
    let s = Sample::small();
    assert_eq!(create(&h, &a, &s).await.status, StatusCode::CREATED);
    upload_all(&h, &a, &s).await;
    assert_eq!(delete(&h, &a, &s).await.status, StatusCode::NO_CONTENT);
    assert!(blob_files(&h).is_empty(), "delete removes the ciphertext");
    for d in [&a, &b] {
        let res = create(&h, d, &s).await;
        assert_eq!((res.status, res.error().as_str()), (StatusCode::CONFLICT, "conflict"));
    }
    assert!(list(&h, &a).await.json()["shares"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn senders_see_and_change_only_their_own_shares() {
    let h = harness();
    let (a, b) = (new_device(&h).await, new_device(&h).await);
    let s = Sample::small();
    create(&h, &a, &s).await;

    let mine = list(&h, &a).await.json();
    assert_eq!(mine["shares"][0]["share_id"], s.id.encode());
    assert_eq!(mine["shares"][0]["state"], "uploading");
    assert_eq!(mine["shares"][0]["total_size"], s.total());
    assert_eq!(mine["shares"][0]["has_password"], false);
    assert_eq!(mine["shares"][0]["opens"], json!([]));
    assert!(list(&h, &b).await.json()["shares"].as_array().unwrap().is_empty());

    assert_eq!(put_part(&h, &b, &s, 0, 0).await.error(), "forbidden");
    assert_eq!(commit(&h, &b, &s).await.error(), "forbidden");
    assert_eq!(delete(&h, &b, &s).await.error(), "forbidden");
    let unknown = Sample::small();
    assert_eq!(delete(&h, &a, &unknown).await.error(), "not_available");
    assert_eq!(list(&h, &a).await.json()["shares"].as_array().unwrap().len(), 1, "nothing changed");
}

#[tokio::test]
async fn json_is_parsed_strictly() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    let good = serde_json::to_string(&s.create).unwrap();
    let post = |body: String| {
        let (app, token) = (h.app.clone(), d.access.clone());
        async move { call(&app, "POST", route::SHARES, &json_headers(Some(&token)), body.into_bytes()).await }
    };
    // A duplicate key, at the top level and inside the header, is refused even when both values are valid.
    let dup_top = good.replacen("\"read_once\":true", "\"read_once\":true,\"read_once\":false", 1);
    let dup_nested = good.replacen("\"v\":1", "\"v\":1,\"v\":1", 1);
    let unknown = good.replacen('{', "{\"extra\":1,", 1);
    for (name, body) in
        [("duplicate key", dup_top), ("duplicate nested key", dup_nested), ("unknown field", unknown), ("trailing text", format!("{good} x"))]
    {
        let res = post(body).await;
        assert_eq!((res.status, res.error().as_str()), (StatusCode::BAD_REQUEST, "invalid_request"), "{name}");
    }
    assert!(list(&h, &d).await.json()["shares"].as_array().unwrap().is_empty(), "nothing was created");
    assert_eq!(post(good).await.status, StatusCode::CREATED);
}

/// Hostile inputs: none may change state, and each gets a share-v1 error.
#[tokio::test]
async fn hostile_requests_are_refused_and_change_nothing() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    create(&h, &d, &s).await;
    let part = route::part(&s.id, 1, 0);
    let bytes = s.parts[1][0].clone();
    let ok_headers = put_headers(&d.access, bytes.len());

    let with = |name: &str, value: String| -> Vec<(&'static str, String)> {
        let mut v: Vec<_> = ok_headers.iter().filter(|(k, _)| *k != name).cloned().collect();
        if !value.is_empty() {
            v.push((
                if name == "authorization" {
                    "authorization"
                } else if name == "content-type" {
                    "content-type"
                } else {
                    "content-length"
                },
                value,
            ));
        }
        v
    };
    let mut cases: Vec<(&str, Vec<(&str, String)>, Vec<u8>, &str)> = vec![
        ("no token", with("authorization", String::new()), bytes.clone(), "unauthorized"),
        ("wrong scheme", with("authorization", format!("Basic {}", d.access)), bytes.clone(), "unauthorized"),
        ("lower-case scheme", with("authorization", format!("bearer {}", d.access)), bytes.clone(), "unauthorized"),
        ("extra text", with("authorization", format!("Bearer {} x", d.access)), bytes.clone(), "unauthorized"),
        ("short token", with("authorization", "Bearer abc".into()), bytes.clone(), "unauthorized"),
        ("unknown token", with("authorization", format!("Bearer {}", "A".repeat(43))), bytes.clone(), "unauthorized"),
        ("the refresh token", with("authorization", format!("Bearer {}", d.refresh)), bytes.clone(), "unauthorized"),
        ("wrong content type", with("content-type", "text/plain".into()), bytes.clone(), "invalid_request"),
        ("no content type", with("content-type", String::new()), bytes.clone(), "invalid_request"),
        ("bad content length", with("content-length", "abc".into()), bytes.clone(), "invalid_request"),
        ("a huge declared length", with("content-length", "99999999999".into()), bytes.clone(), "too_large"),
        ("truncated body", with("content-length", String::new()), bytes[..bytes.len() - 1].to_vec(), "invalid_request"),
        ("oversized body", with("content-length", String::new()), [bytes.clone(), vec![0; 1]].concat(), "too_large"),
        ("empty body", with("content-length", String::new()), Vec::new(), "invalid_request"),
    ];
    let two_headers = {
        let mut v = ok_headers.clone();
        v.push(("authorization", format!("Bearer {}", d.access)));
        v
    };
    cases.push(("two Authorization headers", two_headers, bytes.clone(), "unauthorized"));
    for (name, headers, body, want) in cases {
        let res = call(&h.app, "PUT", &part, &headers, body).await;
        assert_eq!(res.error(), want, "{name}");
        assert!(res.status.is_client_error(), "{name}");
    }

    for (name, path) in [
        ("short share id", "/api/v1/shares/abc/commit".to_owned()),
        ("non-numeric part", format!("/api/v1/shares/{}/objects/1/parts/x", s.id.encode())),
    ] {
        let method = if path.ends_with("commit") { "POST" } else { "PUT" };
        let headers = if method == "POST" { json_headers(Some(&d.access)) } else { put_headers(&d.access, 1) };
        let res = call(&h.app, method, &path, &headers, if method == "POST" { b"{}".to_vec() } else { vec![0] }).await;
        assert_eq!(res.error(), "invalid_request", "{name}");
    }

    // JSON bodies: not UTF-8, too large, empty, wrong type, wrong content type.
    for (name, body, want) in [
        ("not UTF-8", vec![0xff, 0xfe, b'{', b'}'], "invalid_request"),
        ("empty", Vec::new(), "invalid_request"),
        ("an array", b"[]".to_vec(), "invalid_request"),
        ("over 64 KiB", vec![b' '; 70_000], "too_large"),
    ] {
        let res = call(&h.app, "POST", route::SHARES, &json_headers(Some(&d.access)), body).await;
        assert_eq!(res.error(), want, "{name}");
    }
    let plain = call(
        &h.app,
        "POST",
        route::SHARES,
        &[("authorization", format!("Bearer {}", d.access)), ("content-type", "text/plain".into())],
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(plain.error(), "invalid_request");

    let unknown_route = call(&h.app, "GET", "/nothing/here", &[], Vec::new()).await;
    assert_eq!((unknown_route.status, unknown_route.error().as_str()), (StatusCode::NOT_FOUND, "not_found"));
    let wrong_method = call(&h.app, "PATCH", route::SHARES, &bearer(&d.access), Vec::new()).await;
    assert_eq!((wrong_method.status, wrong_method.error().as_str()), (StatusCode::NOT_FOUND, "not_found"));

    // Nothing above changed the share: it is still empty, and the right upload still works.
    assert!(blob_files(&h).is_empty(), "hostile uploads leave no files: {:?}", blob_files(&h));
    let shares = list(&h, &d).await.json();
    assert_eq!(shares["shares"].as_array().unwrap().len(), 1);
    assert_eq!(shares["shares"][0]["state"], "uploading");
    upload_all(&h, &d, &s).await;
    assert_eq!(commit(&h, &d, &s).await.status, StatusCode::OK);
}

#[tokio::test]
async fn every_response_carries_the_no_cache_headers() {
    let h = harness();
    let d = new_device(&h).await;
    for res in [
        h.app.clone().oneshot(Request::builder().uri("/nothing").body(Body::empty()).unwrap()).await.unwrap(),
        h.app
            .clone()
            .oneshot(Request::builder().uri(route::SHARES).header("authorization", format!("Bearer {}", d.access)).body(Body::empty()).unwrap())
            .await
            .unwrap(),
    ] {
        let headers = res.headers();
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert!(headers.get("access-control-allow-origin").is_none(), "no CORS headers");
    }
}

#[tokio::test]
async fn sender_events_are_kept_without_content() {
    let h = harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    create(&h, &d, &s).await;
    upload_all(&h, &d, &s).await;
    commit(&h, &d, &s).await;
    delete(&h, &d, &s).await;
    assert_eq!(event_kinds(&h), ["enrolled", "share_created", "share_committed", "share_deleted"]);
    for e in h.store.events(None, None).unwrap() {
        assert!(e.client_ip.is_none());
        assert!(!e.detail_json.contains("f0.bin"), "no file names in events");
    }
}
