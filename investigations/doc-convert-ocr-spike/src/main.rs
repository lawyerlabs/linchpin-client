//! M0/M0b spike: prove the `pdf_oxide` `ocr-tract` path accepts explicit local
//! models and produces text + confidence, without any network or native
//! inference runtime (M0), and that a structured JSON layer (layout regions +
//! tables, no field extraction) can be produced for receipts/invoices from a
//! text PDF, a scan PDF, or a plain image (M0b). Not production code.
//! See EVIDENCE.md.
#![forbid(unsafe_code)]

use std::error::Error;
use std::time::Instant;

use pdf_oxide::ocr::{
    detect_page_type, needs_ocr, ocr_page, OcrConfig, OcrEngine, OcrExtractOptions, OcrOutput,
};
use pdf_oxide::structure::{detect_tables_from_spans, TableDetectionConfig};
use pdf_oxide::PdfDocument;
use serde::Serialize;

type Spanned = Result<(), Box<dyn Error>>;

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Spanned {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("image") if args.len() == 5 => image_cmd(&args[1], &args[2], &args[3], &args[4]),
        Some("pdf") if args.len() == 5 => pdf_cmd(&args[1], &args[2], &args[3], &args[4]),
        Some("json") if args.len() == 5 => json_cmd(&args[1], &args[2], &args[3], &args[4]),
        _ => {
            eprintln!(
                "usage:\n  ocr-spike image <det.onnx> <rec.onnx> <dict.txt> <file.png|jpg>\n  \
                 ocr-spike pdf   <det.onnx> <rec.onnx> <dict.txt> <file.pdf>\n  \
                 ocr-spike json  <det.onnx> <rec.onnx> <dict.txt> <file.png|jpg|pdf>"
            );
            std::process::exit(2);
        },
    }
}

fn engine(det: &str, rec: &str, dict: &str) -> Result<OcrEngine, Box<dyn Error>> {
    // Explicit local files only. OcrConfig::default() sets no model paths and
    // the ocr-tract backend has no bundled-model or download path.
    Ok(OcrEngine::new(det, rec, dict, OcrConfig::default())?)
}

fn confidence_stats(out: &OcrOutput) -> (usize, f32, f32) {
    let n = out.spans.len();
    if n == 0 {
        return (0, 0.0, 0.0);
    }
    let min = out
        .spans
        .iter()
        .map(|s| s.confidence)
        .fold(f32::INFINITY, f32::min);
    let mean = out.spans.iter().map(|s| s.confidence).sum::<f32>() / n as f32;
    (n, min, mean)
}

fn image_cmd(det: &str, rec: &str, dict: &str, file: &str) -> Spanned {
    let eng = engine(det, rec, dict)?;
    let img = image::open(file)?;
    let t0 = Instant::now();
    let out = eng.ocr_image(&img)?;
    let ms = t0.elapsed().as_millis();
    println!("{}", out.text_in_reading_order());
    let (n, min, mean) = confidence_stats(&out);
    eprintln!("spans={n} conf_min={min:.4} conf_mean={mean:.4} total_conf={:.4} elapsed_ms={ms}", out.total_confidence);
    for (i, s) in out.spans.iter().enumerate() {
        eprintln!("  span[{i}] conf={:.4} text={:?}", s.confidence, s.text);
    }
    Ok(())
}

fn pdf_cmd(det: &str, rec: &str, dict: &str, file: &str) -> Spanned {
    let eng = engine(det, rec, dict)?;
    let doc = PdfDocument::open(file)?;
    let pages = doc.page_count()?;
    eprintln!("pages={pages}");
    for page in 0..pages {
        let ptype = detect_page_type(&doc, page)?;
        let needs = needs_ocr(&doc, page)?;
        let imgs = doc.extract_images(page)?;
        println!("=== page {page}: type={ptype:?} needs_ocr={needs} images={}", imgs.len());
        let mut sizes = Vec::new();
        for im in &imgs {
            sizes.push(format!("{}x{}", im.width(), im.height()));
        }
        eprintln!("  image sizes: {sizes:?}");

        // EXPLICIT path: OCR every embedded image, not only the largest.
        for (i, im) in imgs.iter().enumerate() {
            let dyn_img = im.to_dynamic_image()?;
            let t0 = Instant::now();
            let out = eng.ocr_image(&dyn_img)?;
            let ms = t0.elapsed().as_millis();
            let (n, min, mean) = confidence_stats(&out);
            println!("--- explicit image[{i}] {}x{} text: {}", im.width(), im.height(), out.text_in_reading_order());
            eprintln!(
                "  explicit image[{i}] spans={n} conf_min={min:.4} conf_mean={mean:.4} total_conf={:.4} elapsed_ms={ms}",
                out.total_confidence
            );
        }

        // pdf_oxide's largest-image helper (ocr_page).
        match ocr_page(&doc, page, &eng, &OcrExtractOptions::default()) {
            Ok(text) => println!("--- ocr_page(largest-image helper) text: {text}"),
            Err(e) => eprintln!("  ocr_page(largest-image helper) error: {e}"),
        }

        // Free-function automatic route (ocr/mod.rs). The PdfDocument method
        // of the same name is gated on the `ocr` feature and is NOT available.
        match pdf_oxide::ocr::extract_text_with_ocr(&doc, page, Some(&eng), OcrExtractOptions::default()) {
            Ok(text) => println!("--- ocr::extract_text_with_ocr text: {text}"),
            Err(e) => eprintln!("  ocr::extract_text_with_ocr error: {e}"),
        }

        // Native text length, for comparison.
        let native = doc.extract_text(page).unwrap_or_default();
        eprintln!("  native text chars={}", native.chars().count());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// M0b: structured JSON output.
//
// One schema for every input type:
//   { source_file, pages: [ { index, width, height,
//       regions: [ { kind, text, bbox, provenance, confidence? } ],
//       tables:  [ { bbox?, rows: [[cell, ...]], provenance } ] } ] }
// provenance is NativeText | Ocr | Fallback.
//
// Text PDF page  -> extract_structured + extract_tables (provenance NativeText)
// Scan PDF page  -> OCR every embedded image, map image pixels to page points
//                   via the image placement matrix (provenance Ocr)
// Image file     -> OCR the image; page space is image pixels (provenance Ocr)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct DocOut {
    source_file: String,
    pages: Vec<PageOut>,
}

#[derive(Serialize)]
struct PageOut {
    index: usize,
    width: f32,
    height: f32,
    regions: Vec<RegionOut>,
    tables: Vec<TableOut>,
}

#[derive(Serialize)]
struct RegionOut {
    kind: serde_json::Value,
    text: String,
    bbox: Bbox,
    provenance: Provenance,
    #[serde(skip_serializing_if = "Option::is_none")]
    confidence: Option<f32>,
}

#[derive(Serialize)]
struct TableOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    bbox: Option<Bbox>,
    rows: Vec<Vec<String>>,
    provenance: Provenance,
}

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Provenance {
    NativeText,
    Ocr,
    Fallback,
}

#[derive(Serialize, Clone, Copy)]
struct Bbox {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

fn bbox_of(r: pdf_oxide::geometry::Rect) -> Bbox {
    Bbox {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    }
}

fn json_cmd(det: &str, rec: &str, dict: &str, file: &str) -> Spanned {
    let is_pdf = file.to_ascii_lowercase().ends_with(".pdf");
    let pages = if is_pdf {
        let doc = PdfDocument::open(file)?;
        let mut pages = Vec::new();
        for pi in 0..doc.page_count()? {
            pages.push(if needs_ocr(&doc, pi)? {
                ocr_pdf_page(det, rec, dict, &doc, pi)?
            } else {
                native_pdf_page(&doc, pi)?
            });
        }
        pages
    } else {
        let img = image::open(file)?;
        let eng = engine(det, rec, dict)?;
        vec![image_page(&img, &eng)?]
    };
    let out = DocOut {
        source_file: file.to_string(),
        pages,
    };
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

fn native_pdf_page(doc: &PdfDocument, pi: usize) -> Result<PageOut, Box<dyn Error>> {
    let structured = doc.extract_structured(pi)?;
    let (llx, lly, urx, ury) = doc.get_page_media_box(pi)?;
    let width = urx - llx;
    let height = ury - lly;

    // Evidence hook: dump the raw pdf_oxide StructuredPage once (page 0) when
    // OCR_SPIKE_RAW_STRUCTURED points at a writable path.
    if let Ok(path) = std::env::var("OCR_SPIKE_RAW_STRUCTURED") {
        if pi == 0 {
            std::fs::write(&path, serde_json::to_string_pretty(&structured)?)?;
        }
    }

    let mut regions = Vec::new();
    for r in &structured.regions {
        regions.push(RegionOut {
            kind: serde_json::to_value(&r.kind)?,
            text: r.text.clone(),
            bbox: bbox_of(r.bbox),
            provenance: Provenance::NativeText,
            confidence: None,
        });
    }
    let tables = doc
        .extract_tables(pi)?
        .into_iter()
        .map(|t| TableOut {
            bbox: t.bbox.map(bbox_of),
            rows: t
                .rows
                .iter()
                .map(|row| row.cells.iter().map(|c| c.text.trim().to_string()).collect())
                .collect(),
            provenance: Provenance::NativeText,
        })
        .collect();
    Ok(PageOut {
        index: pi,
        width,
        height,
        regions,
        tables,
    })
}

fn ocr_pdf_page(
    det: &str,
    rec: &str,
    dict: &str,
    doc: &PdfDocument,
    pi: usize,
) -> Result<PageOut, Box<dyn Error>> {
    let eng = engine(det, rec, dict)?;
    let (llx, lly, urx, ury) = doc.get_page_media_box(pi)?;
    let width = urx - llx;
    let height = ury - lly;
    let page_box = Bbox {
        x: llx,
        y: lly,
        width,
        height,
    };
    let imgs = doc.extract_images(pi)?;
    let mut regions = Vec::new();
    let mut tables = Vec::new();
    for (i, im) in imgs.iter().enumerate() {
        let dyn_img = im.to_dynamic_image()?;
        let out = eng.ocr_image(&dyn_img)?;
        let wpx = im.width().max(1) as f32;
        let hpx = im.height().max(1) as f32;
        // Placement: pdf_oxide exposes the image CTM (matrix) and its transformed
        // bbox, so image pixels map to page points exactly. When a producer gives
        // no placement we fall back to a full-page assumption for single-image
        // pages (labelled Fallback); multi-image pages without placement cannot be
        // located and keep raw pixel coordinates.
        let matrix = im.matrix();
        let placement_known = im.bbox().is_some();
        let single = imgs.len() == 1;
        let prov = if placement_known {
            Provenance::Ocr
        } else if single {
            Provenance::Fallback
        } else {
            Provenance::Ocr
        };
        if !placement_known {
            eprintln!(
                "  image[{i}] has no placement; {} full-page assumption",
                if single { "using" } else { "cannot locate," }
            );
        }
        let m = if placement_known { Some(matrix) } else if single {
            None
        } else {
            None
        };
        for s in &out.spans {
            let r = s.bounding_rect();
            let bbox = place(&r, wpx, hpx, m, &page_box);
            regions.push(RegionOut {
                kind: serde_json::json!("TextLine"),
                text: s.text.clone(),
                bbox,
                provenance: prov,
                confidence: Some(s.confidence),
            });
        }
        let spans = out.to_text_spans(1.0);
        for t in detect_tables_from_spans(&spans, &TableDetectionConfig::default()) {
            let bbox = t.bbox.map(|r| place(&r, wpx, hpx, m, &page_box));
            tables.push(TableOut {
                bbox,
                rows: t
                    .rows
                    .iter()
                    .map(|row| row.cells.iter().map(|c| c.text.trim().to_string()).collect())
                    .collect(),
                provenance: Provenance::Ocr,
            });
        }
    }
    Ok(PageOut {
        index: pi,
        width,
        height,
        regions,
        tables,
    })
}

fn image_page(img: &image::DynamicImage, eng: &OcrEngine) -> Result<PageOut, Box<dyn Error>> {
    let out = eng.ocr_image(img)?;
    let wpx = img.width().max(1) as f32;
    let hpx = img.height().max(1) as f32;
    let mut regions = Vec::new();
    for s in &out.spans {
        let r = s.bounding_rect();
        regions.push(RegionOut {
            kind: serde_json::json!("TextLine"),
            text: s.text.clone(),
            bbox: Bbox {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
            },
            provenance: Provenance::Ocr,
            confidence: Some(s.confidence),
        });
    }
    let spans = out.to_text_spans(1.0);
    let tables = detect_tables_from_spans(&spans, &TableDetectionConfig::default())
        .into_iter()
        .map(|t| TableOut {
            bbox: t.bbox.map(bbox_of),
            rows: t
                .rows
                .iter()
                .map(|row| row.cells.iter().map(|c| c.text.trim().to_string()).collect())
                .collect(),
            provenance: Provenance::Ocr,
        })
        .collect();
    Ok(PageOut {
        index: 0,
        width: wpx,
        height: hpx,
        regions,
        tables,
    })
}

/// Map a rectangle in image-pixel space (origin top-left, y down) into page
/// space. With a placement matrix, use the PDF unit-square mapping: image pixel
/// (px,py) -> unit (px/w, 1 - py/h) -> CTM. Without one, assume the image fills
/// `page` (top row at the page top).
fn place(px: &pdf_oxide::geometry::Rect, w: f32, h: f32, m: Option<[f32; 6]>, page: &Bbox) -> Bbox {
    let corners = [
        (px.x, px.y),
        (px.x + px.width, px.y),
        (px.x, px.y + px.height),
        (px.x + px.width, px.y + px.height),
    ];
    let mapped: Vec<(f32, f32)> = corners
        .iter()
        .map(|(cx, cy)| {
            let u = cx / w;
            let v = 1.0 - cy / h;
            match m {
                Some([a, b, c, d, e, f]) => (a * u + c * v + e, b * u + d * v + f),
                None => (page.x + u * page.width, page.y + v * page.height),
            }
        })
        .collect();
    let minx = mapped.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let maxx = mapped.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let miny = mapped.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let maxy = mapped.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    Bbox {
        x: minx,
        y: miny,
        width: maxx - minx,
        height: maxy - miny,
    }
}