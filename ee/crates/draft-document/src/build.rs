//! Builds a new Word file from the content and the field values.

use std::sync::Arc;

use craft_wordmodel::control::{ControlKind, ControlLock};
use craft_wordmodel::numbering::Level;
use craft_wordmodel::props::{Align, CharProps, NumRef, Rgb, TextColor};
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::{Blocks, Document, InlineObject, Paragraph, SectionProps};
use linchpin_draft_contract::{BlockKind, Edit, Piece};

use crate::layout::{Ids, control, para_block, part_blocks, push_field};
use crate::{Input, Refused};

/// The content blocks, in template order, only those staff kept.
fn body_blocks(input: &Input, ids: &mut Ids, num_id: Option<u32>) -> Result<Blocks, Refused> {
    let mut out = Vec::new();
    for block in &input.document.template.blocks {
        if !input.blocks.contains(&block.slug) {
            continue;
        }
        let mut p = Paragraph::new();
        p.props.space_after = Some(12.0);
        if block.numbered {
            if let Some(num) = num_id {
                p.props.numbering = Some(NumRef { num, level: block.level.saturating_sub(1) });
            }
        } else if block.kind == BlockKind::Heading {
            p.props.style = Some(format!("Heading{}", block.level));
        } else if block.level > 0 {
            // Unnumbered text is indented by its level, in 36 pt steps.
            p.props.indent_left = Some(36.0 * block.level as f32);
        }
        let plain = CharProps::default();
        // Staff can delete their own paragraph with a field in it, but cannot change the field.
        let lock = if block.edit == Edit::Locked { ControlLock::SdtContentLocked } else { ControlLock::ContentLocked };
        if let Some(tag) = &block.tag {
            let prompt = block.kind == BlockKind::StaffText;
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
                Piece::Field(key) => push_field(&mut p, key, input, input.values, lock, ids)?,
            }
        }
        if block.tag.is_some() {
            p.push_object(InlineObject::ControlEnd, &plain);
        }
        out.push(para_block(p));
    }
    Ok(out)
}

/// One list for the whole document: `1.`, then `(a)`, then `(i)`, 36 pt apart with 36 pt hanging.
fn make_list(doc: &mut Document) -> Result<u32, Refused> {
    let levels: Vec<Level> = [(NumFormat::Decimal, "%1."), (NumFormat::LowerLetter, "(%2)"), (NumFormat::LowerRoman, "(%3)")]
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

/// Build the Word file. Missing values leave their field empty.
pub fn build(input: &Input) -> Result<Vec<u8>, Refused> {
    let Some(doc_type) = input.contract.document_type(&input.document.template.document_type) else {
        return Err(Refused::new("layout_version", input.document.template.document_type.clone()));
    };
    let expected: Vec<&String> = doc_type.layout_parts.iter().filter(|p| *p != "body").collect();
    // The recorded layout must name exactly the document type's parts.
    for key in input.document.layout.keys() {
        if !expected.contains(&key) {
            return Err(Refused::new("layout_version", key.clone()));
        }
    }
    for part in expected {
        let Some(version) = input.document.layout.get(part.as_str()) else { return Err(Refused::new("layout_version", part.clone())) };
        if input.contract.part(part).is_none_or(|p| p.version(*version).is_none()) {
            return Err(Refused::new("layout_version", part.clone()));
        }
    }
    for slug in input.blocks {
        if !input.document.template.blocks.iter().any(|b| &b.slug == slug) {
            return Err(Refused::new("unknown_block", slug.clone()));
        }
    }
    for block in &input.document.template.blocks {
        if block.required && !input.blocks.contains(&block.slug) {
            return Err(Refused::new("required_block", block.slug.clone()));
        }
    }

    let mut doc = Document::new();
    {
        let base = &mut Arc::make_mut(&mut doc.styles).default_chr;
        (base.font, base.size) = (Some("Times New Roman".into()), Some(12.0));
        (base.font_ascii_theme, base.font_hansi_theme) = (None, None);
    }
    heading_styles(&mut doc);
    let numbered = input.document.template.blocks.iter().any(|b| b.numbered && input.blocks.contains(&b.slug));
    let num_id = if numbered { Some(make_list(&mut doc)?) } else { None };

    let mut ids = Ids(0);
    let mut body: Blocks = Vec::new();
    for part in &doc_type.layout_parts {
        body.extend(if part == "body" { body_blocks(input, &mut ids, num_id)? } else { part_blocks(part, input, input.values, &mut ids)? });
    }
    doc.body = body;
    let mut last = SectionProps::default();
    last.set_landscape(true);
    doc.last_section = last;
    craft_docx::write(&doc).map_err(|_| Refused::new("write", "file"))
}
