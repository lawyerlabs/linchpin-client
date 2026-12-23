use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use craft_wordmodel::control::{ControlKind, ControlLock};
use craft_wordmodel::numbering::ListKind;
use craft_wordmodel::props::{Align, Border, Borders, CharProps, NumRef, RowProps};
use craft_wordmodel::{Block, Blocks, Cell, ContentControl, Document, InlineObject, Paragraph, Row, SectionProps, Table};

const PARTS: [&str; 3] = ["court_heading", "jurat", "backsheet"];
/// Fields in prescribed wording. A field in editable text can go with its paragraph.
const REQUIRED_FIELDS: [&str; 2] = ["deponent_name", "deponent_location"];
const LOCK: ControlLock = ControlLock::SdtContentLocked;

#[derive(serde::Deserialize)]
struct Fields {
    court_name: String,
    court_file_number: String,
    applicants: Vec<String>,
    respondents: Vec<String>,
    deponent_name: String,
    deponent_location: String,
    lawyer_name: String,
    firm_name: String,
    court_location: String,
    lawyer_address: String,
    lawyer_phone: String,
    lawyer_email: String,
    lawyer_lso_number: String,
    lawyer_for: String,
}

impl Fields {
    fn value(&self, name: &str) -> Option<String> {
        match name {
            "court_name" => Some(self.court_name.clone()),
            "court_file_number" => Some(self.court_file_number.clone()),
            "deponent_name" => Some(self.deponent_name.clone()),
            "deponent_location" => Some(self.deponent_location.clone()),
            "lawyer_name" => Some(self.lawyer_name.clone()),
            "firm_name" => Some(self.firm_name.clone()),
            "court_location" => Some(self.court_location.clone()),
            "lawyer_address" => Some(self.lawyer_address.clone()),
            "lawyer_phone" => Some(self.lawyer_phone.clone()),
            "lawyer_email" => Some(self.lawyer_email.clone()),
            "lawyer_lso_number" => Some(self.lawyer_lso_number.clone()),
            "lawyer_for" => Some(self.lawyer_for.clone()),
            n if n.starts_with("applicant_") => {
                let i: usize = n["applicant_".len()..].parse::<usize>().ok()?.checked_sub(1)?;
                self.applicants.get(i).cloned()
            }
            n if n.starts_with("respondent_") => {
                let i: usize = n["respondent_".len()..].parse::<usize>().ok()?.checked_sub(1)?;
                self.respondents.get(i).cloned()
            }
            _ => None,
        }
    }
    fn known_fields(&self) -> HashSet<String> {
        let mut s: HashSet<String> = [
            "court_name",
            "court_file_number",
            "deponent_name",
            "deponent_location",
            "lawyer_name",
            "firm_name",
            "court_location",
            "lawyer_address",
            "lawyer_phone",
            "lawyer_email",
            "lawyer_lso_number",
            "lawyer_for",
        ]
        .iter()
        .map(|x| (*x).to_string())
        .collect();
        for i in 1..=self.applicants.len() {
            s.insert(format!("applicant_{i}"));
        }
        for i in 1..=self.respondents.len() {
            s.insert(format!("respondent_{i}"));
        }
        s
    }
}

#[derive(serde::Deserialize)]
struct Content {
    clauses: Vec<Clause>,
}
#[derive(serde::Deserialize)]
struct Clause {
    slug: String,
    content: String,
    display_order: i64,
    enrichments: Enrichments,
}
#[derive(serde::Deserialize)]
struct Enrichments {
    block: BlockSpec,
}
#[derive(serde::Deserialize)]
struct BlockSpec {
    kind: String,
    edit: String,
    numbering: Option<String>,
    level: Option<u8>,
}

struct Ids(i64);
impl Ids {
    fn next(&mut self) -> i64 {
        self.0 += 1;
        self.0
    }
}

fn control(tag: &str, kind: ControlKind, block: bool, ids: &mut Ids) -> ContentControl {
    let mut c = ContentControl::new(kind);
    c.id = Some(ids.next());
    c.tag = tag.to_string();
    c.lock = LOCK;
    c.block = block;
    c
}

fn para_block(p: Paragraph) -> Arc<Block> {
    Arc::new(Block::Para(p))
}

fn push_field(p: &mut Paragraph, name: &str, fields: &Fields, ids: &mut Ids) {
    push_locked_field(p, name, LOCK, fields, ids);
}

fn push_locked_field(p: &mut Paragraph, name: &str, lock: ControlLock, fields: &Fields, ids: &mut Ids) {
    let props = CharProps::default();
    let mut field = control(&format!("field:{name}"), ControlKind::Text { multi_line: false }, false, ids);
    field.lock = lock;
    p.push_object(InlineObject::ControlStart { control: Box::new(field) }, &props);
    if let Some(v) = fields.value(name) {
        p.push_text(&v, &props);
    }
    p.push_object(InlineObject::ControlEnd, &props);
}

/// Append template text, substituting `{{name}}` with inline field controls.
fn push_template(p: &mut Paragraph, content: &str, lock: ControlLock, fields: &Fields, ids: &mut Ids) {
    let props = CharProps::default();
    let mut rest = content;
    loop {
        match (rest.find("{{"), rest.find("}}")) {
            (Some(a), Some(b)) if b > a + 1 => {
                p.push_text(&rest[..a], &props);
                push_locked_field(p, rest[a + 2..b].trim(), lock, fields, ids);
                rest = &rest[b + 2..];
            }
            _ => {
                p.push_text(rest, &props);
                break;
            }
        }
    }
}

// ---------- layout parts ----------

const MARKER: usize = '\u{fffc}'.len_utf8();

fn bold() -> CharProps {
    CharProps { bold: Some(true), ..Default::default() }
}

fn line(text: &str, align: Align, props: CharProps) -> Paragraph {
    let mut p = Paragraph::with_text(text, props);
    p.props.align = Some(align);
    p.props.space_after = Some(6.0);
    p
}

fn field_line(before: &str, name: &str, after: &str, align: Align, fields: &Fields, ids: &mut Ids) -> Paragraph {
    let mut p = line(before, align, CharProps::default());
    push_field(&mut p, name, fields, ids);
    p.push_text(after, &CharProps::default());
    p
}

/// "A, B and C", each name its own field.
fn party_line(role: &str, count: usize, align: Align, fields: &Fields, ids: &mut Ids) -> Paragraph {
    let mut p = line("", align, CharProps::default());
    for i in 1..=count {
        if i > 1 {
            p.push_text(if i == count { " and " } else { ", " }, &CharProps::default());
        }
        push_field(&mut p, &format!("{role}_{i}"), fields, ids);
    }
    p
}

fn cell(paragraphs: Vec<Paragraph>) -> Cell {
    Cell { props: Default::default(), blocks: paragraphs.into_iter().map(para_block).collect(), controls: Default::default() }
}

fn table(rows: Vec<Vec<Cell>>, grid: Vec<f32>, borders: Borders) -> Arc<Block> {
    let rows = rows
        .into_iter()
        .map(|mut cells| {
            for (c, w) in cells.iter_mut().zip(&grid) {
                c.props.width = Some(*w);
            }
            // A layout row, such as the jurat, must not split across pages.
            let props = RowProps { cant_split: true, ..Default::default() };
            Row { props, cells, controls: Default::default() }
        })
        .collect();
    let mut t = Table { props: Default::default(), grid, rows, controls: Default::default() };
    t.props.fixed = true;
    t.props.borders = Some(borders);
    Arc::new(Block::Table(t))
}

/// Wrap blocks (first and last are paragraphs) in one locked block control.
fn part(name: &str, mut blocks: Blocks, ids: &mut Ids) -> Blocks {
    let start = InlineObject::ControlStart { control: Box::new(control(&format!("part:{name}"), ControlKind::RichText, true, ids)) };
    let props = CharProps::default();
    match Arc::make_mut(blocks.first_mut().expect("part has blocks")) {
        Block::Para(p) => p.insert_object(0, start, &props).expect("insert at 0"),
        Block::Table(_) => unreachable!("a part starts with a paragraph"),
    }
    match Arc::make_mut(blocks.last_mut().expect("part has blocks")) {
        Block::Para(p) => p.push_object(InlineObject::ControlEnd, &props),
        Block::Table(_) => unreachable!("a part ends with a paragraph"),
    }
    blocks
}

/// Explicitly no lines: an absent border falls back to the table style's grid.
fn no_lines() -> Borders {
    Borders::all(Border::default())
}

fn heading_blocks(fields: &Fields, ids: &mut Ids) -> Blocks {
    let plain = CharProps::default;
    let mut court = line("", Align::Center, plain());
    push_field(&mut court, "court_name", fields, ids);
    court.format(0, court.len(), &|c| c.bold = Some(true)).expect("whole paragraph");
    let blocks = vec![
        para_block(field_line("Court File No. ", "court_file_number", "", Align::Right, fields, ids)),
        para_block(line("ONTARIO", Align::Center, bold())),
        para_block(court),
        para_block(line("BETWEEN:", Align::Left, plain())),
        table(
            vec![vec![
                cell(vec![line("", Align::Left, plain())]),
                cell(vec![
                    party_line("applicant", fields.applicants.len(), Align::Center, fields, ids),
                    line(if fields.applicants.len() == 1 { "Applicant" } else { "Applicants" }, Align::Right, plain()),
                    line("- and -", Align::Center, plain()),
                    party_line("respondent", fields.respondents.len(), Align::Center, fields, ids),
                    line(if fields.respondents.len() == 1 { "Respondent" } else { "Respondents" }, Align::Right, plain()),
                ]),
            ]],
            vec![54.0, 414.0],
            no_lines(),
        ),
        para_block(line("AFFIDAVIT", Align::Center, bold())),
    ];
    part("court_heading", blocks, ids)
}

fn jurat_blocks(ids: &mut Ids) -> Blocks {
    let l = |s: &str| line(s, Align::Left, CharProps::default());
    let mut last = l("");
    last.section = Some(Box::new(SectionProps::default()));
    let blocks = vec![
        para_block(l("")),
        table(
            vec![vec![
                cell(vec![
                    l("SWORN before me at the ______________"),
                    l("of ______________________________,"),
                    l("in the Province of Ontario,"),
                    l("on ______________________________."),
                    l(""),
                    l("__________________________________"),
                    l("Commissioner for Taking Affidavits"),
                    l("(or as may be)"),
                ]),
                cell(vec![l(""), l(""), l(""), l(""), l("__________________________________"), l("(Signature of deponent)")]),
            ]],
            vec![234.0, 234.0],
            no_lines(),
        ),
        para_block(last),
    ];
    part("jurat", blocks, ids)
}

fn backsheet_blocks(fields: &Fields, ids: &mut Ids) -> Blocks {
    let plain = CharProps::default;
    let rule = Borders { top: Some(Border::single(0.75)), ..no_lines() };
    let mut court = line("", Align::Center, plain());
    push_field(&mut court, "court_name", fields, ids);
    // Third column: court, document name, then the contact block with close lines.
    let mut title = line("AFFIDAVIT", Align::Center, bold());
    title.props.space_before = Some(12.0);
    // `space` keeps the text clear of the lines above and below it.
    let edge = Some(Border { space: 6.0, ..Border::single(0.75) });
    title.props.borders = Some(Borders { top: edge, bottom: edge, ..Default::default() });
    title.props.space_after = Some(18.0);
    let mut contact = vec![
        field_line("", "firm_name", "", Align::Left, fields, ids),
        field_line("", "lawyer_address", "", Align::Left, fields, ids),
        field_line("", "lawyer_name", "", Align::Left, fields, ids),
        field_line("LSO No. ", "lawyer_lso_number", "", Align::Left, fields, ids),
        field_line("Tel: ", "lawyer_phone", "", Align::Left, fields, ids),
        field_line("Email: ", "lawyer_email", "", Align::Left, fields, ids),
        field_line("Lawyer for the ", "lawyer_for", "", Align::Left, fields, ids),
    ];
    for (i, p) in contact.iter_mut().enumerate() {
        // Space before the lawyer's name and before "Lawyer for the".
        p.props.space_before = Some(if i == 2 || i == 6 { 10.0 } else { 0.0 });
        p.props.space_after = Some(0.0);
    }
    let mut third = vec![
        line("ONTARIO", Align::Center, bold()),
        court,
        field_line("Proceeding commenced at ", "court_location", "", Align::Center, fields, ids),
        title,
    ];
    third.extend(contact);
    let mut last = Paragraph::new();
    last.mark.size = Some(1.0);
    let blocks = vec![
        para_block(field_line("Court File No. ", "court_file_number", "", Align::Right, fields, ids)),
        table(
            vec![vec![
                cell(vec![
                    party_line("applicant", fields.applicants.len(), Align::Left, fields, ids),
                    line(if fields.applicants.len() == 1 { "Applicant" } else { "Applicants" }, Align::Left, plain()),
                ]),
                cell(vec![line("and", Align::Center, plain())]),
                cell(vec![
                    party_line("respondent", fields.respondents.len(), Align::Right, fields, ids),
                    line(if fields.respondents.len() == 1 { "Respondent" } else { "Respondents" }, Align::Right, plain()),
                ]),
            ]],
            vec![290.0, 68.0, 290.0],
            no_lines(),
        ),
        para_block(line("", Align::Left, plain())),
        table(
            vec![vec![cell(vec![line("", Align::Left, plain())]), cell(vec![line("", Align::Left, plain())]), cell(third)]],
            vec![290.0, 68.0, 290.0],
            rule,
        ),
        para_block(last),
    ];
    part("backsheet", blocks, ids)
}

fn body_blocks(content: &Content, fields: &Fields, ids: &mut Ids, num_id: u32) -> Blocks {
    let mut clauses: Vec<&Clause> = content.clauses.iter().collect();
    clauses.sort_by_key(|c| c.display_order);
    let mut out = Vec::new();
    for clause in clauses {
        let spec = &clause.enrichments.block;
        let numbered = spec.numbering.as_deref() == Some("paragraph");
        let level = spec.level.unwrap_or(0);
        if spec.kind == "staff_text" {
            let mut p = Paragraph::new();
            p.push_text(&clause.content, &CharProps::default());
            if numbered {
                p.props.numbering = Some(NumRef { num: num_id, level });
            }
            out.push(para_block(p));
        } else if spec.edit == "locked" {
            let mut p = Paragraph::new();
            p.push_object(
                InlineObject::ControlStart { control: Box::new(control(&format!("fixed:{}", clause.slug), ControlKind::RichText, true, ids)) },
                &CharProps::default(),
            );
            push_template(&mut p, &clause.content, LOCK, fields, ids);
            p.push_object(InlineObject::ControlEnd, &CharProps::default());
            if numbered {
                p.props.numbering = Some(NumRef { num: num_id, level });
            }
            out.push(para_block(p));
        } else {
            let mut p = Paragraph::new();
            // Staff can delete their own paragraph, with the field in it, but can't change the field.
            push_template(&mut p, &clause.content, ControlLock::ContentLocked, fields, ids);
            if numbered {
                p.props.numbering = Some(NumRef { num: num_id, level });
            }
            out.push(para_block(p));
        }
    }
    out
}

fn build_document(content: &Content, fields: &Fields) -> Document {
    let mut doc = Document::new();
    let base = &mut Arc::make_mut(&mut doc.styles).default_chr;
    (base.font, base.size) = (Some("Times New Roman".into()), Some(12.0));
    (base.font_ascii_theme, base.font_hansi_theme) = (None, None);
    let num_id = Arc::make_mut(&mut doc.numbering).add_list(ListKind::Numbered);
    let mut ids = Ids(0);
    let mut body = Vec::new();
    body.extend(heading_blocks(fields, &mut ids));
    body.extend(body_blocks(content, fields, &mut ids, num_id));
    body.extend(jurat_blocks(&mut ids));
    body.extend(backsheet_blocks(fields, &mut ids));
    doc.body = body;
    let mut last = SectionProps::default();
    last.set_landscape(true);
    doc.last_section = last;
    doc
}

// ---------- part ranges ----------

/// Map part name -> (first block index, last block index), validated.
fn part_ranges(body: &Blocks) -> Result<BTreeMap<String, (usize, usize)>, String> {
    let mut starts: BTreeMap<String, usize> = BTreeMap::new();
    let mut ends: BTreeMap<String, usize> = BTreeMap::new();
    let mut start_count: BTreeMap<String, usize> = BTreeMap::new();
    let mut end_count: BTreeMap<String, usize> = BTreeMap::new();
    for (i, b) in body.iter().enumerate() {
        let Block::Para(p) = &**b else { continue };
        for o in &p.objects {
            match o {
                InlineObject::ControlStart { control } if control.tag.starts_with("part:") => {
                    *start_count.entry(control.tag.clone()).or_default() += 1;
                    starts.entry(control.tag.clone()).or_insert(i);
                }
                _ => {}
            }
        }
    }
    // Ends carry no tag: walk with a stack of every open control, recording the
    // block where a part: control closes.
    let mut open: Vec<Option<String>> = Vec::new();
    for (i, b) in body.iter().enumerate() {
        let Block::Para(p) = &**b else { continue };
        for o in &p.objects {
            match o {
                InlineObject::ControlStart { control } => {
                    open.push(if control.tag.starts_with("part:") { Some(control.tag.clone()) } else { None });
                }
                InlineObject::ControlEnd => {
                    if let Some(Some(tag)) = open.pop() {
                        *end_count.entry(tag.clone()).or_default() += 1;
                        ends.entry(tag).or_insert(i);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = BTreeMap::new();
    for name in PARTS {
        let tag = format!("part:{name}");
        match (start_count.get(&tag).copied(), end_count.get(&tag).copied()) {
            (None, _) => return Err(format!("part {name} is missing")),
            (Some(n), _) if n > 1 => return Err(format!("part {name} occurs {n} times")),
            (Some(1), None) => return Err(format!("part {name} start has no matching end")),
            (Some(1), Some(n)) if n > 1 => return Err(format!("part {name} end occurs {n} times")),
            (Some(1), Some(1)) => {
                let (s, e) = (starts[&tag], ends[&tag]);
                if s > e {
                    return Err(format!("part {name} end precedes its start"));
                }
                out.insert(name.to_string(), (s, e));
            }
            _ => return Err(format!("part {name} is malformed")),
        }
    }
    // Any other part: tag seen?
    for tag in start_count.keys().chain(end_count.keys()) {
        if !PARTS.iter().any(|n| format!("part:{n}") == *tag) {
            return Err(format!("unknown part tag {tag}"));
        }
    }
    let order: Vec<usize> = PARTS.iter().map(|n| out[*n].0).collect();
    if order != {
        let mut sorted = order.clone();
        sorted.sort_unstable();
        sorted
    } || order.windows(2).any(|w| w[0] >= w[1])
    {
        return Err("parts are out of order".to_string());
    }
    Ok(out)
}

fn all_controls(doc: &Document) -> Vec<ContentControl> {
    let mut out = Vec::new();
    craft_wordmodel::control::walk_controls(&doc.body, &mut |c| out.push(c.clone()));
    out
}

fn validate_apply(doc: &Document, fields: &Fields) -> Result<BTreeMap<String, (usize, usize)>, String> {
    let ranges = part_ranges(&doc.body)?;
    let known = fields.known_fields();
    let mut seen_fixed = false;
    let mut present: HashSet<String> = HashSet::new();
    let mut outside = Vec::new();
    for (i, b) in doc.body.iter().enumerate() {
        if !ranges.values().any(|(s, e)| (*s..=*e).contains(&i)) {
            outside.push(b.clone());
        }
    }
    craft_wordmodel::control::walk_controls(&outside, &mut |c| {
        if let Some(n) = c.tag.strip_prefix("field:") {
            present.insert(n.to_string());
        }
    });
    for c in all_controls(doc) {
        if let Some(rest) = c.tag.strip_prefix("part:") {
            if !PARTS.contains(&rest) {
                return Err(format!("unknown control tag {}", c.tag));
            }
        } else if let Some(rest) = c.tag.strip_prefix("field:") {
            if !known.contains(rest) {
                return Err(format!("unknown control tag {}", c.tag));
            }
        } else if c.tag.starts_with("fixed:") {
            seen_fixed = true;
        }
    }
    if !seen_fixed {
        return Err("a fixed: block is missing".to_string());
    }
    for req in REQUIRED_FIELDS {
        if !present.contains(req) {
            return Err(format!("field:{req} is missing"));
        }
    }
    Ok(ranges)
}

// ---------- field text replacement ----------

fn obj_offsets(text: &str) -> Vec<usize> {
    text.char_indices().filter(|(_, c)| *c == '\u{fffc}').map(|(i, _)| i).collect()
}

/// Set the text of every `field:` control in a paragraph, back to front so offsets stay valid.
fn set_fields_in_para(p: &mut Paragraph, fields: &Fields) {
    let mut open: Vec<(usize, String)> = Vec::new();
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    for (off, o) in p.objects_with_offsets() {
        match o {
            InlineObject::ControlStart { control } => open.push((off + MARKER, control.tag.clone())),
            InlineObject::ControlEnd => {
                if let Some((start, tag)) = open.pop()
                    && let Some(value) = tag.strip_prefix("field:").and_then(|n| fields.value(n))
                {
                    found.push((start, off, value));
                }
            }
            _ => {}
        }
    }
    for (start, end, value) in found.into_iter().rev() {
        if p.text[start..end] == value {
            continue;
        }
        let props = p.props_of_char(if start < end { start } else { start - MARKER }).clone();
        p.delete(start, end).expect("range inside the control");
        p.insert_text(start, &value, &props).expect("offset inside the control");
    }
}

fn set_fields_in_block(b: &mut Block, fields: &Fields) {
    match b {
        Block::Para(p) => set_fields_in_para(p, fields),
        Block::Table(t) => {
            for r in &mut t.rows {
                for c in &mut r.cells {
                    for blk in &mut c.blocks {
                        set_fields_in_block(Arc::make_mut(blk), fields);
                    }
                }
            }
        }
    }
}

/// The visible text of blocks, with row and cell boundaries.
fn layout_text(blocks: &[Arc<Block>], out: &mut String) {
    for b in blocks {
        match &**b {
            Block::Para(p) => {
                out.extend(p.text.chars().filter(|c| *c != '\u{fffc}'));
                out.push('\n');
            }
            Block::Table(t) => {
                for r in &t.rows {
                    out.push_str("[row]");
                    for c in &r.cells {
                        out.push_str("[cell]");
                        layout_text(&c.blocks, out);
                    }
                }
            }
        }
    }
}

fn part_blocks(name: &str, fields: &Fields, ids: &mut Ids) -> Blocks {
    match name {
        "court_heading" => heading_blocks(fields, ids),
        "jurat" => jurat_blocks(ids),
        _ => backsheet_blocks(fields, ids),
    }
}

/// Each part must hold exactly what the saved field values built. The editor puts text typed at
/// the edge of a locked part in the part's own paragraph, and saving moves it inside the control,
/// so rebuilding the part would drop it. Anything unexpected is a refusal, never a loss.
fn check_parts_untouched(doc: &Document, saved: &Fields) -> Result<(), String> {
    for (name, (s, e)) in part_ranges(&doc.body)? {
        let (mut found, mut expected) = (String::new(), String::new());
        layout_text(&doc.body[s..=e], &mut found);
        layout_text(&part_blocks(&name, saved, &mut Ids(0)), &mut expected);
        if found != expected {
            return Err(format!("part {name} does not match its saved field values; text may have been typed in or beside it"));
        }
    }
    let mut wrong = None;
    each_field(&doc.body, &mut |name, text| {
        if saved.value(name).as_deref() != Some(text) {
            wrong.get_or_insert(name.to_string());
        }
    });
    match wrong {
        Some(name) => Err(format!("field {name} does not hold its saved value; other text may have moved into it")),
        None => Ok(()),
    }
}

/// Call `f` with the name and text of every `field:` control, also when it spans paragraphs.
fn each_field(blocks: &Blocks, f: &mut dyn FnMut(&str, &str)) {
    let mut open: Vec<(String, String)> = Vec::new();
    for b in blocks {
        match &**b {
            Block::Para(p) => {
                let mut objects = p.objects.iter();
                for ch in p.text.chars() {
                    if ch != '\u{fffc}' {
                        open.iter_mut().for_each(|(_, s)| s.push(ch));
                        continue;
                    }
                    match objects.next() {
                        Some(InlineObject::ControlStart { control }) => open.push((control.tag.clone(), String::new())),
                        Some(InlineObject::ControlEnd) => {
                            if let Some((tag, text)) = open.pop()
                                && let Some(name) = tag.strip_prefix("field:")
                            {
                                f(name, &text);
                            }
                        }
                        _ => {}
                    }
                }
                open.iter_mut().for_each(|(_, s)| s.push('\n'));
            }
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| each_field(&c.blocks, f)),
        }
    }
    open.iter().filter_map(|(tag, text)| Some((tag.strip_prefix("field:")?, text))).for_each(|(n, s)| f(n, s));
}

fn do_apply(doc: &Document, saved: &Fields, fields: &Fields) -> Result<Document, String> {
    let ranges = validate_apply(doc, fields)?;
    check_parts_untouched(doc, saved)?;
    let max_id = all_controls(doc).iter().filter_map(|c| c.id).max().unwrap_or(0);
    let mut ids = Ids(max_id);
    let mut new_doc = doc.clone();
    // Preserve non-part segments, updating their field texts in place.
    let segs: Vec<(usize, usize)> = {
        let mut v = Vec::new();
        let mut cur = 0usize;
        for name in PARTS {
            let (s, e) = ranges[name];
            if s > cur {
                v.push((cur, s - 1));
            }
            cur = e + 1;
        }
        if cur < doc.body.len() {
            v.push((cur, doc.body.len() - 1));
        }
        v
    };
    let mut body: Blocks = Vec::new();
    let mut seg_idx = 0usize;
    let push_seg = |body: &mut Blocks, (a, b): (usize, usize)| {
        for blk in &doc.body[a..=b] {
            let mut blk = blk.clone();
            set_fields_in_block(Arc::make_mut(&mut blk), fields);
            body.push(blk);
        }
    };
    for name in PARTS {
        while seg_idx < segs.len() && segs[seg_idx].1 < ranges[name].0 {
            let seg = segs[seg_idx];
            push_seg(&mut body, seg);
            seg_idx += 1;
        }
        body.extend(part_blocks(name, fields, &mut ids));
    }
    while seg_idx < segs.len() {
        let seg = segs[seg_idx];
        push_seg(&mut body, seg);
        seg_idx += 1;
    }
    new_doc.body = body;
    Ok(new_doc)
}

// ---------- compare ----------

fn outside_blocks(doc: &Document) -> Result<Vec<Block>, String> {
    let ranges = part_ranges(&doc.body)?;
    let mut out = Vec::new();
    let mut cur = 0usize;
    for name in PARTS {
        let (s, e) = ranges[name];
        for blk in &doc.body[cur..s] {
            out.push((**blk).clone());
        }
        cur = e + 1;
    }
    for blk in &doc.body[cur..] {
        out.push((**blk).clone());
    }
    Ok(out)
}

fn obj_token(o: &InlineObject) -> String {
    match o {
        InlineObject::ControlStart { control } => {
            format!("start:{}:{}:{:?}:{:?}", control.tag, control.kind.name(), control.lock, control.id)
        }
        InlineObject::ControlEnd => "end".to_string(),
        other => format!("{:?}", other),
    }
}

/// (char, props) tokens, with field-control contents replaced by a placeholder.
fn masked_para(p: &Paragraph) -> Vec<String> {
    let mut out = Vec::new();
    let mut k = 0usize; // object index
    let mut in_field = false;
    let mut cursor = 0usize;
    let mut run_props: Vec<(usize, usize, &CharProps)> = Vec::new();
    for r in &p.runs {
        run_props.push((cursor, cursor + r.len, &r.props));
        cursor += r.len;
    }
    let props_at = |off: usize| -> &CharProps { run_props.iter().find(|(a, b, _)| off >= *a && off < *b).map(|(_, _, pr)| *pr).unwrap_or(&p.mark) };
    for (off, ch) in p.text.char_indices() {
        if ch == '\u{fffc}' {
            let o = p.objects.get(k).cloned();
            k += 1;
            match o {
                Some(InlineObject::ControlStart { control }) if control.tag.starts_with("field:") => {
                    out.push(format!("FIELD-START:{}", control.tag));
                    in_field = true;
                }
                Some(InlineObject::ControlEnd) if in_field => {
                    out.push("FIELD-END".to_string());
                    in_field = false;
                }
                Some(o) => out.push(obj_token(&o)),
                None => out.push("OBJ?".to_string()),
            }
        } else if !in_field {
            out.push(format!("{:?}@{:?}", ch, props_at(off)));
        }
    }
    out
}

fn diff_para(pa: &Paragraph, pb: &Paragraph, na: &craft_wordmodel::Numbering, nb: &craft_wordmodel::Numbering, path: &str, diffs: &mut Vec<String>) {
    if masked_para(pa) != masked_para(pb) {
        diffs.push(format!("{path}: text/runs differ"));
    }
    if format!("{:?}", pa.props) != format!("{:?}", pb.props) {
        diffs.push(format!("{path}: paragraph properties differ"));
    }
    if format!("{:?}", pa.section) != format!("{:?}", pb.section) {
        diffs.push(format!("{path}: section break differs"));
    }
    let ra = pa.props.numbering;
    let rb = pb.props.numbering;
    if ra != rb {
        diffs.push(format!("{path}: numbering reference differs ({ra:?} vs {rb:?})"));
    } else if let (Some(x), Some(y)) = (ra, rb) {
        let la = na.level(x.num, x.level);
        let lb = nb.level(y.num, y.level);
        if format!("{:?}", la) != format!("{:?}", lb) {
            diffs.push(format!("{path}: numbering definition differs"));
        }
    }
}

fn diff_blocks(ba: &[Block], bb: &[Block], na: &craft_wordmodel::Numbering, nb: &craft_wordmodel::Numbering, path: &str, diffs: &mut Vec<String>) {
    if ba.len() != bb.len() {
        diffs.push(format!("{path}: block count differs ({} vs {})", ba.len(), bb.len()));
        return;
    }
    for (i, (a, b)) in ba.iter().zip(bb.iter()).enumerate() {
        let p = format!("{path}[{i}]");
        match (a, b) {
            (Block::Para(pa), Block::Para(pb)) => diff_para(pa, pb, na, nb, &p, diffs),
            (Block::Table(ta), Block::Table(tb)) => diff_table(ta, tb, na, nb, &p, diffs),
            _ => diffs.push(format!("{p}: block kind differs")),
        }
    }
}

fn diff_table(ta: &Table, tb: &Table, na: &craft_wordmodel::Numbering, nb: &craft_wordmodel::Numbering, path: &str, diffs: &mut Vec<String>) {
    if format!("{:?}", ta.props) != format!("{:?}", tb.props) || ta.grid != tb.grid {
        diffs.push(format!("{path}: table properties/grid differ"));
    }
    if ta.rows.len() != tb.rows.len() {
        diffs.push(format!("{path}: row count differs"));
        return;
    }
    for (ri, (ra, rb)) in ta.rows.iter().zip(tb.rows.iter()).enumerate() {
        if format!("{:?}", ra.props) != format!("{:?}", rb.props) || ra.cells.len() != rb.cells.len() {
            diffs.push(format!("{path}.row[{ri}]: row differs"));
            continue;
        }
        for (ci, (ca, cb)) in ra.cells.iter().zip(rb.cells.iter()).enumerate() {
            if format!("{:?}", ca.props) != format!("{:?}", cb.props) {
                diffs.push(format!("{path}.row[{ri}].cell[{ci}]: cell properties differ"));
            }
            let a_blocks: Vec<Block> = ca.blocks.iter().map(|b| (**b).clone()).collect();
            let b_blocks: Vec<Block> = cb.blocks.iter().map(|b| (**b).clone()).collect();
            diff_blocks(&a_blocks, &b_blocks, na, nb, &format!("{path}.row[{ri}].cell[{ci}]"), diffs);
        }
    }
}

fn compare_docs(a: &Document, b: &Document) -> Result<Vec<String>, String> {
    let (oa, ob) = (outside_blocks(a)?, outside_blocks(b)?);
    let mut diffs = Vec::new();
    diff_blocks(&oa, &ob, &a.numbering, &b.numbering, "body", &mut diffs);
    Ok(diffs)
}

// ---------- io helpers ----------

fn read_json<T: for<'de> serde::Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_str(&s).map_err(|e| format!("parse {}: {e}", path.display()))
}

fn read_docx(path: &Path) -> Result<Document, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    craft_docx::read(&bytes).map_err(|e| format!("read docx {}: {e}", path.display()))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename to {}: {e}", path.display())
    })
}

fn write_docx(path: &Path, doc: &Document) -> Result<(), String> {
    let bytes = craft_docx::write(doc).map_err(|e| format!("write docx: {e}"))?;
    write_atomic(path, &bytes)
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

// ---------- commands ----------

fn cmd_build(content_path: &Path, fields_path: &Path, out: &Path) -> Result<(), String> {
    let content: Content = read_json(content_path)?;
    let fields: Fields = read_json(fields_path)?;
    write_docx(out, &build_document(&content, &fields))
}

fn cmd_apply(inp: &Path, saved_path: &Path, fields_path: &Path, out: &Path) -> Result<(), String> {
    if same_path(inp, out) {
        return Err("refusing to write over the input file".to_string());
    }
    let fields: Fields = read_json(fields_path)?;
    let saved: Fields = read_json(saved_path)?;
    let doc = read_docx(inp)?;
    let new_doc = do_apply(&doc, &saved, &fields)?;
    write_docx(out, &new_doc)
}

fn cmd_compare(before: &Path, after: &Path) -> Result<(), String> {
    let (a, b) = (read_docx(before)?, read_docx(after)?);
    let diffs = compare_docs(&a, &b)?;
    if diffs.is_empty() {
        let n = outside_blocks(&a).map(|v| v.len()).unwrap_or(0);
        println!("identical: {n} blocks");
        Ok(())
    } else {
        for d in &diffs {
            eprintln!("difference: {d}");
        }
        Err(format!("{} difference(s)", diffs.len()))
    }
}

/// Print the text inside each locked control, for the browser test to compare.
fn cmd_locked(path: &Path) -> Result<(), String> {
    fn go(blocks: &Blocks, open: &mut Vec<(String, String)>, out: &mut Vec<(String, String)>) {
        for b in blocks {
            match &**b {
                Block::Para(p) => {
                    let mut k = 0;
                    for ch in p.text.chars() {
                        if ch != '\u{fffc}' {
                            open.iter_mut().for_each(|(_, s)| s.push(ch));
                            continue;
                        }
                        match p.objects.get(k) {
                            Some(InlineObject::ControlStart { control }) => open.push((control.tag.clone(), format!("{:?}|", control.lock))),
                            Some(InlineObject::ControlEnd) => out.extend(open.pop()),
                            _ => {}
                        }
                        k += 1;
                    }
                    open.iter_mut().for_each(|(_, s)| {
                        s.push_str(&format!("|{:?}/{:?}\n", p.props.align, p.run_ranges().map(|(_, c)| c.bold).collect::<Vec<_>>()))
                    });
                }
                Block::Table(t) => {
                    for r in &t.rows {
                        open.iter_mut().for_each(|(_, s)| s.push_str("[row]"));
                        for c in &r.cells {
                            open.iter_mut().for_each(|(_, s)| s.push_str("[cell]"));
                            go(&c.blocks, open, out);
                        }
                    }
                }
            }
        }
    }
    let doc = read_docx(path)?;
    let mut out = Vec::new();
    go(&doc.body, &mut Vec::new(), &mut out);
    println!("{}", serde_json::to_string(&out).map_err(|e| e.to_string())?);
    Ok(())
}

fn cmd_damage(inp: &Path, kind: &str, out: &Path) -> Result<(), String> {
    let mut doc = read_docx(inp)?;
    match kind {
        "missing-part" => {
            let ranges = part_ranges(&doc.body)?;
            let (s, e) = ranges["jurat"];
            doc.body.drain(s..=e);
        }
        "duplicate-part" => {
            let ranges = part_ranges(&doc.body)?;
            let (s, e) = ranges["court_heading"];
            let dup: Blocks = doc.body[s..=e].to_vec();
            let at = e + 1;
            for (j, blk) in dup.into_iter().enumerate() {
                doc.body.insert(at + j, blk);
            }
        }
        "unknown-tag" => {
            let mut p = Paragraph::new();
            let mut ids = Ids(9000);
            p.push_object(
                InlineObject::ControlStart {
                    control: Box::new(control("field:unknown_field", ControlKind::Text { multi_line: false }, false, &mut ids)),
                },
                &CharProps::default(),
            );
            p.push_text("UNKNOWN", &CharProps::default());
            p.push_object(InlineObject::ControlEnd, &CharProps::default());
            doc.body.insert(1.min(doc.body.len()), para_block(p));
        }
        "missing-field" => {
            let mut found = false;
            for blk in doc.body.iter_mut() {
                if let Block::Para(p) = Arc::make_mut(blk) {
                    let offsets = obj_offsets(&p.text);
                    let mut si = None;
                    let mut ei = None;
                    for (k, o) in p.objects.iter().enumerate() {
                        if let InlineObject::ControlStart { control } = o {
                            if control.tag == "field:deponent_name" {
                                si = Some(k);
                            }
                        } else if matches!(o, InlineObject::ControlEnd) && si.is_some() && ei.is_none() {
                            ei = Some(k);
                        }
                    }
                    if let (Some(si), Some(ei)) = (si, ei)
                        && let (Some(&so), Some(&eo)) = (offsets.get(si), offsets.get(ei))
                    {
                        let _ = p.delete(so, eo + 3);
                        found = true;
                        break;
                    }
                }
            }
            if !found {
                return Err("no field:deponent_name control found to remove".to_string());
            }
        }
        other => return Err(format!("unknown damage kind {other}")),
    }
    write_docx(out, &doc)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let result: Result<(), String> = match args.get(1).map(String::as_str) {
        Some("build") if args.len() == 5 => cmd_build(&PathBuf::from(&args[2]), &PathBuf::from(&args[3]), &PathBuf::from(&args[4])),
        Some("apply") if args.len() == 6 => {
            cmd_apply(&PathBuf::from(&args[2]), &PathBuf::from(&args[3]), &PathBuf::from(&args[4]), &PathBuf::from(&args[5]))
        }
        Some("compare") if args.len() == 4 => cmd_compare(&PathBuf::from(&args[2]), &PathBuf::from(&args[3])),
        Some("locked") if args.len() == 3 => cmd_locked(&PathBuf::from(&args[2])),
        Some("damage") if args.len() == 5 => cmd_damage(&PathBuf::from(&args[2]), &args[3], &PathBuf::from(&args[4])),
        _ => Err("usage: draft-layout build|apply|compare|locked|damage ...".to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            if args.get(1).map(String::as_str) == Some("compare") { ExitCode::from(1) } else { ExitCode::from(2) }
        }
    }
}
