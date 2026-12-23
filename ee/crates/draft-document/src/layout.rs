//! Layout parts, version 1. A published version never changes; a correction adds a version.

use std::sync::Arc;

use craft_wordmodel::control::{ControlKind, ControlLock};
use craft_wordmodel::props::{Align, Border, Borders, CharProps, RowProps};
use craft_wordmodel::{Block, Blocks, Cell, ContentControl, InlineObject, Paragraph, Row, SectionProps, Table};
use linchpin_draft_contract::{FieldType, Resolved, field_tag};

use crate::{Input, Refused};

pub(crate) struct Ids(pub i64);

impl Ids {
    pub(crate) fn next(&mut self) -> i64 {
        self.0 += 1;
        self.0
    }
}

pub(crate) fn control(tag: &str, kind: ControlKind, block: bool, lock: ControlLock, ids: &mut Ids) -> ContentControl {
    let mut c = ContentControl::new(kind);
    c.id = Some(ids.next());
    c.tag = tag.to_string();
    c.lock = lock;
    c.block = block;
    c
}

pub(crate) fn para_block(p: Paragraph) -> Arc<Block> {
    Arc::new(Block::Para(p))
}

/// Whether a field can hold line breaks: `lines` and `records` text does.
fn multi_line(input: &Input, key: &str) -> bool {
    let Some(doc) = input.contract.document_type(&input.document.template.document_type) else { return false };
    input.contract.fields(doc).any(|f| f.key == key && matches!(f.kind, FieldType::Lines | FieldType::Records))
}

/// One inline field control holding exactly the resolved text, empty when the value is empty.
pub(crate) fn push_field(p: &mut Paragraph, key: &str, input: &Input, values: &Resolved, lock: ControlLock, ids: &mut Ids) -> Result<(), Refused> {
    let Some(text) = values.text.get(key) else { return Err(Refused::new("missing_value", key)) };
    let props = CharProps::default();
    let field = control(&field_tag(key), ControlKind::Text { multi_line: multi_line(input, key) }, false, lock, ids);
    p.push_object(InlineObject::ControlStart { control: Box::new(field) }, &props);
    p.push_text(text, &props);
    p.push_object(InlineObject::ControlEnd, &props);
    Ok(())
}

fn bold() -> CharProps {
    CharProps { bold: Some(true), ..Default::default() }
}

fn line(text: &str, align: Align, props: CharProps) -> Paragraph {
    let mut p = Paragraph::with_text(text, props);
    p.props.align = Some(align);
    p.props.space_after = Some(6.0);
    p
}

fn field_line(before: &str, key: &str, after: &str, align: Align, input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Paragraph, Refused> {
    let mut p = line(before, align, CharProps::default());
    push_field(&mut p, key, input, values, ControlLock::SdtContentLocked, ids)?;
    p.push_text(after, &CharProps::default());
    Ok(p)
}

/// One party line: the joined names in a single field, not one control per party.
fn party_line(key: &str, align: Align, input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Paragraph, Refused> {
    let mut p = line("", align, CharProps::default());
    push_field(&mut p, key, input, values, ControlLock::SdtContentLocked, ids)?;
    Ok(p)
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
    let props = CharProps::default();
    if let Some(Block::Para(p)) = blocks.first_mut().map(Arc::make_mut) {
        let start = InlineObject::ControlStart {
            control: Box::new(control(&format!("part:{name}"), ControlKind::RichText, true, ControlLock::SdtContentLocked, ids)),
        };
        let _ = p.insert_object(0, start, &props);
    }
    if let Some(Block::Para(p)) = blocks.last_mut().map(Arc::make_mut) {
        p.push_object(InlineObject::ControlEnd, &props);
    }
    blocks
}

/// Explicitly no lines: an absent border falls back to the table style's grid.
fn no_lines() -> Borders {
    Borders::all(Border::default())
}

fn heading_blocks(input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Blocks, Refused> {
    let plain = CharProps::default;
    let title = input.contract.document_type(&input.document.template.document_type).map(|d| d.title.clone()).unwrap_or_default();
    let mut court = line("", Align::Center, plain());
    push_field(&mut court, "court_name", input, values, ControlLock::SdtContentLocked, ids)?;
    let _ = court.format(0, court.len(), &|c| c.bold = Some(true));
    let mut blocks = vec![
        para_block(field_line("Court File No. ", "court_file_number", "", Align::Right, input, values, ids)?),
        para_block(line("ONTARIO", Align::Center, bold())),
        para_block(court),
        para_block(line("BETWEEN:", Align::Left, plain())),
        table(
            vec![vec![
                cell(vec![line("", Align::Left, plain())]),
                cell(vec![
                    party_line("first_parties", Align::Center, input, values, ids)?,
                    field_line("", "first_role", "", Align::Right, input, values, ids)?,
                    line("- and -", Align::Center, plain()),
                    party_line("second_parties", Align::Center, input, values, ids)?,
                    field_line("", "second_role", "", Align::Right, input, values, ids)?,
                ]),
            ]],
            vec![54.0, 414.0],
            no_lines(),
        ),
    ];
    // Only when there is a rule to name; an empty value leaves no paragraph behind.
    let under = values.text.get("application_under").ok_or_else(|| Refused::new("missing_value", "application_under"))?;
    if !under.is_empty() {
        blocks.push(para_block(field_line("APPLICATION UNDER ", "application_under", "", Align::Center, input, values, ids)?));
    }
    blocks.push(para_block(line(&title, Align::Center, bold())));
    Ok(part("court_heading", blocks, ids))
}

fn signature_blocks(input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Blocks, Refused> {
    let mut blocks = vec![para_block(line("Date: ______________________", Align::Left, CharProps::default()))];
    let mut signature = line("______________________________", Align::Left, CharProps::default());
    signature.props.space_after = Some(0.0);
    blocks.push(para_block(signature));
    // Close lines keep no space between them, so the block reads as one signature.
    for (before, key) in [
        ("", "firm_name"),
        ("", "lawyer_address"),
        ("", "lawyer_name"),
        ("LSO No. ", "lawyer_lso_number"),
        ("Tel: ", "lawyer_phone"),
        ("Email: ", "lawyer_email"),
        ("Lawyer for the ", "lawyer_for"),
    ] {
        let mut p = field_line(before, key, "", Align::Left, input, values, ids)?;
        p.props.space_after = Some(0.0);
        blocks.push(para_block(p));
    }
    // The date, the signature line and the lawyer's details stay on one page.
    let last = blocks.len() - 1;
    for (i, b) in blocks.iter_mut().enumerate() {
        if let Block::Para(p) = Arc::make_mut(b) {
            p.props.keep_next = Some(i < last);
            p.props.keep_lines = Some(true);
        }
    }
    let others = values.text.get("other_lawyers").ok_or_else(|| Refused::new("missing_value", "other_lawyers"))?;
    if !others.is_empty() {
        let mut to = line("TO:", Align::Left, CharProps::default());
        to.props.keep_next = Some(true);
        blocks.push(para_block(to));
        blocks.push(para_block(field_line("", "other_lawyers", "", Align::Left, input, values, ids)?));
    }
    Ok(part("signature_block", blocks, ids))
}

fn jurat_blocks(input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Blocks, Refused> {
    // The first word follows the oath choice; with no choice both words are offered.
    let word = input
        .contract
        .document_type(&input.document.template.document_type)
        .and_then(|doc| input.contract.fields(doc).find(|f| f.key == "oath"))
        .and_then(|f| values.text.get("oath").and_then(|text| f.options.iter().find(|o| &o.text == text)))
        .and_then(|option| {
            input.contract.part("jurat").and_then(|p| p.version(1)).and_then(|v| v.wording.get("oath")).and_then(|words| words.get(&option.id))
        })
        .map(String::as_str)
        .unwrap_or("SWORN/AFFIRMED")
        .to_string();
    let l = |s: &str| line(s, Align::Left, CharProps::default());
    let blocks = vec![
        para_block(l("")),
        table(
            vec![vec![
                cell(vec![
                    l(&format!("{word} before me at the ______________")),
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
        para_block(l("")),
    ];
    Ok(part("jurat", blocks, ids))
}

fn backsheet_blocks(input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Blocks, Refused> {
    let plain = CharProps::default;
    let title = input.contract.document_type(&input.document.template.document_type).map(|d| d.title.clone()).unwrap_or_default();
    let rule = Borders { top: Some(Border::single(0.75)), ..no_lines() };
    let mut court = line("", Align::Center, plain());
    push_field(&mut court, "court_name", input, values, ControlLock::SdtContentLocked, ids)?;
    // Third column: court, document name, then the contact block with close lines.
    let mut title_para = line(&title, Align::Center, bold());
    title_para.props.space_before = Some(12.0);
    // `space` keeps the text clear of the lines above and below it.
    let edge = Some(Border { space: 6.0, ..Border::single(0.75) });
    title_para.props.borders = Some(Borders { top: edge, bottom: edge, ..Default::default() });
    title_para.props.space_after = Some(18.0);
    let mut contact = vec![
        field_line("", "firm_name", "", Align::Left, input, values, ids)?,
        field_line("", "lawyer_address", "", Align::Left, input, values, ids)?,
        field_line("", "lawyer_name", "", Align::Left, input, values, ids)?,
        field_line("LSO No. ", "lawyer_lso_number", "", Align::Left, input, values, ids)?,
        field_line("Tel: ", "lawyer_phone", "", Align::Left, input, values, ids)?,
        field_line("Email: ", "lawyer_email", "", Align::Left, input, values, ids)?,
        field_line("Lawyer for the ", "lawyer_for", "", Align::Left, input, values, ids)?,
    ];
    for (i, p) in contact.iter_mut().enumerate() {
        // Space before the lawyer's name and before "Lawyer for the".
        p.props.space_before = Some(if i == 2 || i == 6 { 10.0 } else { 0.0 });
        p.props.space_after = Some(0.0);
    }
    let mut third = vec![
        line("ONTARIO", Align::Center, bold()),
        court,
        field_line("Proceeding commenced at ", "court_location", "", Align::Center, input, values, ids)?,
        title_para,
    ];
    third.extend(contact);
    let mut last = Paragraph::new();
    last.mark.size = Some(1.0);
    let blocks = vec![
        para_block(field_line("Court File No. ", "court_file_number", "", Align::Right, input, values, ids)?),
        table(
            vec![vec![
                cell(vec![
                    party_line("first_parties", Align::Left, input, values, ids)?,
                    field_line("", "first_role", "", Align::Left, input, values, ids)?,
                ]),
                cell(vec![line("and", Align::Center, plain())]),
                cell(vec![
                    party_line("second_parties", Align::Right, input, values, ids)?,
                    field_line("", "second_role", "", Align::Right, input, values, ids)?,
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
    Ok(part("backsheet", blocks, ids))
}

/// The blocks of one part. [`crate::apply`] builds a part again to compare it, so the same values
/// must always give the same text.
pub(crate) fn part_blocks(part: &str, input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Blocks, Refused> {
    let mut blocks = match (part, input.document.layout.get(part)) {
        ("court_heading", Some(1)) => heading_blocks(input, values, ids),
        ("signature_block", Some(1)) => signature_blocks(input, values, ids),
        ("jurat", Some(1)) => jurat_blocks(input, values, ids),
        ("backsheet", Some(1)) => backsheet_blocks(input, values, ids),
        _ => Err(Refused::new("layout_version", part)),
    }?;
    // The part before the backsheet ends the portrait section; the backsheet is landscape.
    let parts = input.contract.document_type(&input.document.template.document_type).map_or(&[][..], |d| &d.layout_parts);
    if parts.windows(2).any(|w| w[0] == part && w[1] == "backsheet")
        && let Some(Block::Para(p)) = blocks.last_mut().map(Arc::make_mut)
    {
        p.section = Some(Box::new(SectionProps::default()));
    }
    Ok(blocks)
}
