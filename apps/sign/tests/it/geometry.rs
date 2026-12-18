//! #164 geometry: relation checks over every rotation, offset crops and both user units.

use linchpin_sign::geometry::{DisplayRect, MIN_FIELD_PT, PageBox, PdfRect, Percent, fit_min, same_position};

const EPS: f64 = 1e-9;

/// Every rotation for an offset crop and a page at the origin, with user_unit 1 and 2.
fn pages() -> Vec<PageBox> {
    let mut out = Vec::new();
    for crop in [[100.0, 200.0, 400.0, 500.0], [0.0, 0.0, 612.0, 792.0]] {
        for rotation in [0u16, 90, 180, 270] {
            for user_unit in [1.0, 2.0] {
                out.push(PageBox::new(crop, rotation, user_unit).expect("valid page box"));
            }
        }
    }
    out
}

fn crop_rect(page: &PageBox) -> PdfRect {
    let [x0, y0, x1, y1] = page.crop();
    PdfRect { x0, y0, x1, y1 }
}

fn close_rect(a: PdfRect, b: PdfRect) -> bool {
    [(a.x0 - b.x0).abs(), (a.y0 - b.y0).abs(), (a.x1 - b.x1).abs(), (a.y1 - b.y1).abs()].iter().all(|d| *d <= EPS)
}

#[test]
fn display_and_percent_round_trips_hold_for_every_rotation() {
    for page in pages() {
        let r = PdfRect { x0: 120.0, y0: 260.0, x1: 220.0, y1: 330.0 };
        assert!(close_rect(page.to_pdf(page.to_display(r)), r), "display round trip {page:?}");
        assert!(close_rect(page.from_percent(page.to_percent(r)), r), "percent round trip {page:?}");
        // The percent stays inside the displayed page.
        let p = page.to_percent(r);
        assert!(p.x >= -EPS && p.y >= -EPS && p.x + p.w <= 100.0 + EPS && p.y + p.h <= 100.0 + EPS, "percent escapes page {page:?}");
    }
}

#[test]
fn crop_box_maps_to_full_display_and_full_percent() {
    for page in pages() {
        let (w, h) = page.display_size();
        let d = page.to_display(crop_rect(&page));
        assert!(d.x.abs() <= EPS && d.y.abs() <= EPS, "crop display origin {page:?}");
        assert!((d.w - w).abs() <= EPS && (d.h - h).abs() <= EPS, "crop display size {page:?}");
        let p = page.to_percent(crop_rect(&page));
        assert!(p.x.abs() <= EPS && p.y.abs() <= EPS && (p.w - 100.0).abs() <= EPS && (p.h - 100.0).abs() <= EPS, "crop percent {page:?}");
    }
}

#[test]
fn visually_top_left_corner_maps_to_display_origin() {
    for page in pages() {
        let [cx0, cy0, cx1, cy1] = page.crop();
        // The visually top-left corner and the direction inward from it (in user space).
        let (ax, ay, ix, iy) = match page.rotation() {
            0 => (cx0, cy1, 1.0, -1.0),
            90 => (cx0, cy0, 1.0, 1.0),
            180 => (cx1, cy0, -1.0, 1.0),
            _ => (cx1, cy1, -1.0, -1.0),
        };
        let t = 0.5;
        let corner = PdfRect { x0: ax.min(ax + ix * t), y0: ay.min(ay + iy * t), x1: ax.max(ax + ix * t), y1: ay.max(ay + iy * t) };
        let d = page.to_display(corner);
        assert!(d.x.abs() <= EPS && d.y.abs() <= EPS, "corner {page:?} -> {d:?}");
    }
}

#[test]
fn display_size_scales_and_swaps_for_quarter_turns() {
    for page in pages() {
        let [x0, y0, x1, y1] = page.crop();
        let (w, h) = ((x1 - x0) * page.user_unit(), (y1 - y0) * page.user_unit());
        let (dw, dh) = page.display_size();
        if matches!(page.rotation(), 90 | 270) {
            assert!((dw - h).abs() <= EPS && (dh - w).abs() <= EPS, "swapped {page:?}");
        } else {
            assert!((dw - w).abs() <= EPS && (dh - h).abs() <= EPS, "unswapped {page:?}");
        }
    }
}

#[test]
fn clamp_keeps_rects_inside_and_leaves_fitting_rects_alone() {
    for page in pages() {
        let [cx0, cy0, cx1, cy1] = page.crop();
        let inside = PdfRect { x0: cx0 + 10.0, y0: cy0 + 10.0, x1: cx0 + 50.0, y1: cy0 + 60.0 };
        assert!(close_rect(page.clamp(inside).expect("valid rectangle"), inside), "clamp moved a fitting rect {page:?}");

        let sticking_out = PdfRect { x0: cx0 - 10.0, y0: cy0 - 10.0, x1: cx0 + 50.0, y1: cy0 + 60.0 };
        let moved = page.clamp(sticking_out).expect("valid rectangle");
        assert!(
            moved.x0 >= cx0 - EPS && moved.y0 >= cy0 - EPS && moved.x1 <= cx1 + EPS && moved.y1 <= cy1 + EPS,
            "clamped rect escapes the crop {page:?}"
        );
        // Moving must not shrink when the rect fits the crop.
        assert!((moved.x1 - moved.x0 - 60.0).abs() <= EPS && (moved.y1 - moved.y0 - 70.0).abs() <= EPS, "clamp shrank a fitting rect {page:?}");

        let huge = PdfRect { x0: cx0 - 100.0, y0: cy0 - 100.0, x1: cx1 + 100.0, y1: cy1 + 100.0 };
        assert!(close_rect(page.clamp(huge).expect("valid rectangle"), crop_rect(&page)), "oversized rect {page:?}");
    }
}

#[test]
fn page_box_rejects_degenerate_pages() {
    let crop = [100.0, 200.0, 400.0, 500.0];
    assert!(PageBox::new([100.0, 200.0, 100.0, 500.0], 0, 1.0).is_none(), "zero-width crop");
    assert!(PageBox::new(crop, 45, 1.0).is_none(), "rotation 45");
    assert!(PageBox::new(crop, 0, 0.0).is_none(), "user_unit zero");
    assert!(PageBox::new(crop, 0, f64::NAN).is_none(), "user_unit NaN");
    assert!(PageBox::new(crop, 0, f64::INFINITY).is_none(), "user_unit infinite");
    assert!(PageBox::new([100.0, f64::NAN, 400.0, 500.0], 0, 1.0).is_none(), "NaN crop");
    assert!(PageBox::new([-f64::MAX, 0.0, f64::MAX, 1.0], 0, 1.0).is_none(), "overflowing span");
    assert!(PageBox::new(crop, 0, f64::MAX).is_none(), "overflowing scaled size");
    assert!(PageBox::new([0.0, 0.0, f64::MIN_POSITIVE, 1.0], 0, f64::MIN_POSITIVE).is_none(), "underflowing scaled size");
    // A valid page normalises a swapped crop to the same box as the sorted one.
    assert_eq!(
        PageBox::new([400.0, 500.0, 100.0, 200.0], 90, 2.0).expect("swapped crop"),
        PageBox::new([100.0, 200.0, 400.0, 500.0], 90, 2.0).expect("sorted crop")
    );
}

#[test]
fn same_position_uses_the_service_tolerance() {
    let base = Percent { x: 10.0, y: 20.0, w: 30.0, h: 40.0 };
    let near = Percent { x: 10.0 + 0.009, y: 20.0 - 0.009, w: 30.0 + 0.009, h: 40.0 - 0.009 };
    let far = Percent { x: 10.0 + 0.02, y: 20.0, w: 30.0, h: 40.0 };
    assert!(same_position(base, near), "0.009 must compare equal");
    assert!(!same_position(base, far), "0.02 must compare unequal");
}

#[test]
fn fit_min_enlarges_about_the_top_left_and_never_shrinks() {
    let tiny = fit_min(DisplayRect { x: 5.0, y: 6.0, w: 1.0, h: 2.0 });
    assert_eq!((tiny.x, tiny.y), (5.0, 6.0), "top-left must stay fixed");
    assert!(tiny.w >= MIN_FIELD_PT.0 && tiny.h >= MIN_FIELD_PT.1, "below the minimum");
    let big = DisplayRect { x: 5.0, y: 6.0, w: 30.0, h: 20.0 };
    let kept = fit_min(big);
    assert!(kept.w >= big.w && kept.h >= big.h && kept.x == big.x && kept.y == big.y, "must not shrink");
}

#[test]
fn hostile_rectangles_are_refused_without_panicking() {
    let page = PageBox::new([0.0, 0.0, 612.0, 792.0], 0, 1.0).expect("page");
    for rect in [
        PdfRect { x0: f64::NAN, y0: 0.0, x1: 30.0, y1: 20.0 },
        PdfRect { x0: 0.0, y0: 0.0, x1: f64::INFINITY, y1: 20.0 },
        PdfRect { x0: 30.0, y0: 0.0, x1: 0.0, y1: 20.0 },
        PdfRect { x0: -f64::MAX, y0: 0.0, x1: f64::MAX, y1: 20.0 },
    ] {
        assert!(page.clamp(rect).is_none(), "invalid geometry must not reach clamping arithmetic");
    }
}
