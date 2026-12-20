//! Step 2 acceptance: `.eml` adapter, threading, quotes, abstentions.
//! All fixtures are synthetic.

use linchpin_graph::email::{
    MimeTextError, attachments, body_text, ingest_eml, mime_attachment_bytes, mime_attachment_name, mime_text_part, mime_text_span, thread_of,
};
use linchpin_graph::{AbstentionReason, Graph, Id};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/it/fixtures/thread/{name}", env!("CARGO_MANIFEST_DIR"))).expect(name)
}

fn ingest_thread() -> (Graph, Vec<Id>) {
    let mut g = Graph::new();
    let ids: Vec<Id> = ["1-root.eml", "2-reply.eml", "3-reply-to-reply.eml"]
        .iter()
        .map(|name| ingest_eml(&mut g, &format!("thread/{name}"), &fixture(name)).unwrap())
        .collect();
    (g, ids)
}

fn party_by_name<'g>(g: &'g Graph, name: &str) -> &'g linchpin_graph::Entity {
    g.entities().values().find(|e| e.name == name).expect(name)
}

#[test]
fn thread_gives_three_sent_events_and_one_root() {
    let (g, ids) = ingest_thread();
    assert_eq!(g.events().values().filter(|e| e.label == "Email sent").count(), 3);
    for id in &ids {
        assert_eq!(thread_of(&g, id), ids[0]);
    }
    // Sender / recipient relations.
    assert!(g.relations().values().any(|r| r.predicate == "sent" && r.object == ids[0] && r.subject == party_by_name(&g, "alice@example.com").id));
    assert!(g.relations().values().any(|r| r.predicate == "received" && r.object == ids[0] && r.subject == party_by_name(&g, "bob@example.org").id));
    assert!(
        g.relations().values().any(|r| r.predicate == "received" && r.object == ids[2] && r.subject == party_by_name(&g, "alice@example.com").id)
    );
}

#[test]
fn same_address_merges_with_alias_and_many_mentions() {
    let (g, _) = ingest_thread();
    let alice = party_by_name(&g, "alice@example.com");
    assert!(alice.mentions.len() >= 2, "mentions: {}", alice.mentions.len());
    assert!(alice.aliases.contains(&"Alice Example".to_owned()), "aliases: {:?}", alice.aliases);
    assert_eq!(g.entities().values().filter(|e| e.type_name == "party").count(), 3);
}

#[test]
fn quoted_text_adds_no_events_and_is_absent_from_body() {
    let (g, _) = ingest_thread();
    let before = g.events().len();
    let body = body_text(&fixture("2-reply.eml")).unwrap();
    assert!(body.contains("prepare the papers"));
    assert!(!body.contains("signing date is confirmed"));
    assert!(!body.contains('>'));
    assert_eq!(g.events().len(), before);
}

#[test]
fn exact_mime_spans_resolve_transfer_decoded_plain_text() {
    let plain = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\nHello caf\xc3\xa9";
    assert_eq!(mime_text_part(plain, &[]).unwrap(), "Hello caf\u{e9}");
    assert_eq!(mime_text_span(plain, &[], 6, 11).unwrap(), "caf\u{e9}");
    assert_eq!(mime_text_span(plain, &[], 10, 11), Err(MimeTextError::InvalidRange));
    let base64 = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nSGVsbG8gY2Fmw6k=";
    assert_eq!(mime_text_span(base64, &[], 6, 11).unwrap(), "caf\u{e9}");
    let padded = b"Content-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\n\r\nQQ==\r\n";
    assert_eq!(mime_text_span(padded, &[], 0, 1).unwrap(), "A");
    let qp = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nHello caf=C3=A9";
    assert_eq!(mime_text_span(qp, &[], 6, 11).unwrap(), "caf\u{e9}");

    let nested = fixture("nested-attachments.eml");
    assert_eq!(mime_text_span(&nested, &[0, 1], 0, 5).unwrap(), "first");
    assert_eq!(mime_text_span(&nested, &[0, 2], 0, 6), Err(MimeTextError::UnsupportedEncoding));
    assert_eq!(mime_text_span(&nested, &[3], 0, 1), Err(MimeTextError::InvalidPart));
    assert_eq!(mime_text_span(&nested, &[], 0, 1), Err(MimeTextError::InvalidPart));
    let ambiguous_parent = String::from_utf8(nested).unwrap().replace(
        "Content-Type: multipart/related; boundary=\"related-boundary\"",
        "Content-Type: multipart/related; boundary=\"related-boundary\"\nContent-Type: multipart/mixed; boundary=\"other\"",
    );
    assert_eq!(mime_text_span(ambiguous_parent.as_bytes(), &[0, 1], 0, 5), Err(MimeTextError::InvalidPart));
}

#[test]
fn mime_spans_reject_lossy_ambiguous_or_unsupported_content() {
    let invalid_utf8 = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\nabc\xff";
    assert_eq!(mime_text_span(invalid_utf8, &[], 0, 3), Err(MimeTextError::InvalidText));
    let wrong_ascii = b"Content-Type: text/plain; charset=us-ascii\r\nContent-Transfer-Encoding: 8bit\r\n\r\ncaf\xc3\xa9";
    assert_eq!(mime_text_span(wrong_ascii, &[], 0, 3), Err(MimeTextError::InvalidText));
    let html = b"Content-Type: text/html; charset=utf-8\r\n\r\n<b>hello</b>";
    assert_eq!(mime_text_span(html, &[], 0, 1), Err(MimeTextError::UnsupportedEncoding));
    let unknown_charset = b"Content-Type: text/plain; charset=iso-8859-1\r\n\r\nhello";
    assert_eq!(mime_text_span(unknown_charset, &[], 0, 1), Err(MimeTextError::UnsupportedEncoding));
    let duplicate = b"Content-Type: text/plain; charset=utf-8\r\nContent-Type: text/html\r\n\r\nhello";
    assert_eq!(mime_text_span(duplicate, &[], 0, 1), Err(MimeTextError::InvalidPart));
    let duplicate_charset = b"Content-Type: text/plain; charset=utf-8; charset=us-ascii\r\n\r\nhello";
    assert_eq!(mime_text_span(duplicate_charset, &[], 0, 1), Err(MimeTextError::InvalidPart));
    let duplicate_transfer = b"Content-Type: text/plain\r\nContent-Transfer-Encoding: 7bit\r\nContent-Transfer-Encoding: base64\r\n\r\nhello";
    assert_eq!(mime_text_span(duplicate_transfer, &[], 0, 1), Err(MimeTextError::InvalidPart));
    let unknown_transfer = b"Content-Type: text/plain\r\nContent-Transfer-Encoding: x-unknown\r\n\r\nhello";
    assert_eq!(mime_text_span(unknown_transfer, &[], 0, 1), Err(MimeTextError::UnsupportedEncoding));
    let list_transfer = b"Content-Type: text/plain\r\nContent-Transfer-Encoding: 7bit, base64\r\n\r\nSGVsbG8=";
    assert!(mime_text_span(list_transfer, &[], 0, 1).is_err());
    let split_padding = b"Content-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\n\r\nQQ = =\r\n";
    assert!(mime_text_span(split_padding, &[], 0, 1).is_err());
    let split_charset = b"Content-Type: text/plain; charset*0=utf-; charset*1=8\r\n\r\nhello";
    assert!(mime_text_span(split_charset, &[], 0, 1).is_err());
    let folded_charset = b"Content-Type: text/plain; charset\r\n *0=utf-; charset *1=8\r\n\r\nhello";
    assert!(mime_text_span(folded_charset, &[], 0, 1).is_err());
    let utf8_alias = b"Content-Type: text/plain; charset=utf8\r\n\r\nhello";
    assert_eq!(mime_text_span(utf8_alias, &[], 0, 1), Err(MimeTextError::UnsupportedEncoding));
    let bad_base64 = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nSGVsbG8!";
    assert!(mime_text_span(bad_base64, &[], 0, 1).is_err());
    let bad_qp = b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nhello=";
    assert!(mime_text_span(bad_qp, &[], 0, 1).is_err());
}

#[test]
fn missing_date_is_abstention_not_event() {
    let mut g = Graph::new();
    ingest_eml(&mut g, "thread/no-date.eml", &fixture("no-date.eml")).unwrap();
    assert!(g.events().is_empty());
    assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::NotFound && a.what == "Email sent"));
}

#[test]
fn attachments_return_name_bytes_and_stable_part_position() {
    let found = attachments(&fixture("with-attachment.eml"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name.as_deref(), Some("notes.txt"));
    assert_eq!(found[0].bytes, b"hello attachment\n");
    assert_eq!(found[0].part, vec![1], "second child of the root multipart");
}

#[test]
fn attachment_bytes_require_lossless_transfer_decoding() {
    let email = |payload: &str| {
        format!(
            "Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nbody\r\n--x\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"file.bin\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{payload}\r\n--x--\r\n"
        )
    };
    assert_eq!(mime_attachment_bytes(email("aGVsbG8=").as_bytes(), &[1]).unwrap(), b"hello");
    for payload in ["aGVsbG8", "aGVs!bG8=", "%%%%", "aGVsbG8=QQ=="] {
        assert!(mime_attachment_bytes(email(payload).as_bytes(), &[1]).is_err(), "accepted {payload}");
    }
    assert!(mime_attachment_bytes(email("aGVsbG8=").as_bytes(), &[0]).is_err(), "body is not an attachment");
    let truncated = email("aGVsbG8=").replace("--x--\r\n", "");
    assert!(mime_attachment_bytes(truncated.as_bytes(), &[1]).is_err(), "unclosed multipart must not claim verified bytes");
}

#[test]
fn attachment_bytes_reject_ambiguous_or_invalid_part_locations() {
    let nested = fixture("nested-attachments.eml");
    assert_eq!(mime_attachment_bytes(&nested, &[0, 1]).unwrap(), b"first\n");
    assert_eq!(mime_attachment_bytes(&nested, &[0, 2]).unwrap(), b"second\n");
    assert!(mime_attachment_bytes(&nested, &[0]).is_err());
    assert!(mime_attachment_bytes(&nested, &[99]).is_err());
    let ambiguous = String::from_utf8(nested).unwrap().replace(
        "Content-Type: multipart/related; boundary=\"related-boundary\"",
        "Content-Type: multipart/related; boundary=\"related-boundary\"\nContent-Type: multipart/mixed; boundary=\"other\"",
    );
    assert!(mime_attachment_bytes(ambiguous.as_bytes(), &[0, 1]).is_err());
}

#[test]
fn attachment_bytes_accept_supported_binary_transfers_and_reject_ambiguity() {
    let wrap = |headers: &str, payload: &[u8]| {
        let mut bytes = format!("Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"file.bin\"\r\n{headers}\r\n")
            .into_bytes();
        bytes.extend_from_slice(payload);
        bytes.extend_from_slice(b"\r\n--x--\r\n");
        bytes
    };
    assert_eq!(mime_attachment_bytes(&wrap("Content-Transfer-Encoding: quoted-printable\r\n", b"A=00B"), &[0]).unwrap(), b"A\0B");
    assert_eq!(mime_attachment_bytes(&wrap("Content-Transfer-Encoding: 7bit\r\n", b"hello"), &[0]).unwrap(), b"hello");
    assert_eq!(mime_attachment_bytes(&wrap("Content-Transfer-Encoding: binary\r\n", b"A\xffB"), &[0]).unwrap(), b"A\xffB");
    assert!(mime_attachment_bytes(&wrap("Content-Transfer-Encoding: quoted-printable\r\n", b"A=0"), &[0]).is_err());
    assert!(mime_attachment_bytes(&wrap("Content-Transfer-Encoding: quoted-printable\r\n", b"A\xffB"), &[0]).is_err());
    assert!(mime_attachment_bytes(&wrap("Content-Transfer-Encoding: 7bit\r\n", b"A\xffB"), &[0]).is_err());
    assert!(mime_attachment_bytes(&wrap("Content-Transfer-Encoding: 7bit\r\nContent-Transfer-Encoding: base64\r\n", b"aGVsbG8="), &[0]).is_err());
    assert!(mime_attachment_bytes(&wrap("Content-Disposition: attachment; filename=\"other.bin\"\r\n", b"hello"), &[0]).is_err());
}

#[test]
fn attachment_byte_paths_include_single_part_and_parser_classified_inline_parts() {
    let single = b"Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"file.bin\"\r\nContent-Transfer-Encoding: base64\r\n\r\naGVsbG8=";
    assert_eq!(mime_attachment_bytes(single, &[]).unwrap(), b"hello");

    let inline = b"Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: image/png\r\nContent-Disposition: inline\r\nContent-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--x--\r\n";
    assert_eq!(mime_attachment_bytes(inline, &[0]).unwrap(), b"hello");
}

#[test]
fn non_utf8_text_attachment_keeps_transfer_decoded_bytes() {
    let email = b"Content-Type: text/plain; charset=windows-1252\r\nContent-Disposition: attachment; filename=\"note.txt\"\r\nContent-Transfer-Encoding: base64\r\n\r\n6Q==";
    assert_eq!(mime_attachment_bytes(email, &[]).unwrap(), b"\xe9");
    let malformed = b"Content-Type: text/plain; charset=windows-1252\r\nContent-Disposition: attachment; filename=\"note.txt\"\r\nContent-Transfer-Encoding: base64\r\n\r\n6Q";
    assert!(mime_attachment_bytes(malformed, &[]).is_err());
}

#[test]
fn attachment_names_reject_ambiguous_and_extended_parameters() {
    let root = |disposition: &str, content_type: &str| format!("Content-Type: {content_type}\r\nContent-Disposition: {disposition}\r\n\r\nhello");
    assert_eq!(mime_attachment_name(root("attachment; filename=\"note.txt\"", "text/plain").as_bytes(), &[]).unwrap().as_deref(), Some("note.txt"));
    assert_eq!(mime_attachment_name(root("attachment", "text/plain; name=\"note.txt\"").as_bytes(), &[]).unwrap().as_deref(), Some("note.txt"));
    assert_eq!(mime_attachment_name(root("attachment", "application/octet-stream").as_bytes(), &[]).unwrap(), None);
    assert!(mime_attachment_name(root("attachment; filename=a; filename=b", "application/octet-stream").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment; filename=a", "application/octet-stream; name=b").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment; filename*=UTF-8''note.txt", "application/octet-stream").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment; filename*0=a; filename*1=b", "application/octet-stream").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment; filename=a; filename", "application/octet-stream").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment; filename=\"unterminated", "application/octet-stream").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment; filename=\"filename.txt\"", "application/octet-stream").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment", "text/plain; name=a; name=b").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment", "text/plain; name*=UTF-8''note.txt").as_bytes(), &[]).is_err());
    assert!(mime_attachment_name(root("attachment", "text/name").as_bytes(), &[]).is_err());
    let duplicate_headers = b"Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=a\r\nContent-Disposition: attachment; filename=b\r\n\r\nhello";
    assert!(mime_attachment_name(duplicate_headers, &[]).is_err());
    let folded = b"Content-Type: application/octet-stream\r\nContent-Disposition: attachment;\r\n\tfilename=\"note.txt\"\r\n\r\nhello";
    assert_eq!(mime_attachment_name(folded, &[]).unwrap().as_deref(), Some("note.txt"));
    let escaped = root("attachment; filename=\"a\\\"b.txt\"", "application/octet-stream");
    assert_eq!(mime_attachment_name(escaped.as_bytes(), &[]).unwrap().as_deref(), Some("a\"b.txt"));
}

#[test]
fn nested_attachments_keep_positions_and_content_type_name_fallback() {
    let found = attachments(&fixture("nested-attachments.eml"));
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].name.as_deref(), Some("notes.txt"), "Content-Type name= fallback when no disposition filename");
    assert_eq!(found[0].bytes, b"first\n");
    assert_eq!(found[0].part, vec![0, 1]);
    assert_eq!(found[1].name.as_deref(), Some("notes.txt"));
    assert_eq!(found[1].bytes, b"second\n");
    assert_eq!(found[1].part, vec![0, 2]);
    assert_ne!(found[0].part, found[1].part, "same-name occurrences stay distinct by position");
}

#[test]
fn same_second_messages_from_same_sender_stay_distinct() {
    let mut g = Graph::new();
    let a = ingest_eml(&mut g, "thread/same-second-a.eml", &fixture("same-second-a.eml")).unwrap();
    let b = ingest_eml(&mut g, "thread/same-second-b.eml", &fixture("same-second-b.eml")).unwrap();
    assert_ne!(a, b);
    assert_eq!(g.events().values().filter(|e| e.label == "Email sent").count(), 2);
}

fn eml_with_date(date: &str) -> Vec<u8> {
    format!("From: a@example.com\nTo: b@example.com\nDate: {date}\nMessage-ID: <m1@example.com>\nSubject: x\n\nbody\n").into_bytes()
}

#[test]
fn malformed_zones_are_unparseable_not_exact() {
    for date in ["Mon, 3 Mar 2025 09:15:00 +2561", "Mon, 3 Mar 2025 09:15:00 XYZ", "Mon, 3 Mar 2025 09:15:00 "] {
        let mut g = Graph::new();
        ingest_eml(&mut g, "bad-date.eml", &eml_with_date(date)).unwrap();
        assert!(g.events().is_empty(), "date {date:?} must not become an exact fact");
        assert!(g.abstentions().iter().any(|a| a.reason == AbstentionReason::Unparseable), "{date:?}");
    }
}

#[test]
fn cyclic_thread_references_resolve_to_one_canonical_root() {
    let mk = |id: &str, parent: &str| {
        format!("From: a@example.com\nDate: Mon, 3 Mar 2025 09:00:00 +0000\nMessage-ID: <{id}@example.com>\nIn-Reply-To: <{parent}@example.com>\nSubject: x\n\nb\n").into_bytes()
    };
    let mut g = Graph::new();
    let a = ingest_eml(&mut g, "a.eml", &mk("a", "b")).unwrap();
    let b = ingest_eml(&mut g, "b.eml", &mk("b", "a")).unwrap();
    let c = ingest_eml(&mut g, "c.eml", &mk("c", "a")).unwrap();
    assert_eq!(thread_of(&g, &a), thread_of(&g, &b));
    assert_eq!(thread_of(&g, &c), thread_of(&g, &a));
}

#[test]
fn non_utf8_base64_attachment_keeps_original_octets() {
    let bytes = b"From: a@example.com\nDate: Mon, 3 Mar 2025 09:00:00 +0000\nMessage-ID: <att@example.com>\nContent-Type: multipart/mixed; boundary=\"b\"\n\n--b\nContent-Type: text/plain; charset=iso-8859-1; name=\"caf.txt\"\nContent-Disposition: attachment; filename=\"caf.txt\"\nContent-Transfer-Encoding: base64\n\nY2Fm6Q==\n--b--\n";
    let found = attachments(bytes);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].bytes, b"caf\xe9", "transfer-decoded original octets, not charset-reencoded UTF-8");
}

fn attachment_eml(encoding: &str, payload: &str) -> Vec<u8> {
    format!(
        "From: a@example.com\nDate: Mon, 3 Mar 2025 09:00:00 +0000\nMessage-ID: <att@example.com>\nContent-Type: multipart/mixed; boundary=\"b\"\n\n--b\nContent-Type: text/plain; name=\"x.txt\"\nContent-Disposition: attachment; filename=\"x.txt\"\nContent-Transfer-Encoding: {encoding}\n\n{payload}\n--b--\n"
    )
    .into_bytes()
}

#[test]
fn malformed_base64_attachments_are_omitted_not_hashed_as_empty() {
    // Malformed padding, truncated input, data after padding, invalid char.
    for payload in ["Y2Fm6Q=", "Y2Fm6", "Y2Fm6Q==Y2Fm", "Y2Fm6Q==!", "Y2Fm6Q==YQ=="] {
        assert!(attachments(&attachment_eml("base64", payload)).is_empty(), "payload {payload:?} must be omitted");
    }
    // Well-formed still decodes.
    let found = attachments(&attachment_eml("base64", "Y2Fm6Q=="));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].bytes, b"caf\xe9");
}

#[test]
fn quoted_printable_trailing_equals_does_not_panic() {
    let found = attachments(&attachment_eml("quoted-printable", "hello="));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].bytes, b"hello=");
}
