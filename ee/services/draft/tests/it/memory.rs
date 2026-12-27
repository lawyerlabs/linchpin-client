//! Repeatable Linux child-process high-water measurements, using only synthetic OOXML.
use super::*;
use std::io::Read as _;

fn bitmap(len: usize) -> Vec<u8> {
    let mut bmp = vec![0; len];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&(len as u32).to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&1u32.to_le_bytes());
    bmp[22..26].copy_from_slice(&1u32.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    bmp[34..38].copy_from_slice(&4u32.to_le_bytes());
    bmp
}

fn pictures() -> String {
    (0..2).map(|n| format!("<w:p><w:r><w:drawing xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><wp:inline><wp:extent cx=\"9525\" cy=\"9525\"/><wp:docPr id=\"{}\" name=\"Synthetic\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"0\" name=\"Synthetic\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rStress{n}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>", 1000000+n)).collect()
}

pub fn append_body(bytes: &[u8], body: &str, extras: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut extras: std::collections::BTreeMap<_, _> = extras.into_iter().collect();
    let media = extras.contains_key("word/media/stress0.bmp");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut entries = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "word/document.xml" {
            data = String::from_utf8(data).unwrap().replace("</w:body>", &format!("{body}</w:body>")).into_bytes();
        }
        if media && name == "[Content_Types].xml" {
            data =
                String::from_utf8(data).unwrap().replace("</Types>", "<Default Extension=\"bmp\" ContentType=\"image/bmp\"/></Types>").into_bytes();
        }
        if media && name == "word/_rels/document.xml.rels" {
            let rels = (0..2).map(|n| format!("<Relationship Id=\"rStress{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/stress{n}.bmp\"/>")).collect::<String>();
            data = String::from_utf8(data).unwrap().replace("</Relationships>", &format!("{rels}</Relationships>")).into_bytes();
        }
        data = extras.remove(&name).unwrap_or(data);
        entries.push((name, data));
    }
    entries.extend(extras);
    zip_bytes(&entries.iter().map(|(n, b)| (n.as_str(), b.clone())).collect::<Vec<_>>())
}

/// The DOCX of a new draft with the content of one case added. It passes `check_docx`.
pub fn stress_docx(current: &linchpin_draft_service::DraftContent, case: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&current.docx)).unwrap();
    let mut baseline_elements = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let mut data = String::new();
            entry.read_to_string(&mut data).unwrap();
            let mut reader = quick_xml::Reader::from_str(&data);
            loop {
                match reader.read_event().unwrap() {
                    quick_xml::events::Event::Start(_) | quick_xml::events::Event::Empty(_) => baseline_elements += 1,
                    quick_xml::events::Event::Eof => break,
                    _ => {}
                }
            }
        }
    }
    drop(archive);
    let mut extras = Vec::new();
    let available = linchpin_draft_service::docx::MAX_XML_ELEMENTS - baseline_elements;
    let body = match case {
        "elements" => "<w:p/>".repeat(available),
        "elements_attributes" => "<w:p a=\"xxxxxxxxxxxxxxxxxxxx\" b=\"xxxxxxxxxxxxxxxxxxxx\"/>".repeat(available),
        "combined_budgets" | "combined_expanded" => {
            extras.push(("customXml/stress.xml".into(), format!("<root>{}</root>", "x".repeat(7_800_000)).into_bytes()));
            let open = (0..13).map(|i| format!("<w:sdt><w:sdtPr><w:tag w:val=\"synthetic-{i}\"/></w:sdtPr><w:sdtContent>")).collect::<String>();
            format!(
                "{}<w:p>{open}<w:r><w:t>{}</w:t></w:r>{}</w:p>",
                "<w:p a=\"x\" b=\"x\"/>".repeat(available - 200),
                "x".repeat(6_000_000),
                "</w:sdtContent></w:sdt>".repeat(13)
            )
        }
        "attributes" => {
            let attrs = (0..20).map(|i| format!(" a{i}=\"{}\"", "x".repeat(20))).collect::<String>();
            format!("<w:p{attrs}/>").repeat(9_900)
        }
        "long_text" => format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", "x".repeat(7_900_000)),
        "tables" => format!("<w:tbl><w:tr>{}</w:tr></w:tbl>", "<w:tc><w:p><w:r><w:t>Cell text</w:t></w:r></w:p></w:tc>".repeat(18_000)),
        "nested_controls" => {
            let open = (0..13).map(|i| format!("<w:sdt><w:sdtPr><w:tag w:val=\"synthetic-{i}\"/></w:sdtPr><w:sdtContent>")).collect::<String>();
            format!("<w:p>{open}<w:r><w:t>{}</w:t></w:r>{}</w:p>", "x".repeat(7_800_000), "</w:sdtContent></w:sdt>".repeat(13))
        }
        "near_total_bytes" => {
            // XML parts alongside the document approach the aggregate byte cap.
            for n in 0..2 {
                extras.push((format!("customXml/stress{n}.xml"), format!("<root>{}</root>", "x".repeat(7_900_000)).into_bytes()));
            }
            "<w:p/>".to_owned()
        }
        "styles_numbering" => {
            let styles = format!(
                "<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">{}</w:styles>",
                (0..12_000)
                    .map(|i| format!("<w:style w:type=\"paragraph\" w:styleId=\"stress{i}\"><w:name w:val=\"Synthetic style {i}\"/></w:style>"))
                    .collect::<String>()
            );
            let numbering = format!("<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">{}</w:numbering>", (0..12_000).map(|i| format!("<w:abstractNum w:abstractNumId=\"{i}\"><w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1.\"/></w:lvl></w:abstractNum>")).collect::<String>());
            extras.push(("word/styles.xml".into(), styles.into_bytes()));
            extras.push(("word/numbering.xml".into(), numbering.into_bytes()));
            "<w:p/>".to_owned()
        }
        "hyperlink_targets" => {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&current.docx)).unwrap();
            let mut rels = String::new();
            archive.by_name("word/_rels/document.xml.rels").unwrap().read_to_string(&mut rels).unwrap();
            let target = format!("https://example.invalid/{}", "x".repeat(linchpin_draft_service::docx::MAX_XML_ATTRIBUTE_BYTES - 24));
            let relation = format!(
                "<Relationship Id=\"rStressLink\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{target}\" TargetMode=\"External\"/>"
            );
            extras
                .push(("word/_rels/document.xml.rels".into(), rels.replace("</Relationships>", &format!("{relation}</Relationships>")).into_bytes()));
            "<w:p><w:hyperlink xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id=\"rStressLink\"><w:r><w:t>x</w:t></w:r></w:hyperlink></w:p>".repeat((available - 1) / 4)
        }
        // The two files of the memory gate: the reader copies one long value into every run. The runs
        // alternate, because the reader joins equal neighbours.
        "link_field_runs" => format!(
            "<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText>HYPERLINK \"https://example.invalid/{}\"</w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>{}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>",
            "x".repeat(100_000),
            "<w:r><w:rPr><w:b/></w:rPr><w:t>x</w:t></w:r><w:r><w:t>x</w:t></w:r>".repeat((available - 100) / 6)
        ),
        "style_name_symbols" => {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&current.docx)).unwrap();
            let mut styles = String::new();
            archive.by_name("word/styles.xml").unwrap().read_to_string(&mut styles).unwrap();
            let name = "x".repeat(linchpin_draft_service::docx::MAX_XML_ATTRIBUTE_BYTES - 8);
            let style = format!("<w:style w:type=\"character\" w:styleId=\"{name}\"><w:name w:val=\"{name}\"/></w:style></w:styles>");
            extras.push(("word/styles.xml".into(), styles.replace("</w:styles>", &style).into_bytes()));
            format!(
                "<w:p><w:r><w:rPr><w:rStyle w:val=\"{name}\"/></w:rPr>{}</w:r></w:p>",
                "<w:sym w:font=\"Symbol\" w:char=\"F0B7\"/><w:sym w:font=\"Wingdings\" w:char=\"F0B7\"/>".repeat((available - 100) / 2)
            )
        }
        "expanded_bytes" => pictures(),
        "200_pages" => (0..200)
            .map(|_| {
                format!(
                    "{}<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>",
                    "<w:p><w:r><w:t>A synthetic line of text on this page.</w:t></w:r></w:p>".repeat(50)
                )
            })
            .collect(),
        _ => panic!("unknown memory case"),
    };
    let mut body = body;
    if case == "expanded_bytes" || case == "combined_expanded" {
        if case == "combined_expanded" {
            body.push_str(&pictures());
        }
        let mut seed = extras.clone();
        for n in 0..2 {
            seed.push((format!("word/media/stress{n}.bmp"), bitmap(58)));
        }
        let seed_docx = append_body(&current.docx, &body, seed);
        let archive = zip::ZipArchive::new(std::io::Cursor::new(&seed_docx)).unwrap();
        let non_media: usize = archive.decompressed_size().unwrap() as usize - 2 * 58;
        let media_bytes = linchpin_draft_service::MAX_EXPANDED_BYTES - non_media;
        let first = media_bytes.min(linchpin_draft_service::docx::MAX_ENTRY_BYTES);
        for (n, len) in [first, media_bytes - first].into_iter().enumerate() {
            extras.push((format!("word/media/stress{n}.bmp"), bitmap(len)));
        }
    }
    let docx = append_body(&current.docx, &body, extras);
    check_docx(&docx).unwrap();
    docx
}

#[test]
fn apply_memory_child() {
    let Ok(case) = std::env::var("DRAFT_MEMORY_CASE") else { return };
    let tmp = tempfile::tempdir().unwrap();
    let mut store = make_store(tmp.path());
    let proc = make_proc(&mut store, OWNER);
    let slug = first_slug(&store);
    let id = make_draft(&mut store, &proc, &slug);
    let current = store.read_draft(&pid(PERSON), &id).unwrap();
    let docx = stress_docx(&current, &case);
    let contract = linchpin_draft_contract::Contract::load().unwrap();
    let document = store.release().documents.iter().find(|d| d.template.slug == slug).unwrap();
    let resolved = contract.resolve(&document.template, &current.proceeding, &current.details, &current.kept).unwrap();
    let input = linchpin_draft_document::Input { contract: &contract, document, values: &resolved };
    let rebuilt = linchpin_draft_document::apply(&docx, &input, &resolved).unwrap().docx;
    assert!(!rebuilt.is_empty());
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let peak: u64 = status.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    println!("DRAFT_PEAK_KIB:{peak}");
}

// The cases without a hard limit. `apply_child.rs` has the cases that need the limit.
#[test]
fn apply_memory_peaks_under_512_mib_in_child_processes() {
    for case in [
        "elements",
        "elements_attributes",
        "combined_budgets",
        "expanded_bytes",
        "combined_expanded",
        "hyperlink_targets",
        "attributes",
        "long_text",
        "tables",
        "nested_controls",
        "styles_numbering",
        "near_total_bytes",
        "200_pages",
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "memory::apply_memory_child", "--nocapture"])
            .env("DRAFT_MEMORY_CASE", case)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "memory case {case}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let peak: u64 = stdout.lines().find_map(|l| l.strip_prefix("DRAFT_PEAK_KIB:")).unwrap().parse().unwrap();
        println!("Apply {case}: {peak} KiB peak RSS");
        assert!(peak < 512 * 1024, "Apply {case}: {peak} KiB peak RSS");
    }
}
