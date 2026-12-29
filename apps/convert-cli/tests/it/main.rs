//! One integration binary per crate. Assertions check relations and
//! source order, not exact renderer output. The OCR case skips when its
//! files are not installed; these tests never download them.

use linchpin_convert_cli::{Command, Io, OcrFiles, USAGE, parse, run};
use std::path::Path;

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name).to_string_lossy().into_owned()
}

struct Output {
    code: i32,
    stdout: String,
    stderr: String,
}

fn convert(args: &[&str]) -> Output {
    let words: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let command = parse(&words).expect("test arguments parse");
    let mut stdout: Vec<u8> = Vec::new();
    let mut stderr: Vec<u8> = Vec::new();
    let code = {
        let mut io = Io { stdout: &mut stdout, stderr: &mut stderr };
        run(command, &mut io)
    };
    Output { code, stdout: String::from_utf8_lossy(&stdout).into_owned(), stderr: String::from_utf8_lossy(&stderr).into_owned() }
}

const OCR_PATHS: [&str; 2] = ["LINCHPIN_OCR_RUNTIME", "LINCHPIN_OCR_MODELS"];

/// True when the runtime library and the models are configured and present.
fn models_present() -> bool {
    OCR_PATHS.iter().all(|var| std::env::var_os(var).is_some_and(|v| Path::new(&v).exists()))
}

fn any_model_env_set() -> bool {
    OCR_PATHS.iter().any(|var| std::env::var_os(var).is_some())
}

#[test]
fn text_pdf_yields_markdown_with_known_phrases_in_order() {
    let out = convert(&[&fixture("text.pdf")]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    for phrase in ["Sample Agreement", "Sample Holdings Inc", "John Q. Sample", "$4,250.00", "Second page body text"] {
        assert!(out.stdout.contains(phrase), "stdout missing {phrase:?}");
    }
    let heading_at = out.stdout.find("Sample Agreement").expect("heading present");
    let second_at = out.stdout.find("Second page body text").expect("second page present");
    assert!(second_at > heading_at, "page order must be preserved");
    // Larger text becomes a heading; body text stays a plain line.
    let heading = out.stdout.lines().find(|line| line.contains("Sample Agreement")).expect("heading line");
    assert!(heading.starts_with('#'), "heading not a Markdown heading: {heading:?}");
}

#[test]
fn conversion_is_labelled_unredacted_on_stderr_not_stdout() {
    let out = convert(&[&fixture("text.pdf")]);
    assert_eq!(out.code, 0);
    assert!(out.stderr.contains("unredacted"), "stderr: {}", out.stderr);
    assert!(!out.stdout.contains("unredacted"), "label leaked into stdout");
}

#[test]
fn json_output_describes_pages_regions_and_provenance() {
    let out = convert(&["--json", &fixture("text.pdf")]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);

    let value: serde_json::Value = serde_json::from_str(&out.stdout).expect("valid JSON");
    assert_eq!(value["kind"], "pdf");
    assert_eq!(value["unredacted"], true, "JSON result must carry the label");

    let pages = value["pages"].as_array().expect("pages array");
    assert_eq!(pages.len(), 2, "fixture has two pages");

    let page = &pages[0];
    assert_eq!(page["index"], 0);
    assert!(page["width"].is_null() || page["width"].is_number(), "page width: {page}");
    assert_eq!(page["provenance"], "native_text");
    assert!(page["confidence"].is_null(), "native text has no confidence");

    let regions = page["regions"].as_array().expect("regions array");
    assert!(!regions.is_empty(), "page has regions");
    let mut with_bbox = 0;
    for region in regions {
        assert!(region["text"].is_string(), "region text: {region}");
        assert!(region["provenance"].is_string(), "region provenance: {region}");
        assert!(region.get("confidence").is_some(), "region confidence: {region}");
        if let Some(bbox) = region.get("bbox").and_then(|b| b.as_object()) {
            for key in ["x", "y", "width", "height"] {
                assert!(bbox[key].is_number(), "bbox {key}: {region}");
            }
            with_bbox += 1;
        }
    }
    assert!(with_bbox > 0, "no region carried a bbox: {regions:?}");
    assert!(regions[0]["text"].as_str().expect("text").contains("Sample Agreement"), "first region: {}", regions[0]);
    // The structured layout carries no Markdown body.
    assert!(value.get("markdown").is_none());
    assert!(value["ocr_engine"].is_null(), "no text came from OCR");
}

#[test]
fn unusable_input_exits_non_zero_with_the_library_reason() {
    let dir = tempfile::tempdir().expect("temp dir");
    let junk = dir.path().join("not-a-document.pdf");
    std::fs::write(&junk, b"this is not a PDF at all").expect("write fixture");

    let out = convert(&[&junk.to_string_lossy()]);
    assert_ne!(out.code, 0, "garbage input must not report success");
    assert_eq!(out.stdout.trim(), "", "stdout must stay empty on failure");
    assert!(out.stderr.contains("convert-cli"), "stderr: {}", out.stderr);
}

#[test]
fn missing_file_exits_non_zero() {
    let out = convert(&["/nonexistent/linchpin-fixture.pdf"]);
    assert_ne!(out.code, 0);
    assert_eq!(out.stdout.trim(), "");
    assert!(out.stderr.contains("cannot read"));
}

#[test]
fn image_without_ocr_is_unsupported() {
    let out = convert(&[&fixture("scan.png")]);
    assert_ne!(out.code, 0, "an image needs OCR");
    assert_eq!(out.stdout.trim(), "");
    // The library's own reason, verbatim, with no app-invented label.
    assert!(out.stderr.contains("image input requires OCR"), "stderr: {}", out.stderr);
}

#[test]
fn image_with_ocr_but_no_models_is_unsupported() {
    if any_model_env_set() {
        eprintln!("skipping: model environment is set in this run");
        return;
    }
    let out = convert(&["--ocr", &fixture("scan.png")]);
    assert_ne!(out.code, 0);
    assert_eq!(out.stdout.trim(), "");
    assert!(out.stderr.contains("never downloads models"), "stderr: {}", out.stderr);
}

#[test]
fn ocr_flag_leaves_native_text_pages_unaffected_without_models() {
    if any_model_env_set() {
        eprintln!("skipping: model environment is set in this run");
        return;
    }
    // A page with a text layer is never OCR'd, so --ocr still succeeds
    // and never needs a model file.
    let out = convert(&["--ocr", &fixture("text.pdf")]);
    assert_eq!(out.code, 0, "native pages need no models: {}", out.stderr);
    assert!(out.stdout.contains("Sample Agreement"));
    assert!(!out.stderr.contains("approximate"), "native text is not approximate: {}", out.stderr);
}

#[test]
fn a_scan_is_read_when_the_files_are_present() {
    if !models_present() {
        eprintln!("skipping: LINCHPIN_OCR_RUNTIME and LINCHPIN_OCR_MODELS are not set to existing paths");
        return;
    }
    let out = convert(&["--ocr", "--json", &fixture("ledger.png")]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("approximate"), "stderr: {}", out.stderr);
    let value: serde_json::Value = serde_json::from_str(&out.stdout).expect("valid JSON");
    assert_eq!(value["pages"][0]["provenance"], "ocr");
    assert!(value["ocr_engine"].is_string(), "the result must name the engine");
    for text in ["Rent ledger", "Payment by e-transfer", "1,181.73"] {
        assert!(out.stdout.contains(text), "stdout missing {text:?}");
    }
}

#[test]
fn help_documents_the_offline_contract() {
    let words: Vec<String> = ["help"].iter().map(|s| (*s).to_owned()).collect();
    let mut stdout: Vec<u8> = Vec::new();
    let mut stderr: Vec<u8> = Vec::new();
    let code = {
        let mut io = Io { stdout: &mut stdout, stderr: &mut stderr };
        run(parse(&words).expect("parses"), &mut io)
    };
    assert_eq!(code, 0);
    let text = String::from_utf8_lossy(&stdout);
    assert!(text.contains("--ocr"));
    assert!(text.contains("LINCHPIN_OCR_RUNTIME"));
    assert!(USAGE.contains("nothing is ever downloaded"));
}

#[test]
fn unknown_option_is_a_usage_error() {
    let parsed = |args: &[&str]| {
        let words: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        parse(&words)
    };
    assert!(parsed(&["--nope"]).is_err());
    assert!(parsed(&[]).is_err(), "a file is required");
    assert!(parsed(&["--json"]).is_err(), "a file is required");
    assert!(parsed(&["--models"]).is_err(), "--models requires a value");
}

#[test]
fn flags_name_the_ocr_paths() {
    let words: Vec<String> = ["--json", "--ocr", "--runtime", "/tmp/runtime.so", "--models", "/tmp/models", &fixture("text.pdf")]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    match parse(&words) {
        Ok(Command::Convert { files, ocr, .. }) => {
            assert!(ocr);
            assert_eq!(files.runtime.as_deref(), Some(Path::new("/tmp/runtime.so")));
            assert_eq!(files.models.as_deref(), Some(Path::new("/tmp/models")));
        }
        other => panic!("expected a convert command, got {other:?}"),
    }
}

#[test]
fn a_flag_value_that_looks_like_a_flag_is_rejected() {
    let parsed = |args: &[&str]| {
        let words: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        parse(&words)
    };
    assert!(parsed(&["--runtime", "--models", "file.pdf"]).is_err());
    assert!(parsed(&["--runtime"]).is_err());
    // The grouping keeps the paths explicit and defaults empty.
    assert_eq!(OcrFiles::default(), OcrFiles { runtime: None, models: None });
}
