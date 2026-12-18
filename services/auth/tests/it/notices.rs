//! #183 mail transport and notice worker tests: synthetic identities, temporary
//! storage, injected time and a fake in-process sink. The real executable path
//! is exercised only against stub shell-script fixtures, never live mail.

use super::*;
use linchpin_auth_server::mail::{self, FakeSink, MailError, MailTransport, SENDMAIL_TIMEOUT, SendmailTransport};
use linchpin_auth_server::store::notice::{DeliveryReport, NoticeWorker};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A harness like challenge.rs's, with the clock handle the retry timing needs.
struct NoticeHarness {
    _dir: tempfile::TempDir,
    data: std::path::PathBuf,
    store: Store,
    clock: Arc<ManualClock>,
}

fn notice_harness() -> NoticeHarness {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let store = Store::open(&data, clock.clone()).unwrap();
    NoticeHarness { _dir: dir, data, store, clock }
}

/// Bootstraps the admin, starts a login and verifies the code, which queues
/// the new-session notice. Returns the transient code value.
fn queue_notice(h: &mut NoticeHarness, peer_host: u8) -> String {
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    let started = h.store.start_login("ada@example.invalid", IpAddr::from([10, 0, 0, peer_host])).unwrap();
    let code = started.code.clone().unwrap();
    h.store.verify_code(&started.transaction_id, &started.csrf_token, &code).unwrap();
    code
}

fn raw(data: &Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    conn
}

fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// A sink that parks in `deliver` until released, to hold a delivery open
/// while the test proves the database stays usable.
struct ParkedSink {
    entered: Arc<AtomicBool>,
    /// `Mutex` gives the channel receiver the `Sync` the transport trait needs.
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    recipients: std::sync::Mutex<Vec<String>>,
}

impl MailTransport for ParkedSink {
    fn deliver(&self, recipient: &str, _message: &str) -> Result<(), MailError> {
        self.entered.store(true, Ordering::SeqCst);
        self.release.lock().unwrap().recv().unwrap();
        self.recipients.lock().unwrap().push(recipient.to_string());
        Ok(())
    }
}

/// Writes an executable stub shell script; the fixture, not a live mailer.
fn stub(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Quotes a path for interpolation into a stub script body.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display())
}

fn wait_until(entered: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !entered.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "sink never entered delivery");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Polls until the given pid is gone (killed and reaped), then returns. Reads
/// `/proc`, so on a platform without it the check passes trivially: the
/// timeout outcome and elapsed-time assertions are the portable part.
fn wait_gone(pid: u32) {
    let proc_entry = PathBuf::from(format!("/proc/{pid}"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while proc_entry.exists() {
        assert!(Instant::now() < deadline, "timed-out child was not reaped");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn worker_delivers_due_notice_once_and_marks_success() {
    let mut h = notice_harness();
    let code = queue_notice(&mut h, 1);
    // The queue carries no credentials: no notice column holds the code.
    let conn = raw(&h.data);
    let queued: String = conn
        .query_row("SELECT id || firm_id || user_id || event || created_at || attempts || deliver_after FROM notices", [], |row| row.get(0))
        .unwrap();
    assert!(!queued.contains(&code), "the login code must never enter the notice queue");
    drop(conn);

    // The worker delivers to the validated stored address, once.
    let sink = Arc::new(FakeSink::new());
    let mut worker = NoticeWorker::new(Store::open(&h.data, h.clock.clone()).unwrap(), sink.clone());
    assert_eq!(worker.run_due().unwrap(), DeliveryReport { delivered: 1, failed: 0 });
    let deliveries = sink.deliveries();
    assert_eq!(deliveries.len(), 1);
    let (recipient, message) = &deliveries[0];
    assert_eq!(recipient, "ada@example.invalid");
    assert!(!message.contains(&code), "a notice message never carries authenticating content");
    assert!(message.starts_with("To: ada@example.invalid\nSubject: New sign-in\nDate: "));
    assert!(message.contains("was recorded at"));
    // A second pass finds nothing due; the queue shows one delivered row.
    assert_eq!(worker.run_due().unwrap(), DeliveryReport::default());
    assert_eq!(sink.deliveries().len(), 1);
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM notices WHERE delivered = 1 AND attempts = 0"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'notice_delivery' AND outcome = 'succeeded'"), 1);
}

#[test]
fn failed_delivery_backs_off_then_completes() {
    let mut h = notice_harness();
    let code = queue_notice(&mut h, 1);
    let sink = Arc::new(FakeSink::failing(2, MailError::Failed));
    let mut worker = NoticeWorker::new(Store::open(&h.data, h.clock.clone()).unwrap(), sink.clone());
    // First pass: the failure is marked, not propagated.
    assert_eq!(worker.run_due().unwrap(), DeliveryReport { delivered: 0, failed: 1 });
    let conn = raw(&h.data);
    let (attempts, deliver_after): (i64, i64) =
        conn.query_row("SELECT attempts, deliver_after FROM notices", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!(attempts, 1);
    assert!((deliver_after - T0) >= 60 && (deliver_after - T0) <= 900, "first retry inside the bounded window");
    drop(conn);
    // Not yet due: the next pass picks up nothing.
    assert_eq!(worker.run_due().unwrap(), DeliveryReport::default());
    h.clock.advance(60);
    // Second failure: the delay grows, still inside the cap.
    assert_eq!(worker.run_due().unwrap(), DeliveryReport { delivered: 0, failed: 1 });
    let conn = raw(&h.data);
    let (attempts, deliver_after): (i64, i64) =
        conn.query_row("SELECT attempts, deliver_after FROM notices", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!(attempts, 2);
    assert!(deliver_after - T0 > 120, "later retries wait longer than the first");
    assert!(deliver_after - T0 <= 900, "the retry delay is capped");
    drop(conn);
    // After the second backoff the delivery completes; the audit log holds
    // both failures and the success, with fixed labels and no subject.
    h.clock.advance(120);
    assert_eq!(worker.run_due().unwrap(), DeliveryReport { delivered: 1, failed: 0 });
    assert_eq!(sink.deliveries().len(), 1);
    let conn = raw(&h.data);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM notices WHERE delivered = 1 AND attempts = 2"), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'notice_delivery' AND outcome = 'failed'"), 2);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM audit_events WHERE event = 'notice_delivery' AND outcome = 'succeeded'"), 1);
    let labels: String =
        conn.query_row("SELECT group_concat(event || outcome) FROM audit_events WHERE event = 'notice_delivery'", [], |row| row.get(0)).unwrap();
    assert!(!labels.contains("example.invalid") && !labels.contains(&code));
}

#[test]
fn slow_delivery_holds_no_database_lock() {
    let mut h = notice_harness();
    queue_notice(&mut h, 1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel::<()>(0);
    let sink =
        Arc::new(ParkedSink { entered: Arc::new(AtomicBool::new(false)), release: release_rx.into(), recipients: std::sync::Mutex::new(Vec::new()) });
    let worker = NoticeWorker::new(Store::open(&h.data, h.clock.clone()).unwrap(), sink.clone());
    let entered = Arc::clone(&sink.entered);
    let handle = std::thread::spawn(move || {
        let mut worker = worker;
        worker.run_due()
    });
    wait_until(&entered);
    // While the send is parked, an independent connection mutates the store:
    // nothing the worker holds blocks the serving path (SQLite stays free).
    let mut serving = Store::open(&h.data, h.clock.clone()).unwrap();
    serving.record_public_bind_override().unwrap();
    release_tx.send(()).unwrap();
    assert_eq!(handle.join().unwrap().unwrap(), DeliveryReport { delivered: 1, failed: 0 });
    assert_eq!(sink.recipients.lock().unwrap().last().map(String::as_str), Some("ada@example.invalid"));
}

#[test]
fn sendmail_stub_receives_fixed_argv_and_stdin_message() {
    let dir = temp_root();
    let argv_file = dir.path().join("argv.txt");
    let stdin_file = dir.path().join("stdin.txt");
    let script = stub(dir.path(), "record", &format!("printf '%s\\n' \"$@\" > {}\ncat > {}\nexit 0\n", quoted(&argv_file), quoted(&stdin_file)));
    let transport = SendmailTransport::new(script.to_str().unwrap(), SENDMAIL_TIMEOUT);
    let message = mail::login_code_message("ada@example.invalid", "12345678", T0).unwrap();
    transport.deliver("ada@example.invalid", &message).unwrap();
    // argv is exactly the one recipient — no shell, no flags, no sender override.
    let argv = std::fs::read_to_string(&argv_file).unwrap();
    assert_eq!(argv.split_whitespace().collect::<Vec<_>>(), vec!["ada@example.invalid"]);
    // The full message arrived on stdin, unmodified.
    assert_eq!(std::fs::read_to_string(&stdin_file).unwrap(), message);
    // The message format itself: validated recipient in the To line, the code
    // only in the body, fixed subject, RFC 2822 date.
    assert!(message.starts_with("To: ada@example.invalid\nSubject: Your sign-in code\nDate: "));
    assert!(message.ends_with("\nYour sign-in code is 12345678. It can be used once and expires in 10 minutes.\n"));
}

#[test]
fn sendmail_failure_is_reported_not_logged() {
    let dir = temp_root();
    let script = stub(dir.path(), "fail", "exit 3\n");
    let transport = SendmailTransport::new(script.to_str().unwrap(), SENDMAIL_TIMEOUT);
    assert_eq!(transport.deliver("ada@example.invalid", "To: ada@example.invalid\n\nhi\n"), Err(MailError::Failed));
    // A missing executable fails the same fixed way.
    let missing = SendmailTransport::new(dir.path().join("nope").to_str().unwrap(), SENDMAIL_TIMEOUT);
    assert_eq!(missing.deliver("ada@example.invalid", "To: ada@example.invalid\n\nhi\n"), Err(MailError::Failed));
}

#[test]
fn sendmail_timeout_kills_and_reaps_the_child() {
    let dir = temp_root();
    let pid_file = dir.path().join("pid.txt");
    let script = stub(dir.path(), "hang", &format!("echo $$ > {}\nexec sleep 30\n", quoted(&pid_file)));
    let transport = SendmailTransport::new(script.to_str().unwrap(), Duration::from_millis(500));
    let started = Instant::now();
    let outcome = transport.deliver("ada@example.invalid", "To: ada@example.invalid\n\nhi\n");
    assert_eq!(outcome, Err(MailError::Timeout));
    // The hard bound held: past the injected timeout, far below an unbounded hang.
    let elapsed = started.elapsed();
    assert!(elapsed >= Duration::from_millis(500) && elapsed < Duration::from_secs(5));
    // The child was killed and reaped, not left running or zombie.
    let pid: String = std::fs::read_to_string(&pid_file).unwrap().trim().to_string();
    wait_gone(pid.parse().unwrap());
}

/// Waits until `pid` is gone or a zombie. Linux-only: it reads `/proc`. Other
/// supported platforms keep the portable timeout and exit tests above and
/// below; descendant cleanup there is untested, a stated portability limit.
#[cfg(target_os = "linux")]
fn wait_dead_or_zombie(pid: u32, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => return,
            Ok(stat) if stat.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with('Z')) => return,
            Ok(_) => assert!(Instant::now() < deadline, "{what}"),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sendmail_timeout_kills_forked_descendants() {
    let dir = temp_root();
    let pid_file = dir.path().join("grandchild.txt");
    // The wrapper forks a background sleeper, records its pid and waits.
    // Killing only the direct child would leave the sleeper running.
    let script = stub(dir.path(), "fork", &format!("sleep 30 &\necho $! > {}\nwait\n", quoted(&pid_file)));
    let transport = SendmailTransport::new(script.to_str().unwrap(), Duration::from_millis(500));
    assert_eq!(transport.deliver("ada@example.invalid", "To: ada@example.invalid\n\nhi\n"), Err(MailError::Timeout));
    let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    wait_dead_or_zombie(pid, "forked descendant survived the timeout");
}

#[cfg(target_os = "linux")]
#[test]
fn sendmail_early_exit_zero_still_cleans_a_backgrounded_descendant() {
    let dir = temp_root();
    let pid_file = dir.path().join("background.txt");
    // A contract-violating wrapper backgrounds a sender and exits 0. The
    // acceptance (exit 0) is kept, and the leftover group member is killed.
    let script = stub(dir.path(), "bg", &format!("cat > /dev/null\nsleep 30 >/dev/null 2>&1 &\necho $! > {}\nexit 0\n", quoted(&pid_file)));
    let transport = SendmailTransport::new(script.to_str().unwrap(), SENDMAIL_TIMEOUT);
    assert_eq!(transport.deliver("ada@example.invalid", "To: ada@example.invalid\n\nhi\n"), Ok(()));
    let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    wait_dead_or_zombie(pid, "backgrounded descendant survived an exit-zero wrapper");
}

#[test]
fn sendmail_nonzero_exit_fails_even_with_clean_group() {
    let dir = temp_root();
    let script = stub(dir.path(), "reject", "cat > /dev/null\nexit 75\n");
    let transport = SendmailTransport::new(script.to_str().unwrap(), SENDMAIL_TIMEOUT);
    assert_eq!(transport.deliver("ada@example.invalid", "To: ada@example.invalid\n\nhi\n"), Err(MailError::Failed));
}

#[test]
fn recipients_cannot_inject_options_or_headers() {
    let dir = temp_root();
    let argv_file = dir.path().join("argv.txt");
    let script = stub(dir.path(), "record", &format!("printf '%s\\n' \"$@\" > {}\ncat > /dev/null\n", quoted(&argv_file)));
    let transport = SendmailTransport::new(script.to_str().unwrap(), SENDMAIL_TIMEOUT);
    // Mail-boundary policy: a plain single mailbox only. Options, header
    // injection, lists, groups, comments, angle and quoted forms, `%`/`!`
    // routing and malformed domains are all refused before the child runs.
    for recipient in [
        "-ada@example.invalid",
        "ada@example.invalid\nBcc: eve@example.invalid",
        "a a@example.invalid",
        "ada@example.invalid,root",
        "ada@example.invalid,root@example.invalid",
        "<ada@example.invalid>",
        "Ada <ada@example.invalid>",
        "ada@example.invalid;",
        "group:ada@example.invalid;",
        "ada(comment)@example.invalid",
        "\"ada\"@example.invalid",
        "ada\\@example.invalid",
        ":ada@example.invalid",
        "ada%example.invalid@example.invalid",
        "example.invalid!ada@example.invalid",
        "@example.invalid:ada@example.invalid",
        "ada@.",
        "ada@example..invalid",
        "ada@example.invalid.",
        "ada@-example.invalid",
        "ada@example-.invalid",
        ".ada@example.invalid",
        "ada.@example.invalid",
        "ada..lovelace@example.invalid",
    ] {
        assert_eq!(transport.deliver(recipient, "To: x\n\nhi\n"), Err(MailError::Failed), "{recipient:?} must be refused");
    }
    assert!(!argv_file.exists(), "no child may run for a refused recipient");
    // The message builders apply the same guard at the header boundary.
    assert_eq!(mail::login_code_message("-ada@example.invalid", "12345678", T0), Err(MailError::Failed));
    assert_eq!(mail::login_code_message("ada@example.invalid,root", "12345678", T0), Err(MailError::Failed));
    assert_eq!(mail::login_code_message("ada@example.invalid", "12x45678", T0), Err(MailError::Failed));
    assert_eq!(mail::login_code_message("ada@example.invalid", "12345678\nBcc: eve", T0), Err(MailError::Failed));
    assert_eq!(mail::new_session_message("a\nb@example.invalid", T0), Err(MailError::Failed));
    assert_eq!(mail::new_session_message("ada@example.invalid,root", T0), Err(MailError::Failed));
    assert_eq!(mail::new_session_message("ada@.", T0), Err(MailError::Failed));
    assert_eq!(mail::login_code_message("ada%example.invalid@example.invalid", "12345678", T0), Err(MailError::Failed));
}

#[test]
fn plain_mailboxes_are_accepted_and_normalized() {
    let dir = temp_root();
    let argv_file = dir.path().join("argv.txt");
    let script = stub(dir.path(), "record", &format!("printf '%s\\n' \"$@\" > {}\ncat > /dev/null\n", quoted(&argv_file)));
    let transport = SendmailTransport::new(script.to_str().unwrap(), SENDMAIL_TIMEOUT);
    for (given, argv) in [
        ("ada@example.invalid", "ada@example.invalid"),
        ("Ada.Lovelace+tag@Mail.Example.Invalid", "ada.lovelace+tag@mail.example.invalid"),
        ("a_b-c@sub-1.example.invalid", "a_b-c@sub-1.example.invalid"),
    ] {
        assert_eq!(transport.deliver(given, "To: x\n\nhi\n"), Ok(()), "{given:?} must be accepted");
        assert_eq!(std::fs::read_to_string(&argv_file).unwrap().trim(), argv);
    }
    assert!(mail::new_session_message("ada@example.invalid", T0).is_ok());
    assert!(mail::login_code_message("ada@example.invalid", "12345678", T0).is_ok());
}

#[test]
fn oversized_message_is_refused_before_spawn() {
    let dir = temp_root();
    let argv_file = dir.path().join("argv.txt");
    let script = stub(dir.path(), "record", &format!("printf '%s\\n' \"$@\" > {}\ncat > /dev/null\n", quoted(&argv_file)));
    let transport = SendmailTransport::new(script.to_str().unwrap(), SENDMAIL_TIMEOUT);
    let body = format!("To: ada@example.invalid\n\n{}", "x".repeat(5000));
    assert_eq!(transport.deliver("ada@example.invalid", &body), Err(MailError::Failed));
    assert!(!argv_file.exists(), "an oversized message must never reach a child");
}

/// Completes `n` sign-ins for one user and leaves `n` notices queued. Sign-ins
/// are spaced just over a tenth of a day apart so neither the hourly (3) nor the
/// daily (10) per-email issuance limit binds.
fn queue_notices(h: &mut NoticeHarness, n: u32) {
    h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    for _ in 0..n {
        h.clock.advance(8641);
        let started = h.store.start_login("ada@example.invalid", IpAddr::from([10, 0, 0, 1])).unwrap();
        h.store.verify_code(&started.transaction_id, &started.csrf_token, &started.code.unwrap()).unwrap();
    }
}

#[test]
fn due_notice_selection_is_bounded_and_ordered() {
    let mut h = notice_harness();
    // 70 queued notices: more than the 64 cap.
    queue_notices(&mut h, 70);
    assert_eq!(count(&raw(&h.data), "SELECT COUNT(*) FROM notices WHERE delivered = 0"), 70);
    assert_eq!(h.store.due_notices(0).unwrap().len(), 0);
    assert_eq!(h.store.due_notices(2).unwrap().len(), 2);
    // A request above the cap is capped at 64, oldest first.
    let capped = h.store.due_notices(u32::MAX).unwrap();
    assert_eq!(capped.len(), 64);
    assert!(capped.windows(2).all(|pair| pair[0].created_at <= pair[1].created_at), "oldest first");
    assert!(capped.iter().all(|notice| notice.event == "new_session"));
}

#[test]
fn worker_pass_takes_at_most_sixteen_and_drains_in_batches() {
    let mut h = notice_harness();
    queue_notices(&mut h, 40);
    let sink = Arc::new(FakeSink::new());
    let mut worker = NoticeWorker::new(Store::open(&h.data, h.clock.clone()).unwrap(), sink.clone());
    assert_eq!(worker.run_due().unwrap(), DeliveryReport { delivered: 16, failed: 0 });
    assert_eq!(worker.run_due().unwrap(), DeliveryReport { delivered: 16, failed: 0 });
    assert_eq!(worker.run_due().unwrap(), DeliveryReport { delivered: 8, failed: 0 });
    assert_eq!(worker.run_due().unwrap(), DeliveryReport::default());
    assert_eq!(sink.deliveries().len(), 40);
}
