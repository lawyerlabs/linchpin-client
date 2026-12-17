//! Integration tests for the PDF preview module (#163).
//!
//! Tests assert relations between geometry values, pixel centroids and event counts — not
//! exact chosen values or timings. All PDFs are synthetic fixtures from `fixtures.rs`.
//! No network, no service, no real documents.

use crate::fixtures;
use linchpin_sign::preview::cache::ByteLru;
use linchpin_sign::preview::engine::{PreviewError, RenderedPage, with_document};
use linchpin_sign::preview::pane::PreviewPane;
use linchpin_sign::preview::plan::{MAX_PIXELS, plan_render};
use linchpin_sign::preview::source::PdfSource;
use linchpin_sign::preview::worker::{DocId, Event, PreviewWorker, RenderKey};

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Open a one-page source, compute geometry, render it, and return both.
fn render_first(bytes: Vec<u8>, width_pt: f32) -> Result<(RenderedPage, linchpin_sign::preview::engine::PageGeometry), PreviewError> {
    let source = PdfSource::new(bytes);
    with_document(&source, |doc| {
        let g = doc.geometry(0)?;
        let plan = plan_render(&g, width_pt, 1.0);
        let image = doc.render(0, &plan, Arc::new(AtomicBool::new(false)))?;
        Ok((image, g))
    })?
}

/// Centroid of matching pixels as a fraction (0..1) of the image dimensions.
fn centroid(img: &RenderedPage, pick: impl Fn(u8, u8, u8) -> bool) -> Option<(f32, f32)> {
    let (mut sx, mut sy, mut n) = (0.0_f64, 0.0_f64, 0.0_f64);
    for y in 0..img.height as usize {
        for x in 0..img.width as usize {
            let i = (y * img.width as usize + x) * 4;
            if pick(img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]) {
                sx += x as f64;
                sy += y as f64;
                n += 1.0;
            }
        }
    }
    (n > 20.0).then(|| ((sx / n) as f32 / img.width as f32, (sy / n) as f32 / img.height as f32))
}

fn is_red(r: u8, g: u8, b: u8) -> bool {
    r > 150 && g < 80 && b < 80
}
fn is_blue(r: u8, g: u8, b: u8) -> bool {
    b > 150 && r < 80 && g < 100
}
fn is_dark(r: u8, g: u8, b: u8) -> bool {
    r < 60 && g < 60 && b < 60
}

fn wait_for_event(worker: &mut PreviewWorker, want: impl Fn(&Event) -> bool) -> Option<Event> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        for event in worker.poll() {
            if want(&event) {
                return Some(event);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

// ---------------------------------------------------------------------------
// 1. Geometry: orientation
// ---------------------------------------------------------------------------

#[test]
fn portrait_and_landscape_report_orientation() -> R {
    let (_, p) = render_first(fixtures::portrait(1), 300.0)?;
    let (_, l) = render_first(fixtures::landscape(), 300.0)?;
    assert!(p.height_pt > p.width_pt, "portrait is taller than wide");
    assert!(l.width_pt > l.height_pt, "landscape is wider than tall");
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. Geometry: image aspect matches page aspect
// ---------------------------------------------------------------------------

#[test]
fn rendered_image_matches_page_aspect() -> R {
    let cases = [fixtures::portrait(1), fixtures::landscape(), fixtures::rotated(90), fixtures::cropped(), fixtures::user_unit()];
    for bytes in cases {
        let (img, g) = render_first(bytes, 400.0)?;
        let page_ratio = g.height_pt / g.width_pt;
        let image_ratio = img.height as f32 / img.width as f32;
        assert!((page_ratio - image_ratio).abs() < 0.02, "aspect mismatch: page {page_ratio:.4} vs image {image_ratio:.4}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 3. Marker positions on an unrotated page
// ---------------------------------------------------------------------------

#[test]
fn markers_land_at_expected_positions_unrotated() -> R {
    let (img, _) = render_first(fixtures::portrait(1), 400.0)?;
    let (rx, ry) = centroid(&img, is_red).ok_or("no red marker")?;
    let (bx, by) = centroid(&img, is_blue).ok_or("no blue marker")?;
    // Red: top-left quadrant; blue: bottom-right quadrant.
    assert!(rx < 0.5 && ry < 0.5, "red should be top-left: ({rx:.2},{ry:.2})");
    assert!(bx > 0.5 && by > 0.5, "blue should be bottom-right: ({bx:.2},{by:.2})");
    Ok(())
}

// ---------------------------------------------------------------------------
// 4. /Rotate 90 / 180 / 270: extent swap and clockwise marker movement
// ---------------------------------------------------------------------------

#[test]
fn rotation_swaps_extent_and_moves_markers_clockwise() -> R {
    let (base, bg) = render_first(fixtures::portrait(1), 400.0)?;
    assert!(base.height > base.width && bg.rotation_degrees == 0, "baseline is portrait");

    let (_, rot90) = render_first(fixtures::rotated(90), 400.0)?;
    assert!(rot90.width_pt > rot90.height_pt, "90° swaps landscape extent");

    for deg in [90, 180, 270] {
        let (img, g) = render_first(fixtures::rotated(deg), 400.0)?;
        assert_eq!(g.rotation_degrees as i32, deg, "/Rotate {deg} in geometry");
        let (rx, ry) = centroid(&img, is_red).ok_or("no red")?;
        let (bx, by) = centroid(&img, is_blue).ok_or("no blue")?;
        match deg {
            90 => assert!(rx > 0.5 && ry < 0.5 && bx < 0.5 && by > 0.5, "90°: red top-right ({rx:.2},{ry:.2}) blue bottom-left ({bx:.2},{by:.2})"),
            180 => assert!(rx > 0.5 && ry > 0.5 && bx < 0.5 && by < 0.5, "180°: red bottom-right ({rx:.2},{ry:.2}) blue top-left ({bx:.2},{by:.2})"),
            _ => assert!(rx < 0.5 && ry > 0.5 && bx > 0.5 && by < 0.5, "270°: red bottom-left ({rx:.2},{ry:.2}) blue top-right ({bx:.2},{by:.2})"),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 5. CropBox: visible area is narrowed and offset from the origin
// ---------------------------------------------------------------------------

#[test]
fn crop_box_defines_visible_area() -> R {
    let (img, g) = render_first(fixtures::cropped(), 300.0)?;
    // The visible width and height come from the crop box, which is smaller than the media.
    assert!(g.width_pt < g.media_box[2] as f32, "crop narrows width: {:.0} < {:.0}", g.width_pt, g.media_box[2]);
    assert!(g.height_pt < g.media_box[3] as f32, "crop shortens height: {:.0} < {:.0}", g.height_pt, g.media_box[3]);
    // The crop box differs from the media box in both position and size.
    assert_ne!(g.crop_box, g.media_box, "crop and media box must differ");
    // The crop box produces a square visible area (300×300 from the fixture).
    assert!((g.width_pt - g.height_pt).abs() < 1.0, "fixture crop box is square: {:.0}×{:.0}", g.width_pt, g.height_pt);
    // Red marker is inside the cropped (top-left) area.
    let (rx, ry) = centroid(&img, is_red).ok_or("crop hid the red marker")?;
    assert!(rx < 0.5 && ry < 0.5, "red should be top-left after crop: ({rx:.2},{ry:.2})");
    Ok(())
}

// ---------------------------------------------------------------------------
// 6. CropBox + /Rotate + media box origin off zero compose correctly
// ---------------------------------------------------------------------------

#[test]
fn crop_rotation_offset_compose() -> R {
    let (img, g) = render_first(fixtures::rotated_cropped_offset(), 300.0)?;
    // Crop produces a square visible area; rotation makes width_pt == height_pt.
    assert!((g.width_pt - g.height_pt).abs() < 1.0, "combined crop+rotate is square: {:.0}×{:.0}", g.width_pt, g.height_pt);
    // After 90° rotation, the red marker moves from top-left to top-right.
    let (rx, ry) = centroid(&img, is_red).ok_or("no red")?;
    assert!(rx > 0.5 && ry < 0.5, "90° rotated crop: red top-right ({rx:.2},{ry:.2})");
    Ok(())
}

// ---------------------------------------------------------------------------
// 7. UserUnit scales the apparent page size
// ---------------------------------------------------------------------------

#[test]
fn user_unit_scales_displayed_size() -> R {
    let (_, g) = render_first(fixtures::user_unit(), 200.0)?;
    // With UserUnit=2, a 200×300 media box presents as 400×600 points.
    assert!(g.user_unit > 1.0, "user unit is greater than 1: {}", g.user_unit);
    assert!(g.width_pt > 300.0 && g.height_pt > 400.0, "user unit scales both dimensions: {:.0}×{:.0}", g.width_pt, g.height_pt);
    // Height-to-width ratio is preserved after scaling.
    assert!(g.height_pt > g.width_pt, "scaled page is still portrait: {:.0}×{:.0}", g.width_pt, g.height_pt);
    Ok(())
}

// ---------------------------------------------------------------------------
// 8. Mixed page sizes report per-page geometry
// ---------------------------------------------------------------------------

#[test]
fn mixed_page_sizes_report_per_page_geometry() -> R {
    let source = PdfSource::new(fixtures::mixed_sizes());
    let sizes = with_document(&source, |doc| (0..doc.page_count()).map(|i| doc.geometry(i)).collect::<Result<Vec<_>, _>>())??;
    assert_eq!(sizes.len(), 4, "four pages in the fixture");
    // Page 2 is A4 landscape: wider than tall.
    assert!(sizes[1].width_pt > sizes[1].height_pt, "page 2 is landscape: {:.0}×{:.0}", sizes[1].width_pt, sizes[1].height_pt);
    // Page 4 is a tall narrow page: much taller than wide.
    assert!(sizes[3].height_pt > sizes[3].width_pt * 3.0, "page 4 is very tall: {:.0}×{:.0}", sizes[3].width_pt, sizes[3].height_pt);
    // All four pages have distinct sizes.
    let distinct = sizes.iter().map(|g| (g.width_pt as i32, g.height_pt as i32)).collect::<std::collections::HashSet<_>>();
    assert_eq!(distinct.len(), 4, "each page has a unique size");
    Ok(())
}

// ---------------------------------------------------------------------------
// 9. Standard-font text produces ink without an embedded font
// ---------------------------------------------------------------------------

#[test]
fn standard_font_text_produces_ink() -> R {
    let mut spec = fixtures::PageSpec::marked(fixtures::LETTER, "");
    spec.content = b"0 g BT /F1 48 Tf 72 400 Td (Hello World) Tj ET".to_vec();
    let (img, _) = render_first(fixtures::build(&[spec]), 612.0)?;
    let ink = (0..img.rgba.len() / 4).filter(|i| is_dark(img.rgba[i * 4], img.rgba[i * 4 + 1], img.rgba[i * 4 + 2])).count();
    assert!(ink > 1000, "standard-font text must produce visible ink: {ink} dark pixels");
    Ok(())
}

// ---------------------------------------------------------------------------
// 10. Scan and dense-vector pages both render successfully
// ---------------------------------------------------------------------------

#[test]
fn scan_and_vector_pages_render() -> R {
    // Scan page: image has a range of gray values (paper + ink bars).
    let (scan, _) = render_first(fixtures::scan(1, 850, 1100), 500.0)?;
    let (lo, hi) = (0..scan.rgba.len() / 4).fold((255u8, 0u8), |(lo, hi), i| (lo.min(scan.rgba[i * 4]), hi.max(scan.rgba[i * 4])));
    assert!(hi > 180 && lo < 120, "scan has paper and ink tones: lo={lo} hi={hi}");

    // Dense-vector page: many line segments produce visible dark pixels.
    let (vec, _) = render_first(fixtures::vector_heavy(5000), 500.0)?;
    let ink = (0..vec.rgba.len() / 4).filter(|i| vec.rgba[i * 4] < 200).count();
    assert!(ink > 2000, "vector page must draw strokes: {ink} non-white pixels");
    Ok(())
}

// ---------------------------------------------------------------------------
// 11. Hostile inputs fail with specific errors, not blank pages
// ---------------------------------------------------------------------------

#[test]
fn hostile_inputs_fail_specifically() {
    let not_pdf = PdfSource::new(fixtures::not_a_pdf());
    let no_pgs = PdfSource::new(fixtures::no_pages());

    assert_eq!(with_document(&not_pdf, |_| ()).err(), Some(PreviewError::Unreadable), "non-PDF bytes produce Unreadable");
    assert_eq!(with_document(&no_pgs, |_| ()).err(), Some(PreviewError::NoPages), "zero-page PDF produces NoPages");

    // Truncated input must be refused, not silently shown as fewer pages.
    let truncated_result = with_document(&PdfSource::new(fixtures::truncated()), |d| d.page_count());
    assert!(truncated_result.is_err(), "truncated file must be refused, got Ok({:?})", truncated_result.ok());

    // Encrypted PDF must be refused.
    let enc_result = with_document(&PdfSource::new(fixtures::declares_encryption()), |d| d.page_count());
    assert!(matches!(enc_result, Err(PreviewError::Encrypted | PreviewError::Unreadable)), "encrypted input must be refused: got {enc_result:?}");
}

// ---------------------------------------------------------------------------
// 12. Zero-area page — characterization of a known backend behaviour
// ---------------------------------------------------------------------------

/// The backend substitutes a zero-area MediaBox with a default before the page API can be
/// queried, so a page with no defined size appears as *some* positive size. This test
/// characterizes that behaviour; it does not assert the exact substitute value. If this test
/// fails, the upstream backend changed: revisit the characterization in the progress notes.
#[test]
fn zero_area_page_characterization() -> R {
    let (_, g) = render_first(fixtures::zero_area_page(), 300.0)?;
    assert!(g.width_pt > 0.0 && g.height_pt > 0.0, "backend renders a zero-area page as some positive size: {:.0}×{:.0}", g.width_pt, g.height_pt);
    Ok(())
}

// ---------------------------------------------------------------------------
// 13. Cancelled render returns Cancelled; document stays usable after
// ---------------------------------------------------------------------------

#[test]
fn cancelled_render_leaves_document_usable() -> R {
    let source = PdfSource::new(fixtures::vector_heavy(2000));
    with_document(&source, |doc| -> R {
        let g = doc.geometry(0)?;
        let plan = plan_render(&g, 500.0, 1.0);
        let stop = Arc::new(AtomicBool::new(true));
        assert_eq!(doc.render(0, &plan, stop).err(), Some(PreviewError::Cancelled), "pre-cancelled flag must return Cancelled");
        // The document is still usable after a cancellation.
        let ok = doc.render(0, &plan, Arc::new(AtomicBool::new(false)));
        assert!(ok.is_ok(), "document usable after Cancelled: {ok:?}");
        Ok(())
    })??;
    Ok(())
}

// ---------------------------------------------------------------------------
// 14. Out-of-range page index is an error
// ---------------------------------------------------------------------------

#[test]
fn out_of_range_page_errors() -> R {
    let source = PdfSource::new(fixtures::portrait(2));
    let r = with_document(&source, |d| d.geometry(2))?;
    assert_eq!(r.err(), Some(PreviewError::PageOutOfRange));
    Ok(())
}

// ---------------------------------------------------------------------------
// 15. Plan: pixel budget is never exceeded; nearby widths reuse one image size
// ---------------------------------------------------------------------------

#[test]
fn plan_budget_and_width_step() -> R {
    let (_, g) = render_first(fixtures::portrait(1), 300.0)?;

    // A moderate size is not budget-limited.
    let ok = plan_render(&g, 600.0, 2.0);
    assert!(!ok.limited, "moderate size should not be limited");

    // A very large request is clamped to the budget.
    let huge = plan_render(&g, 20_000.0, 2.0);
    assert!(huge.limited, "oversize request must be marked limited");
    assert!(
        u64::from(huge.width_px) * u64::from(huge.height_px) <= MAX_PIXELS,
        "clamped plan stays within MAX_PIXELS: {}",
        u64::from(huge.width_px) * u64::from(huge.height_px)
    );

    // Two nearby display widths produce the same pixel width (step rounding).
    let a = plan_render(&g, 401.0, 1.0);
    let b = plan_render(&g, 440.0, 1.0);
    assert_eq!(a.width_px, b.width_px, "nearby widths are rounded to the same step: {} vs {}", a.width_px, b.width_px);
    Ok(())
}

// ---------------------------------------------------------------------------
// 16. Worker events carry the document id of their own document
// ---------------------------------------------------------------------------

#[test]
fn worker_events_carry_document_id() -> R {
    let a_src = PdfSource::new(fixtures::portrait(2));
    let b_src = PdfSource::new(fixtures::landscape());
    assert_ne!(a_src.digest(), b_src.digest(), "fixtures must be distinct");

    let mut a = PreviewWorker::spawn(DocId(1), a_src, Arc::new(|| {}));
    let mut b = PreviewWorker::spawn(DocId(2), b_src, Arc::new(|| {}));

    let Some(Event::Opened { doc: da, pages }) = wait_for_event(&mut a, |e| matches!(e, Event::Opened { .. })) else {
        return Err("worker A did not send Opened within deadline".into());
    };
    assert_eq!(da, DocId(1), "A's Opened carries A's id");
    assert_eq!(pages.len(), 2, "A has two pages");

    let Some(Event::Opened { doc: db, pages: b_pages }) = wait_for_event(&mut b, |e| matches!(e, Event::Opened { .. })) else {
        return Err("worker B did not send Opened within deadline".into());
    };
    assert_eq!(db, DocId(2), "B's Opened carries B's id");
    assert_eq!(b_pages.len(), 1, "B has one page");

    // Request a render from B; check that the Rendered event carries B's id.
    let g = b_pages[0].clone()?;
    let plan = plan_render(&g, 300.0, 1.0);
    let key = RenderKey { page: 0, width_px: plan.width_px };
    b.request(key, plan);

    let Some(Event::Rendered { doc: dr, image, .. }) = wait_for_event(&mut b, |e| matches!(e, Event::Rendered { .. })) else {
        return Err("worker B did not send Rendered within deadline".into());
    };
    assert_eq!(dr, DocId(2), "Rendered event carries B's id");
    assert!(image.width > image.height, "B's image is landscape");

    // A never rendered, so it must not have leaked any Rendered events.
    assert!(a.poll().iter().all(|e| !matches!(e, Event::Rendered { .. })), "A's channel must not contain Rendered events from B");
    Ok(())
}

// ---------------------------------------------------------------------------
// 17. Document switch: stale events from the replaced document are dropped
// ---------------------------------------------------------------------------

#[test]
fn document_switch_drops_stale_events_from_old_document() {
    // Use a minimal egui context. set_document spawns a worker thread and stores a repaint
    // callback, but the headless context handles request_repaint as a no-op.
    let ctx = egui::Context::default();

    let src_a = PdfSource::new(fixtures::portrait(1));
    let src_b = PdfSource::new(fixtures::portrait(2));

    let mut pane = PreviewPane::new(16 * 1024 * 1024);
    // set_document assigns DocId(1) to A.
    pane.set_document(&ctx, "DocA", Some(src_a));
    // set_document assigns DocId(2) to B, dropping A's worker.
    pane.set_document(&ctx, "DocB", Some(src_b));

    let before = pane.stats().stale_events_dropped;

    // Forge events that claim to be from DocId(1) (the now-replaced document).
    let stale_opened = Event::Opened { doc: DocId(1), pages: vec![] };
    let stale_rendered = Event::Rendered {
        doc: DocId(1),
        key: RenderKey { page: 0, width_px: 64 },
        image: RenderedPage { width: 10, height: 10, rgba: vec![255u8; 400], content_warning: false, render_ms: 0.0 },
    };

    pane.ingest(&ctx, stale_opened);
    pane.ingest(&ctx, stale_rendered);

    let after = pane.stats().stale_events_dropped;
    assert!(after > before, "stale events from the old document must increment stale_events_dropped: {before} -> {after}");
    // No image should be shown for B: no events from DocId(2) have been ingested.
    assert!(!pane.shows_image(), "stale rendered event from A must not set an image for B");
}

// ---------------------------------------------------------------------------
// 18. Cache budget: used never exceeds budget; oversized entries are refused
// ---------------------------------------------------------------------------

#[test]
fn cache_budget_refuses_oversized_and_stays_within_budget() {
    let budget = 1000;
    let mut cache: ByteLru<u32, Vec<u8>> = ByteLru::new(budget);

    // Every insert must leave the cache within budget.
    for i in 0..20_u32 {
        let size = (i * 73 + 11) as usize % (budget / 2 + 1);
        cache.insert(i, vec![0u8; size], size);
        assert!(cache.used() <= cache.budget(), "used {} exceeded budget {} after inserting key {i} size {size}", cache.used(), cache.budget());
    }

    // An entry larger than the whole budget must be refused without evicting anything.
    let before_used = cache.used();
    let before_len = cache.len();
    let refused = cache.insert(999, vec![0u8; budget + 1], budget + 1);
    assert!(!refused, "entry larger than budget must be refused");
    assert_eq!(cache.used(), before_used, "cache.used() must not change on a refused insert");
    assert_eq!(cache.len(), before_len, "cache.len() must not change on a refused insert");
}

// ---------------------------------------------------------------------------
// 19. Sign UI: no document shows the PREVIEW_FALLBACK notice
// ---------------------------------------------------------------------------

#[test]
fn sign_ui_no_document_shows_preview_fallback() {
    use egui_kittest::{Harness, kittest::Queryable};
    use linchpin_sign::ui::{SignApp, text};

    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh egui context");
        SignApp::new()
    });
    h.run();
    assert!(h.query_by_label(text::PREVIEW_FALLBACK).is_some(), "the preview fallback notice must be visible when no document is open");
}

// ---------------------------------------------------------------------------
// 20. Sign UI: opening a valid PDF eventually replaces the fallback with a rendered image
// ---------------------------------------------------------------------------

#[test]
fn sign_ui_real_render_shows_page_image() {
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use linchpin_sign::ui::{SignApp, text};
    use std::fs;

    let dir = std::env::temp_dir().join(format!("linchpin-sign-163-preview-render-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    let pdf_path = dir.join("render-test.pdf");
    fs::write(&pdf_path, fixtures::portrait(1)).expect("write synthetic PDF");

    let path_clone = pdf_path.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(move |cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh egui context");
        let mut app = SignApp::new();
        app.open_path(&path_clone);
        app
    });
    h.run();

    // Drive up to 200 frames with 50 ms sleeps (≤10 s total) until rendering completes.
    // Each h.step() calls pane.drain(), which picks up worker events.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut rendered = false;
    for _ in 0..200 {
        if Instant::now() >= deadline {
            break;
        }
        h.step();
        if h.query_all_by_role(egui::accesskit::Role::Image)
            .find(|node| node.accesskit_node().label().is_some_and(|label| label.contains("rendered preview image")))
            .is_some()
        {
            rendered = true;
            break;
        }
        assert!(h.query_by_label(text::PREVIEW_FALLBACK).is_some(), "fallback must remain until an actual page image is shown");
        std::thread::sleep(Duration::from_millis(50));
    }

    if !rendered {
        // Report what was observed so a CI failure is diagnosable.
        let fallback_gone = h.query_by_label(text::PREVIEW_FALLBACK).is_none();
        panic!(
            "preview pane did not show a rendered image within the time budget; \
             fallback_gone={fallback_gone} (true means document opened, rendering stalled)"
        );
    }

    // The fallback notice must not be visible alongside the rendered image.
    assert!(h.query_by_label(text::PREVIEW_FALLBACK).is_none(), "PREVIEW_FALLBACK must not appear when a rendered image is shown");

    fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn unreadable_preview_announces_the_error_away_from_focus() -> R {
    use egui_kittest::{Harness, kittest::AccessKitNode};
    use linchpin_sign::ui::SignApp;
    fn announced(node: &AccessKitNode<'_>) -> bool {
        (node.live() == egui::accesskit::Live::Polite
            && [node.label(), node.value()].into_iter().flatten().any(|text| text == "This PDF could not be read."))
            || node.children().any(|child| announced(&child))
    }
    let dir = crate::temp_dir("unreadable-preview-announcement");
    let path = dir.join("synthetic.pdf");
    std::fs::write(&path, b"%PDF-1.7\nsynthetic unreadable PDF\n")?;
    let mut harness = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(move |cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&path);
        app
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !announced(&harness.kittest_state().root()) && Instant::now() < deadline {
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(announced(&harness.kittest_state().root()), "asynchronous preview failure must reach the live region");
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
