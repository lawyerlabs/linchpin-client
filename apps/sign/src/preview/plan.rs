//! Turn a zoom level and display density into a bounded render size.
//!
//! The pixel budget keeps any single page under 16 Mpx (64 MiB RGBA), lower than craft-pdf's
//! 64 Mpx ceiling. Width is rounded to 64-pixel steps so a continuous resize reuses one image
//! instead of triggering a new render on every pixel.
use crate::preview::engine::PageGeometry;

/// Maximum pixels per page image: 16 Mpx (64 MiB RGBA).
pub const MAX_PIXELS: u64 = 16_000_000;

/// Width step in pixels. Widths are rounded up to a multiple of this value.
pub const WIDTH_STEP: u32 = 64;

/// The resolved render size for one page at a given display width and density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderPlan {
    pub width_px: u32,
    pub height_px: u32,
    /// Device pixels per PDF point.
    pub scale: f32,
    /// True when the requested size exceeded the pixel budget and was reduced.
    pub limited: bool,
}

/// Compute a [`RenderPlan`] for `points_wide` egui points at `pixels_per_point` density.
pub fn plan_render(geometry: &PageGeometry, points_wide: f32, pixels_per_point: f32) -> RenderPlan {
    let aspect = geometry.height_pt / geometry.width_pt;
    let wanted = (points_wide * pixels_per_point).clamp(1.0, craft_pdf::raster::MAX_SIDE as f32);
    let mut width = ((wanted / WIDTH_STEP as f32).ceil() as u32).max(1) * WIDTH_STEP;
    let max_side = craft_pdf::raster::MAX_SIDE;
    let mut limited = false;
    let fits = |w: u32| -> bool {
        let h = (w as f32 * aspect).ceil() as u64;
        w <= max_side && h <= u64::from(max_side) && u64::from(w) * h <= MAX_PIXELS
    };
    while !fits(width) {
        limited = true;
        width = ((width as f32) * 0.9) as u32;
        if width < 1 {
            width = 1;
            break;
        }
    }
    let height_px = ((width as f32 * aspect).ceil() as u32).max(1);
    RenderPlan { width_px: width, height_px, scale: width as f32 / geometry.width_pt, limited }
}
