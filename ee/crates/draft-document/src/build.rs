//! Builds a new Word file from the content and the field values.

use std::sync::Arc;

use craft_wordmodel::control::{ControlKind, ControlLock};
use craft_wordmodel::numbering::Level;
use craft_wordmodel::props::{Align, CharProps, NumRef, Rgb, TextColor};
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::{Blocks, Document, InlineObject, Paragraph};
use linchpin_draft_contract::{BODY, Block, BlockKind, Numbering, Piece, Resolved};

use crate::layout::{Ids, control, para_block, part_blocks, push_field};
use crate::{Input, Refused};

/// One content block. `list` is the list that numbers it.
pub(crate) fn block_paragraph(block: &Block, list: Option<u32>, input: &Input, values: &Resolved, ids: &mut Ids) -> Result<Paragraph, Refused> {
    let mut p = Paragraph::new();
    p.props.space_after = Some(12.0);
    if block.kind == BlockKind::Heading {
        p.props.style = Some(format!("Heading{}", block.level));
    }
    p.props.numbering = list.filter(|_| block.numbered).map(|num| NumRef { num, level: block.level.saturating_sub(1) });
    let plain = CharProps::default();
    // Staff can delete their own paragraph with a field in it, but cannot change the field.
    let lock = if block.locked { ControlLock::SdtContentLocked } else { ControlLock::ContentLocked };
    if let Some(tag) = &block.tag {
        let prompt = block.kind == BlockKind::Prompt;
        let mut c = control(tag, ControlKind::RichText, !prompt, if prompt { ControlLock::Unlocked } else { lock }, ids);
        if prompt {
            // A placeholder only: its words are never document text.
            (c.showing_placeholder, c.temporary) = (true, true);
            c.placeholder_text = block.text.iter().filter_map(|p| if let Piece::Text(t) = p { Some(t.as_str()) } else { None }).collect();
        }
        p.push_object(InlineObject::ControlStart { control: Box::new(c) }, &plain);
    }
    for piece in &block.text {
        match piece {
            Piece::Text(text) => drop(p.push_text(text, &plain)),
            Piece::Field(key) => push_field(&mut p, key, input, values, lock, ids)?,
        }
    }
    if block.tag.is_some() {
        p.push_object(InlineObject::ControlEnd, &plain);
    }
    Ok(p)
}

/// The content blocks that are in the document, in template order.
fn body_blocks(input: &Input, doc: &mut Document, ids: &mut Ids) -> Result<Blocks, Refused> {
    let numbering = input.document.template.numbering;
    let (mut out, mut list) = (Vec::new(), None);
    for block in input.document.template.blocks.iter().filter(|b| input.values.blocks.contains(&b.slug)) {
        if block.kind == BlockKind::Heading && numbering == Numbering::Section {
            list = None;
        }
        if block.numbered && list.is_none() {
            list = Some(make_list(doc, numbering)?);
        }
        out.push(para_block(block_paragraph(block, list, input, input.values, ids)?));
    }
    Ok(out)
}

/// The number formats of a list, from the first level.
pub(crate) fn formats(numbering: Numbering) -> [(NumFormat, &'static str); 3] {
    match numbering {
        Numbering::Document => [(NumFormat::Decimal, "%1."), (NumFormat::LowerLetter, "(%2)"), (NumFormat::LowerRoman, "(%3)")],
        Numbering::Section => [(NumFormat::LowerLetter, "(%1)"), (NumFormat::LowerRoman, "(%2)"), (NumFormat::UpperLetter, "(%3)")],
    }
}

/// A list that starts again from its first number, 36 pt a level with 36 pt hanging.
pub(crate) fn make_list(doc: &mut Document, numbering: Numbering) -> Result<u32, Refused> {
    let levels: Vec<Level> = formats(numbering)
        .into_iter()
        .enumerate()
        .map(|(i, (format, text))| Level { format, text: text.into(), indent: 36.0 * (i as f32 + 1.0), hanging: 36.0, ..Level::default() })
        .collect();
    Arc::make_mut(&mut doc.numbering).try_add_levels(None, levels).map_err(|_| Refused::new("numbering", "file"))
}

/// Headings carry their look in the styles, not on each run.
fn heading_styles(doc: &mut Document) {
    for level in 1..=3u32 {
        let id = format!("Heading{level}");
        if let Some(style) = Arc::make_mut(&mut doc.styles).styles.iter_mut().find(|s| s.id == id) {
            style.chr.font = Some("Times New Roman".into());
            style.chr.size = Some(12.0);
            style.chr.bold = Some(true);
            style.chr.color = Some(TextColor::Rgb(Rgb(0, 0, 0)));
            if level == 1 {
                style.para.align = Some(Align::Center);
            }
        }
    }
}

/// The recorded layout names exactly the template's parts, each with a version that exists.
pub(crate) fn check_layout(input: &Input) -> Result<(), Refused> {
    let (layout, template) = (&input.document.layout, &input.document.template);
    let known = |part: &String| layout.get(part).is_some_and(|v| input.contract.part(part).is_some_and(|p| p.version(*v).is_some()));
    let extra = layout.keys().find(|key| !template.built_parts().any(|p| p == *key));
    match extra.or_else(|| template.built_parts().find(|p| !known(p))) {
        Some(part) => Err(Refused::new("layout_version", part.clone())),
        None => Ok(()),
    }
}

/// Build the Word file. A missing value leaves its field empty.
pub fn build(input: &Input) -> Result<Vec<u8>, Refused> {
    check_layout(input)?;
    let mut doc = Document::new();
    {
        let base = &mut Arc::make_mut(&mut doc.styles).default_chr;
        (base.font, base.size) = (Some("Times New Roman".into()), Some(12.0));
        (base.font_ascii_theme, base.font_hansi_theme) = (None, None);
        // Word and the editor check the spelling in this language until a person changes it.
        base.lang = Some("en-CA".into());
    }
    heading_styles(&mut doc);

    let mut ids = Ids(0);
    let mut body: Blocks = Vec::new();
    let parts = &input.document.template.layout_parts;
    for part in parts {
        body.extend(if part == BODY { body_blocks(input, &mut doc, &mut ids)? } else { part_blocks(part, input, input.values, &mut ids)? });
    }
    doc.body = body;
    // Only the backsheet is landscape. It is always the last part.
    doc.last_section.set_landscape(parts.last().is_some_and(|p| p == "backsheet"));
    craft_docx::write(&doc).map_err(|_| Refused::new("write", "file"))
}
