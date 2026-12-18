//! Device credentials (spec §7).

use super::*;

#[tokio::test]
async fn an_enrolment_code_works_once_and_expires() {
    let h = harness();
    let sender = h.store.add_sender("Test Sender", "sender@example.test").unwrap();
    let code = h.store.create_enrol_code(&sender).unwrap().code;
    let body = json!({"code": code, "device_name": "A"});
    assert_eq!(post_json(&h.app, route::ENROL, None, &body).await.status, StatusCode::CREATED);
    let again = post_json(&h.app, route::ENROL, None, &body).await;
    assert_eq!((again.status, again.error().as_str()), (StatusCode::UNAUTHORIZED, "unauthorized"));

    // Typed by a person: lower case, spaces for hyphens.
    let typed = h.store.create_enrol_code(&sender).unwrap().code.to_lowercase().replace('-', " ");
    assert_eq!(post_json(&h.app, route::ENROL, None, &json!({"code": typed, "device_name": "B"})).await.status, StatusCode::CREATED);

    let late = h.store.create_enrol_code(&sender).unwrap();
    h.clock.advance(late.expires_at - T0 + 1);
    assert_eq!(post_json(&h.app, route::ENROL, None, &json!({"code": late.code, "device_name": "C"})).await.status, StatusCode::UNAUTHORIZED);

    let wrong = post_json(&h.app, route::ENROL, None, &json!({"code": "AAAA-AAAA-AAAA-AAAA-AAAA-AA", "device_name": "D"})).await;
    assert_eq!(wrong.error(), "unauthorized");
}

#[tokio::test]
async fn access_tokens_expire_and_a_refresh_gives_a_working_pair() {
    let h = harness();
    let d = new_device(&h).await;
    assert_eq!(list(&h, &d).await.status, StatusCode::OK);
    h.clock.advance(901);
    assert_eq!(list(&h, &d).await.error(), "unauthorized", "an access token lives 15 minutes");
    let res = refresh(&h, &d.refresh).await;
    assert_eq!(res.status, StatusCode::OK);
    let fresh = Device { access: res.json()["access_token"].as_str().unwrap().to_owned(), ..d.clone() };
    assert_eq!(list(&h, &fresh).await.status, StatusCode::OK);
}

#[tokio::test]
async fn the_refresh_chain_ends_at_ninety_days() {
    let h = harness();
    let mut d = new_device(&h).await;
    // A refresh token lives 30 days and each refresh renews it, so the chain would run for ever
    // without the family limit.
    for _ in 0..10 {
        h.clock.advance(11 * 86_400);
        let res = refresh(&h, &d.refresh).await;
        if res.status != StatusCode::OK {
            assert_eq!(res.error(), "unauthorized");
            return;
        }
        d.refresh = res.json()["refresh_token"].as_str().unwrap().to_owned();
    }
    panic!("the token family never ended");
}

#[tokio::test]
async fn concurrent_refreshes_inside_the_grace_window_keep_the_device() {
    let h = harness();
    let d = new_device(&h).await;
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let (app, token) = (h.app.clone(), d.refresh.clone());
            tokio::spawn(async move { post_json(&app, route::REFRESH, None, &json!({"refresh_token": token})).await })
        })
        .collect();
    let mut pairs = Vec::new();
    for t in tasks {
        let res = t.await.unwrap();
        assert_eq!(res.status, StatusCode::OK, "{}", res.error());
        let b = res.json();
        pairs.push((b["access_token"].clone(), b["refresh_token"].clone()));
    }
    assert!(pairs.windows(2).all(|w| w[0] == w[1]), "every caller gets the same successor pair");
    let fresh = Device { access: pairs[0].0.as_str().unwrap().to_owned(), refresh: pairs[0].1.as_str().unwrap().to_owned(), ..d.clone() };
    assert_eq!(list(&h, &fresh).await.status, StatusCode::OK);
    assert_eq!(refresh(&h, &fresh.refresh).await.status, StatusCode::OK, "the successor rotates on");
    assert!(h.store.devices(None).unwrap().iter().all(|x| x.revoked_at.is_none()));
}

#[tokio::test]
async fn reuse_after_the_grace_window_revokes_the_device() {
    let h = harness();
    let d = new_device(&h).await;
    let first = refresh(&h, &d.refresh).await.json();
    h.clock.advance(31);
    let reuse = refresh(&h, &d.refresh).await;
    assert_eq!((reuse.status, reuse.error().as_str()), (StatusCode::UNAUTHORIZED, "device_revoked"));
    // The whole device is out: the newer tokens stop working too.
    let newer = Device { access: first["access_token"].as_str().unwrap().to_owned(), ..d.clone() };
    assert_eq!(list(&h, &newer).await.error(), "device_revoked");
    assert_eq!(refresh(&h, first["refresh_token"].as_str().unwrap()).await.error(), "device_revoked");
    let kinds = event_kinds(&h);
    assert!(kinds.contains(&"token_reuse".to_owned()) && kinds.contains(&"device_revoked".to_owned()), "{kinds:?}");
}

#[tokio::test]
async fn reuse_once_the_successor_was_used_revokes_the_device_even_inside_the_window() {
    let h = harness();
    let d = new_device(&h).await;
    let first = refresh(&h, &d.refresh).await.json();
    assert_eq!(refresh(&h, first["refresh_token"].as_str().unwrap()).await.status, StatusCode::OK);
    assert_eq!(refresh(&h, &d.refresh).await.error(), "device_revoked");
}

#[tokio::test]
async fn the_sealed_successor_is_gone_after_the_window_and_opens_only_for_the_old_token() {
    let h = harness();
    let d = new_device(&h).await;
    let other = new_device(&h).await;
    refresh(&h, &d.refresh).await;
    // Another device's token cannot read this device's pair, and a wrong token is just unknown.
    assert_eq!(refresh(&h, &other.access).await.error(), "unauthorized");
    h.clock.advance(31);
    h.store.purge_grace_keys().unwrap();
    assert_eq!(refresh(&h, &d.refresh).await.error(), "device_revoked");
}

#[tokio::test]
async fn a_revoked_device_and_a_disabled_sender_are_refused_everywhere() {
    let h = harness();
    let (a, b) = (new_device(&h).await, new_device(&h).await);
    assert_eq!(list(&h, &a).await.status, StatusCode::OK);

    h.store.revoke_device(&a.device_id).unwrap();
    assert_eq!(list(&h, &a).await.error(), "device_revoked");
    assert_eq!(create(&h, &a, &Sample::small()).await.error(), "device_revoked");
    assert_eq!(refresh(&h, &a.refresh).await.error(), "device_revoked");

    h.store.disable_sender(&b.sender).unwrap();
    let res = list(&h, &b).await;
    assert_eq!((res.status, res.error().as_str()), (StatusCode::UNAUTHORIZED, "device_revoked"));
    assert_eq!(refresh(&h, &b.refresh).await.error(), "device_revoked");
    let code_for_disabled = h.store.create_enrol_code(&b.sender);
    assert!(code_for_disabled.is_err(), "no new code for a disabled sender");
}

#[tokio::test]
async fn a_code_made_before_the_sender_was_disabled_does_not_enrol() {
    let h = harness();
    let sender = h.store.add_sender("Test Sender", "sender@example.test").unwrap();
    let code = h.store.create_enrol_code(&sender).unwrap().code;
    h.store.disable_sender(&sender).unwrap();
    assert_eq!(post_json(&h.app, route::ENROL, None, &json!({"code": code, "device_name": "A"})).await.error(), "unauthorized");
}

#[tokio::test]
async fn credential_events_are_recorded_without_secrets() {
    let h = harness();
    let d = new_device(&h).await;
    refresh(&h, &d.refresh).await;
    let events = h.store.events(None, Some(&d.sender)).unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["enrolled", "refreshed"]);
    assert!(events.iter().all(|e| e.client_ip.is_none()), "only claim and completion events carry an IP address");
}
