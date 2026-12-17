//! Large-message transport tests against shell-script stubs. The stubs stand in
//! for a sendmail-compatible executable; no live mail is sent.

use linchpin_sendmail::{MailError, MailTransport, SendmailTransport};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LARGE: usize = 14 * 1024 * 1024;
const TO: &str = "ada@example.invalid";

/// Writes an executable `#!/bin/sh` stub into `dir`.
fn stub(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("sendmail");
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A message of `len` bytes with a header line and a non-repeating tail, so a
/// truncated or reordered copy cannot compare equal.
fn message(len: usize) -> String {
    let mut out = format!("To: {TO}\nSubject: large\n\n");
    let mut n: u64 = 0;
    while out.len() < len {
        out.push_str(&format!("{n:016x}\n"));
        n += 1;
    }
    out.truncate(len);
    out
}

#[test]
fn large_message_arrives_byte_identical_from_a_slow_reader() {
    let dir = tempfile::tempdir().unwrap();
    let received = dir.path().join("received");
    // The child waits before reading, so the stdin write must block on the pipe.
    let script = stub(dir.path(), &format!("sleep 1\ncat > {}\n", received.display()));
    let transport = SendmailTransport::with_limits(script.to_str().unwrap(), Duration::from_secs(60), LARGE);
    let body = message(LARGE);
    assert_eq!(transport.deliver(TO, &body), Ok(()));
    assert_eq!(std::fs::read(&received).unwrap(), body.as_bytes());
}

#[test]
fn child_that_exits_without_reading_fails_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let script = stub(dir.path(), "exit 0\n");
    let transport = SendmailTransport::with_limits(script.to_str().unwrap(), Duration::from_secs(10), LARGE);
    assert_eq!(transport.deliver(TO, &message(LARGE)), Err(MailError::Failed));
}

#[test]
fn sleeping_child_times_out_within_the_bound() {
    let dir = tempfile::tempdir().unwrap();
    // Never reads stdin: the large write blocks and the deadline must still hold.
    let script = stub(dir.path(), "sleep 30\n");
    let transport = SendmailTransport::with_limits(script.to_str().unwrap(), Duration::from_millis(500), LARGE);
    let started = Instant::now();
    assert_eq!(transport.deliver(TO, &message(LARGE)), Err(MailError::Timeout));
    assert!(started.elapsed() < Duration::from_secs(10), "timeout took {:?}", started.elapsed());
}

#[test]
fn caller_limits_are_capped() {
    // A request above the cap is held to it: a message just over the size cap
    // is refused before spawn, so the marker file is never created.
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let script = stub(dir.path(), &format!("touch {}\ncat > /dev/null\n", marker.display()));
    let transport = SendmailTransport::with_limits(script.to_str().unwrap(), Duration::from_secs(600), usize::MAX);
    let over = message(linchpin_sendmail::MAX_LARGE_MESSAGE_BYTES + 1);
    assert_eq!(transport.deliver(TO, &over), Err(MailError::Failed));
    assert!(!marker.exists());
}

fn attachment_message(data: &[u8]) -> String {
    linchpin_sendmail::Multipart {
        to: TO,
        subject: "Signed copy",
        text: "Line one\nLine two",
        attachment: linchpin_sendmail::Attachment { filename: "doc.pdf", content_type: "application/pdf", data },
    }
    .compose()
    .unwrap()
}

#[test]
fn compose_encodes_attachment_as_rfc4648_base64_with_crlf() {
    // RFC 4648 §10 vectors cover the 0, 1, 2 and 3 byte padding cases.
    let msg = attachment_message(b"foobar");
    assert!(msg.contains("\r\nZm9vYmFy\r\n"), "{msg}");
    assert!(msg.contains("Content-Transfer-Encoding: base64\r\n\r\n"));
    assert!(msg.contains("Line one\r\nLine two"));
    assert!(!msg.replace("\r\n", "").contains('\n'));
    assert!(attachment_message(b"f").contains("\r\nZg==\r\n"));
    assert!(attachment_message(b"fo").contains("\r\nZm8=\r\n"));
}

#[test]
fn compose_wraps_base64_at_76_columns() {
    let msg = attachment_message(&[0xAB; 300]);
    let body = msg.split("base64\r\n\r\n").nth(1).unwrap();
    let lines: Vec<&str> = body.split("\r\n").take_while(|l| !l.starts_with("--")).filter(|l| !l.is_empty()).collect();
    assert!(lines.len() > 1);
    // Every line but the last is full; the last carries the remainder.
    assert!(lines[..lines.len() - 1].iter().all(|l| l.len() == 76));
}

#[test]
fn compose_refuses_a_body_that_contains_the_boundary() {
    let text = "x\n--linchpin-mime-boundary-6b1f0c2e9d4a7e3f\ny";
    let result = linchpin_sendmail::Multipart {
        to: TO,
        subject: "s",
        text,
        attachment: linchpin_sendmail::Attachment { filename: "a.pdf", content_type: "application/pdf", data: b"x" },
    }
    .compose();
    assert_eq!(result.map(|_| ()), Err(MailError::Failed));
}

#[test]
fn compose_refuses_header_injection_and_bad_names() {
    let base = linchpin_sendmail::Multipart {
        to: TO,
        subject: "ok",
        text: "t",
        attachment: linchpin_sendmail::Attachment { filename: "a.pdf", content_type: "application/pdf", data: b"x" },
    };
    let bad_subject = linchpin_sendmail::Multipart { subject: "a\r\nBcc: x@example.invalid", ..base };
    assert!(bad_subject.compose().is_err());
    let bad_name = linchpin_sendmail::Multipart { attachment: linchpin_sendmail::Attachment { filename: "a\"b.pdf", ..base.attachment }, ..base };
    assert!(bad_name.compose().is_err());
    let bad_to = linchpin_sendmail::Multipart { to: "a@example.invalid,b@example.invalid", ..base };
    assert!(bad_to.compose().is_err());
}

#[test]
fn compose_refuses_a_final_message_over_the_size_cap() {
    let data = vec![0u8; linchpin_sendmail::MAX_LARGE_MESSAGE_BYTES / 4 * 3];
    let result = linchpin_sendmail::Multipart {
        to: TO,
        subject: "big",
        text: "t",
        attachment: linchpin_sendmail::Attachment { filename: "a.pdf", content_type: "application/pdf", data: &data },
    }
    .compose();
    assert_eq!(result.map(|_| ()), Err(MailError::Failed));
}

#[test]
fn composed_attachment_message_arrives_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let received = dir.path().join("received");
    let script = stub(dir.path(), &format!("cat > {}\n", received.display()));
    let data: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
    let msg = attachment_message(&data);
    let transport = SendmailTransport::with_limits(script.to_str().unwrap(), Duration::from_secs(10), linchpin_sendmail::MAX_LARGE_MESSAGE_BYTES);
    assert_eq!(transport.deliver(TO, &msg), Ok(()));
    assert_eq!(std::fs::read(&received).unwrap(), msg.as_bytes());
}

#[test]
fn timeout_is_uncertain_and_never_reports_success() {
    // Killed at the deadline: the caller gets Timeout, not Ok, so it cannot
    // assume non-delivery and retry without reconciliation.
    let dir = tempfile::tempdir().unwrap();
    let script = stub(dir.path(), "sleep 30\n");
    let transport = SendmailTransport::new(script.to_str().unwrap(), Duration::from_millis(300));
    assert_eq!(transport.deliver(TO, "To: a@example.invalid\n\nhi\n"), Err(MailError::Timeout));
}
