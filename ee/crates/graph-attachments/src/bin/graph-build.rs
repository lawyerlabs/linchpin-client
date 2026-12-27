//! `graph build` development tool (plan step 6): read a matter folder,
//! ingest its `.eml` files, and write `graph.json`, `timeline.md` and
//! `timeline.html` into an output folder.
//!
//! Thin developer binary, not a product: no network, no model, no
//! firm-facing behaviour. Other file kinds are skipped until their
//! adapters land (plan steps 7-8). A skipped or failed input is
//! reported on stderr and makes the exit code non-zero, but the
//! outputs for the files that did ingest are still written. Symbolic
//! links are skipped, and input is read only through the opened folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cap_std::{ambient_authority, fs::Dir};
use linchpin_graph::email::ingest_eml;
use linchpin_graph::resolve::ambiguous_names;
use linchpin_graph::timeline::{timeline, to_markdown};
use linchpin_graph::{Graph, Locator, Mention};
use linchpin_graph_attachments::{AttachmentStatus, convert_email_attachments};

fn usage() -> String {
    "usage: graph-build <input-folder> <output-folder>\n".to_owned()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprint!("{}", usage());
        return ExitCode::from(2);
    }
    match run(Path::new(&args[0]), Path::new(&args[1])) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("graph-build: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(input: &Path, output: &Path) -> Result<(), String> {
    let root =
        Dir::open_ambient_dir(input, ambient_authority()).map_err(|e| format!("input folder not found or inaccessible: {}: {e}", input.display()))?;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut skipped = 0usize;
    collect(&root, &root, Path::new(""), 0, &mut files, &mut skipped).map_err(|e| format!("walking {}: {e}", input.display()))?;
    files.sort_by_key(|p| relative(p));

    let mut graph = Graph::new();
    let mut failures = 0usize;
    let mut incomplete = 0usize;
    for file in &files {
        let rel = relative(file);
        let display_rel = diagnostic(&rel);
        match root.read(file).map_err(|e| e.to_string()).and_then(|bytes| {
            ingest_eml(&mut graph, &rel, &bytes)
                .map_err(|e| e.to_string())
                .and_then(|source_id| convert_email_attachments(&mut graph, &source_id, &bytes).map_err(|e| e.to_string()))
        }) {
            Ok(report) => {
                for outcome in &report.outcomes {
                    if outcome.status != AttachmentStatus::Converted {
                        incomplete += 1;
                        eprintln!(
                            "graph-build: {display_rel}: attachment {} at mime part {:?}: {:?}{}",
                            diagnostic(outcome.name.as_deref().unwrap_or("with no file name")),
                            outcome.part,
                            outcome.status,
                            outcome.error.as_deref().map(|e| format!(": {}", diagnostic(e))).unwrap_or_default()
                        );
                        if outcome.markdown_without_regions {
                            eprintln!("graph-build: {display_rel}: attachment at mime part {:?} has text without citable regions", outcome.part);
                        }
                        for note in &outcome.dropped {
                            eprintln!("graph-build: {display_rel}: attachment at mime part {:?}: {}", outcome.part, diagnostic(note));
                        }
                    }
                }
            }
            Err(e) => {
                failures += 1;
                eprintln!("graph-build: failed to fully ingest {display_rel}; partial data may be retained: {}", diagnostic(&e));
            }
        }
    }

    fs::create_dir_all(output).map_err(|e| format!("creating {}: {e}", output.display()))?;
    let json = graph.to_json().map_err(|e| e.to_string())?;
    write_file(&output.join("graph.json"), &json)?;
    write_file(&output.join("timeline.md"), &to_markdown(&graph))?;
    write_file(&output.join("timeline.html"), &to_html(&graph))?;

    if failures > 0 || skipped > 0 || incomplete > 0 {
        return Err(format!(
            "{failures} file(s) failed to ingest, {skipped} input(s) skipped, {incomplete} attachment outcome(s) incomplete; partial outputs written"
        ));
    }
    Ok(())
}

fn diagnostic(text: &str) -> String {
    text.chars().flat_map(char::escape_debug).collect()
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    fs::write(path, contents).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Folder levels allowed below the input folder.
const MAX_DEPTH: usize = 128;

/// Collect `.eml` files by path relative to `root`, skipping links and
/// other kinds. `root` confines every later open, so an entry replaced by
/// a link after this listing cannot lead outside the input folder.
fn collect(root: &Dir, dir: &Dir, parent: &Path, depth: usize, out: &mut Vec<PathBuf>, skipped: &mut usize) -> std::io::Result<()> {
    for entry in dir.entries()? {
        let entry = entry?;
        let path = parent.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if depth == MAX_DEPTH {
                return Err(std::io::Error::other(format!("folder depth limit of {MAX_DEPTH} levels exceeded")));
            }
            collect(root, &root.open_dir(&path)?, &path, depth + 1, out, skipped)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("eml")) {
            out.push(path);
        } else {
            *skipped += 1;
            let what = if kind.is_symlink() { "link" } else { "unsupported input" };
            eprintln!("graph-build: skipping {what} {}", diagnostic(&relative(&path)));
        }
    }
    Ok(())
}

/// Path relative to the input folder, with `/` separators.
fn relative(path: &Path) -> String {
    path.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// Escape text for HTML content and attribute values.
fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Short, exact locator label: header name, page (and bbox), line range,
/// sheet cell, or MIME-part path. Demo rendering only; the graph keeps
/// the structured [`Locator`] in `graph.json`.
fn locator_label(locator: &Locator) -> String {
    match locator {
        Locator::Header { name } => format!("header: {name}"),
        Locator::Page { page, bbox } => match bbox {
            Some(b) => format!("page {page}, bbox {},{},{},{}", b.x, b.y, b.width, b.height),
            None => format!("page {page}"),
        },
        Locator::Lines { start, end } => format!("lines {start}-{end}"),
        Locator::Cell { sheet, row, col } => format!("cell {sheet} row {row} col {col}"),
        Locator::MimePart { path } => {
            if path.is_empty() {
                "mime part root".to_owned()
            } else {
                format!("mime part {}", path.iter().map(ToString::to_string).collect::<Vec<_>>().join("."))
            }
        }
        Locator::MimeText { path, start, end } => {
            let part = if path.is_empty() { "root".to_owned() } else { path.iter().map(ToString::to_string).collect::<Vec<_>>().join(".") };
            format!("mime part {part}, text bytes {start}–{end}")
        }
    }
}

/// One distinct piece of evidence behind a fact: a source plus the exact
/// locator inside it. The anchor is derived from the graph source ID and
/// the locator only — never from the file name — so it is stable across
/// rebuilds and safe to use as an HTML fragment for any file name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Evidence {
    anchor: String,
    path: String,
    label: String,
    source_id: String,
    kind: &'static str,
}

/// Deterministic evidence anchor: `evidence-` plus the first 16 hex
/// digits of a SHA-256 over the source ID and each locator component,
/// NUL-separated so components cannot bleed into one another.
fn evidence_anchor(source: &linchpin_graph::Id, locator: &Locator) -> String {
    let mut parts: Vec<String> = vec![source.0.clone()];
    match locator {
        Locator::Header { name } => parts.extend(["header".to_owned(), name.clone()]),
        Locator::Page { page, bbox } => {
            parts.extend(["page".to_owned(), page.to_string()]);
            match bbox {
                Some(b) => parts.extend(["bbox".to_owned(), b.x.to_string(), b.y.to_string(), b.width.to_string(), b.height.to_string()]),
                None => parts.push("no-bbox".to_owned()),
            }
        }
        Locator::Lines { start, end } => parts.extend(["lines".to_owned(), start.to_string(), end.to_string()]),
        Locator::Cell { sheet, row, col } => parts.extend(["cell".to_owned(), sheet.clone(), row.to_string(), col.to_string()]),
        Locator::MimePart { path } => {
            parts.push("mime-part".to_owned());
            if path.is_empty() {
                parts.push("root".to_owned());
            } else {
                parts.extend(path.iter().map(ToString::to_string));
            }
        }
        Locator::MimeText { path, start, end } => {
            parts.push("mime-text".to_owned());
            if path.is_empty() {
                parts.push("root".to_owned());
            } else {
                parts.extend(path.iter().map(ToString::to_string));
            }
            parts.extend(["start".to_owned(), start.to_string(), "end".to_owned(), end.to_string()]);
        }
    }
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    for part in &parts {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    let digest = hash.finalize();
    format!("evidence-{}", digest[..8].iter().map(|b| format!("{b:02x}")).collect::<String>())
}

fn source_kind_name(kind: linchpin_graph::SourceKind) -> &'static str {
    match kind {
        linchpin_graph::SourceKind::Email => "email",
        linchpin_graph::SourceKind::Attachment => "attachment",
        linchpin_graph::SourceKind::Calendar => "calendar",
        linchpin_graph::SourceKind::Contact => "contact",
        linchpin_graph::SourceKind::Sheet => "sheet",
    }
}

/// Exact evidence for mentions: one entry per distinct (source, locator)
/// pair, deduplicated by anchor and sorted by path then locator label.
/// Path-only citations do not say which part of the source backs a fact.
fn evidence(graph: &Graph, mentions: &[Mention]) -> Vec<Evidence> {
    mentions
        .iter()
        .filter_map(|m| {
            graph.sources().get(&m.source).map(|s| Evidence {
                anchor: evidence_anchor(&m.source, &m.locator),
                path: s.path.clone(),
                label: locator_label(&m.locator),
                source_id: s.id.0.clone(),
                kind: source_kind_name(s.kind),
            })
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Render evidence as clickable `<cite>` links to the Evidence section.
/// The href is only the deterministic anchor; the file name appears
/// solely as escaped link text, so a hostile name cannot inject markup
/// or a URL.
fn cite_links(cites: &[Evidence]) -> String {
    cites
        .iter()
        .map(|c| format!("<cite><a href=\"#{}\">{} [{}]</a></cite>", c.anchor, escape_html(&c.path), escape_html(&c.label)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// HTML timeline mirroring `timeline::to_markdown`: sorted entries with
/// participant names and exact source-and-locator citations, then held
/// abstentions and ambiguous names. All interpolated data is HTML-escaped.
fn to_html(graph: &Graph) -> String {
    let mut out = String::from(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Matter timeline</title>\n</head>\n<body>\n<h1>Matter timeline</h1>\n<ul>\n",
    );
    for entry in timeline(graph) {
        let mut item = format!(
            "  <li><time datetime=\"{}\">{}</time> {}",
            escape_html(&entry.day.to_string()),
            escape_html(&entry.day.to_string()),
            escape_html(&entry.label)
        );
        if !entry.participants.is_empty() {
            item.push_str(&format!(" \u{2014} {}", escape_html(&entry.participants.join(", "))));
        }
        let cites = graph.events().get(&entry.event).map(|e| evidence(graph, &e.mentions)).unwrap_or_default();
        if !cites.is_empty() {
            item.push_str(&format!(" \u{2014} {}", cite_links(&cites)));
        }
        item.push_str("</li>\n");
        out.push_str(&item);
    }
    out.push_str("</ul>\n<h2>Held for review</h2>\n<ul>\n");
    for abstention in graph.abstentions() {
        let mut line = format!("  <li>{}: {}", abstention.reason.label(), escape_html(&abstention.what));
        let cites = evidence(graph, &abstention.mentions);
        if !cites.is_empty() {
            line.push_str(&format!(" \u{2014} {}", cite_links(&cites)));
        }
        line.push_str("</li>\n");
        out.push_str(&line);
    }
    out.push_str("</ul>\n<h2>Ambiguous names</h2>\n<ul>\n");
    for (alias, ids) in ambiguous_names(graph) {
        let ids: Vec<String> = ids.iter().map(|id| escape_html(&id.0)).collect();
        out.push_str(&format!("  <li>{}: {}</li>\n", escape_html(&alias), ids.join(", ")));
    }
    out.push_str("</ul>\n<h2>Evidence</h2>\n");
    // Union of every cited evidence item, deduplicated by anchor and
    // sorted, so each cite link resolves to exactly one entry here.
    let mut all: Vec<Evidence> = graph.events().values().flat_map(|e| evidence(graph, &e.mentions)).collect();
    all.extend(graph.abstentions().iter().flat_map(|a| evidence(graph, &a.mentions)));
    all.sort();
    all.dedup();
    for item in &all {
        out.push_str(&format!(
            "<section id=\"{}\"><p>{} [{}] \u{2014} source {} ({})</p></section>\n",
            item.anchor,
            escape_html(&item.path),
            escape_html(&item.label),
            escape_html(&item.source_id),
            item.kind
        ));
    }
    out.push_str("</body>\n</html>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::{diagnostic, escape_html, evidence_anchor, locator_label};

    #[cfg(unix)]
    #[test]
    fn replacement_after_collection_cannot_read_outside_input() {
        use std::os::unix::fs::symlink;
        use std::path::Path;

        let tmp = std::env::temp_dir().join(format!("linchpin-graph-race-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("input/sub")).unwrap();
        std::fs::create_dir_all(tmp.join("outside")).unwrap();
        std::fs::write(tmp.join("input/sub/message.eml"), b"synthetic inside").unwrap();
        std::fs::write(tmp.join("outside/message.eml"), b"synthetic outside").unwrap();
        let root = cap_std::fs::Dir::open_ambient_dir(tmp.join("input"), cap_std::ambient_authority()).unwrap();
        let (mut paths, mut skipped) = (Vec::new(), 0);
        super::collect(&root, &root, Path::new(""), 0, &mut paths, &mut skipped).unwrap();
        let listed = tmp.join("input/sub/message.eml");
        std::fs::remove_file(&listed).unwrap();
        for target in [tmp.join("outside/message.eml"), "../../outside/message.eml".into()] {
            symlink(target, &listed).unwrap();
            assert!(root.read(&paths[0]).is_err(), "file replaced by a link");
            std::fs::remove_file(&listed).unwrap();
        }
        std::fs::remove_dir(tmp.join("input/sub")).unwrap();
        symlink(tmp.join("outside"), tmp.join("input/sub")).unwrap();
        assert!(root.read(&paths[0]).is_err(), "folder replaced by a link");
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn diagnostics_escape_terminal_controls() {
        let value = diagnostic("synthetic\x1b[31m\nname");
        assert!(!value.contains('\x1b'));
        assert!(!value.contains('\n'));
        assert!(value.contains("synthetic"));
    }
    use linchpin_graph::{Bbox, Id, Locator};

    #[test]
    fn escape_html_escapes_all_markup_characters() {
        assert_eq!(escape_html(r#"a<b>&c"d'e"#), "a&lt;b&gt;&amp;c&quot;d&#39;e");
    }

    #[test]
    fn escape_html_escapes_ampersand_before_other_entities() {
        // A pre-existing entity must become visible text, not markup.
        assert_eq!(escape_html("&lt;"), "&amp;lt;");
        assert_eq!(escape_html("&amp;"), "&amp;amp;");
    }

    #[test]
    fn evidence_anchor_is_deterministic_and_locator_sensitive() {
        let src = Id("src_abc".to_owned());
        let header = Locator::Header { name: "Date".to_owned() };
        assert_eq!(evidence_anchor(&src, &header), evidence_anchor(&src, &header));
        assert_ne!(evidence_anchor(&src, &header), evidence_anchor(&src, &Locator::Header { name: "From".to_owned() }));
        assert_ne!(evidence_anchor(&src, &header), evidence_anchor(&Id("src_other".to_owned()), &header));
        assert!(evidence_anchor(&src, &header).starts_with("evidence-"));
    }

    #[test]
    fn evidence_anchor_distinguishes_every_locator_type() {
        let src = Id("src_abc".to_owned());
        let bbox = Bbox { x: 1.0, y: 2.0, width: 3.0, height: 4.0 };
        let anchors: Vec<String> = [
            Locator::Header { name: "Date".to_owned() },
            Locator::Page { page: 4, bbox: Some(bbox) },
            Locator::Page { page: 4, bbox: None },
            Locator::Page { page: 5, bbox: None },
            Locator::Lines { start: 10, end: 12 },
            Locator::Cell { sheet: "Sheet1".to_owned(), row: 1, col: 2 },
            Locator::MimePart { path: vec![1] },
            Locator::MimePart { path: vec![0, 1] },
            Locator::MimePart { path: vec![] },
            Locator::MimeText { path: vec![], start: 0, end: 4 },
            Locator::MimeText { path: vec![1], start: 0, end: 4 },
            Locator::MimeText { path: vec![1], start: 1, end: 4 },
        ]
        .iter()
        .map(|l| evidence_anchor(&src, l))
        .collect();
        for (i, a) in anchors.iter().enumerate() {
            assert!(anchors[..i].iter().all(|other| other != a), "distinct anchors: {anchors:?}");
        }
    }

    #[test]
    fn locator_labels_preserve_every_locator_type() {
        assert_eq!(locator_label(&Locator::Header { name: "Date".to_owned() }), "header: Date");
        assert_eq!(locator_label(&Locator::Page { page: 4, bbox: None }), "page 4");
        assert_eq!(locator_label(&Locator::Page { page: 4, bbox: Some(Bbox { x: 1.0, y: 2.0, width: 3.0, height: 4.0 }) }), "page 4, bbox 1,2,3,4");
        assert_eq!(locator_label(&Locator::Lines { start: 10, end: 12 }), "lines 10-12");
        assert_eq!(locator_label(&Locator::Cell { sheet: "Sheet1".to_owned(), row: 1, col: 2 }), "cell Sheet1 row 1 col 2");
        assert_eq!(locator_label(&Locator::MimePart { path: vec![1] }), "mime part 1");
        assert_eq!(locator_label(&Locator::MimePart { path: vec![0, 1] }), "mime part 0.1");
        assert_eq!(locator_label(&Locator::MimePart { path: vec![] }), "mime part root");
        assert_eq!(locator_label(&Locator::MimeText { path: vec![0, 1], start: 3, end: 9 }), "mime part 0.1, text bytes 3–9");
    }

    #[test]
    fn escape_html_leaves_plain_text_unchanged() {
        assert_eq!(escape_html("Matter timeline 2025-03-07"), "Matter timeline 2025-03-07");
        assert_eq!(escape_html(""), "");
    }
}
