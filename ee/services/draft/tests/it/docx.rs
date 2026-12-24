//! Synthetic OOXML fixtures authored here, with no third-party assets.
use super::*;

fn code(bytes: Vec<u8>, want: &str) {
    match check_docx(&bytes) {
        Err(Error::Refused { code, .. }) => assert_eq!(code, want),
        other => panic!("expected {want}, got {other:?}"),
    }
}
fn package(parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut entries = vec![("[Content_Types].xml", CT.to_vec()), ("word/document.xml", document("<w:p/>"))];
    entries.extend_from_slice(parts);
    zip_bytes(&entries)
}
fn document(body: &str) -> Vec<u8> {
    format!("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{body}</w:body></w:document>").into_bytes()
}
fn main_xml(xml: Vec<u8>) -> Vec<u8> {
    zip_bytes(&[("[Content_Types].xml", CT.to_vec()), ("word/document.xml", xml)])
}

#[test]
fn content_type_allowlist_refuses_prefixed_fake_type_and_vector() {
    for ty in ["application/vnd.openxmlformats-officedocument.wordprocessingml.evil+xml", "image/svg+xml", "application/vnd.ms-office.activeX+xml"] {
        let ct = String::from_utf8(CT.to_vec())
            .unwrap()
            .replace("</Types>", &format!("<Override PartName=\"/word/extra.xml\" ContentType=\"{ty}\"/></Types>"));
        code(
            zip_bytes(&[("[Content_Types].xml", ct.into_bytes()), ("word/document.xml", document("")), ("word/extra.xml", b"<root/>".to_vec())]),
            "unknown_type",
        );
    }
}

#[test]
fn external_relationship_requires_hyperlink_and_safe_decoded_scheme() {
    let rel = |ty: &str, target: &str| {
        format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}\" Target=\"{target}\" TargetMode=\"External\"/></Relationships>").into_bytes()
    };
    for target in ["https://example.invalid", "http://example.invalid", "mailto:synthetic@example.invalid", "https&#58;//example.invalid"] {
        check_docx(&package(&[("word/_rels/document.xml.rels", rel("hyperlink", target))])).unwrap();
    }
    for (ty, target) in [("image", "https://example.invalid"), ("hyperlink", "file:///synthetic"), ("hyperlink", "java&#115;cript:synthetic")] {
        code(package(&[("word/_rels/document.xml.rels", rel(ty, target))]), "external_relationship");
    }
    for forbidden in ["vbaProject", "activeXControl", "oleObject", "aFChunk", "attachedToolbars"] {
        code(package(&[("word/_rels/document.xml.rels", rel(forbidden, "https://example.invalid"))]), "forbidden_relationship");
    }
}

#[test]
fn xml_typed_as_a_picture_is_refused() {
    let types = String::from_utf8(CT.to_vec()).unwrap().replace("</Types>", "<Default Extension=\"png\" ContentType=\"image/png\"/></Types>");
    let with = |bytes: &[u8]| {
        zip_bytes(&[("[Content_Types].xml", types.clone().into_bytes()), ("word/document.xml", document("")), ("word/a.png", bytes.to_vec())])
    };
    check_docx(&with(b"\x89PNG\r\n\x1a\n")).unwrap();
    code(with(b"<!DOCTYPE a><a/>"), "not_a_picture");
    code(with(b"\xff\xfe<\0a\0/\0>\0"), "not_a_picture");
}

#[test]
fn a_utf8_byte_order_mark_is_accepted() {
    check_docx(&package(&[("customXml/item1.xml", [b"\xef\xbb\xbf<?xml version=\"1.0\"?>".to_vec(), b"<a/>".to_vec()].concat())])).unwrap();
}

#[test]
fn a_long_link_passes() {
    let target = format!("https://example.invalid/{}", "x".repeat(4000 - 24));
    let rels = format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{target}\" TargetMode=\"External\"/></Relationships>"
    );
    check_docx(&package(&[("word/_rels/document.xml.rels", rels.into_bytes())])).unwrap();
}

#[test]
fn exact_duplicate_entry_refused() {
    let mut bytes = package(&[("word/documenu.xml", document("<w:p/>"))]);
    for at in 0..bytes.len() - 17 {
        if &bytes[at..at + 17] == b"word/documenu.xml" {
            bytes[at..at + 17].copy_from_slice(b"word/document.xml");
        }
    }
    code(bytes, "duplicate_name");
}

#[test]
fn case_duplicate_rejected_before_package_parsing() {
    code(package(&[("WORD/DOCUMENT.XML", b"<root/>".to_vec())]), "duplicate_name");
}

#[test]
fn element_budget_is_package_wide() {
    let n = linchpin_draft_service::docx::MAX_XML_ELEMENTS / 2 + 1;
    let xml = format!("<root>{}</root>", "<a/>".repeat(n)).into_bytes();
    code(package(&[("customXml/one.xml", xml.clone()), ("customXml/two.xml", xml)]), "xml_limits");
}

#[test]
fn xml_must_be_well_formed_utf8_with_real_word_root() {
    for bad in [
        b"<w:document/>".to_vec(),
        b"<w:document xmlns:w=\"urn:wrong\"/>".to_vec(),
        b"<document xmlns=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/><extra/>".to_vec(),
        b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:p></w:r></w:document>".to_vec(),
        document("<w:p x=\"1\" x=\"2\"/>"),
        document("<w:p xmlns:a=\"urn:x\" xmlns:b=\"urn:x\" a:x=\"1\" b:x=\"2\"/>"),
        document("<w:p>&unknown;</w:p>"),
        document("<w:p>&#1;</w:p>"),
        document("<w:p>\u{0}</w:p>"),
        document("<w:p><!DOCTYPE evil></w:p>"),
        document("<w:p 1x=\"bad\"/>"),
        document("<w:p x=\"<\"/>"),
        document("<w:p><!-- bad -- comment --></w:p>"),
        [b"<?xml version=\"1.0\" encoding=\"UTF-16\"?>".to_vec(), document("")].concat(),
        vec![0xff, 0xfe, 0x01, 0x00],
    ] {
        assert!(check_docx(&main_xml(bad)).is_err());
    }
}

#[test]
fn xml_attributes_depth_bytes_and_entry_limits() {
    code(main_xml(document(&format!("<w:p a=\"{}\"/>", "x".repeat(linchpin_draft_service::docx::MAX_XML_ATTRIBUTE_BYTES + 1)))), "xml_limits");
    let attrs = (0..=linchpin_draft_service::docx::MAX_ELEMENT_ATTRIBUTES).map(|n| format!(" a{n}=\"v\"")).collect::<String>();
    code(main_xml(document(&format!("<w:p{attrs}/>"))), "xml_limits");
    let n = linchpin_draft_service::docx::MAX_XML_DEPTH;
    code(main_xml(document(&format!("{}{}", "<w:p>".repeat(n), "</w:p>".repeat(n)))), "xml_limits");
    let large = vec![b'x'; linchpin_draft_service::docx::MAX_XML_PART_BYTES + 1];
    code(package(&[("customXml/item.xml", large)]), "xml_too_large");
    let entries: Vec<_> = (0..=linchpin_draft_service::docx::MAX_ENTRIES).map(|i| (format!("customXml/{i}.xml"), b"<a/>".to_vec())).collect();
    let refs: Vec<_> = entries.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    code(zip_bytes(&refs), "too_many_entries");
}

#[test]
fn encrypted_zip_and_unsafe_names_refused() {
    for name in ["../evil.xml", "C:/evil.xml", "word/./evil.xml", "word/%2e%2e/evil.xml", "word/attachedToolbars.xml", "word/embeddings/object.xml"] {
        code(package(&[(name, b"<a/>".to_vec())]), "bad_name");
    }
    let mut bytes = good_docx();
    let mut at = 0;
    while let Some(pos) = bytes[at..].windows(4).position(|w| w == b"PK\x03\x04" || w == b"PK\x01\x02") {
        let p = at + pos;
        let offset = if &bytes[p..p + 4] == b"PK\x03\x04" { 6 } else { 8 };
        bytes[p + offset] |= 1;
        at = p + 4;
    }
    assert!(check_docx(&bytes).is_err());
}

#[test]
fn an_editor_save_with_a_comment_passes() {
    use craft_wordmodel::{Block, Comment, InlineObject, PartKind, props::CharProps};
    let dir = tempfile::tempdir().unwrap();
    let mut store = make_store(dir.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let draft = store.read_draft(&pid(PERSON), &id).unwrap();
    let mut word = craft_docx::read(&draft.docx).unwrap();
    let part = word.add_part(PartKind::Comment, vec![Block::Para(Default::default()).into()]);
    word.comments.insert(1, Comment { author: "Synthetic".into(), part, ..Default::default() });
    let p = word
        .body
        .iter_mut()
        .find_map(|b| match std::sync::Arc::make_mut(b) {
            Block::Para(p) => Some(p),
            _ => None,
        })
        .unwrap();
    p.insert_object(0, InlineObject::CommentStart { id: 1 }, &CharProps::default()).unwrap();
    p.push_object(InlineObject::CommentEnd { id: 1 }, &CharProps::default());
    let docx = craft_docx::write(&word).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&docx)).unwrap();
    for part in ["word/comments.xml", "word/commentsIds.xml", "word/commentsExtensible.xml"] {
        assert!(archive.by_name(part).is_ok(), "the writer adds {part}");
    }
    store.save_draft(&pid(PERSON), &id, draft.summary.revision, SaveKind::Manual, docx).unwrap();
}
