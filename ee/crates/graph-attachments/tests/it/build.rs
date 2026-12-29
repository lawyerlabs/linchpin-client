//! Step 6 acceptance: `graph-build` dev binary end to end.
//! All data is synthetic.

use std::path::PathBuf;
use std::process::Command;

use linchpin_graph::Graph;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../graph/tests/it/fixtures/thread/{name}", env!("CARGO_MANIFEST_DIR"))).expect(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("linchpin-graph-build-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_build(input: &PathBuf, output: &PathBuf) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_graph-build")).arg(input).arg(output).output().expect("run graph-build")
}

#[cfg(unix)]
#[test]
fn input_links_do_not_read_outside_the_selected_folder() {
    use std::os::unix::fs::symlink;

    let root = scratch("linked-input");
    let input = root.join("matter");
    let outside = root.join("outside");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("1-root.eml"), fixture("1-root.eml")).unwrap();
    symlink(&outside, input.join("linked-folder")).unwrap();
    symlink(outside.join("1-root.eml"), input.join("linked.eml")).unwrap();
    symlink(&input, input.join("loop")).unwrap();

    let run = run_build(&input, &output);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "unprocessed links must make the build incomplete: {stderr}");
    assert!(stderr.contains("3 input(s) skipped"), "{stderr}");
    let graph = Graph::from_json(&std::fs::read_to_string(output.join("graph.json")).unwrap()).unwrap();
    assert!(graph.sources().is_empty(), "no source outside the selected folder is ingested");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn deeply_nested_input_stops_at_the_traversal_limit() {
    let root = scratch("deep");
    let input = root.join("matter");
    let mut deepest = input.clone();
    deepest.extend(std::iter::repeat_n("d", 130));
    std::fs::create_dir_all(&deepest).unwrap();

    let run = run_build(&input, &root.join("out"));
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success() && stderr.contains("depth limit"), "{stderr}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn skipped_inputs_make_the_build_incomplete_but_keep_partial_outputs() {
    let root = scratch("unsupported");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(input.join("nested")).unwrap();
    std::fs::write(input.join("1-root.eml"), fixture("1-root.eml")).unwrap();
    std::fs::write(input.join("meeting.ics"), "synthetic calendar").unwrap();
    std::fs::write(input.join("nested/ledger.CSV"), "synthetic ledger").unwrap();

    let run = run_build(&input, &output);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "skipped inputs must make the build incomplete: {stderr}");
    assert!(stderr.contains("meeting.ics") && stderr.contains("nested/ledger.CSV"), "{stderr}");
    assert!(stderr.contains("2 input(s) skipped"), "{stderr}");
    let graph = Graph::from_json(&std::fs::read_to_string(output.join("graph.json")).unwrap()).unwrap();
    assert!(graph.sources().values().any(|source| source.path == "1-root.eml"));
    assert!(output.join("timeline.md").exists() && output.join("timeline.html").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unnamed_attachment_makes_the_build_incomplete() {
    let root = scratch("unnamed-attachment");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(
        input.join("email.eml"),
        b"From: A <a@example.com>\nDate: Fri, 7 Mar 2025 10:00:00 +0000\nContent-Type: multipart/mixed; boundary=x\n\n--x\nContent-Type: text/plain\n\nSynthetic body.\n--x\nContent-Type: application/octet-stream\nContent-Disposition: attachment\n\nsynthetic\n--x--\n",
    )
    .unwrap();
    let run = run_build(&input, &output);
    assert!(!run.status.success(), "unnamed attachment was skipped");
    assert!(String::from_utf8_lossy(&run.stderr).contains("no file name"));
    assert!(output.join("graph.json").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_writes_graph_json_and_both_timelines() {
    let root = scratch("ok");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    for name in ["1-root.eml", "2-reply.eml", "3-reply-to-reply.eml", "no-date.eml"] {
        std::fs::write(input.join(name), fixture(name)).unwrap();
    }
    // A distinct synthetic message whose file name needs HTML escaping.
    // `&` is valid on Windows; `<` and `>` are not, so the escaping of
    // those is covered by the binary's own unit tests instead.
    std::fs::write(
        input.join("a&b.eml"),
        b"From: Eve Example <eve@example.com>\nTo: Alice Example <alice@example.com>\nDate: Fri, 7 Mar 2025 10:00:00 +0000\nMessage-ID: <special-1@example.com>\nSubject: Special\n\nHi Alice,\n",
    )
    .unwrap();
    let run = run_build(&input, &output);
    assert!(run.status.success(), "stderr: {}", String::from_utf8_lossy(&run.stderr));

    let graph = Graph::from_json(&std::fs::read_to_string(output.join("graph.json")).unwrap()).unwrap();
    assert_eq!(graph.events().len(), 4, "three thread emails plus the special one; no-date is held");
    assert!(graph.abstentions().iter().any(|a| a.what == "Email sent"), "no-date email held for review");
    assert!(graph.sources().values().any(|s| s.path == "a&b.eml"), "source path kept verbatim in graph.json");

    let md = std::fs::read_to_string(output.join("timeline.md")).unwrap();
    assert!(md.starts_with("# Matter timeline"), "{md}");
    let first = md.find("2025-03-03").unwrap();
    let last = md.find("2025-03-07").unwrap();
    assert!(first < last, "markdown timeline sorted by day: {md}");
    assert!(md.contains("## Held for review"), "{md}");
    assert!(md.contains("a&b.eml"), "markdown keeps the source path verbatim: {md}");

    let html = std::fs::read_to_string(output.join("timeline.html")).unwrap();
    assert!(html.contains("<h1>Matter timeline</h1>"), "{html}");
    assert!(html.contains("<time datetime=\"2025-03-07\">2025-03-07</time>"), "{html}");
    assert!(html.contains(">a&amp;b.eml [header: Date]</a>"), "source citation HTML-escaped with exact locator, as a link: {html}");
    assert!(html.contains("<cite><a href=\"#evidence-"), "cites are links to evidence anchors: {html}");
    assert!(html.contains(">1-root.eml [header: Date]</a>"), "every entry cites source and locator, not path alone: {html}");
    assert!(html.contains("<h2>Evidence</h2>"), "evidence anchors present: {html}");
    assert!(!html.contains("a&b.eml"), "raw ampersand must not appear in HTML: {html}");
    assert!(html.contains("<h2>Held for review</h2>"), "{html}");
    assert!(html.contains("<h2>Ambiguous names</h2>"), "{html}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_ingests_attachment_metadata_with_exact_mime_provenance() {
    let root = scratch("attachments");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("with-attachment.eml"), fixture("with-attachment.eml")).unwrap();
    // A second message whose attachment name looks like a path traversal:
    // the name is only a graph label (no file is written from it), so it
    // must be recorded verbatim, cited at its exact MIME-part position.
    std::fs::write(
        input.join("traversal.eml"),
        b"From: Dave Example <dave@example.com>\nTo: Alice Example <alice@example.com>\nDate: Fri, 7 Mar 2025 09:00:00 +0000\nMessage-ID: <traversal-1@example.com>\nSubject: Traversal\nContent-Type: multipart/mixed; boundary=\"b\"\n\n--b\nContent-Type: text/plain\n\nSee attached.\n--b\nContent-Type: text/plain; name=\"../../evil/notes.txt\"\nContent-Disposition: attachment; filename=\"../../evil/notes.txt\"\nContent-Transfer-Encoding: base64\n\n aGVsbG8gYXR0YWNobWVudAo=\n--b--\n",
    )
    .unwrap();
    // A nested message: the attachment is the second child of the first
    // child of the root, so its provenance is path [0, 1], not [1].
    std::fs::write(input.join("nested-attachments.eml"), fixture("nested-attachments.eml")).unwrap();

    let run = run_build(&input, &output);
    // Text attachments are Unsupported, not Converted: every non-Converted
    // outcome is reported and makes the build incomplete, while partial
    // outputs (metadata at exact MIME parts) are still written.
    assert!(!run.status.success(), "unsupported attachments must make the build incomplete");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("Unsupported"), "{stderr}");
    assert!(stderr.contains("4 attachment outcome(s) incomplete"), "{stderr}");

    let graph = Graph::from_json(&std::fs::read_to_string(output.join("graph.json")).unwrap()).unwrap();
    let attachments: Vec<_> = graph.sources().values().filter(|s| s.kind == linchpin_graph::SourceKind::Attachment).collect();
    assert_eq!(attachments.len(), 4, "all attachments recorded as metadata only: {attachments:?}");
    assert!(attachments.iter().any(|s| s.path == "../../evil/notes.txt"), "cited name preserved verbatim, not reduced: {attachments:?}");
    assert!(attachments.iter().all(|s| s.parent.is_some() && !s.content_hash.is_empty()), "attachment keeps parent email and content hash");
    assert!(graph.entities().values().any(|e| e.type_name == "document" && e.name == "notes.txt"), "document entity recorded");
    assert!(graph.relations().values().any(|r| r.predicate == "attached_to"), "attached_to relation recorded");
    // Exact provenance: a MimePart mention on the parent email for each
    // occurrence, at its own position, with no fabricated page evidence.
    let mime_mentions: Vec<_> = graph
        .entities()
        .values()
        .flat_map(|e| e.mentions.iter())
        .filter(|m| matches!(&m.locator, linchpin_graph::Locator::MimePart { .. }))
        .collect();
    assert!(
        mime_mentions.iter().any(|m| m.locator == linchpin_graph::Locator::MimePart { path: vec![1] } && m.text == "notes.txt"),
        "top-level attachment at [1]: {mime_mentions:?}"
    );
    assert!(
        mime_mentions.iter().any(|m| m.locator == linchpin_graph::Locator::MimePart { path: vec![0, 1] }),
        "nested attachment at [0, 1]: {mime_mentions:?}"
    );
    assert!(
        mime_mentions.iter().any(|m| m.locator == linchpin_graph::Locator::MimePart { path: vec![0, 2] }),
        "second nested attachment at [0, 2]: {mime_mentions:?}"
    );
    assert!(
        mime_mentions.iter().any(|m| m.locator == linchpin_graph::Locator::MimePart { path: vec![1] } && m.text == "../../evil/notes.txt"),
        "traversal name cited verbatim at [1]: {mime_mentions:?}"
    );
    assert!(
        !graph.entities().values().flat_map(|e| e.mentions.iter()).any(|m| matches!(&m.locator, linchpin_graph::Locator::Page { .. })),
        "metadata-only ingest fabricates no page evidence"
    );
    assert!(!root.join("evil").exists() && !root.join("matter/evil").exists(), "no attachment file written outside the input");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_html_cites_are_clickable_evidence_links() {
    // Regression: cites were plain text. Each cite must be a link to an
    // internal evidence anchor backed by graph.json, with a matching
    // evidence entry, and the output must be deterministic across builds.
    let root = scratch("links");
    let input = root.join("matter");
    std::fs::create_dir_all(&input).unwrap();
    for name in ["1-root.eml", "2-reply.eml", "3-reply-to-reply.eml", "no-date.eml"] {
        std::fs::write(input.join(name), fixture(name)).unwrap();
    }
    std::fs::write(
        input.join("a&b.eml"),
        b"From: Eve Example <eve@example.com>\nTo: Alice Example <alice@example.com>\nDate: Fri, 7 Mar 2025 10:00:00 +0000\nMessage-ID: <special-1@example.com>\nSubject: Special\n\nHi Alice,\n",
    )
    .unwrap();
    let out1 = root.join("out1");
    let out2 = root.join("out2");
    assert!(run_build(&input, &out1).status.success());
    assert!(run_build(&input, &out2).status.success());
    let html = std::fs::read_to_string(out1.join("timeline.html")).unwrap();
    assert_eq!(html, std::fs::read_to_string(out2.join("timeline.html")).unwrap(), "evidence anchors are deterministic across rebuilds");
    assert!(html.contains("<h2>Evidence</h2>"), "evidence section present: {html}");
    // No plain-text cite remains: every cite wraps a link.
    let cite_count = html.matches("<cite>").count();
    assert!(cite_count > 0 && html.matches("<cite><a href=\"#evidence-").count() == cite_count, "every cite is a link: {html}");
    assert!(html.contains(">a&amp;b.eml [header: Date]</a>"), "filename escaped in link text, locator preserved: {html}");
    assert!(!html.contains("href=\"#a"), "anchor must not be built from the raw filename: {html}");
    // Every link target exists exactly once as an evidence entry.
    let mut targets = Vec::new();
    let mut rest = &html[..];
    while let Some(pos) = rest.find("href=\"#evidence-") {
        let after = &rest[pos + "href=\"#evidence-".len()..];
        let end = after.find('"').unwrap();
        targets.push(format!("evidence-{}", &after[..end]));
        rest = &after[end..];
    }
    assert!(!targets.is_empty());
    for target in &targets {
        assert_eq!(html.matches(&format!("id=\"{target}\"")).count(), 1, "one evidence entry for {target}: {html}");
        assert!(html.contains(&format!("<section id=\"{target}\">")), "evidence entry is a section: {html}");
    }
    // Evidence entries cite a source path that exists in graph.json.
    let graph = Graph::from_json(&std::fs::read_to_string(out1.join("graph.json")).unwrap()).unwrap();
    let evidence_section = html.split("<h2>Evidence</h2>").nth(1).unwrap();
    for source in graph.sources().values() {
        if source.path.contains('&') {
            assert!(evidence_section.contains(&source.path.replace('&', "&amp;")), "evidence entry escapes source path: {evidence_section}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_rejects_wrong_argument_count() {
    let run = Command::new(env!("CARGO_BIN_EXE_graph-build")).output().expect("run graph-build");
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("usage: graph-build"));
}

fn write_eml(input: &std::path::Path, name: &str, bytes: &[u8]) {
    std::fs::write(input.join(name), bytes).unwrap();
}

#[test]
fn build_converts_pdf_attachment_with_page_regions() {
    let root = scratch("pdf");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    write_eml(&input, "m1.eml", &super::eml_with_pdf_attachment(&super::synthetic_pdf("Synthetic Agreement Note")));
    let run = run_build(&input, &output);
    assert!(run.status.success(), "stderr: {}", String::from_utf8_lossy(&run.stderr));
    let graph = Graph::from_json(&std::fs::read_to_string(output.join("graph.json")).unwrap()).unwrap();
    assert!(
        graph
            .entities()
            .values()
            .flat_map(|e| e.mentions.iter())
            .any(|m| matches!(m.locator, linchpin_graph::Locator::Page { .. }) && m.text.contains("Synthetic Agreement Note"))
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_reports_docx_without_regions_as_incomplete() {
    let root = scratch("docx");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    let docx = std::fs::read(format!("{}/tests/fixtures/doc.docx", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let email = String::from_utf8(super::eml_with_pdf_attachment(&docx))
        .unwrap()
        .replace("application/pdf; name=\"note.pdf\"", "application/vnd.openxmlformats-officedocument.wordprocessingml.document; name=\"note.docx\"")
        .replace("filename=\"note.pdf\"", "filename=\"note.docx\"");
    write_eml(&input, "m1.eml", email.as_bytes());
    let run = run_build(&input, &output);
    assert!(!run.status.success(), "DOCX without regions is Incomplete");
    assert!(String::from_utf8_lossy(&run.stderr).contains("Incomplete"));
    assert!(String::from_utf8_lossy(&run.stderr).contains("text without citable regions"));
    let graph = Graph::from_json(&std::fs::read_to_string(output.join("graph.json")).unwrap()).unwrap();
    assert!(
        graph.entities().values().flat_map(|e| e.mentions.iter()).all(|m| !matches!(m.locator, linchpin_graph::Locator::Page { .. })),
        "no fabricated page evidence"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_reports_corrupt_attachment_error_and_keeps_partial_outputs() {
    let root = scratch("corrupt");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    write_eml(&input, "bad.eml", &super::eml_with_pdf_attachment(b"not a pdf"));
    let run = run_build(&input, &output);
    assert!(!run.status.success());
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("note.pdf") && (stderr.contains("Error") || stderr.contains("Unsupported")), "{stderr}");
    assert!(output.join("graph.json").exists(), "partial outputs preserved");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn invalid_mime_reports_that_partial_email_data_can_remain() {
    let root = scratch("invalid-mime");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    let email = b"From: A <a@example.com>\r\nDate: Fri, 7 Mar 2025 10:00:00 +0000\r\nSubject: Synthetic\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nbody\r\n--x\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"file.bin\"\r\nContent-Transfer-Encoding: base64\r\n\r\nnot!base64\r\n--x--\r\n";
    write_eml(&input, "invalid.eml", email);
    let run = run_build(&input, &output);
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("partial data may be retained"));
    let graph = Graph::from_json(&std::fs::read_to_string(output.join("graph.json")).unwrap()).unwrap();
    assert!(graph.sources().values().any(|source| source.kind == linchpin_graph::SourceKind::Email));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_succeeds_with_no_attachments() {
    let root = scratch("no-attachments");
    let input = root.join("matter");
    let output = root.join("out");
    std::fs::create_dir_all(&input).unwrap();
    write_eml(&input, "plain.eml", b"From: A <a@example.com>\nDate: Fri, 7 Mar 2025 10:00:00 +0000\nSubject: Plain\n\nSynthetic body.\n");
    let run = run_build(&input, &output);
    assert!(run.status.success(), "zero attachments are not failures: {}", String::from_utf8_lossy(&run.stderr));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn build_reports_missing_input_folder() {
    let root = scratch("missing");
    let run = run_build(&root.join("no-such-folder"), &root.join("out"));
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("input folder not found"));
    let _ = std::fs::remove_dir_all(&root);
}
