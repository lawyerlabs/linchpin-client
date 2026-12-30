//! Builds the Word file of a court document, and applies changed field values to a file that staff
//! edited (ADR 0026 decisions 7 and 8). `linchpin/contracts/draft/README.md` has the rules.
//!
//! [`without_prompts`] prepares a file that leaves Draft. The functions work on bytes in memory. They do not read files, log or contact anything. The
//! caller limits the size of a file before it calls [`apply`] or [`without_prompts`].

mod apply;
mod build;
mod export;
pub mod firm;
mod layout;

use std::collections::BTreeSet;
use std::fmt;

use linchpin_draft_contract::{Contract, Document, Include, Resolved};

pub use apply::{Applied, Disconnected, apply};
pub use build::build;
pub use export::without_prompts;

/// Everything that decides the text Draft writes. Staff text is only in the Word file.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    pub contract: &'a Contract,
    /// The template version and the layout versions that the draft recorded.
    pub document: &'a Document,
    /// The text of each field, and the content blocks in the document.
    pub values: &'a Resolved,
}

/// The blocks that staff can take out of a new document. [`Contract::resolve`] adds the others.
pub fn default_blocks(document: &Document) -> BTreeSet<String> {
    document.template.blocks.iter().filter(|b| b.include == Include::Suggested).map(|b| b.slug.clone()).collect()
}

/// Why nothing was built or changed: a stable code, and the part, field or block. It never quotes
/// text of the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: &'static str,
    pub at: String,
}

impl Refused {
    pub(crate) fn new(code: &'static str, at: impl Into<String>) -> Refused {
        Refused { code, at: at.into() }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.at, self.code)
    }
}

impl std::error::Error for Refused {}
