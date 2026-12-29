//! `convert-cli`: offline single-file document conversion. The engine and its
//! result semantics live in `doc-convert`; this app owns only file reading,
//! stream routing and the app-facing labels ("unredacted", "approximate").
//!
//! Exit codes: 0 success, 1 conversion error, 2 usage error. Markdown or JSON
//! go to stdout; diagnostics, notes and errors go to stderr. Nothing here
//! reaches the network and no OCR file is ever downloaded: the paths are
//! operator-supplied.

use doc_convert::{Conversion, ConvertError, OcrConfig, Options, Provenance, convert, convert_with_ocr};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The streams a conversion runs against. Tests supply in-memory buffers.
pub struct Io<'a> {
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
}

/// Operator-supplied OCR files. Nothing here is ever downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OcrFiles {
    /// The ONNX Runtime shared library.
    pub runtime: Option<PathBuf>,
    /// The directory with the Indra Tiny models.
    pub models: Option<PathBuf>,
}

/// What `convert-cli` should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Convert { file: PathBuf, json: bool, ocr: bool, files: OcrFiles },
}

/// The usage text printed for `--help` and after a usage error.
pub const USAGE: &str = "\
Convert one document to Markdown, offline.

Usage:
  convert-cli <file> [--json] [--ocr] [--runtime PATH] [--models DIR]
  convert-cli help

Options:
  --json     print the structured layout as JSON instead of Markdown
  --ocr      OCR scanned pages and image input (files supplied by path or env)
  --runtime  ONNX Runtime shared library
  --models   directory with the Indra Tiny models

The paths may also come from LINCHPIN_OCR_RUNTIME and LINCHPIN_OCR_MODELS.
Flags take precedence over the environment. Both are local files only:
nothing is ever downloaded. Output is the document's text,
unredacted; OCR-derived text is marked approximate.";

/// Parses the arguments after the program name. No file access, no network.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let mut file: Option<PathBuf> = None;
    let mut json = false;
    let mut ocr = false;
    let mut files = OcrFiles::default();

    let mut index = 0;
    while index < args.len() {
        let mut step = 1;
        match args[index].as_str() {
            "--help" | "-h" | "help" => return Ok(Command::Help),
            "--json" => json = true,
            "--ocr" => ocr = true,
            "--runtime" => {
                files.runtime = Some(flag_value("--runtime", args, index)?);
                step = 2;
            }
            "--models" => {
                files.models = Some(flag_value("--models", args, index)?);
                step = 2;
            }
            word if word.starts_with('-') => return Err(format!("convert-cli: unknown option '{word}'")),
            word => {
                if file.is_some() {
                    return Err(format!("convert-cli: unexpected argument '{word}'"));
                }
                file = Some(PathBuf::from(word));
            }
        }
        index += step;
    }

    let Some(file) = file else {
        return Err("convert-cli: a file to convert is required".to_owned());
    };
    Ok(Command::Convert { file, json, ocr, files })
}

fn flag_value(name: &str, args: &[String], index: usize) -> Result<PathBuf, String> {
    let value = args.get(index + 1).filter(|value| !value.starts_with('-')).ok_or_else(|| format!("convert-cli: {name} requires a path"))?;
    Ok(PathBuf::from(value))
}

/// Runs one command and returns the process exit code.
pub fn run(command: Command, io: &mut Io) -> i32 {
    match command {
        Command::Help => {
            let _ = io.stdout.write_all(USAGE.as_bytes());
            let _ = io.stdout.write_all(b"\n");
            0
        }
        Command::Convert { file, json, ocr, files } => convert_file(&file, json, ocr, files, io),
    }
}

fn convert_file(file: &Path, json: bool, ocr: bool, files: OcrFiles, io: &mut Io) -> i32 {
    let mut input = Vec::new();
    if let Err(e) = std::fs::File::open(file).and_then(|mut f| f.read_to_end(&mut input)) {
        let _ = writeln!(io.stderr, "convert-cli: cannot read {}: {e}", file.display());
        return 1;
    }

    let opts = Options::default();
    let result = if ocr { convert_with_ocr(&input, None, &opts, &ocr_config(files)) } else { convert(&input, None, &opts) };

    match result {
        Ok(conversion) => emit(conversion, json, io),
        Err(e) => {
            // Report the library's reason verbatim; never an empty success.
            let _ = writeln!(io.stderr, "convert-cli: {}", describe(&e));
            1
        }
    }
}

/// Resolve the OCR paths: flags take precedence over the environment.
fn ocr_config(files: OcrFiles) -> OcrConfig {
    OcrConfig {
        runtime_library: files.runtime.or_else(|| env_path("LINCHPIN_OCR_RUNTIME")),
        model_dir: files.models.or_else(|| env_path("LINCHPIN_OCR_MODELS")),
        threads: std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn describe(e: &ConvertError) -> String {
    match e {
        ConvertError::Unsupported { reason } => reason.clone(),
        other => other.to_string(),
    }
}

/// Writes the successful conversion: Markdown or JSON to stdout, and the
/// app-owned labels plus dropped-content notes to stderr.
fn emit(conversion: Conversion, json: bool, io: &mut Io) -> i32 {
    let approximate = conversion.pages.iter().any(|page| matches!(page.provenance, Provenance::Ocr | Provenance::Fallback));

    let body = if json { layout_json(&conversion).to_string() } else { conversion.markdown.clone() };
    let _ = io.stdout.write_all(body.as_bytes());
    let _ = io.stdout.write_all(b"\n");

    // App policy lives here, never in the library.
    let _ = io.stderr.write_all(b"note: output is unredacted document text\n");
    if approximate {
        let _ = io.stderr.write_all(b"note: output is approximate (OCR-derived text)\n");
    }
    for note in &conversion.dropped {
        match note.page {
            // The library counts pages from zero; a reader counts from one.
            Some(page) => {
                let _ = writeln!(io.stderr, "note: page {}: {}", page + 1, note.message);
            }
            None => {
                let _ = writeln!(io.stderr, "note: {}", note.message);
            }
        }
    }
    0
}

/// Builds the structured JSON layout: pages, regions, provenance and confidence.
fn layout_json(conversion: &Conversion) -> serde_json::Value {
    let pages: Vec<serde_json::Value> = conversion
        .pages
        .iter()
        .map(|page| {
            let regions: Vec<serde_json::Value> = page
                .regions
                .iter()
                .map(|region| {
                    serde_json::json!({
                        "text": region.text,
                        "bbox": region.bbox.as_ref().map(|b| serde_json::json!({
                            "x": b.x, "y": b.y, "width": b.width, "height": b.height,
                        })),
                        "provenance": provenance_str(region.provenance),
                        "confidence": region.confidence,
                    })
                })
                .collect();
            serde_json::json!({
                "index": page.index,
                "width": page.width,
                "height": page.height,
                "provenance": provenance_str(page.provenance),
                "confidence": page.confidence,
                "regions": regions,
            })
        })
        .collect();

    let dropped: Vec<serde_json::Value> =
        conversion.dropped.iter().map(|note| serde_json::json!({ "page": note.page, "message": note.message })).collect();

    serde_json::json!({
        "kind": kind_str(conversion.kind),
        "unredacted": true,
        "pages": pages,
        "dropped": dropped,
        "ocr_engine": conversion.ocr_engine,
    })
}

fn kind_str(k: doc_convert::Kind) -> &'static str {
    match k {
        doc_convert::Kind::Pdf => "pdf",
        doc_convert::Kind::Docx => "docx",
        doc_convert::Kind::Png => "png",
        doc_convert::Kind::Jpeg => "jpeg",
    }
}

fn provenance_str(p: Provenance) -> &'static str {
    match p {
        Provenance::NativeText => "native_text",
        Provenance::Ocr => "ocr",
        Provenance::Fallback => "fallback",
    }
}
