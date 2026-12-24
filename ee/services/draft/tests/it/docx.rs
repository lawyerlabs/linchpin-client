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
    // The target of a link is only text: a word in it says nothing about the package.
    for target in ["tel:+15555550100", "https://example.invalid/embeddings/activeX?q=vbaProject", "HTTPS://example.invalid/oleObject"] {
        check_docx(&package(&[("word/_rels/document.xml.rels", rel("hyperlink", target))])).unwrap();
    }
    for ty in ["image", "frame", "attachedTemplate"] {
        code(package(&[("word/_rels/document.xml.rels", rel(ty, "https://example.invalid"))]), "external_relationship");
    }
    for target in ["file:///MARKER", "java&#115;cript:MARKER", "MARKER.docx", "ftp://MARKER/embeddings"] {
        let bytes = package(&[("word/_rels/document.xml.rels", rel("hyperlink", target))]);
        let error = check_docx(&bytes).unwrap_err();
        assert!(!format!("{error:?} {error}").contains("MARKER"));
        code(bytes, "link_not_allowed");
    }
    code(package(&[("word/_rels/settings.xml.rels", rel("mailMergeSource", "file:///synthetic.csv"))]), "external_relationship");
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

const FIELDS: [&str; 8] = ["DDE", "DDEAUTO", "LINK", "INCLUDETEXT", "INCLUDE", "INCLUDEPICTURE", "IMPORT", "DATABASE"];

fn mark(kind: &str) -> String {
    format!("<w:r><w:fldChar w:fldCharType=\"{kind}\"/></w:r>")
}
fn instr(text: &str) -> String {
    format!("<w:r><w:instrText xml:space=\"preserve\">{text}</w:instrText></w:r>")
}
fn field(instruction: &str) -> String {
    format!("{}{instruction}{}<w:r><w:t>LINK result</w:t></w:r>{}", mark("begin"), mark("separate"), mark("end"))
}
fn body(runs: &str) -> Vec<u8> {
    main_xml(document(&format!("<w:p>{runs}</w:p>")))
}

#[test]
fn active_fields_are_refused_in_every_form() {
    for name in FIELDS {
        let lower = name.to_lowercase();
        let (a, b) = name.split_at(2);
        for runs in [
            format!("<w:fldSimple w:instr=\" {lower} synthetic\"><w:r><w:t>x</w:t></w:r></w:fldSimple>"),
            format!("<w:fldSimple w:instr=\"{name}\"/>"),
            format!("<w:fldSimple instr=\"{name}\"/>"),
            field(&instr(&format!(" {lower} synthetic"))),
            field(&instr(name)),
            field(&instr(&format!("{name}&quot;synthetic&quot;"))),
            field(&format!("{}{}", instr(&format!(" {a}")), instr(&format!("{b} synthetic")))),
            field(&format!("{}</w:p><w:p>{}", instr(a), instr(&format!("{b} synthetic")))),
            field(&format!("{}</w:p><w:p>{}", instr(name), instr("synthetic"))),
            field(&instr(&format!("&#{};{}<![CDATA[ x]]>", a.as_bytes()[0], &name[1..]))),
            field(&format!("{}{}", instr("REF x "), field(&instr(name)))),
            format!("{}{}{}", mark("begin"), instr(name), mark("end")),
            field(&instr(name)).replace("instrText", "delInstrText"),
            field(&format!("{}{}", instr("REF x").replace("instrText", "delInstrText"), instr(&format!("{name} x")))),
            field(&instr(&format!("{name} x")).replace("w:instrText", "w:t")),
            // The whole name is there again when the reader rejects the deletion.
            field(&format!("{}{}", instr(a), instr(&format!("{b} x")).replace("instrText", "delInstrText"))),
        ] {
            code(body(&runs), "active_field");
        }
    }
}

#[test]
fn a_field_name_that_is_not_plain_text_is_refused() {
    let nested = field(&instr(" QUOTE x"));
    for runs in [
        field(&nested),
        field(&format!("{}{nested}", instr("DD"))),
        field(&format!("{}<w:fldSimple w:instr=\"QUOTE E\"/>", instr(" "))),
        // Another reader may see other parts of these: the name is never certain.
        field(&format!("<x:any xmlns:x=\"urn:x\">{}</x:any>{}", instr("REF "), instr("DDE x"))),
        field(&format!("<mc:Choice xmlns:mc=\"urn:x\">{}</mc:Choice>{}", mark("end"), instr("DDE x"))),
        format!("<mc:Choice xmlns:mc=\"urn:x\">{}</mc:Choice>{}{}", mark("begin"), instr("DDE x"), mark("end")),
    ] {
        code(body(&runs), "active_field");
    }
}

#[test]
fn one_attribute_in_both_word_namespaces_is_refused() {
    let strict = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    code(body(&format!("<w:fldSimple xmlns:s=\"{strict}\" s:instr=\"DDE x\" w:instr=\"PAGE\"/>")), "bad_xml");
    code(body(&format!("<w:fldSimple xmlns:s=\"{strict}\" w:instr=\"PAGE\" s:instr=\"DDE x\"/>")), "bad_xml");
}

#[test]
fn a_text_box_cannot_close_the_field_around_it() {
    let inner = format!("<w:txbxContent>{}</w:txbxContent>", mark("end"));
    let runs = format!("{}{}{}{}{}{}", mark("begin"), instr("REF x "), inner, field(&instr("PAGE")), field(&instr("LINK x")), mark("end"));
    code(body(&runs), "active_field");
}

#[test]
fn other_fields_and_ordinary_text_pass() {
    let all = FIELDS.join(" ");
    let mut runs = format!("<w:r><w:t>{all}</w:t></w:r><w:fldSimple w:instr=\" DATE \\@ LINK\"/>");
    for name in ["HYPERLINK", "PAGE", "NUMPAGES", "REF", "TOC", "DATE", "IF", "= 1 +"] {
        runs += &field(&instr(&format!(" {name} {all} ")));
    }
    runs += &field(&instr("PAGE"));
    runs += &field(&format!("{}{}{}", instr(" = "), field(&instr("NUMPAGES")), instr(" - 1 LINK")));
    // A table of contents holds other fields in its result.
    runs += &format!("{}{}{}{}{}", mark("begin"), instr("TOC"), mark("separate"), field(&instr("HYPERLINK LINK")), mark("end"));
    check_docx(&body(&runs)).unwrap();
}

#[test]
fn active_fields_are_refused_in_every_xml_part() {
    let types = |name: &str, kind: &str| {
        String::from_utf8(CT.to_vec())
            .unwrap()
            .replace(
                "</Types>",
                &format!("<Override PartName=\"/{name}\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml\"/></Types>"),
            )
            .into_bytes()
    };
    for ns in ["http://schemas.openxmlformats.org/wordprocessingml/2006/main", "http://purl.oclc.org/ooxml/wordprocessingml/main"] {
        for (kind, inner) in [
            ("header", format!("<w:p>{}</w:p>", field(&instr("DDE x")))),
            ("footnotes", format!("<w:footnote><w:p>{}</w:p></w:footnote>", field(&instr("DDE x")))),
            ("document.glossary", "<w:fldSimple w:instr=\"LINK x\"/>".to_owned()),
            ("settings", "<w:mailMerge/>".to_owned()),
        ] {
            let xml = format!("<w:root xmlns:w=\"{ns}\">{inner}</w:root>").into_bytes();
            code(
                zip_bytes(&[("[Content_Types].xml", types("word/part.bin", kind)), ("word/document.xml", document("")), ("word/part.bin", xml)]),
                "active_field",
            );
        }
    }
}

#[test]
fn normal_word_part_types_pass_with_their_relationships() {
    let parts = [
        (
            "word/webSettings.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.webSettings+xml",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/webSettings",
        ),
        (
            "word/people.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.people+xml",
            "http://schemas.microsoft.com/office/2011/relationships/people",
        ),
        (
            "word/stylesWithEffects.xml",
            "application/vnd.ms-word.stylesWithEffects+xml",
            "http://schemas.microsoft.com/office/2007/relationships/stylesWithEffects",
        ),
        (
            "docMetadata/LabelInfo.xml",
            "application/vnd.ms-office.classificationlabels+xml",
            "http://schemas.microsoft.com/office/2020/02/relationships/classificationlabels",
        ),
    ];
    for (name, ty, rel) in parts {
        let types =
            String::from_utf8(CT.to_vec()).unwrap().replace("</Types>", &format!("<Override PartName=\"/{name}\" ContentType=\"{ty}\"/></Types>"));
        let rels = format!(
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"{rel}\" Target=\"/{name}\"/></Relationships>"
        );
        check_docx(&zip_bytes(&[
            ("[Content_Types].xml", types.into_bytes()),
            ("word/document.xml", document("")),
            (name, b"<root/>".to_vec()),
            ("word/_rels/document.xml.rels", rels.into_bytes()),
        ]))
        .unwrap();
    }
    let frame = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/frame\" Target=\"https://example.invalid/f.htm\" TargetMode=\"External\"/></Relationships>";
    code(package(&[("word/_rels/webSettings.xml.rels", frame.as_bytes().to_vec())]), "external_relationship");
}

#[test]
fn total_expanded_size_is_limited() {
    use linchpin_draft_service::docx::{MAX_ENTRY_BYTES, MAX_EXPANDED_BYTES};
    let types = String::from_utf8(CT.to_vec()).unwrap().replace("</Types>", "<Default Extension=\"png\" ContentType=\"image/png\"/></Types>");
    let mut picture = vec![0u8; MAX_EXPANDED_BYTES / 3 + 1];
    assert!(picture.len() < MAX_ENTRY_BYTES, "each entry alone is allowed");
    picture[..4].copy_from_slice(b"\x89PNG");
    let with = |names: &[&str]| {
        let mut entries = vec![("[Content_Types].xml", types.clone().into_bytes()), ("word/document.xml", document(""))];
        entries.extend(names.iter().map(|n| (*n, picture.clone())));
        zip_bytes(&entries)
    };
    check_docx(&with(&["a.png", "b.png"])).unwrap();
    code(with(&["a.png", "b.png", "c.png"]), "expanded_too_large");
}

#[test]
fn two_main_document_parts_are_refused() {
    let types = String::from_utf8(CT.to_vec()).unwrap().replace(
        "</Types>",
        "<Override PartName=\"/word/document2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>",
    );
    code(
        zip_bytes(&[("[Content_Types].xml", types.into_bytes()), ("word/document.xml", document("")), ("word/document2.xml", document(""))]),
        "two_main_parts",
    );
}
