//! M0 spike: prove the `pdf_oxide` `ocr-tract` path accepts explicit local
//! models and produces text + confidence, without any network or native
//! inference runtime. Not production code. See EVIDENCE.md.
#![forbid(unsafe_code)]

use std::error::Error;
use std::time::Instant;

use pdf_oxide::ocr::{detect_page_type, needs_ocr, ocr_page, OcrConfig, OcrEngine, OcrExtractOptions};
use pdf_oxide::PdfDocument;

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
        Some("image") if args.len() == 5 => {
            image_cmd(&args[1], &args[2], &args[3], &args[4])
        },
        Some("pdf") if args.len() == 5 => pdf_cmd(&args[1], &args[2], &args[3], &args[4]),
        _ => {
            eprintln!(
                "usage:\n  ocr-spike image <det.onnx> <rec.onnx> <dict.txt> <file.png|jpg>\n  \
                 ocr-spike pdf   <det.onnx> <rec.onnx> <dict.txt> <file.pdf>"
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

fn confidence_stats(out: &pdf_oxide::ocr::OcrOutput) -> (usize, f32, f32) {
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
        match pdf_oxide::ocr::extract_text_with_ocr(
            &doc,
            page,
            Some(&eng),
            OcrExtractOptions::default(),
        ) {
            Ok(text) => println!("--- ocr::extract_text_with_ocr text: {text}"),
            Err(e) => eprintln!("  ocr::extract_text_with_ocr error: {e}"),
        }

        // Native text length, for comparison.
        let native = doc.extract_text(page).unwrap_or_default();
        eprintln!("  native text chars={}", native.chars().count());
    }
    Ok(())
}
