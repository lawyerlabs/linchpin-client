//! Applies changed field values to a Word file that staff edited.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use std::sync::Arc;

use craft_wordmodel::control::walk_controls;
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Block, Blocks, Document as Word, InlineObject, Paragraph, SectionProps};
use linchpin_draft_contract::{BODY, Block as ContentBlock, BlockKind, Numbering, Piece, Resolved};

use crate::build::{block_paragraph, check_layout, formats, make_list};
use crate::layout::{Ids, para_block, part_blocks};
use crate::{Input, Refused};

const MARKER: usize = '\u{fffc}'.len_utf8();

/// The file that Apply wrote, and the old values that it could not change.
#[derive(Debug)]
pub struct Applied {
    pub docx: Vec<u8>,
    pub disconnected: BTreeSet<Disconnected>,
}

/// A field with a new value in a paragraph that staff own. The paragraph has the text that Draft
/// wrote, but not the control of the field, so the old value stays.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Disconnected {
    /// The slug of the block.
    pub block: String,
    pub field: String,
}

/// One control, as walked in document order. `start_block`/`end_block` are top-level block
/// indices; `*_top` says whether the paragraph itself was top-level, not in a table cell.
#[derive(Debug)]
struct Rec {
    tag: String,
    text: String,
    start_block: usize,
    end_block: Option<usize>,
    start_top: bool,
    end_top: bool,
    depth_at_start: usize,
    inside_part: bool,
    contains_control: bool,
    /// The control continues after the end of a paragraph.
    split: bool,
}

fn unbalanced() -> Refused {
    Refused::new("unbalanced", "file")
}

/// Walk paragraphs and tables in document order, tracking open controls. A control that
/// contains another start is flagged, so a field hiding other text can be refused.
fn walk_blocks(blocks: &[Arc<Block>], top: bool, top_index: usize, stack: &mut Vec<Rec>, out: &mut Vec<Rec>) -> Result<(), Refused> {
    for b in blocks {
        match &**b {
            Block::Para(p) => walk_para(p, top, top_index, stack, out)?,
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        walk_blocks(&cell.blocks, false, top_index, stack, out)?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn walk_para(p: &Paragraph, top: bool, top_index: usize, stack: &mut Vec<Rec>, out: &mut Vec<Rec>) -> Result<(), Refused> {
    let mut objects = p.objects.iter();
    for ch in p.text.chars() {
        if ch != '\u{fffc}' {
            for rec in stack.iter_mut() {
                rec.text.push(ch);
            }
            continue;
        }
        let Some(obj) = objects.next() else { return Err(unbalanced()) };
        match obj {
            InlineObject::ControlStart { control } => {
                if !stack.is_empty() {
                    for rec in stack.iter_mut() {
                        rec.contains_control = true;
                    }
                }
                let rec = Rec {
                    tag: control.tag.clone(),
                    text: String::new(),
                    start_block: top_index,
                    end_block: None,
                    start_top: top,
                    end_top: false,
                    depth_at_start: stack.len(),
                    inside_part: stack.iter().any(|r| r.tag.starts_with("part:")),
                    contains_control: false,
                    split: false,
                };
                stack.push(rec);
            }
            InlineObject::ControlEnd => {
                let Some(mut rec) = stack.pop() else { return Err(unbalanced()) };
                rec.end_block = Some(top_index);
                rec.end_top = top;
                out.push(rec);
            }
            _ => {}
        }
    }
    // A paragraph end is a line break in the text of every control still open.
    for rec in stack.iter_mut() {
        rec.text.push('\n');
        rec.split = true;
    }
    Ok(())
}

/// The visible text of blocks, with row and cell boundaries, so a table edit in a part is seen.
fn layout_text(blocks: &[Arc<Block>], out: &mut String) {
    for b in blocks {
        match &**b {
            Block::Para(p) => {
                out.extend(p.text.chars().filter(|c| *c != '\u{fffc}'));
                out.push('\n');
            }
            Block::Table(t) => {
                for row in &t.rows {
                    out.push_str("[row]");
                    for cell in &row.cells {
                        out.push_str("[cell]");
                        layout_text(&cell.blocks, out);
                    }
                }
            }
        }
    }
}

/// Word puts this hidden bookmark where a person last worked. It holds nothing.
fn last_position(o: &InlineObject) -> bool {
    matches!(o, InlineObject::BookmarkStart { name } | InlineObject::BookmarkEnd { name } if name == "_GoBack")
}

/// Whether the range has an insertion or deletion that nobody accepted or refused yet.
fn tracked(p: &Paragraph, start: usize, end: usize) -> bool {
    p.run_ranges().any(|(r, props)| r.start < end && r.end > start && (props.ins.is_some() || props.del.is_some()))
}

fn tracked_paragraph(p: &Paragraph) -> bool {
    p.mark.ins.is_some() || p.mark.del.is_some() || tracked(p, 0, p.len())
}

/// Whether blocks hold something that their text does not show, such as a comment, a note, a
/// picture or a tracked change. Building a part again would lose it.
fn has_more_than_text(blocks: &[Arc<Block>]) -> bool {
    blocks.iter().any(|b| match &**b {
        Block::Para(p) => {
            tracked_paragraph(p)
                || p.objects.iter().any(|o| !matches!(o, InlineObject::ControlStart { .. } | InlineObject::ControlEnd) && !last_position(o))
        }
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).any(|c| has_more_than_text(&c.blocks)),
    })
}

fn draft_tag(tag: &str) -> bool {
    ["part:", "fixed:", "prompt:", "field:"].iter().any(|p| tag.starts_with(p))
}

/// The text a template block renders with the saved values.
fn block_text(block: &ContentBlock, saved: &Resolved) -> Result<String, Refused> {
    let mut out = String::new();
    for piece in &block.text {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Field(key) => {
                let Some(value) = saved.text.get(key) else { return Err(Refused::new("missing_value", key.clone())) };
                out.push_str(value);
            }
        }
    }
    Ok(out)
}

/// Set the text of every `field:` control wholly inside one paragraph, back to front so
/// offsets stay valid. A paragraph whose fields are already right is left untouched.
fn set_fields_in_para(p: &mut Paragraph, values: &Resolved) -> Result<(), Refused> {
    let mut open: Vec<(usize, String)> = Vec::new();
    let mut found: Vec<(usize, usize, String, String)> = Vec::new();
    for (off, obj) in p.objects_with_offsets() {
        match obj {
            InlineObject::ControlStart { control } => open.push((off + MARKER, control.tag.clone())),
            InlineObject::ControlEnd => {
                if let Some((start, tag)) = open.pop()
                    && let Some(key) = tag.strip_prefix("field:")
                {
                    let Some(value) = values.text.get(key) else { return Err(Refused::new("missing_value", key)) };
                    found.push((start, off, key.to_string(), value.clone()));
                }
            }
            _ => {}
        }
    }
    let mut changed = Vec::new();
    for (start, end, key, value) in found {
        if start <= end && p.text.get(start..end).is_some_and(|t| t == value) {
            continue;
        }
        // Writing the value would remove a comment mark, or put new text in a tracked change.
        if tracked(p, start, end) || p.objects_with_offsets().any(|(off, o)| off >= start && off < end && !last_position(o)) {
            return Err(Refused::new("field_changed", key));
        }
        changed.push((start, end, value));
    }
    for (start, end, value) in changed.into_iter().rev() {
        if end < start || !p.text.is_char_boundary(start) || !p.text.is_char_boundary(end) {
            return Err(Refused::new("write", "file"));
        }
        let props = if start < end { p.props_of_char(start).clone() } else { p.props_of_char(start.saturating_sub(MARKER)).clone() };
        p.delete(start, end).map_err(|_| Refused::new("write", "file"))?;
        p.insert_text(start, &value, &props).map_err(|_| Refused::new("write", "file"))?;
    }
    Ok(())
}

fn set_fields_in_block(block: &mut Block, values: &Resolved) -> Result<(), Refused> {
    match block {
        Block::Para(p) => set_fields_in_para(p, values),
        Block::Table(t) => {
            for row in &mut t.rows {
                for cell in &mut row.cells {
                    for blk in &mut cell.blocks {
                        set_fields_in_block(Arc::make_mut(blk), values)?;
                    }
                }
            }
            Ok(())
        }
    }
}

/// Content blocks to add before a block of the file, each with the list that numbers it.
type Added<'a> = BTreeMap<usize, Vec<(&'a ContentBlock, Option<u32>)>>;

/// What Apply writes: the blocks of each part, and the added content blocks by place.
type Written = (Vec<Blocks>, BTreeMap<usize, Blocks>);

/// Build the parts and the added blocks, with ids that no kept block uses. Retrying with a higher
/// seed covers ids staff left repeated or near the top of the range.
fn write_blocks(
    parts: &[String],
    added: &Added,
    saved: &Input,
    values: &Resolved,
    used_ids: &HashSet<i64>,
    max_id: Option<i64>,
) -> Result<Written, Refused> {
    let mut seed = max_id.filter(|m| *m < i64::MAX - 100_000).unwrap_or(0);
    for _ in 0..10 {
        let mut ids = Ids(seed);
        let mut built = Vec::new();
        for part in parts {
            built.push(part_blocks(part, saved, values, &mut ids)?);
        }
        let mut content: BTreeMap<usize, Blocks> = BTreeMap::new();
        for (at, blocks) in added {
            for (block, list) in blocks {
                content.entry(*at).or_default().push(para_block(block_paragraph(block, *list, saved, values, &mut ids)?));
            }
        }
        let mut generated = HashSet::new();
        for blocks in built.iter().chain(content.values()) {
            walk_controls(blocks, &mut |c| {
                if let Some(id) = c.id {
                    generated.insert(id);
                }
            });
        }
        if generated.is_disjoint(used_ids) {
            return Ok((built, content));
        }
        seed = seed.checked_add(100_000).unwrap_or(0);
    }
    Err(Refused::new("write", "file"))
}

fn visible(p: &Paragraph) -> String {
    p.text.chars().filter(|c| *c != '\u{fffc}').collect()
}

/// The start and end of each Draft control and of each control in one, as places in the visible text.
/// Ids and hidden bookmarks do not count, and neither does a control that staff put around them.
fn control_boundaries(p: &Paragraph) -> Vec<(usize, Option<&str>)> {
    let (mut out, mut depth) = (Vec::new(), 0usize);
    for (i, (off, obj)) in p.objects_with_offsets().enumerate() {
        let start = match obj {
            InlineObject::ControlStart { control } if depth > 0 || draft_tag(&control.tag) => Some(control.tag.as_str()),
            InlineObject::ControlEnd if depth > 0 => None,
            _ => continue,
        };
        out.push((off - i * MARKER, start));
        depth = if start.is_some() { depth + 1 } else { depth - 1 };
    }
    out
}

/// Whether a paragraph has the formatting that Draft wrote on it. It compares each character,
/// because a save can split a run. A changed style or default of the document is not a change to
/// the paragraph.
fn same_format(p: &Paragraph, expected: &Paragraph, prompt: bool) -> bool {
    // Word sets the spelling language on its own. Word and the editor give a placeholder a style of
    // their own when they show it again.
    let own = |c: &CharProps| CharProps {
        style: c.style.clone().filter(|_| !prompt),
        lang: None,
        lang_ea: None,
        lang_bidi: None,
        no_proof: None,
        ..c.clone()
    };
    let chars = |p: &Paragraph| -> Vec<CharProps> {
        p.run_ranges().flat_map(|(range, props)| p.text[range].chars().filter(|c| *c != '\u{fffc}').map(move |_| own(props))).collect()
    };
    p.props == expected.props && own(&p.mark) == own(&expected.mark) && chars(p) == chars(expected)
}

/// The place of a content block in the file: its own paragraph, with the text that Draft wrote. A
/// block without a tag counts only if exactly one paragraph has its text.
fn locate(block: &ContentBlock, body: &[Arc<Block>], content: &Range<usize>, recs: &[Rec], saved: &Resolved) -> Option<usize> {
    let text = block_text(block, saved).ok()?;
    let mut found = content.clone().filter(|i| {
        let tag = recs.iter().find(|r| r.start_block == *i && (r.tag.starts_with("fixed:") || r.tag.starts_with("prompt:"))).map(|r| r.tag.as_str());
        tag == block.tag.as_deref() && matches!(&*body[*i], Block::Para(p) if visible(p) == text)
    });
    found.next().filter(|_| found.next().is_none())
}

/// Each paragraph of the body, also in tables.
fn body_paragraphs<'a>(block: &'a Block, out: &mut Vec<&'a Paragraph>) {
    match block {
        Block::Para(p) => out.push(p),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks).for_each(|b| body_paragraphs(b, out)),
    }
}

/// The changed fields that have lost a control in a paragraph with the text that Draft wrote. The
/// caller gives the blocks that Apply keeps. Locked wording is refused before, not listed here.
fn disconnected<'a>(kept: impl Iterator<Item = &'a Block>, saved: &Input, values: &Resolved) -> BTreeSet<Disconnected> {
    let mut paragraphs = Vec::new();
    kept.for_each(|block| body_paragraphs(block, &mut paragraphs));
    let mut out = BTreeSet::new();
    for block in saved.document.template.blocks.iter().filter(|b| !b.locked) {
        let changed: BTreeSet<&str> = block.fields().filter(|key| saved.values.text.get(*key) != values.text.get(*key)).collect();
        // Without its values a block can be empty. Then each empty paragraph would have its text.
        let Some(text) = block_text(block, saved.values).ok().filter(|t| !changed.is_empty() && !t.trim().is_empty()) else { continue };
        for p in paragraphs.iter().filter(|p| visible(p) == text) {
            for key in &changed {
                let controls = p
                    .objects
                    .iter()
                    .filter(|o| matches!(o, InlineObject::ControlStart { control } if control.tag.strip_prefix("field:") == Some(*key)));
                if controls.count() < block.fields().filter(|k| k == key).count() {
                    out.insert(Disconnected { block: block.slug.clone(), field: (*key).to_owned() });
                }
            }
        }
    }
    out
}

/// Where to add the block at `n` of the template: beside its closest neighbour in the template that
/// is in the file. The ends of the content are neighbours too.
fn place(n: usize, located: &[Option<usize>], content: &Range<usize>) -> usize {
    let before = (0..n).rev().find_map(|i| Some((n - i, located[i]? + 1))).unwrap_or((n + 1, content.start));
    let after = (n + 1..located.len()).find_map(|i| Some((i - n, located[i]?))).unwrap_or((located.len() - n, content.end));
    if after.0 < before.0 { after.1 } else { before.1 }
}

/// Whether a list has the number format that Draft writes.
fn draft_list(doc: &Word, num: u32, numbering: Numbering) -> bool {
    let [(format, label), ..] = formats(numbering);
    doc.numbering.level(num, 0).is_some_and(|l| l.format == format && l.text == label)
}

/// The list that numbers the paragraphs around a place, if it is one that Draft made.
fn list_at(doc: &Word, at: usize, content: &Range<usize>, numbering: Numbering) -> Option<u32> {
    let ours = |b: &Arc<Block>| match &**b {
        Block::Para(p) => p.props.numbering.map(|n| n.num).filter(|num| draft_list(doc, *num, numbering)),
        Block::Table(_) => None,
    };
    let heading = |b: &Arc<Block>| matches!(&**b, Block::Para(p) if p.props.style.as_deref().is_some_and(|s| s.starts_with("Heading")));
    let same_list = |b: &&Arc<Block>| numbering == Numbering::Document || !heading(b);
    let before = doc.body[content.start..at].iter().rev().take_while(same_list).find_map(ours);
    before.or_else(|| doc.body[at..content.end].iter().take_while(same_list).find_map(ours))
}

/// The blocks of the file to remove, and the content blocks to add.
fn block_changes<'a>(
    doc: &mut Word,
    content: &Range<usize>,
    recs: &[Rec],
    saved: &Input<'a>,
    values: &Resolved,
) -> Result<(BTreeSet<usize>, Added<'a>), Refused> {
    let template = &saved.document.template;
    let find = |b: &ContentBlock| if saved.values.blocks.contains(&b.slug) { locate(b, &doc.body, content, recs, saved.values) } else { None };
    let mut located: Vec<Option<usize>> = template.blocks.iter().map(find).collect();
    // Apply kept a paragraph for its formatting when staff took the block out. If staff select the
    // block again, that paragraph is the block, unless some of its text is deleted.
    for (n, block) in template.blocks.iter().enumerate() {
        if !saved.values.blocks.contains(&block.slug) && values.blocks.contains(&block.slug) {
            let kept = locate(block, &doc.body, content, recs, saved.values);
            if !located.contains(&kept)
                && kept.is_some_and(|at| matches!(&*doc.body[at], Block::Para(p) if p.run_ranges().all(|(_, r)| r.del.is_none())))
            {
                located[n] = kept;
            }
        }
    }
    let mut removed: BTreeSet<usize> = BTreeSet::new();
    let mut added: Added = BTreeMap::new();
    let mut new_list: Option<u32> = None;
    for (n, block) in template.blocks.iter().enumerate() {
        match (saved.values.blocks.contains(&block.slug), values.blocks.contains(&block.slug)) {
            (true, false) => {
                let Some(at) = located[n] else {
                    // Locked wording is in the file, so it is outside the content. It must not stay.
                    if block.locked {
                        return Err(Refused::new("block_changed", block.slug.clone()));
                    }
                    continue;
                };
                let Block::Para(p) = &*doc.body[at] else { continue };
                // A comment, a tracked change or the end of a section would go with the block.
                if p.section.is_some() || has_more_than_text(&doc.body[at..=at]) {
                    return Err(Refused::new("block_changed", block.slug.clone()));
                }
                // A paragraph that staff only formatted is also theirs. Locked text never is.
                if !block.locked {
                    let list = p.props.numbering.map_or(0, |n| n.num);
                    let expected = block_paragraph(block, Some(list), saved, saved.values, &mut Ids(0))?;
                    let same_list = !block.numbered || draft_list(doc, list, template.numbering);
                    if !same_list || !same_format(p, &expected, block.kind == BlockKind::Prompt) {
                        // The paragraph stays, so a value that does not apply any more would too.
                        if let Some(key) = block.fields().find(|key| !values.text.contains_key(*key)) {
                            return Err(Refused::new("field_not_used", key));
                        }
                        continue;
                    }
                }
                removed.insert(at);
            }
            (false, true) => {
                if located[n].is_some() {
                    continue;
                }
                let at = place(n, &located, content);
                let here = added.entry(at).or_default();
                let mut list = None;
                if block.numbered {
                    let whole = template.numbering == Numbering::Document;
                    // A heading that is added here starts its own list.
                    let heading = if whole { None } else { here.iter().rposition(|(b, _)| b.kind == BlockKind::Heading) };
                    list = here[heading.unwrap_or(0)..].iter().find_map(|(_, list)| *list);
                    if list.is_none() && heading.is_none() {
                        list = list_at(doc, at, content, template.numbering).or(new_list.filter(|_| whole));
                    }
                    if list.is_none() {
                        list = Some(make_list(doc, template.numbering)?);
                        new_list = list;
                    }
                }
                here.push((block, list));
            }
            _ => {}
        }
    }
    Ok((removed, added))
}

/// The largest control id in the file, and the ids that kept blocks use.
fn control_ids(body: &Blocks, is_part_block: impl Fn(usize) -> bool) -> (Option<i64>, HashSet<i64>) {
    let (mut max, mut used) = (None, HashSet::new());
    walk_controls(body, &mut |c| max = max.max(c.id));
    for (_, block) in body.iter().enumerate().filter(|(i, _)| !is_part_block(*i)) {
        walk_controls(&vec![block.clone()], &mut |c| used.extend(c.id));
    }
    (max, used)
}

/// Rebuild the layout parts, update the named fields, and add or remove the content blocks that the
/// new values decide. `saved` holds the values that the file was last written with. All other
/// content stays as it is. A file that does not match `saved` is refused.
///
/// A paragraph that staff changed is never removed. If it still has a field that does not apply any
/// more, the file is refused, because that value must not stay in it.
///
/// Staff can remove the control of a field in their own paragraph. Then Apply does not change the old
/// value, and reports it if the paragraph still has the text that Draft wrote.
///
/// The refusal codes are `not_docx`, `unreadable_content`, `layout_version`, `unbalanced`,
/// `unknown_tag`, `field_moved`, `part_missing`, `part_repeated`, `part_moved`, `part_changed`,
/// `block_missing`, `block_repeated`, `block_changed`, `field_changed`, `field_not_used`,
/// `missing_value`, `numbering` and `write`.
pub fn apply(docx: &[u8], saved: &Input, values: &Resolved) -> Result<Applied, Refused> {
    let mut doc = craft_docx::read(docx).map_err(|_| Refused::new("not_docx", "file"))?;
    // The reader left something out, so writing the file would lose it.
    if !doc.skipped_parts.is_empty() || !doc.missing_pictures.list.is_empty() || doc.missing_pictures.truncated {
        return Err(Refused::new("unreadable_content", "file"));
    }
    check_layout(saved)?;
    let template = &saved.document.template;
    let parts: Vec<String> = template.built_parts().cloned().collect();

    let mut stack: Vec<Rec> = Vec::new();
    let mut recs: Vec<Rec> = Vec::new();
    for (i, block) in doc.body.iter().enumerate() {
        walk_blocks(std::slice::from_ref(block), true, i, &mut stack, &mut recs)?;
    }
    if !stack.is_empty() {
        return Err(unbalanced());
    }

    // The walk above sees each control inside the paragraphs of the body. Apply does not write
    // to a header, a note, a text box, or a control around a table, row or cell.
    let mut tags = 0usize;
    walk_controls(&doc.body, &mut |c| tags += usize::from(draft_tag(&c.tag)));
    let seen = recs.iter().filter(|r| draft_tag(&r.tag)).count();
    let mut elsewhere = 0usize;
    for story in doc.parts.values() {
        walk_controls(&story.blocks, &mut |c| elsewhere += usize::from(draft_tag(&c.tag)));
    }
    if tags != seen || elsewhere != 0 {
        return Err(Refused::new("field_moved", "file"));
    }

    // Known tags: parts of this template, its block tags, and fields that are in the saved values
    // and belong to the content or to one of its parts.
    let printed = template.printed();
    let mut known_fields: HashSet<&str> = HashSet::new();
    for key in saved.values.text.keys() {
        if printed.contains(key.as_str()) {
            known_fields.insert(key.as_str());
            continue;
        }
        let in_part = parts.iter().any(|part| {
            saved
                .contract
                .part(part)
                .and_then(|p| saved.document.layout.get(part).and_then(|v| p.version(*v)).map(|v| v.fields.iter().any(|f| f == key)))
                .unwrap_or(false)
        });
        if in_part {
            known_fields.insert(key.as_str());
        }
    }
    let known_block_tags: HashSet<&str> = template.blocks.iter().filter_map(|b| b.tag.as_deref()).collect();

    // Parts: missing and repeated for all parts first, then order and nesting.
    let mut ranges: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for part in &parts {
        let tag = format!("part:{part}");
        let found: Vec<&Rec> = recs.iter().filter(|r| r.tag == tag).collect();
        if found.is_empty() {
            return Err(Refused::new("part_missing", part.clone()));
        }
        if found.len() > 1 {
            return Err(Refused::new("part_repeated", part.clone()));
        }
        let rec = found[0];
        let (Some(end), end_top) = (rec.end_block, rec.end_top) else { return Err(unbalanced()) };
        if rec.start_block > end || !rec.start_top || !end_top || rec.depth_at_start != 0 {
            return Err(Refused::new("part_moved", part.clone()));
        }
        ranges.insert(part.clone(), (rec.start_block, end));
    }
    let mut prev_end: Option<usize> = None;
    for part in &parts {
        let Some((start, end)) = ranges.get(part) else { continue };
        if prev_end.is_some_and(|prev| *start <= prev) {
            return Err(Refused::new("part_moved", part.clone()));
        }
        prev_end = Some(*end);
    }

    // Each part must still hold exactly what the saved values built.
    for part in &parts {
        let Some((start, end)) = ranges.get(part) else { continue };
        let mut found = String::new();
        layout_text(&doc.body[*start..=*end], &mut found);
        let expected = part_blocks(part, saved, saved.values, &mut Ids(0))?;
        let mut want = String::new();
        layout_text(&expected, &mut want);
        if found != want || has_more_than_text(&doc.body[*start..=*end]) {
            return Err(Refused::new("part_changed", part.clone()));
        }
    }

    // Prescribed wording: present once, with its whole paragraph unchanged.
    for block in &template.blocks {
        let Some(tag) = block.tag.as_deref() else { continue };
        if !tag.starts_with("fixed:") {
            continue;
        }
        let found: Vec<&Rec> = recs.iter().filter(|r| r.tag == tag).collect();
        if !saved.values.blocks.contains(&block.slug) {
            if !found.is_empty() {
                return Err(Refused::new("block_repeated", block.slug.clone()));
            }
            continue;
        }
        if found.is_empty() {
            return Err(Refused::new("block_missing", block.slug.clone()));
        }
        if found.len() > 1 {
            return Err(Refused::new("block_repeated", block.slug.clone()));
        }
        let rec = found[0];
        let expected = block_paragraph(block, None, saved, saved.values, &mut Ids(0))?;
        let actual = match (rec.start_top, rec.end_block, rec.end_top) {
            (true, Some(end), true) if end == rec.start_block => match doc.body.get(rec.start_block).map(|b| &**b) {
                Some(Block::Para(p)) if !tracked_paragraph(p) => p,
                _ => return Err(Refused::new("block_changed", block.slug.clone())),
            },
            _ => return Err(Refused::new("block_changed", block.slug.clone())),
        };
        if visible(actual) != visible(&expected) || control_boundaries(actual) != control_boundaries(&expected) {
            return Err(Refused::new("block_changed", block.slug.clone()));
        }
    }

    for rec in &recs {
        let known = if let Some(name) = rec.tag.strip_prefix("part:") {
            parts.iter().any(|p| p == name)
        } else if let Some(key) = rec.tag.strip_prefix("field:") {
            known_fields.contains(key)
        } else if rec.tag.starts_with("fixed:") || rec.tag.starts_with("prompt:") {
            known_block_tags.contains(rec.tag.as_str())
        } else {
            true
        };
        if draft_tag(&rec.tag) && !known {
            return Err(Refused::new("unknown_tag", "file"));
        }
    }

    // Fields outside parts must still hold the saved values. Inside a part they are
    // already covered by the part comparison.
    let in_part_range = |rec: &Rec| ranges.values().any(|(s, e)| rec.start_block >= *s && rec.start_block <= *e);
    for rec in &recs {
        let Some(key) = rec.tag.strip_prefix("field:") else { continue };
        if rec.inside_part || in_part_range(rec) {
            continue;
        }
        let Some(want) = saved.values.text.get(key) else { return Err(Refused::new("missing_value", key)) };
        if rec.contains_control || rec.split || rec.text != *want {
            return Err(Refused::new("field_changed", key));
        }
    }

    // The content is between the parts around it.
    let body_at = template.layout_parts.iter().position(|p| p == BODY).unwrap_or(0);
    let start = body_at.checked_sub(1).and_then(|i| ranges.get(&template.layout_parts[i])).map_or(0, |(_, e)| e + 1);
    let end = template.layout_parts.get(body_at + 1).and_then(|p| ranges.get(p)).map_or(doc.body.len(), |(s, _)| *s);
    let content = start..end;
    let (removed, added) = block_changes(&mut doc, &content, &recs, saved, values)?;

    // New values for every field that will be rewritten in kept blocks.
    for rec in &recs {
        let Some(key) = rec.tag.strip_prefix("field:") else { continue };
        if rec.inside_part || in_part_range(rec) || removed.contains(&rec.start_block) {
            continue;
        }
        if !values.text.contains_key(key) {
            return Err(Refused::new("field_not_used", key));
        }
    }

    let is_part_block = |i: usize| ranges.values().any(|(s, e)| i >= *s && i <= *e);
    let kept = doc.body.iter().enumerate().filter(|(i, _)| !is_part_block(*i) && !removed.contains(i));
    let disconnected = disconnected(kept.map(|(_, block)| &**block), saved, values);
    let (max_id, used_ids) = control_ids(&doc.body, is_part_block);
    let (built, mut content_blocks) = write_blocks(&parts, &added, saved, values, &used_ids, max_id)?;

    // Reassemble: kept blocks with their fields updated, parts rebuilt in layout order.
    let mut new_body: Blocks = Vec::new();
    let mut next_part = 0usize;
    for (i, block) in doc.body.iter().enumerate() {
        new_body.extend(content_blocks.remove(&i).unwrap_or_default());
        if removed.contains(&i) {
            continue;
        }
        let at_start = parts.get(next_part).and_then(|p| ranges.get(p)).filter(|(s, _)| *s == i).map(|(_, e)| *e);
        if let Some(end) = at_start {
            let mut blocks = built.get(next_part).cloned().unwrap_or_default();
            // Keep the file's section on the paragraph before the backsheet when staff
            // changed it away from the default.
            if let Some(Block::Para(last)) = blocks.last_mut().map(Arc::make_mut)
                && last.section.is_some()
                && let Some(Block::Para(old)) = doc.body.get(end).map(|b| &**b)
                && let Some(section) = &old.section
                && **section != SectionProps::default()
            {
                last.section = Some(section.clone());
            }
            new_body.extend(blocks);
            next_part += 1;
            continue;
        }
        if is_part_block(i) {
            continue;
        }
        let mut block = block.clone();
        set_fields_in_block(Arc::make_mut(&mut block), values)?;
        new_body.push(block);
    }
    // A place after the last block of the file.
    new_body.extend(content_blocks.into_values().flatten());
    doc.body = new_body;
    let docx = craft_docx::write(&doc).map_err(|_| Refused::new("write", "file"))?;
    Ok(Applied { docx, disconnected })
}
