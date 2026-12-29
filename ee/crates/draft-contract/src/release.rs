//! `release/release.json`: which content a Linchpin release holds.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::template::{is_date, is_slug, sha256};
use crate::{Contract, Refused, Template};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    schema: String,
    documents: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    slug: String,
    template_version: u32,
    file_sha256: String,
    layout: BTreeMap<String, u32>,
    offered: bool,
    /// Absent until a lawyer approves the layout and one finished example.
    approval: Option<Approval>,
}

/// The approval of the layout and one finished example. The content has its own approval.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub reviewer: String,
    pub date: String,
    /// The digest of the finished example that the reviewer approved.
    pub example_sha256: String,
}

/// One version of one template. A draft records the slug, the version and the layout.
#[derive(Clone, Debug)]
pub struct Document {
    pub template: Template,
    /// The version of each layout part.
    pub layout: BTreeMap<String, u32>,
    /// Staff can start a new document from it. An earlier version stays for existing drafts.
    pub offered: bool,
    pub approval: Option<Approval>,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub documents: Vec<Document>,
}

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

impl Release {
    /// The release that this program was built with. The Draft service and the pages use the same one.
    pub fn embedded(contract: &Contract) -> Result<Release, Refused> {
        Release::read(contract, RELEASE_JSON, |path| EMBEDDED.iter().find(|(key, _)| *key == path).map(|(_, bytes)| bytes.to_vec()))
    }

    /// The path of a content file, below `release/`.
    pub fn path(slug: &str, version: u32) -> String {
        format!("templates/{slug}.v{version}.json")
    }

    /// Read the list and each file in it. One bad entry refuses the whole release.
    /// `file` returns the bytes at a [`Release::path`], or `None`.
    pub fn read(contract: &Contract, list: &[u8], file: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Release, Refused> {
        let list: List = serde_json::from_slice(list).map_err(|_| Refused::new("shape", "release"))?;
        if list.schema != "draft-release/v1" {
            return Err(Refused::new("schema", "release"));
        }
        let (mut versions, mut offered) = (BTreeSet::new(), BTreeSet::new());
        let mut documents = Vec::new();
        for (i, e) in list.documents.into_iter().enumerate() {
            // The slug becomes a file name, so check it before use.
            if !is_slug(&e.slug) {
                return Err(Refused::new("slug", format!("documents.{i}")));
            }
            let at = Release::path(&e.slug, e.template_version);
            let refuse = |code| Err(Refused::new(code, at.clone()));
            if !versions.insert((e.slug.clone(), e.template_version)) {
                return refuse("duplicate_version");
            }
            if e.offered && !offered.insert(e.slug.clone()) {
                return refuse("two_offered");
            }
            let Some(bytes) = file(&at) else { return refuse("missing_file") };
            if sha256(&bytes) != e.file_sha256 {
                return refuse("changed_file");
            }
            let template = Template::read(contract, &bytes)?;
            if template.slug != e.slug || template.version != e.template_version {
                return refuse("wrong_file");
            }
            let content_approved = template.approved()?.is_some();
            let built: BTreeSet<&String> = template.built_parts().collect();
            if !e.layout.keys().eq(built) || e.layout.iter().any(|(p, v)| contract.part(p).is_none_or(|p| p.version(*v).is_none())) {
                return refuse("layout_version");
            }
            if let Some(a) = &e.approval {
                let digest = a.example_sha256.len() == 64 && a.example_sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
                if !content_approved || a.reviewer.trim().is_empty() || !is_date(&a.date) || !digest {
                    return refuse("example_not_approved");
                }
            }
            documents.push(Document { template, layout: e.layout, offered: e.offered, approval: e.approval });
        }
        Ok(Release { documents })
    }

    /// The version that a draft recorded.
    pub fn document(&self, slug: &str, version: u32) -> Option<&Document> {
        self.documents.iter().find(|d| d.template.slug == slug && d.template.version == version)
    }

    /// The documents that staff can start.
    pub fn offered(&self) -> impl Iterator<Item = &Document> {
        self.documents.iter().filter(|d| d.offered)
    }
}
