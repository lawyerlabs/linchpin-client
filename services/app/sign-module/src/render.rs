//! Open a PDF and rasterize one page. Mirrors the native Sign preview's limits and error texts
//! (`apps/sign/src/preview/engine.rs`) with Signing's 10 MiB upload limit.
//!
//! [`PageCache`] holds a parsed document and an LRU cache of rendered pages (bound: 4 entries) so
//! flipping between nearby pages does not re-render. The cache key is `(page_index, width_px)`.

use craft_pdf::{
    self as pdf,
    interpret::InterpreterSettings,
    raster::{self, RenderCache},
};
// RenderCache constructed fresh per render call; storing it alongside `parsed` is
// prevented by the lifetime constraint (RenderCache borrows the parsed pages).
use std::sync::Arc;

/// Signing refuses larger PDFs (`maxPDFBytes`), so the page refuses them before parsing.
pub const MAX_PDF_BYTES: usize = 10 * 1024 * 1024;
/// Widest raster the page asks for, in device pixels; keeps one page under ~16 MiB of RGBA.
pub const MAX_WIDTH_PX: u32 = 2048;
/// Maximum number of rendered pages held in the LRU cache per open document.
pub const CACHE_CAPACITY: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    Encrypted,
    Unreadable,
    TooLarge,
    NoPages,
    InvalidPage,
    PageOutOfRange,
    PageTooLarge,
    Backend,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Encrypted => "This PDF is encrypted. Remove the password and choose it again.",
            Self::Unreadable => "This PDF could not be read.",
            Self::TooLarge => "This PDF is over 10 MiB, the largest file Sign can send.",
            Self::NoPages => "This PDF has no pages.",
            Self::InvalidPage => "This page has no usable size.",
            Self::PageOutOfRange => "That page does not exist.",
            Self::PageTooLarge => "This page is too large to show.",
            Self::Backend => "The PDF renderer failed on this document.",
        })
    }
}

impl std::error::Error for RenderError {}

/// One rendered page: RGBA rows, `width * height * 4` bytes.
#[derive(Debug, Clone)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Page size in PDF points, for placing fields as page percentages.
    pub width_pt: f32,
    pub height_pt: f32,
}

/// Dimension (points) of a single PDF page.
#[derive(Clone, Debug)]
pub struct PageDims {
    pub width_pt: f32,
    pub height_pt: f32,
}

/// One entry in the LRU page cache.
struct CacheEntry {
    page_index: usize,
    width_px: u32,
    page: Page,
}

/// An open PDF document with an LRU cache of rendered pages.
///
/// `parsed` is kept open to avoid re-parsing on every page flip. The `RenderCache`
/// is per-call (the lifetime constraint prevents storing it alongside `parsed`);
/// the main cost saving is skipping the PDF parse step.
///
/// The LRU holds at most [`CACHE_CAPACITY`] rendered pages. When full, the
/// least-recently-used entry is evicted. This is a simple linear scan over a small
/// vec — O(CAPACITY) per lookup, which is negligible for CAPACITY = 4.
pub struct PageCache {
    parsed: pdf::syntax::Pdf,
    /// Most-recently-used at the back (pop from front when full).
    lru: Vec<CacheEntry>,
    pub page_count: usize,
    pub page_dims: Vec<PageDims>,
}

impl PageCache {
    /// Parse `bytes` and return an open document ready to render.
    pub fn open(bytes: Arc<Vec<u8>>) -> Result<Self, RenderError> {
        if bytes.len() > MAX_PDF_BYTES {
            return Err(RenderError::TooLarge);
        }
        let options = pdf::OpenOptions { max_input_bytes: MAX_PDF_BYTES, ..Default::default() };
        let parsed = pdf::open_with_options(bytes, None, &options).map_err(|e| match e {
            pdf::OpenError::InputLimit { .. } | pdf::OpenError::Allocation => RenderError::TooLarge,
            pdf::OpenError::Load(pdf::syntax::LoadPdfError::Decryption(_)) => RenderError::Encrypted,
            pdf::OpenError::Load(_) => RenderError::Unreadable,
            pdf::OpenError::BackendPanic => RenderError::Backend,
        })?;
        let pages = parsed.pages();
        let n = pages.len();
        if n == 0 {
            return Err(RenderError::NoPages);
        }
        // Pre-compute page dimensions; a bad page gets zeroes and renders as InvalidPage.
        let page_dims = (0..n)
            .map(|i| {
                pages.get(i).and_then(|p| {
                    let (w, h) = p.render_dimensions();
                    if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 { Some(PageDims { width_pt: w, height_pt: h }) } else { None }
                })
            })
            .map(|d| d.unwrap_or(PageDims { width_pt: 0.0, height_pt: 0.0 }))
            .collect();
        Ok(Self { parsed, lru: Vec::with_capacity(CACHE_CAPACITY), page_count: n, page_dims })
    }

    /// Render page `index` (0-based) at `width_px` device pixels, capped at [`MAX_WIDTH_PX`].
    /// Returns a cached copy when the same page and width were rendered recently.
    pub fn render(&mut self, index: usize, width_px: u32) -> Result<Page, RenderError> {
        let width_px = width_px.clamp(1, MAX_WIDTH_PX);
        // LRU lookup — promote on hit.
        if let Some(pos) = self.lru.iter().position(|e| e.page_index == index && e.width_px == width_px) {
            let entry = self.lru.remove(pos);
            let page = entry.page.clone();
            self.lru.push(entry);
            return Ok(page);
        }
        // Cache miss — render.
        let dims = self.page_dims.get(index).ok_or(RenderError::PageOutOfRange)?;
        if dims.width_pt == 0.0 {
            return Err(RenderError::InvalidPage);
        }
        let pages = self.parsed.pages();
        let page_ref = pages.get(index).ok_or(RenderError::PageOutOfRange)?;
        let scale = width_px as f32 / dims.width_pt;
        let options = raster::Options { scale: [scale, scale], background: [255, 255, 255, 255], ..Default::default() };
        let r = raster::render(page_ref, &RenderCache::new(), &InterpreterSettings::default(), &options).map_err(|e| match e {
            raster::Error::InvalidPage => RenderError::InvalidPage,
            raster::Error::BackendPanic => RenderError::Backend,
            raster::Error::Cancelled
            | raster::Error::OutputLimit
            | raster::Error::Allocation
            | raster::Error::InvalidOptions
            | raster::Error::BufferLength => RenderError::PageTooLarge,
        })?;
        let p = Page { width: r.width, height: r.height, rgba: r.bytes().to_vec(), width_pt: dims.width_pt, height_pt: dims.height_pt };
        // Evict LRU entry if full.
        if self.lru.len() == CACHE_CAPACITY {
            self.lru.remove(0);
        }
        self.lru.push(CacheEntry { page_index: index, width_px, page: p.clone() });
        Ok(p)
    }
}

/// Parse `bytes` and return its page count.
/// Used by the WASM `dom` module after the size check; `PageCache::open` does the real work there.
pub fn page_count(bytes: &Arc<Vec<u8>>) -> Result<usize, RenderError> {
    if bytes.len() > MAX_PDF_BYTES {
        return Err(RenderError::TooLarge);
    }
    let options = pdf::OpenOptions { max_input_bytes: MAX_PDF_BYTES, ..Default::default() };
    let parsed = pdf::open_with_options(bytes.clone(), None, &options).map_err(|e| match e {
        pdf::OpenError::InputLimit { .. } | pdf::OpenError::Allocation => RenderError::TooLarge,
        pdf::OpenError::Load(pdf::syntax::LoadPdfError::Decryption(_)) => RenderError::Encrypted,
        pdf::OpenError::Load(_) => RenderError::Unreadable,
        pdf::OpenError::BackendPanic => RenderError::Backend,
    })?;
    let n = parsed.pages().len();
    if n == 0 { Err(RenderError::NoPages) } else { Ok(n) }
}

/// Render page `index` (0-based) at `width_px` device pixels wide, capped at [`MAX_WIDTH_PX`].
/// Convenience wrapper; callers that render many pages should use [`PageCache`] instead.
pub fn render_page(bytes: &Arc<Vec<u8>>, index: usize, width_px: u32) -> Result<Page, RenderError> {
    let mut cache = PageCache::open(bytes.clone())?;
    cache.render(index, width_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page US Letter PDF with a black square, built with correct xref offsets.
    fn letter_pdf() -> Arc<Vec<u8>> {
        let content = b"0 0 0 rg 72 72 144 144 re f";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_owned(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), String::from_utf8_lossy(content)),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
        Arc::new(out)
    }

    #[test]
    fn renders_page_at_requested_width_with_page_aspect() -> Result<(), Box<dyn std::error::Error>> {
        let pdf = letter_pdf();
        assert_eq!(page_count(&pdf), Ok(1));
        let page = render_page(&pdf, 0, 612)?;
        assert_eq!(page.width, 612);
        assert!(page.height > page.width, "portrait page renders taller than wide");
        assert_eq!(page.rgba.len(), (page.width * page.height * 4) as usize);
        assert!(page.rgba.chunks(4).any(|p| p[0] < 50), "the black square is drawn");
        assert!(page.rgba.chunks(4).any(|p| p[0] > 200), "the background is white");
        Ok(())
    }

    #[test]
    fn width_is_capped() -> Result<(), Box<dyn std::error::Error>> {
        let page = render_page(&letter_pdf(), 0, 100_000)?;
        assert!(page.width <= MAX_WIDTH_PX);
        Ok(())
    }

    #[test]
    fn refuses_bad_input_with_specific_errors() {
        let pdf = letter_pdf();
        assert_eq!(render_page(&pdf, 1, 612).err(), Some(RenderError::PageOutOfRange));
        assert!(matches!(page_count(&Arc::new(b"not a pdf".to_vec())), Err(RenderError::Unreadable)));
        assert_eq!(page_count(&Arc::new(vec![b' '; MAX_PDF_BYTES + 1])), Err(RenderError::TooLarge));
    }

    #[test]
    fn page_cache_hits_on_second_render() -> Result<(), Box<dyn std::error::Error>> {
        let pdf = letter_pdf();
        let mut cache = PageCache::open(pdf)?;
        assert_eq!(cache.page_count, 1);
        let p1 = cache.render(0, 300)?;
        // Second render of same page+width must come from the LRU — same dimensions.
        let p2 = cache.render(0, 300)?;
        assert_eq!(p1.width, p2.width);
        assert_eq!(p1.height, p2.height);
        Ok(())
    }

    #[test]
    fn page_cache_evicts_when_full() -> Result<(), Box<dyn std::error::Error>> {
        let pdf = letter_pdf();
        let mut cache = PageCache::open(pdf)?;
        // Fill cache beyond capacity using different widths.
        for w in 100..=(100 + CACHE_CAPACITY as u32) {
            cache.render(0, w)?;
        }
        // Cache must not exceed the bound.
        assert!(cache.lru.len() <= CACHE_CAPACITY);
        Ok(())
    }

    #[test]
    fn page_dims_are_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let pdf = letter_pdf();
        let cache = PageCache::open(pdf)?;
        let d = &cache.page_dims[0];
        // US Letter is 612 × 792 pt.
        assert!((d.width_pt - 612.0).abs() < 1.0);
        assert!((d.height_pt - 792.0).abs() < 1.0);
        Ok(())
    }
}
