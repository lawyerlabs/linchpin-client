//! Open a document and render its pages. No state lives here beyond the bytes provided.
//!
//! [`with_document`] parses the bytes and passes a [`Document`] to its callback.
//! The parser is freed when the callback returns.
use crate::preview::{plan::RenderPlan, source::PdfSource};
use craft_pdf::{
    self as pdf,
    interpret::InterpreterSettings,
    raster::{self, RenderCache},
    syntax::page::{Pages, Rotation},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

/// Maximum input file size accepted for preview: 256 MiB.
/// Sign's own accepted-file policy sets the real limit for the app.
pub const MAX_INPUT_BYTES: usize = 256 * 1024 * 1024;

/// Why a preview cannot be shown. Display text is user-facing and truthful.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewError {
    Encrypted,
    Unreadable,
    TooLarge,
    NoPages,
    InvalidPage,
    PageOutOfRange,
    PageTooLarge,
    Cancelled,
    /// The backend panicked. The parser and cache are discarded.
    Backend,
}

impl std::fmt::Display for PreviewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Encrypted => "This PDF is encrypted and cannot be previewed.",
            Self::Unreadable => "This PDF could not be read.",
            Self::TooLarge => "This PDF exceeds the preview size limit.",
            Self::NoPages => "This PDF has no pages to preview.",
            Self::InvalidPage => "This page has no usable size.",
            Self::PageOutOfRange => "That page does not exist.",
            Self::PageTooLarge => "This page is too large to preview at this zoom.",
            Self::Cancelled => "Rendering was cancelled.",
            Self::Backend => "The PDF renderer failed on this document.",
        })
    }
}

impl std::error::Error for PreviewError {}

/// Page size after crop, rotation and user-unit scaling. All dimensions are in PDF points (1/72 in).
#[derive(Clone, Debug, PartialEq)]
pub struct PageGeometry {
    pub index: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    /// Clockwise display rotation: 0, 90, 180 or 270 degrees.
    pub rotation_degrees: u16,
    pub user_unit: f32,
    /// `[x0, y0, x1, y1]` in unrotated user space.
    pub media_box: [f64; 4],
    pub crop_box: [f64; 4],
}

/// One rendered page. RGBA8, opaque white background.
#[derive(Debug)]
pub struct RenderedPage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// True if the backend reported omitted or limited content.
    pub content_warning: bool,
    pub render_ms: f32,
}

impl RenderedPage {
    pub fn bytes(&self) -> usize {
        self.rgba.len()
    }
}

/// An open document, valid only for the duration of a [`with_document`] call.
pub struct Document<'a> {
    pages: &'a Pages<'a>,
    cache: RenderCache<'a>,
}

fn map_open_error(e: pdf::OpenError) -> PreviewError {
    match e {
        pdf::OpenError::InputLimit { .. } | pdf::OpenError::Allocation => PreviewError::TooLarge,
        pdf::OpenError::Load(pdf::syntax::LoadPdfError::Decryption(_)) => PreviewError::Encrypted,
        pdf::OpenError::Load(_) => PreviewError::Unreadable,
        pdf::OpenError::BackendPanic => PreviewError::Backend,
    }
}

fn rect_to_array(r: pdf::syntax::object::Rect) -> [f64; 4] {
    [r.x0, r.y0, r.x1, r.y1]
}

/// Parse `source` and call `f` with the resulting document. The parser is freed when `f` returns.
pub fn with_document<R>(source: &PdfSource, f: impl FnOnce(&mut Document<'_>) -> R) -> Result<R, PreviewError> {
    let options = pdf::OpenOptions { max_input_bytes: MAX_INPUT_BYTES, ..Default::default() };
    let parsed = pdf::open_with_options(source.bytes().clone(), None, &options).map_err(map_open_error)?;
    let pages = parsed.pages();
    if pages.is_empty() {
        return Err(PreviewError::NoPages);
    }
    let mut doc = Document { pages, cache: RenderCache::new() };
    Ok(f(&mut doc))
}

impl Document<'_> {
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn geometry(&self, index: usize) -> Result<PageGeometry, PreviewError> {
        let page = self.pages.get(index).ok_or(PreviewError::PageOutOfRange)?;
        let (w, h) = page.render_dimensions();
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(PreviewError::InvalidPage);
        }
        let rotation_degrees = match page.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 90,
            Rotation::Flipped => 180,
            Rotation::FlippedHorizontal => 270,
        };
        Ok(PageGeometry {
            index,
            width_pt: w,
            height_pt: h,
            rotation_degrees,
            user_unit: page.user_unit(),
            media_box: rect_to_array(page.media_box()),
            crop_box: rect_to_array(page.crop_box()),
        })
    }

    /// Render page `index` at the size in `plan`. `cancel` is polled between operators.
    pub fn render(&mut self, index: usize, plan: &RenderPlan, cancel: Arc<AtomicBool>) -> Result<RenderedPage, PreviewError> {
        let page = self.pages.get(index).ok_or(PreviewError::PageOutOfRange)?;
        let settings = InterpreterSettings { cancelled: Some(cancel.clone()), ..Default::default() };
        let options = raster::Options {
            scale: [plan.scale, plan.scale],
            size: Some([plan.width_px, plan.height_px]),
            background: [255, 255, 255, 255],
            ..Default::default()
        };
        let started = Instant::now();
        let raster = raster::render(page, &self.cache, &settings, &options).map_err(|e| match e {
            raster::Error::Cancelled => PreviewError::Cancelled,
            raster::Error::InvalidPage => PreviewError::InvalidPage,
            raster::Error::OutputLimit | raster::Error::Allocation | raster::Error::InvalidOptions | raster::Error::BufferLength => {
                PreviewError::PageTooLarge
            }
            raster::Error::BackendPanic => PreviewError::Backend,
        })?;
        if cancel.load(Ordering::Relaxed) {
            return Err(PreviewError::Cancelled);
        }
        Ok(RenderedPage {
            width: raster.width,
            height: raster.height,
            content_warning: !raster.diagnostics.is_empty(),
            rgba: raster.bytes().to_vec(),
            render_ms: started.elapsed().as_secs_f32() * 1000.0,
        })
    }
}
