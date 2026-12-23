use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use craft_wordmodel::control::walk_controls;
use craft_wordmodel::props::{CharProps, NumRef};
use craft_wordmodel::{Block, Cell, Document, Paragraph, Row, Table};
use std::sync::Arc;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_draft-layout"))
}
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name)
}
fn run(args: &[&str]) -> Output {
    Command::new(bin()).args(args).output().expect("run draft-layout")
}
fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("draft-layout-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn read_doc(path: &Path) -> Document {
    craft_docx::read(&std::fs::read(path).unwrap()).unwrap()
}
fn all_text(doc: &Document) -> String {
    let mut out = String::new();
    fn go(blocks: &craft_wordmodel::Blocks, out: &mut String) {
        for b in blocks {
            match &**b {
                Block::Para(p) => out.push_str(&p.plain_text()),
                Block::Table(t) => {
                    for r in &t.rows {
                        for c in &r.cells {
                            go(&c.blocks, out);
                        }
                    }
                }
            }
        }
    }
    go(&doc.body, &mut out);
    out
}

#[test]
fn build_has_parts_fields_and_locks() {
    let d = tmpdir("build");
    let out = d.join("built.docx");
    let r = run(&["build", fixture("content.json").to_str().unwrap(), fixture("fields-1.json").to_str().unwrap(), out.to_str().unwrap()]);
    assert!(r.status.success(), "stderr: {}", String::from_utf8_lossy(&r.stderr));
    let doc = read_doc(&out);
    let mut tags: Vec<String> = Vec::new();
    walk_controls(&doc.body, &mut |c| tags.push(c.tag.clone()));
    for want in
        ["part:court_heading", "part:jurat", "part:backsheet", "fixed:oath", "field:deponent_name", "field:deponent_location", "field:respondent_1"]
    {
        assert!(tags.iter().any(|t| t == want), "missing control {want} in {tags:?}");
    }
    let mut locks_ok = true;
    walk_controls(&doc.body, &mut |c| {
        if c.tag.starts_with("part:") || c.tag.starts_with("fixed:") || c.tag.starts_with("field:") {
            locks_ok &= !c.lock.can_edit();
        }
    });
    assert!(locks_ok, "a part/fixed/field control is not SdtContentLocked");
    // Unique ids.
    let mut ids: Vec<i64> = Vec::new();
    walk_controls(&doc.body, &mut |c| ids.push(c.id.expect("control without id")));
    assert_eq!(ids.len(), ids.iter().collect::<std::collections::HashSet<_>>().len(), "duplicate control ids");
    // Numbering is real: numbered paragraphs carry a NumRef resolving in the numbering.
    let numbered: Vec<&Paragraph> = doc.body.iter().filter_map(|b| b.as_para()).filter(|p| p.props.numbering.is_some()).collect();
    assert_eq!(numbered.len(), 2, "expected witness + staff_text numbered paragraphs");
    for p in &numbered {
        let nr = p.props.numbering.unwrap();
        assert!(doc.numbering.level(nr.num, nr.level).is_some(), "numbering does not resolve");
    }
}

#[test]
fn apply_after_model_edit_preserves_unrelated_blocks() {
    let d = tmpdir("edit");
    let built = d.join("built.docx");
    assert!(
        run(&["build", fixture("content.json").to_str().unwrap(), fixture("fields-1.json").to_str().unwrap(), built.to_str().unwrap()])
            .status
            .success()
    );
    // Edit in the model: bold numbered staff paragraph, a 2x2 table, unicode text.
    let mut doc = read_doc(&built);
    let num_id = doc.body.iter().filter_map(|b| b.as_para()).filter_map(|p| p.props.numbering).next().expect("a numbered paragraph").num;
    let mut bold = Paragraph::new();
    let cp = CharProps { bold: Some(true), ..Default::default() };
    bold.push_text("Zoë Çelik", &cp);
    bold.props.numbering = Some(NumRef { num: num_id, level: 0 });
    let table = Table {
        props: Default::default(),
        grid: vec![200.0, 200.0],
        rows: vec![
            Row { props: Default::default(), cells: vec![Cell::with_text("a1"), Cell::with_text("a2")], controls: Default::default() },
            Row { props: Default::default(), cells: vec![Cell::with_text("b1"), Cell::with_text("b2")], controls: Default::default() },
        ],
        controls: Default::default(),
    };
    // Insert just before the jurat part (find its first paragraph).
    let jurat_at = doc
        .body
        .iter()
        .position(|b| matches!(&**b, Block::Para(p) if p.objects.iter().any(|o| matches!(o, craft_wordmodel::InlineObject::ControlStart { control } if control.tag == "part:jurat"))))
        .expect("jurat part");
    doc.body.insert(jurat_at, Arc::new(Block::Table(table)));
    doc.body.insert(jurat_at, Arc::new(Block::Para(bold)));
    let edited = d.join("edited.docx");
    std::fs::write(&edited, craft_docx::write(&doc).unwrap()).unwrap();

    let applied = d.join("applied.docx");
    let r = run(&[
        "apply",
        edited.to_str().unwrap(),
        fixture("fields-1.json").to_str().unwrap(),
        fixture("fields-2.json").to_str().unwrap(),
        applied.to_str().unwrap(),
    ]);
    assert!(r.status.success(), "stderr: {}", String::from_utf8_lossy(&r.stderr));

    let cmp = run(&["compare", edited.to_str().unwrap(), applied.to_str().unwrap()]);
    assert!(cmp.status.success(), "compare failed: {}", String::from_utf8_lossy(&cmp.stderr));

    let text = all_text(&read_doc(&applied));
    assert!(text.contains("Zoë Çelik"));
    assert!(!text.contains("SAMPLE RESPONDENT ONE"), "old respondent name survived");
    assert!(text.matches("RENAMED RESPONDENT É & <CO>").count() >= 3, "renamed respondent should be in body, heading and backsheet: {text}");
    assert!(text.matches("SAMPLE RESPONDENT THREE").count() >= 2, "third respondent missing from heading/backsheet");
    assert!(text.contains("CV-00-00000000-0000"));
    for contact in ["Tel: 555-555-0199", "Email: new.lawyer@example.com", "LSO No. 00000A", "Proceeding commenced at Sampletown"] {
        assert!(text.contains(contact), "backsheet lacks {contact}");
    }

    // Third column of the backsheet, in order: court, document name, contact block.
    let doc = read_doc(&applied);
    let backsheet = doc.body.iter().rev().find_map(|b| if let Block::Table(t) = &**b { Some(t) } else { None }).expect("backsheet table");
    let columns: Vec<String> = backsheet.rows[0]
        .cells
        .iter()
        .map(|c| c.blocks.iter().filter_map(|b| if let Block::Para(p) = &**b { Some(p.plain_text()) } else { None }).collect())
        .collect();
    assert_eq!((columns.len(), columns[0].as_str(), columns[1].as_str()), (3, "", ""));
    let order = ["ONTARIO", "SUPERIOR COURT OF JUSTICE", "Proceeding commenced at", "AFFIDAVIT", "SAMPLE FIRM", "Tel:", "Lawyer for the"];
    let at: Vec<usize> = order.iter().map(|s| columns[2].find(s).unwrap_or_else(|| panic!("third column lacks {s}"))).collect();
    assert!(at.is_sorted(), "third column order: {}", columns[2]);

    let doc = read_doc(&applied);
    let secs = doc.sections();
    assert_eq!(secs.len(), 2, "expected portrait + landscape sections");
    assert!(!secs[0].1.landscape, "first section must be portrait");
    assert!(secs[1].1.landscape, "last section must be landscape");
}

#[test]
fn damage_kinds_are_refused_without_output() {
    let d = tmpdir("damage");
    let built = d.join("built.docx");
    assert!(
        run(&["build", fixture("content.json").to_str().unwrap(), fixture("fields-1.json").to_str().unwrap(), built.to_str().unwrap()])
            .status
            .success()
    );
    for kind in ["missing-part", "duplicate-part", "unknown-tag", "missing-field"] {
        let damaged = d.join(format!("{kind}.docx"));
        let r = run(&["damage", built.to_str().unwrap(), kind, damaged.to_str().unwrap()]);
        assert!(r.status.success(), "{kind} damage failed: {}", String::from_utf8_lossy(&r.stderr));
        let out = d.join(format!("{kind}-out.docx"));
        let r = run(&[
            "apply",
            damaged.to_str().unwrap(),
            fixture("fields-1.json").to_str().unwrap(),
            fixture("fields-2.json").to_str().unwrap(),
            out.to_str().unwrap(),
        ]);
        assert_eq!(r.status.code(), Some(2), "{kind}: expected exit 2, got {:?}: {}", r.status, String::from_utf8_lossy(&r.stderr));
        assert!(!out.exists(), "{kind}: output file was created");
    }
}

#[test]
fn applying_same_fields_twice_is_stable() {
    let d = tmpdir("twice");
    let built = d.join("built.docx");
    assert!(
        run(&["build", fixture("content.json").to_str().unwrap(), fixture("fields-1.json").to_str().unwrap(), built.to_str().unwrap()])
            .status
            .success()
    );
    let once = d.join("once.docx");
    let twice = d.join("twice.docx");
    assert!(
        run(&[
            "apply",
            built.to_str().unwrap(),
            fixture("fields-1.json").to_str().unwrap(),
            fixture("fields-1.json").to_str().unwrap(),
            once.to_str().unwrap()
        ])
        .status
        .success()
    );
    assert!(
        run(&[
            "apply",
            once.to_str().unwrap(),
            fixture("fields-1.json").to_str().unwrap(),
            fixture("fields-1.json").to_str().unwrap(),
            twice.to_str().unwrap()
        ])
        .status
        .success()
    );
    let cmp = run(&["compare", once.to_str().unwrap(), twice.to_str().unwrap()]);
    assert!(cmp.status.success(), "compare after second apply failed: {}", String::from_utf8_lossy(&cmp.stderr));
}

fn part_edge(doc: &Document, tag: &str, end: bool) -> usize {
    let at = doc
        .body
        .iter()
        .position(|b| matches!(&**b, Block::Para(p) if p.objects.iter().any(|o| matches!(o, craft_wordmodel::InlineObject::ControlStart { control } if control.tag == tag))))
        .expect("part start");
    if !end {
        return at;
    }
    let title = |b: &Arc<Block>| matches!(&**b, Block::Para(p) if p.plain_text().contains("AFFIDAVIT"));
    at + doc.body[at..].iter().position(title).expect("title")
}

/// Typing at the edge of a locked part puts the text in the part's own paragraph, outside the
/// control. Apply must never drop it silently.
#[test]
fn staff_text_beside_a_locked_part_is_never_lost() {
    let d = tmpdir("beside");
    let built = d.join("built.docx");
    let (content, one, two) = (fixture("content.json"), fixture("fields-1.json"), fixture("fields-2.json"));
    assert!(run(&["build", content.to_str().unwrap(), one.to_str().unwrap(), built.to_str().unwrap()]).status.success());
    for (name, end) in [("before-start", false), ("after-end", true)] {
        let mut doc = read_doc(&built);
        let at = part_edge(&doc, "part:court_heading", end);
        let Block::Para(p) = Arc::make_mut(&mut doc.body[at]) else { panic!("paragraph") };
        let off = if end { p.text.len() } else { 0 };
        p.insert_text(off, "STAFF WORDS", &CharProps::default()).unwrap();
        let edited = d.join(format!("{name}.docx"));
        std::fs::write(&edited, craft_docx::write(&doc).unwrap()).unwrap();
        let out = d.join(format!("{name}-out.docx"));
        let r = run(&["apply", edited.to_str().unwrap(), fixture("fields-1.json").to_str().unwrap(), two.to_str().unwrap(), out.to_str().unwrap()]);
        if r.status.success() {
            assert!(all_text(&read_doc(&out)).contains("STAFF WORDS"), "{name}: Apply dropped staff text without an error");
        } else {
            assert_eq!(r.status.code(), Some(2), "{name}: {}", String::from_utf8_lossy(&r.stderr));
            assert!(!out.exists(), "{name}: output written after a refusal");
        }
    }
}

/// Staff can copy a field, so one paragraph can hold it twice.
#[test]
fn a_field_used_twice_in_one_paragraph_changes_in_both_places() {
    let d = tmpdir("twice-in-para");
    let built = d.join("built.docx");
    let (content, one, two) = (fixture("content.json"), fixture("fields-1.json"), fixture("fields-2.json"));
    assert!(run(&["build", content.to_str().unwrap(), one.to_str().unwrap(), built.to_str().unwrap()]).status.success());
    let mut doc = read_doc(&built);
    let at = doc.body.iter().position(|b| matches!(&**b, Block::Para(p) if p.plain_text().contains("I am a witness"))).unwrap();
    let Block::Para(p) = Arc::make_mut(&mut doc.body[at]) else { panic!("paragraph") };
    let copy = p.clone();
    p.append(copy);
    let edited = d.join("edited.docx");
    std::fs::write(&edited, craft_docx::write(&doc).unwrap()).unwrap();
    let out = d.join("out.docx");
    let r = run(&["apply", edited.to_str().unwrap(), fixture("fields-1.json").to_str().unwrap(), two.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let doc = read_doc(&out);
    let p = doc.body.iter().filter_map(|b| b.as_para()).find(|p| p.plain_text().contains("I am a witness")).unwrap();
    assert_eq!(p.plain_text().matches("RENAMED RESPONDENT É & <CO>").count(), 2, "{}", p.plain_text());
    assert_eq!(p.plain_text().matches("I am a witness in this proceeding against").count(), 2);
}

/// Staff can delete their own paragraph even if it holds a field. Apply must accept that.
#[test]
fn a_deleted_staff_paragraph_with_a_field_is_accepted() {
    let d = tmpdir("deleted");
    let built = d.join("built.docx");
    let (content, one, two) = (fixture("content.json"), fixture("fields-1.json"), fixture("fields-2.json"));
    assert!(run(&["build", content.to_str().unwrap(), one.to_str().unwrap(), built.to_str().unwrap()]).status.success());
    let mut doc = read_doc(&built);
    doc.body.retain(|b| !matches!(&**b, Block::Para(p) if p.plain_text().contains("I am a witness")));
    let (edited, out) = (d.join("edited.docx"), d.join("out.docx"));
    std::fs::write(&edited, craft_docx::write(&doc).unwrap()).unwrap();
    let r = run(&["apply", edited.to_str().unwrap(), one.to_str().unwrap(), two.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
}
