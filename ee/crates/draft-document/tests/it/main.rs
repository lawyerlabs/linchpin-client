//! Builds and changes three different documents with the synthetic fixtures of the Draft contract.

mod apply;
mod build;
mod export;
mod firm;
mod shipped;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use craft_wordmodel::numbering::Counters;
use craft_wordmodel::{Block, Blocks, ContentControl, Document as Word, InlineObject, Paragraph};
use linchpin_draft_contract::{Approval, Contract, Document, Resolved, Template, Values};
use linchpin_draft_document::{Input, build, default_blocks};
use serde_json::Value;

pub const TYPES: [&str; 3] = ["statement_of_claim", "notice_of_motion", "affidavit"];

fn fixture(name: &str) -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../linchpin/contracts/draft/fixtures");
    std::fs::read(dir.join(name)).unwrap()
}

fn json(name: &str) -> Value {
    serde_json::from_slice(&fixture(name)).unwrap()
}

/// One synthetic document with its values.
pub struct Case {
    pub contract: Contract,
    pub document: Document,
    pub proceeding: Values,
    pub details: Values,
    /// The suggested and optional blocks that staff keep.
    pub kept: BTreeSet<String>,
}

impl Case {
    pub fn new(kind: &str) -> Case {
        let contract = Contract::load().unwrap();
        let slug = format!("on-court-synthetic-{}", kind.replace('_', "-"));
        let template = Template::read(&contract, &fixture(&format!("templates/{slug}.v1.json"))).unwrap();
        let layout = template.built_parts().map(|p| (p.clone(), 1)).collect();
        let approval = Approval { reviewer: "Synthetic Reviewer".into(), date: "2026-12-23".into(), example_sha256: "0".repeat(64) };
        let document = Document { template, layout, offered: true, approval: Some(approval) };
        let kept = default_blocks(&document);
        let object = |v: Value| v.as_object().unwrap().clone();
        Case { contract, document, proceeding: object(json("proceeding.json")), details: object(json("details.json")[kind].clone()), kept }
    }

    pub fn values(&self) -> Resolved {
        self.contract.resolve(&self.document.template, &self.proceeding, &self.details, &self.kept).unwrap()
    }

    pub fn input<'a>(&'a self, values: &'a Resolved) -> Input<'a> {
        Input { contract: &self.contract, document: &self.document, values }
    }

    /// The whole slug of a block.
    pub fn slug(&self, name: &str) -> String {
        format!("{}-{name}", self.document.template.slug)
    }

    pub fn built(&self) -> Word {
        read(&build(&self.input(&self.values())).unwrap())
    }
}

pub fn read(docx: &[u8]) -> Word {
    craft_docx::read(docx).unwrap()
}

/// Each paragraph in order, also in tables.
pub fn paragraphs(blocks: &Blocks) -> Vec<Paragraph> {
    let mut out = Vec::new();
    for b in blocks {
        match &**b {
            Block::Para(p) => out.push(p.clone()),
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| out.extend(paragraphs(&c.blocks))),
        }
    }
    out
}

/// Each control with its text, in the order they start. A new paragraph adds a line break.
pub fn controls(doc: &Word) -> Vec<(ContentControl, String)> {
    let mut out: Vec<(ContentControl, String)> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for p in paragraphs(&doc.body) {
        let mut objects = p.objects.iter();
        for ch in p.text.chars() {
            if ch != '\u{fffc}' {
                open.iter().for_each(|i| out[*i].1.push(ch));
                continue;
            }
            match objects.next().unwrap() {
                InlineObject::ControlStart { control } => {
                    open.push(out.len());
                    out.push(((**control).clone(), String::new()));
                }
                InlineObject::ControlEnd => drop(open.pop().expect("a control ends before it starts")),
                _ => {}
            }
        }
        open.iter().for_each(|i| out[*i].1.push('\n'));
    }
    assert!(open.is_empty(), "a control has no end");
    out
}

pub fn text(p: &Paragraph) -> String {
    p.text.chars().filter(|c| *c != '\u{fffc}').collect()
}

/// The texts of each control with this tag.
pub fn tagged(doc: &Word, tag: &str) -> Vec<String> {
    controls(doc).into_iter().filter(|(c, _)| c.tag == tag).map(|(_, t)| t).collect()
}

/// The index of the top-level paragraph that contains `words`.
pub fn position(doc: &Word, words: &str) -> usize {
    doc.body.iter().position(|b| matches!(&**b, Block::Para(p) if text(p).contains(words))).unwrap()
}

pub fn para(doc: &mut Word, i: usize) -> &mut Paragraph {
    match Arc::make_mut(&mut doc.body[i]) {
        Block::Para(p) => p,
        Block::Table(_) => panic!("block {i} is a table"),
    }
}

/// The number that Word shows before each numbered paragraph, with the paragraph's text.
pub fn labels(doc: &Word) -> Vec<(String, String)> {
    let mut counters = Counters::default();
    let numbered = paragraphs(&doc.body).into_iter().filter_map(|p| p.props.numbering.map(|n| (n, text(&p))));
    numbered.map(|(n, t)| (counters.next_label(&doc.numbering, n.num, n.level).unwrap().0, t)).collect()
}
