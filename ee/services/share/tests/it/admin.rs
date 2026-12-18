//! `share-server admin` (spec §6.10, §6.11): the commands work on the service's database file,
//! and audit retention deletes only old audit rows.

use super::*;
use linchpin_share_server::cli::{AdminCommand, Format, parse_admin, run_admin};
use std::os::fd::AsRawFd;

/// A service on a database file, and an admin store on the same file.
fn file_harness() -> (Harness, Store, std::path::PathBuf) {
    logging::init();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("share.sqlite");
    let clock = ManualClock::new(T0);
    let store = Store::open(&db, &dir.path().join("blobs"), Arc::new(clock.clone()), Limits::default())
        .unwrap()
        .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(), Default::default())
        .unwrap();
    store.provision_free_plan("3f2504e0-4f89-41d3-9a0c-0305e82c3301").unwrap();
    let admin = Store::open_database(&db, Arc::new(clock.clone())).unwrap();
    (Harness { app: router_with(store.clone(), Network::default()), store, clock, dir }, admin, db)
}

/// Parses and runs one admin command line; returns its output.
fn admin(store: &Store, db: &std::path::Path, words: &[&str]) -> Result<String, String> {
    let mut args = vec!["--db".to_owned(), db.display().to_string()];
    args.extend(words.iter().map(|w| (*w).to_owned()));
    let (_, command) = parse_admin(&args)?;
    let mut out = Vec::new();
    run_admin(store, &command, &mut out)?;
    Ok(String::from_utf8(out).unwrap())
}

/// Reopens the service store on the harness's database file, so it reads the stored limits.
fn reopen(h: Harness, db: &std::path::Path) -> Harness {
    let Harness { clock, dir, .. } = h;
    let store = Store::open(db, &dir.path().join("blobs"), Arc::new(clock.clone()), Limits::default())
        .unwrap()
        .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(), Default::default())
        .unwrap();
    Harness { app: router_with(store.clone(), Network::default()), store, clock, dir }
}

/// A `cat` child gives a real writable pipe: the parent holds the write end (child stdin) and
/// reads the copied code back from the child stdout. Linux only: `--secret-fd` is Linux-only.
#[cfg(target_os = "linux")]
fn secret_pipe() -> (std::process::Child, std::process::ChildStdin, std::process::ChildStdout) {
    let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let writer = child.stdin.take().unwrap();
    let reader = child.stdout.take().unwrap();
    (child, writer, reader)
}

/// Sender and device commands, portable: they need no secret pipe.
#[tokio::test]
async fn admin_commands_manage_senders_and_devices() {
    let (_h, store, db) = file_harness();
    let sender = admin(&store, &db, &["sender", "add", "--name", "Test Sender", "--email", "sender@example.test"]).unwrap().trim().to_owned();
    assert!(admin(&store, &db, &["devices", "--sender", &sender]).unwrap().is_empty());
    assert!(admin(&store, &db, &["devices", "--sender", "snd_unknown"]).unwrap().is_empty());
    assert!(admin(&store, &db, &["revoke-device", "dev_unknown"]).is_err());
    assert!(admin(&store, &db, &["enrol", "--sender", &sender]).is_err(), "enrol refuses to run without --secret-fd");
    admin(&store, &db, &["sender", "disable", &sender]).unwrap();
}

/// Enrol, device list, revoke, and disabled-sender refusal over a real pipe. Linux only.
#[tokio::test]
#[cfg(target_os = "linux")]
async fn enrol_issues_a_code_that_enrols_and_revokes_through_the_service() {
    let (h, store, db) = file_harness();
    let sender = admin(&store, &db, &["sender", "add", "--name", "Test Sender", "--email", "sender@example.test"]).unwrap().trim().to_owned();
    let (mut child, writer, mut code_pipe) = secret_pipe();
    let fd = writer.as_raw_fd().to_string();
    let enrol = admin(&store, &db, &["enrol", "--sender", &sender, "--secret-fd", &fd]).unwrap();
    assert!(enrol.starts_with(&format!("issued {sender}\nexpires ")));
    drop(writer);
    let mut code_line = String::new();
    std::io::Read::read_to_string(&mut code_pipe, &mut code_line).unwrap();
    let _ = child.wait();
    let code = code_line.trim();

    let res = post_json(&h.app, route::ENROL, None, &json!({"code": code, "device_name": "Test laptop"})).await;
    assert_eq!(res.status, StatusCode::CREATED, "the printed code enrols a device in the running service");
    let device = res.json();
    let device_id = device["device_id"].as_str().unwrap();

    let devices: Vec<Value> =
        admin(&store, &db, &["devices", "--sender", &sender]).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["device_id"], device_id);
    assert_eq!(devices[0]["revoked_at"], Value::Null);

    admin(&store, &db, &["revoke-device", device_id]).unwrap();
    assert_eq!(refresh(&h, device["refresh_token"].as_str().unwrap()).await.error(), "device_revoked");

    // A disabled sender gets no code. The pipe is valid, so the store refusal is what fails here.
    admin(&store, &db, &["sender", "disable", &sender]).unwrap();
    let (_child, writer, _reader) = secret_pipe();
    let fd = writer.as_raw_fd().to_string();
    assert_eq!(admin(&store, &db, &["enrol", "--sender", &sender, "--secret-fd", &fd]).unwrap_err(), "not found");
}

#[tokio::test]
async fn the_audit_exports_as_json_lines_or_csv_and_filters() {
    let (h, store, db) = file_harness();
    let d = new_device(&h).await;
    let other = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;
    h.clock.advance(3600);
    let later = linchpin_share_workflow::wire::Timestamp::from_unix(h.store.now()).unwrap().to_string();
    refresh(&h, &d.refresh).await;

    let all: Vec<Value> = admin(&store, &db, &["events"]).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let kinds: Vec<&str> = all.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["enrolled", "enrolled", "share_created", "share_committed", "refreshed"]);
    assert!(all.iter().all(|e| e["detail"].is_object()), "details are JSON, not text");

    let mine = admin(&store, &db, &["events", "--sender", &d.sender]).unwrap();
    assert!(mine.lines().count() < all.len() && !mine.contains(&other.device_id), "--sender keeps one sender's events");
    let recent = admin(&store, &db, &["events", "--since", &later]).unwrap();
    assert_eq!(recent.lines().count(), 1, "--since keeps later events");

    let csv = admin(&store, &db, &["events", "--format", "csv"]).unwrap();
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("id,at,kind,sender_id,device_id,share_id,client_ip,detail"));
    assert_eq!(rows.count(), all.len());
    assert!(csv.lines().skip(1).all(|row| row.split(',').count() == 8), "eight fields a row");
}

#[tokio::test]
async fn the_audit_export_streams_rows_in_order_and_stops_on_a_write_error() {
    let h = harness();
    let d = new_device(&h).await;
    publish(&h, &d, &Sample::small()).await;
    let all = h.store.events(None, None).unwrap();
    assert!(all.len() > 1, "the test needs several rows");

    let mut streamed = Vec::new();
    h.store
        .for_each_event(None, None, |row| {
            streamed.push(row.clone());
            Ok::<(), linchpin_share_server::ApiError>(())
        })
        .unwrap();
    assert_eq!(streamed, all, "the stream gives the same rows in the same order");

    // A write error stops the export at the row that failed.
    let mut calls = 0;
    let stopped = h.store.for_each_event(None, None, |_| {
        calls += 1;
        Err(linchpin_share_server::ApiError(linchpin_share_workflow::wire::ErrorCode::ServiceUnavailable))
    });
    assert!(stopped.is_err());
    assert_eq!(calls, 1);
}

#[tokio::test]
async fn retention_deletes_only_old_audit_rows() {
    let (h, store, db) = file_harness();
    assert_eq!(admin(&store, &db, &["retention", "show"]).unwrap().trim(), "retention 365 days");
    for bad in ["0", "36501", "-1", "x"] {
        assert!(admin(&store, &db, &["retention", "set", bad]).is_err(), "{bad}");
    }
    admin(&store, &db, &["retention", "set", "1"]).unwrap();
    let d = new_device(&h).await;
    let s = Sample::new(&[10]);
    publish(&h, &d, &s).await;

    h.clock.advance(2 * 86_400);
    h.store.sweep().unwrap();
    let kinds = event_kinds(&h);
    assert!(!kinds.contains(&"enrolled".to_owned()), "old rows without a live share go");
    assert!(kinds.contains(&"share_created".to_owned()), "rows of a share that has not expired stay");
    let d = renew(&h, &d).await;
    let shares = list(&h, &d).await.json();
    assert_eq!(shares["shares"][0]["state"], "ready", "retention deletes audit rows only");
    assert_eq!(list(&h, &d).await.status, StatusCode::OK, "devices keep working");

    // Retention never frees a purged share ID for reuse (spec §6.3).
    let gone = Sample::new(&[10]);
    publish(&h, &d, &gone).await;
    assert_eq!(delete(&h, &d, &gone).await.status, StatusCode::NO_CONTENT);
    h.clock.advance(3 * 86_400);
    h.store.sweep().unwrap();
    let d = renew(&h, &d).await;
    let again = create(&h, &d, &gone).await;
    assert_eq!((again.status, again.error().as_str()), (StatusCode::CONFLICT, "conflict"));
}

#[test]
fn admin_command_lines_are_checked() {
    let parse = |words: &[&str]| parse_admin(&words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>());
    assert_eq!(parse(&["--help"]).unwrap().1, AdminCommand::Help);
    assert_eq!(
        parse(&["--db", "d.sqlite", "events", "--format", "csv"]).unwrap().1,
        AdminCommand::Events { since: None, sender: None, format: Format::Csv }
    );
    assert_eq!(
        parse(&["--db", "d.sqlite", "limits", "set", "max_wrong_attempts", "3"]).unwrap().1,
        AdminCommand::LimitsSet { name: "max_wrong_attempts".into(), value: 3 }
    );
    for bad in [
        &["sender", "add", "--name", "N"][..],
        &["--db"],
        &["--db", "d.sqlite"],
        &["--db", "d.sqlite", "nothing"],
        &["--db", "d.sqlite", "events", "--format", "xml"],
        &["--db", "d.sqlite", "events", "--since", "2026-12-13T10:00:00+01:00"],
        &["--db", "d.sqlite", "events", "--sender", "a", "--sender", "b"],
        &["--db", "d.sqlite", "devices", "--sender"],
        &["--db", "d.sqlite", "revoke-device"],
        &["--db", "d.sqlite", "revoke-device", "a", "b"],
        &["--db", "d.sqlite", "sender", "add", "--name", "N"],
        &["--db", "d.sqlite", "retention", "show", "extra"],
        &["--db", "d.sqlite", "limits", "show", "extra"],
        &["--db", "d.sqlite", "limits", "set", "max_wrong_attempts"],
        &["--db", "d.sqlite", "limits", "set", "max_wrong_attempts", "-1"],
        &["--db", "d.sqlite", "limits", "set", "max_wrong_attempts", "x"],
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
#[cfg(target_os = "linux")]
fn enrol_writes_the_code_only_to_the_secret_pipe() {
    use std::io::Read as _;
    let (mut child, writer, mut pipe) = secret_pipe();
    let fd = writer.as_raw_fd().to_string();
    let (_h, store, db) = file_harness();
    let sender = admin(&store, &db, &["sender", "add", "--name", "Synthetic", "--email", "s@example.test"]).unwrap().trim().to_owned();

    let out = admin(&store, &db, &["enrol", "--sender", &sender, "--secret-fd", &fd]).unwrap();
    assert!(out.starts_with("issued") && out.contains("expires "), "stdout must carry only the confirmation: {out}");

    drop(writer);
    let mut code = String::new();
    pipe.read_to_string(&mut code).unwrap();
    let _ = child.wait();
    assert_eq!(code.lines().count(), 1, "one code line through the pipe: {code:?}");
    assert!(code.trim().len() > 8, "a real enrolment code arrived: {code:?}");

    // A regular file is refused before any code row exists, with a fixed error.
    let file = tempfile::NamedTempFile::new().unwrap();
    let err = admin(&store, &db, &["enrol", "--sender", &sender, "--secret-fd", &file.as_raw_fd().to_string()]).unwrap_err();
    assert_eq!(err, "the secret descriptor must be a pipe");
}

#[tokio::test]
async fn limits_show_lists_the_changeable_limits() {
    let (_h, store, db) = file_harness();
    let defaults = Limits::default();
    let expected = [
        ("max_expiry_secs", defaults.max_expiry_secs),
        ("max_share_bytes", defaults.max_share_bytes),
        ("max_wrong_attempts", u64::from(defaults.max_wrong_attempts)),
        ("public_requests_per_minute", u64::from(defaults.public_requests_per_minute)),
    ];
    let out = admin(&store, &db, &["limits", "show"]).unwrap();
    let shown: Vec<(&str, u64)> = out
        .lines()
        .map(|line| {
            let (name, value) = line.split_once(' ').unwrap();
            (name, value.parse().unwrap())
        })
        .collect();
    assert_eq!(shown, expected.to_vec());
}

#[tokio::test]
async fn a_lowered_limit_reaches_a_running_service_at_the_next_sweep() {
    let (h, store, db) = file_harness();
    let d = new_device(&h).await;
    let s = Sample::small();
    publish(&h, &d, &s).await;
    let wrong = json!({"link_proof": s.create.link_proof, "open_proof": "A".repeat(43)});
    let remaining = |res: Reply| res.json()["attempts_remaining"].as_u64().unwrap();

    let before = remaining(post_json(&h.app, &route::claim(&s.id), None, &wrong).await);
    admin(&store, &db, &["limits", "set", "max_wrong_attempts", "2"]).unwrap();
    let unswept = remaining(post_json(&h.app, &route::claim(&s.id), None, &wrong).await);
    assert!(unswept > 0, "until the sweep, the running service keeps its old limit");
    assert_eq!(before - unswept, 1);

    h.store.sweep().unwrap();
    let swept = remaining(post_json(&h.app, &route::claim(&s.id), None, &wrong).await);
    assert_eq!(swept, 0, "after the sweep, the next wrong password reaches the lowered limit");
    let right = json!({"link_proof": s.create.link_proof, "open_proof": s.create.open_proof});
    assert_eq!(post_json(&h.app, &route::claim(&s.id), None, &right).await.error(), "not_available", "the share is locked");
    assert_eq!(list(&h, &d).await.json()["shares"][0]["state"], "locked");
}

#[tokio::test]
async fn a_lowered_limit_applies_to_a_service_store_opened_after() {
    let (h, store, db) = file_harness();
    admin(&store, &db, &["limits", "set", "max_wrong_attempts", "3"]).unwrap();
    admin(&store, &db, &["limits", "set", "max_expiry_secs", "86400"]).unwrap();
    let h = reopen(h, &db);
    let d = new_device(&h).await;

    // The third wrong password locks the share.
    let mut s = Sample::small();
    s.create.expires_in_secs = 86_400;
    publish(&h, &d, &s).await;
    let wrong = "A".repeat(43);
    for attempt in 1..=3 {
        let res = post_json(&h.app, &route::claim(&s.id), None, &json!({"link_proof": s.create.link_proof, "open_proof": wrong})).await;
        assert_eq!(res.error(), "wrong_proof");
        if attempt == 3 {
            assert_eq!(res.json()["attempts_remaining"], 0);
        }
    }
    let right = json!({"link_proof": s.create.link_proof, "open_proof": s.create.open_proof});
    assert_eq!(post_json(&h.app, &route::claim(&s.id), None, &right).await.error(), "not_available", "the share is locked");
    assert_eq!(list(&h, &d).await.json()["shares"][0]["state"], "locked");

    // A 7-day expiry is refused; the lowered 1-day expiry is allowed.
    let week = CreateShareRequest { expires_in_secs: 604_800, ..Sample::small().create };
    let refused = post_json(&h.app, route::SHARES, Some(&d.access), &serde_json::to_value(&week).unwrap()).await;
    assert_eq!(refused.error(), "invalid_request");
    let day = CreateShareRequest { expires_in_secs: 86_400, ..Sample::small().create };
    assert_eq!(post_json(&h.app, route::SHARES, Some(&d.access), &serde_json::to_value(&day).unwrap()).await.status, StatusCode::CREATED);
}

#[tokio::test]
async fn limits_refuse_bad_values_and_change_nothing() {
    let (_h, store, db) = file_harness();
    let before = admin(&store, &db, &["limits", "show"]).unwrap();
    let over_share = (Limits::default().max_share_bytes + 1).to_string();
    let cases = [
        ("max_expiry_secs", "2592001".to_owned()),
        ("max_expiry_secs", "7200".to_owned()),
        ("max_expiry_secs", "0".to_owned()),
        ("max_share_bytes", over_share),
        ("max_share_bytes", "0".to_owned()),
        ("max_wrong_attempts", "101".to_owned()),
        ("max_wrong_attempts", "0".to_owned()),
        ("public_requests_per_minute", "100001".to_owned()),
        ("public_requests_per_minute", "0".to_owned()),
        ("max_uncommitted_shares", "1".to_owned()),
        ("bogus", "1".to_owned()),
        ("max_expiry_secs", "not-a-number".to_owned()),
    ];
    for (name, value) in cases {
        assert!(admin(&store, &db, &["limits", "set", name, value.as_str()]).is_err(), "{name} {value}");
    }
    assert_eq!(admin(&store, &db, &["limits", "show"]).unwrap(), before, "nothing changed");
}

#[test]
fn sender_list_pages_without_disclosing_email() {
    let (_h, store, db) = file_harness();
    let mut expected: Vec<_> =
        (0..110).map(|index| store.add_sender(&format!("Synthetic sender {index}"), "omitted@example.test").unwrap()).collect();
    expected.sort();
    let disabled = expected.last().unwrap();
    store.disable_sender(disabled).unwrap();

    let first: Value = serde_json::from_str(&admin(&store, &db, &["sender", "list"]).unwrap()).unwrap();
    let cursor = first["next_after"].as_str().expect("more results should be available");
    let second: Value = serde_json::from_str(&admin(&store, &db, &["sender", "list", "--after", cursor]).unwrap()).unwrap();
    assert!(second["next_after"].is_null());
    let senders: Vec<_> = first["senders"].as_array().unwrap().iter().chain(second["senders"].as_array().unwrap()).collect();
    assert_eq!(senders.iter().map(|sender| sender["sender_id"].as_str().unwrap()).collect::<Vec<_>>(), expected);
    let last = senders.last().unwrap();
    assert!(last["disabled_at"].is_i64());
    assert!(!last["display_name"].as_str().unwrap().is_empty());
    assert!(senders.iter().all(|sender| sender.get("email").is_none()));
}

#[test]
fn sender_list_does_not_disclose_linked_auth_identity() {
    let (_h, store, db) = file_harness();
    let linked = store.add_linked_sender("lpa_synthetic", "usr_synthetic", "Linked sender").unwrap();

    let page: Value = serde_json::from_str(&admin(&store, &db, &["sender", "list"]).unwrap()).unwrap();
    let sender = page["senders"].as_array().and_then(|senders| senders.iter().find(|sender| sender["sender_id"] == linked)).unwrap();
    assert!(sender.get("auth_user_id").is_none(), "the host CLI must not disclose Auth identity");
}
