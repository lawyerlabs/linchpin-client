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

const FIELDS: [&str; 9] = ["DDE", "DDEAUTO", "LINK", "INCLUDETEXT", "INCLUDE", "INCLUDEPICTURE", "IMPORT", "DATABASE", "RD"];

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
        let (a, b) = name.split_at(name.len() / 2);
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
    for name in ["PAGE", "NUMPAGES", "REF", "TOC", "DATE", "IF", "= 1 +"] {
        runs += &field(&instr(&format!(" {name} {all} ")));
    }
    runs += &field(&instr("PAGE"));
    runs += &field(&format!("{}{}{}", instr(" = "), field(&instr("NUMPAGES")), instr(" - 1 LINK")));
    // A table of contents holds other fields in its result.
    runs += &format!("{}{}{}{}{}", mark("begin"), instr("TOC"), mark("separate"), field(&instr("HYPERLINK \\l LINK")), mark("end"));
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

fn tracked(kind: &str, runs: &str) -> String {
    let runs = if kind == "del" { runs.replace("instrText", "delInstrText").replace("w:t>", "w:delText>") } else { runs.to_owned() };
    format!("<w:{kind} w:id=\"1\" w:author=\"Synthetic\" w:date=\"2026-01-05T10:00:00Z\">{runs}</w:{kind}>")
}

#[test]
fn whole_tracked_fields_and_changes_in_a_result_pass() {
    let page = field(&instr(" PAGE "));
    let result = "<w:r><w:t>LINK result</w:t></w:r>";
    let open = |name: &str| format!("{}{}{}", mark("begin"), instr(name), mark("separate"));
    for runs in [
        tracked("ins", &page),
        tracked("del", &page),
        tracked("moveFrom", &page),
        tracked("moveTo", &page),
        format!("{}{}", tracked("del", &page), tracked("ins", &field(&instr(" NUMPAGES ")))),
        tracked("ins", &tracked("del", &page)),
        // Word and the document library write one change as many elements.
        [mark("begin"), instr(" PA"), instr("GE "), mark("separate"), result.to_owned(), mark("end")].map(|run| tracked("del", &run)).concat(),
        format!("{}{}{}{}", open("PAGE"), tracked("del", result), tracked("ins", result), mark("end")),
        format!("{}{}{}", open("TOC"), tracked("ins", &field(&instr("HYPERLINK \\l \"a\""))), mark("end")),
        // The document library writes the end of a tracked table of contents outside the change.
        format!("{}</w:p><w:p>{result}{}", tracked("ins", &open("TOC \\h")), mark("end")),
        // Word writes the separator of an inserted field outside the insertion.
        format!("{}{}{}", tracked("ins", &format!("{}{}", mark("begin"), instr("PAGE"))), mark("separate"), tracked("ins", &mark("end"))),
        format!(
            "{}{}{}",
            tracked("ins", &format!("{}{}", mark("begin"), instr("HYPERLINK https://example.invalid"))),
            mark("separate"),
            tracked("ins", &mark("end"))
        ),
        // The name does not change if the rest of the instruction does.
        format!("{}{}{}{}{}", mark("begin"), instr("REF a "), tracked("ins", &instr("\\h")), mark("separate"), mark("end")),
    ] {
        check_docx(&body(&runs)).unwrap_or_else(|e| panic!("{e:?}: {runs}"));
    }
}

#[test]
fn a_field_that_a_tracked_change_divides_is_refused() {
    let (begin, separate, end) = (mark("begin"), mark("separate"), mark("end"));
    let (page, dde) = (instr("PAGE "), instr("DDE x"));
    let other = |runs: &str| tracked("ins", runs).replace("Synthetic", "Other");
    for runs in [
        // Without the change, the instruction is the text after it.
        format!("{begin}{}{dde}{separate}{end}", tracked("ins", &page)),
        format!("{begin}{}{dde}{separate}{end}", tracked("del", &page)),
        format!("{begin}{}{}{separate}{end}", instr("D"), tracked("ins", &instr("ATE"))),
        format!("{}{page}{separate}{end}", tracked("del", &begin)),
        format!("{begin}{page}{}{dde}{end}", tracked("del", &separate)),
        format!("{begin}{page}{}", tracked("del", &end)),
        format!("{begin}{page}{separate}{}", tracked("del", &end)),
        format!("{begin}{page}{separate}{}", tracked("ins", &end)),
        format!("{}{}{}", tracked("ins", &begin), other(&page), tracked("ins", &format!("{separate}{end}"))),
        format!("{begin}<w:r>{}</w:r>{separate}{end}", tracked("ins", "<w:instrText>PAGE x</w:instrText>")),
        // Two parts of one change that are not together can be accepted one at a time.
        format!("{}<w:r><w:tab/></w:r>{}{}", tracked("ins", &format!("{begin}{}", instr("D"))), tracked("ins", &instr("ATE")), tracked("ins", &end)),
        format!("{}<w:r><w:tab/></w:r>{}{dde}", tracked("ins", &format!("{begin}{}", instr("PAGE"))), tracked("ins", &format!("{separate}{end}"))),
        // Without the inner field, its separator is one of the outer field.
        format!("{begin}{page}{}{separate}{end}{dde}{end}", tracked("ins", &format!("{begin}{page}"))),
        format!("{begin}{page}{}{end}{separate}{end}", tracked("ins", &format!("{begin}{page}{separate}"))),
        // Deleted text that is not in a deletion, and the other way round.
        field(&page.replace("instrText", "delInstrText")),
        format!("<w:del w:id=\"1\" w:author=\"Synthetic\">{}</w:del>", field(&page)),
    ] {
        code(body(&runs), "active_field");
    }
    let row = |runs: &str| format!("<w:tr><w:trPr><w:del w:id=\"1\"/></w:trPr><w:tc><w:p>{runs}</w:p></w:tc></w:tr>");
    let table = format!("<w:tbl>{}{}</w:tbl>", row(&begin), row(&format!("{page}{separate}{end}")));
    code(main_xml(document(&table)), "active_field");
}

#[test]
fn a_second_separator_is_refused() {
    let runs = format!("{}{}{}{}{}{}", mark("begin"), instr("PAGE"), mark("separate"), mark("separate"), instr("DDE x"), mark("end"));
    code(body(&runs), "active_field");
}

#[test]
fn text_in_an_inner_scope_of_an_instruction_is_refused() {
    let wrap = |name: &str, runs: &str| format!("<mc:{name} xmlns:mc=\"urn:x\">{runs}</mc:{name}>");
    for text in [instr("x"), instr("x").replace("instrText", "delInstrText"), "<w:r><w:t>x</w:t></w:r>".to_owned()] {
        for name in ["Choice", "Fallback"] {
            code(body(&field(&format!("{}{}", instr("REF a "), wrap(name, &text)))), "active_field");
        }
        code(body(&field(&format!("{}<w:txbxContent><w:p>{text}</w:p></w:txbxContent>", instr("REF a ")))), "active_field");
    }
    let whole = wrap("Choice", &format!("<w:r><w:t>x</w:t></w:r>{}", field(&instr("PAGE"))));
    let runs = format!("{whole}{}{}{}{whole}{}", mark("begin"), instr("REF a"), mark("separate"), mark("end"));
    check_docx(&body(&runs)).unwrap();
}

#[test]
fn field_marks_in_separate_runs_of_one_equation_pass() {
    for ns in ["http://schemas.openxmlformats.org/officeDocument/2006/math", "http://purl.oclc.org/ooxml/officeDocument/math"] {
        let equation = |name: &str| {
            let run = |inner: &str| format!("<m:r>{inner}</m:r>");
            let char = |kind: &str| run(&format!("<w:fldChar w:fldCharType=\"{kind}\"/>"));
            let code = run(&format!("<w:instrText> {name} Equation </w:instrText>"));
            let runs = [char("begin"), code, char("separate"), run("<m:t>1</m:t>"), char("end")].concat();
            body(&format!("<m:oMathPara xmlns:m=\"{ns}\"><m:oMath><m:d><m:e>{runs}</m:e></m:d></m:oMath></m:oMathPara>"))
        };
        check_docx(&equation("SEQ")).unwrap();
        code(equation("DDE"), "active_field");
    }
}

#[test]
fn a_link_field_follows_the_same_scheme_list_as_a_relationship() {
    let simple = |text: &str| body(&format!("<w:fldSimple w:instr=\"{}\"/>", text.replace('"', "&quot;")));
    let complex = |text: &str| body(&field(&instr(&text.replace('"', "&quot;"))));
    let unended = |text: &str| body(&format!("{}{}", mark("begin"), instr(text)));
    for text in [
        r#" HYPERLINK "https://example.invalid/a b" "#,
        r#"hyperlink "HTTP://example.invalid""#,
        r#"HYPERLINK"mailto:synthetic@example.invalid""#,
        "HYPERLINK tel:+15555550100",
        r#"HYPERLINK \l "bookmark""#,
        r#"HYPERLINK \l bookmark \h"#,
        r#"HYPERLINK \n \t "_blank" \o "a \"file:\" tip" "https://example.invalid" \l "part" \* MERGEFORMAT"#,
        r#"HYPERLINK "https://example.invalid/\"q\"\\x""#,
        r#"TOC \o "1-3" \h \z \u"#,
    ] {
        for bytes in [simple(text), complex(text)] {
            check_docx(&bytes).unwrap_or_else(|e| panic!("{e:?}: {text}"));
        }
    }
    for text in [
        r#"HYPERLINK "file:///MARKER""#,
        "HYPERLINK file:///MARKER",
        "HYPERLINK MARKER.docx",
        r#"HYPERLINK "\\\\server\\MARKER""#,
        r"HYPERLINK \\server\MARKER",
        r#"HYPERLINK "javascript:MARKER""#,
        r#"HYPERLINK \o "https://example.invalid" "file:///MARKER""#,
        r#"HYPERLINK \n "file:///MARKER""#,
        r#"HYPERLINK \l "a" "file:///MARKER""#,
        r#"HYPERLINK "https://example.invalid" "file:///MARKER""#,
        r#"HYPERLINK "https://example.invalid" "https://example.invalid/MARKER""#,
        // Not certain: no end, an unknown switch or escape, a quote in a word, no space.
        r#"HYPERLINK "https://example.invalid"#,
        r#"HYPERLINK \o"#,
        r#"HYPERLINK \x "https://example.invalid""#,
        r#"HYPERLINK "https://example.invalid/\x""#,
        r#"HYPERLINK https://example.invalid"file:///MARKER""#,
        r#"HYPERLINK "https://example.invalid"file:///MARKER"#,
        r#"HYPERLINK \l "a"https://example.invalid/MARKER"#,
        "HYPERLINK \u{201c}https://example.invalid\u{201d}",
    ] {
        for bytes in [simple(text), complex(text)] {
            assert!(!format!("{:?}", check_docx(&bytes)).contains("MARKER"));
            code(bytes, "link_not_allowed");
        }
    }
    code(unended("HYPERLINK file:///x"), "link_not_allowed");
    let quote = |text: &str| instr(&text.replace('"', "&quot;"));
    // Text parts make one target. A nested field, a paragraph or a tracked change makes it uncertain.
    check_docx(&body(&field(&format!("{}{}", quote("HYPERLINK \"htt"), quote("ps://example.invalid\""))))).unwrap();
    code(body(&field(&format!("{}{}", quote("HYPERLINK \"fi"), quote("le:///x\"")))), "link_not_allowed");
    for runs in [
        format!("{}{}{}", quote("HYPERLINK \"https://"), field(&instr("REF a")), quote("\"")),
        format!("{}</w:p><w:p>{}", quote("HYPERLINK \"https://a"), quote("b\"")),
        format!("{}<w:r><w:tab/></w:r>{}", quote("HYPERLINK"), quote("file:///x")),
        format!("{}{}{}", quote("HYPERLINK "), tracked("ins", &quote("\\o ")), quote("\"https://example.invalid\"")),
    ] {
        code(body(&field(&runs)), "link_not_allowed");
    }
    // If only the separator is rejected, the result text becomes a part of the instruction.
    let start = tracked("ins", &format!("{}{}", mark("begin"), instr("HYPERLINK \\h ")));
    code(body(&format!("{start}<w:r><w:tab/></w:r>{}", tracked("ins", &format!("{}{}", mark("separate"), mark("end"))))), "link_not_allowed");
}

#[test]
fn an_outside_mark_of_an_inserted_field_passes_in_a_text_box_or_a_result() {
    let (begin, separate, end) = (mark("begin"), mark("separate"), mark("end"));
    let result = "<w:r><w:t>1</w:t></w:r>";
    let boxed = |runs: &str| format!("<w:txbxContent><w:p>{runs}</w:p></w:txbxContent>");
    let toc = |runs: &str| format!("{begin}{}{separate}{runs}{end}", instr("TOC \\h"));
    let open = |runs: &str| format!("{begin}{}{runs}{separate}{end}", instr("REF a "));
    for name in ["PAGEREF a \\h", "HYPERLINK \\l a"] {
        let start = tracked("ins", &format!("{begin}{}", instr(name)));
        let outside_separate = format!("{start}{separate}{}", tracked("ins", &format!("{result}{end}")));
        let outside_end = format!("{}{result}{end}", tracked("ins", &format!("{begin}{}{separate}", instr(name))));
        for inner in [outside_separate, outside_end] {
            for runs in [boxed(&inner), toc(&inner), toc(&toc(&inner)), boxed(&toc(&inner)), toc(&boxed(&inner))] {
                check_docx(&body(&runs)).unwrap_or_else(|e| panic!("{e:?}: {runs}"));
            }
            // A field around it still has its instruction open, so a mark that stays is one of it.
            for runs in [open(&inner), open(&boxed(&inner)), toc(&open(&inner)), open(&toc(&inner))] {
                code(body(&runs), "active_field");
            }
        }
        let active = |runs: &str| toc(&runs.replace(name, "DDE x"));
        code(body(&active(&format!("{start}{separate}{}", tracked("ins", &end)))), "active_field");
    }
}

#[test]
fn an_empty_run_does_not_divide_a_tracked_field() {
    let parts = |gap: &str| {
        let first = tracked("ins", &format!("{}{}", mark("begin"), instr("PA")));
        body(&format!("{first}{gap}{}", tracked("ins", &format!("{}{}{}", instr("GE"), mark("separate"), mark("end")))))
    };
    for gap in ["<w:r/>", "<w:r></w:r>", "<w:r><w:rPr><w:b/></w:rPr></w:r>"] {
        check_docx(&parts(gap)).unwrap_or_else(|e| panic!("{e:?}: {gap}"));
    }
    for gap in ["<w:r><w:tab/></w:r>", "<w:r><w:t>x</w:t></w:r>", "<w:r><w:rPr/><w:lastRenderedPageBreak/></w:r>", "</w:p><w:p>"] {
        code(parts(gap), "active_field");
    }
}

#[test]
fn a_field_name_with_a_strange_start_or_an_invisible_character_is_refused() {
    let both = |text: &str| {
        let text = text.replace('"', "&quot;");
        [body(&format!("<w:fldSimple w:instr=\"{text}\"/>")), body(&field(&instr(&text)))]
    };
    let mut refused: Vec<String> =
        ["\"DDE\" x", "\u{201c}DDE\u{201d} x", "'DDE' x", "\\DDE x", "1DDE x", "(DDE x", "{DDE x"].map(str::to_owned).into();
    for c in [
        '\u{ad}',
        '\u{85}',
        '\u{34f}',
        '\u{61c}',
        '\u{180e}',
        '\u{200b}',
        '\u{200d}',
        '\u{200e}',
        '\u{202e}',
        '\u{2060}',
        '\u{2069}',
        '\u{3164}',
        '\u{fe0f}',
        '\u{feff}',
        '\u{e0001}',
    ] {
        refused.extend([format!("{c}DDE x"), format!("D{c}DE x"), format!("DDE{c} x"), format!("PA{c}GE")]);
    }
    for text in &refused {
        for bytes in both(text) {
            code(bytes, "active_field");
        }
    }
    code(body(&field(&format!("{}{}", instr("D"), instr("\u{200b}DE x")))), "active_field");
    for text in [
        "",
        "  ",
        "=1+2",
        "= SUM(ABOVE)",
        "_x",
        "PAGE",
        "\u{a0}PAGE \\* MERGEFORMAT",
        "MERGEFIELD \"Nom du client\"",
        "SEITE",
        "\u{c4}NDERUNG x",
        "\u{421}\u{422}\u{420}\u{410}\u{41d}\u{418}\u{426}\u{410}",
        "\u{9875}\u{7801}",
        "QUOTE \"a\u{200b}b\u{ad}\"",
    ] {
        for bytes in both(text) {
            check_docx(&bytes).unwrap_or_else(|e| panic!("{e:?}: {text:?}"));
        }
    }
}

#[test]
fn strip_document_properties_removes_properties() {
    let types = String::from_utf8(CT.to_vec())
        .unwrap()
        .replace(
            "</Types>",
            "<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/><Override PartName=\"/docProps/extended.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/></Types>",
        );
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", types.into_bytes()),
        ("word/document.xml", document("<w:p/>")),
        ("docProps/core.xml", b"<coreProperties/>".to_vec()),
        ("docProps/extended.xml", b"<Properties/>".to_vec()),
    ]);
    let cleaned = strip_document_properties(&bytes).unwrap();
    let archive = zip::ZipArchive::new(std::io::Cursor::new(&cleaned)).unwrap();
    for i in 0..archive.len() {
        let name = archive.name_for_index(i).unwrap().unwrap().to_string();
        assert!(!name.contains("docProps"), "found property entry: {name}");
    }
    assert!(cleaned.len() < bytes.len(), "cleaned doc not smaller");
}

#[test]
fn screen_parts_finds_header_text() {
    let header_xml = format!(
        "<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:p><w:r><w:t>Dear John. $120/hr</w:t></w:r></w:p></w:hdr>"
    );
    let ct = String::from_utf8(CT.to_vec())
        .unwrap()
        .replace("</Types>", "<Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/></Types>");
    let rels = format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/header\" Target=\"header1.xml\"/></Relationships>"
    );
    let doc = document("<w:p><w:r><w:t>body</w:t></w:r></w:p>");
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", ct.into_bytes()),
        ("word/document.xml", doc),
        ("word/header1.xml", header_xml.into_bytes()),
        ("word/_rels/document.xml.rels", rels.into_bytes()),
    ]);
    let parts = screen_parts(&bytes).unwrap();
    let texts: Vec<_> = parts.other_texts.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    assert!(texts.iter().any(|(n, t)| n.contains("header") && t.contains("Dear John")), "header text not found: {texts:?}");
}

#[test]
fn screen_parts_finds_footer_text() {
    let footer_xml = format!(
        "<w:ftr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:p><w:r><w:t>Page 1 of 5, example@test.test</w:t></w:r></w:p></w:ftr>"
    );
    let ct = String::from_utf8(CT.to_vec())
        .unwrap()
        .replace("</Types>", "<Override PartName=\"/word/footer1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml\"/></Types>");
    let rels = format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer\" Target=\"footer1.xml\"/></Relationships>"
    );
    let doc = document("<w:p><w:r><w:t>body</w:t></w:r></w:p>");
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", ct.into_bytes()),
        ("word/document.xml", doc),
        ("word/footer1.xml", footer_xml.into_bytes()),
        ("word/_rels/document.xml.rels", rels.into_bytes()),
    ]);
    let parts = screen_parts(&bytes).unwrap();
    let texts: Vec<_> = parts.other_texts.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    assert!(texts.iter().any(|(n, t)| n.contains("footer") && t.contains("example@test.test")), "footer text not found: {texts:?}");
}

#[test]
fn screen_parts_detects_images() {
    let ct = String::from_utf8(CT.to_vec())
        .unwrap()
        .replace("</Types>", "<Default Extension=\"png\" ContentType=\"image/png\"/></Types>");
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", ct.into_bytes()),
        ("word/document.xml", document("<w:p/>")),
        ("word/image.png", b"\x89PNG\r\n\x1a\n".to_vec()),
    ]);
    let parts = screen_parts(&bytes).unwrap();
    assert!(parts.has_images, "images not detected");
}

#[test]
fn screen_parts_detects_comments() {
    let ct = String::from_utf8(CT.to_vec())
        .unwrap()
        .replace("</Types>", "<Override PartName=\"/word/comments.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml\"/></Types>");
    let rels = format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments\" Target=\"comments.xml\"/></Relationships>"
    );
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", ct.into_bytes()),
        ("word/document.xml", document("<w:p/>")),
        ("word/comments.xml", b"<w:comments xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>".to_vec()),
        ("word/_rels/document.xml.rels", rels.into_bytes()),
    ]);
    let parts = screen_parts(&bytes).unwrap();
    assert!(parts.has_comments, "comments not detected");
}

#[test]
fn screen_parts_detects_custom_xml() {
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", CT.to_vec()),
        ("word/document.xml", document("<w:p/>")),
        ("customXml/item1.xml", b"<root/>".to_vec()),
    ]);
    let parts = screen_parts(&bytes).unwrap();
    assert!(parts.has_custom_xml, "custom XML not detected");
}

#[test]
fn screen_parts_extracts_relationship_targets() {
    let rels = format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"mailto:test@example.test\" TargetMode=\"External\"/></Relationships>"
    );
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", CT.to_vec()),
        ("word/document.xml", document("<w:p/>")),
        ("word/_rels/document.xml.rels", rels.into_bytes()),
    ]);
    let parts = screen_parts(&bytes).unwrap();
    assert!(
        parts.relationship_targets.iter().any(|t| t.contains("test@example.test")),
        "relationship target not found: {:?}",
        parts.relationship_targets
    );
}

#[test]
fn strip_document_properties_preserves_normal_content() {
    let bytes = good_docx();
    let cleaned = strip_document_properties(&bytes).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&cleaned)).unwrap();
    assert!(archive.by_name("word/document.xml").is_ok(), "document.xml missing after strip");
    assert!(archive.by_name("[Content_Types].xml").is_ok(), "[Content_Types].xml missing after strip");
}

#[test]
fn stripped_docx_has_no_properties_in_bytes() {
    let types = String::from_utf8(CT.to_vec())
        .unwrap()
        .replace(
            "</Types>",
            "<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/><Override PartName=\"/docProps/extended.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/><Override PartName=\"/word/people.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.people+xml\"/></Types>",
        );
    let bytes = zip_bytes(&[
        ("[Content_Types].xml", types.into_bytes()),
        ("word/document.xml", document("<w:p/>")),
        ("docProps/core.xml", b"<coreProperties/>".to_vec()),
        ("docProps/extended.xml", b"<Properties/>".to_vec()),
        ("word/people.xml", b"<people/>".to_vec()),
    ]);
    let cleaned = strip_document_properties(&bytes).unwrap();
    let cleaned_str = String::from_utf8_lossy(&cleaned);
    assert!(!cleaned_str.contains("docProps"), "docProps found in cleaned bytes");
    assert!(!cleaned_str.contains("people.xml"), "people.xml found in cleaned bytes");
}
