//! Takes the prompts that staff did not replace out of a file that leaves Draft.

use std::ops::Range;
use std::sync::Arc;

use craft_wordmodel::control::walk_controls;
use craft_wordmodel::{Block, Blocks, ContentControl, Document as Word, InlineObject, Paragraph};

use crate::Refused;

const MARKER: usize = '\u{fffc}'.len_utf8();

/// The words of this control are an instruction to staff.
fn is_prompt(control: &ContentControl) -> bool {
    control.showing_placeholder && control.tag.starts_with("prompt:")
}

fn has_prompt(doc: &Word) -> bool {
    let mut found = false;
    for blocks in std::iter::once(&doc.body).chain(doc.parts.values().map(|p| &p.blocks)).chain(doc.glossary.iter().map(|g| &g.blocks)) {
        walk_controls(blocks, &mut |c| found |= is_prompt(c));
    }
    found
}

/// The prompts that start and end in this paragraph, with their markers.
fn prompts(p: &Paragraph) -> Vec<Range<usize>> {
    let (mut open, mut found) = (Vec::new(), Vec::new());
    for (off, object) in p.objects_with_offsets() {
        match object {
            InlineObject::ControlStart { control } => open.push((off, is_prompt(control))),
            InlineObject::ControlEnd => {
                if let Some((start, true)) = open.pop() {
                    found.push(start..off + MARKER);
                }
            }
            _ => {}
        }
    }
    found
}

fn clean(blocks: &mut Blocks) -> Result<(), Refused> {
    let mut at = 0;
    while at < blocks.len() {
        let beside_text =
            [at.checked_sub(1), at.checked_add(1)].into_iter().flatten().any(|i| blocks.get(i).is_some_and(|b| matches!(**b, Block::Para(_))));
        let mut empty = false;
        match Arc::make_mut(&mut blocks[at]) {
            Block::Para(p) => {
                let found = prompts(p);
                for range in found.iter().rev() {
                    p.delete(range.start, range.end).map_err(|_| Refused::new("write", "file"))?;
                }
                // A paragraph that held only a prompt goes, with its number. Word needs a paragraph
                // in each cell and between tables, and a section ends in one.
                empty = !found.is_empty() && p.text.trim().is_empty() && p.section.is_none() && beside_text;
            }
            Block::Table(t) => {
                for cell in t.rows.iter_mut().flat_map(|row| &mut row.cells) {
                    clean(&mut cell.blocks)?;
                }
            }
        }
        if empty {
            blocks.remove(at);
        } else {
            at += 1;
        }
    }
    Ok(())
}

/// The file without its prompts, or `None` if it has none. Text that staff wrote stays. The codes
/// are `not_docx`, `unreadable_content`, `prompt_left` and `write`.
pub fn without_prompts(docx: &[u8]) -> Result<Option<Vec<u8>>, Refused> {
    let mut doc = craft_docx::read(docx).map_err(|_| Refused::new("not_docx", "file"))?;
    if !has_prompt(&doc) {
        return Ok(None);
    }
    // The reader left something out, so writing the file would lose it.
    if !doc.skipped_parts.is_empty() || !doc.missing_pictures.list.is_empty() || doc.missing_pictures.truncated {
        return Err(Refused::new("unreadable_content", "file"));
    }
    clean(&mut doc.body)?;
    // A prompt in a header, a text box or over more than one paragraph.
    if has_prompt(&doc) {
        return Err(Refused::new("prompt_left", "file"));
    }
    craft_docx::write(&doc).map(Some).map_err(|_| Refused::new("write", "file"))
}
