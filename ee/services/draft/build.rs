//! Generates the embedded release list from `release.json`, so no document
//! name appears in source code. Adding a template to the release then needs
//! no edit here.

use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    // Relative to this crate: worktrees that share a target directory also share this binary.
    let release_dir = Path::new("../../../linchpin/contracts/draft/release");
    println!("cargo:rerun-if-changed={}", release_dir.display());
    let list = fs::read(release_dir.join("release.json")).expect("release.json");
    let release: serde_json::Value = serde_json::from_slice(&list).expect("valid release.json");
    let mut paths = Vec::new();
    for doc in release["documents"].as_array().expect("documents array") {
        let slug = doc["slug"].as_str().expect("slug string");
        let version = doc["template_version"].as_u64().expect("template version");
        assert!(slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'), "safe template slug");
        let path = format!("templates/{slug}.v{version}.json");
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    assert!(!paths.is_empty(), "no template paths in release.json");
    let mut out = String::from(
        "pub static RELEASE_JSON: &[u8] = include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../../linchpin/contracts/draft/release/release.json\"));\n\
         pub static EMBEDDED: &[(&str, &[u8])] = &[\n",
    );
    for path in paths {
        out.push_str(&format!(
            "    (\"{path}\", include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../../linchpin/contracts/draft/release/\", \"{path}\"))),\n"
        ));
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("embedded.rs");
    fs::write(dest, out).expect("write embedded.rs");
}
