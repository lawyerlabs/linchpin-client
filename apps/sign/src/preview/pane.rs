//! egui page surface: one selected document, one page at a time, zoom, truthful states.
//!
//! [`PreviewPane`] owns presentation state only (page index, zoom, texture cache). Document bytes
//! arrive through [`PreviewPane::set_document`] and are never written back. Switching documents
//! drops the worker, cache and every texture, so an image cannot outlive its document's identity.
use crate::preview::{
    cache::ByteLru,
    engine::{PageGeometry, PreviewError},
    plan::{RenderPlan, plan_render},
    source::PdfSource,
    worker::{DocId, Event, PreviewWorker, RenderKey},
};
use craft_ui_shell::buttons::Button;
use craft_ui_shell::contract::{Props as _, Show as _};
use craft_ui_shell::display::{Shade, Text};
use craft_ui_shell::notices::Notice;
use craft_ui_shell::runtime::access::{Politeness, announce};
use craft_ui_shell::runtime::env::Env;
use egui::{Key, Modifiers, TextureHandle, TextureOptions, Vec2};
use std::sync::Arc;

/// Zoom levels available from the toolbar, in percent.
pub const ZOOM_STEPS: [u16; 9] = [25, 50, 75, 100, 125, 150, 200, 300, 400];

const MARGIN: f32 = 24.0;
const ARROW_STEP: f32 = 64.0;

mod text {
    pub const PREV_PAGE: &str = "Previous page";
    pub const NEXT_PAGE: &str = "Next page";
    pub const ZOOM_OUT: &str = "Zoom out";
    pub const ZOOM_IN: &str = "Zoom in";
    pub const FIT_WIDTH: &str = "Fit width";
    pub const NO_PAGES: &str = "No pages";
    pub const ZOOM_LIMITED: &str = "Zoom limited: this page is drawn at reduced resolution to bound memory.";
}

/// The pane's zoom setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    FitWidth,
    Percent(u16),
}

/// High-level document state seen by the pane.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    NoDocument,
    Loading,
    Ready { pages: usize },
    Failed(PreviewError),
}

/// Rendering statistics. Used by the footer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub cache_bytes: usize,
    pub cache_budget: usize,
    pub cache_entries: usize,
    pub renders: u64,
    pub evictions_refused: u64,
    pub last_render_ms: f32,
    pub stale_events_dropped: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CacheKey {
    doc: DocId,
    key: RenderKey,
}

struct Loaded {
    id: DocId,
    digest: [u8; 32],
    label: String,
    short_digest: String,
    worker: PreviewWorker,
    pages: Option<Vec<Result<PageGeometry, PreviewError>>>,
    failed: Option<PreviewError>,
    requested: Option<CacheKey>,
    page_error: Option<(usize, PreviewError)>,
    /// Last image shown for the current page, retained while a sharper one renders.
    last_shown: Option<(usize, TextureHandle)>,
    limited: bool,
}

/// Internal page-state classification returned by [`PreviewPane::classify_page`].
enum PageState {
    NoDocument,
    Failed(String),
    Loading(String),
    PageError(String),
    Ready(PageGeometry),
}

/// The actual rendered page surface, in screen coordinates. Consumers can paint and
/// interact with overlays without giving the preview ownership of editable draft state.
#[derive(Clone)]
pub struct PageSurface {
    pub rect: egui::Rect,
    pub clip: egui::Rect,
    pub id: egui::Id,
    pub geometry: PageGeometry,
}

pub struct PreviewPane {
    next_id: u64,
    current: Option<Loaded>,
    textures: ByteLru<CacheKey, TextureHandle>,
    page: usize,
    zoom: Zoom,
    stats: Stats,
    announcement: String,
    last_fit_percent: u16,
    scroll: Vec2,
    pending_scroll: Option<Vec2>,
    surface: Option<PageSurface>,
}

impl PreviewPane {
    pub fn new(cache_budget_bytes: usize) -> Self {
        Self {
            next_id: 1,
            current: None,
            textures: ByteLru::new(cache_budget_bytes),
            page: 0,
            zoom: Zoom::FitWidth,
            stats: Stats { cache_budget: cache_budget_bytes, ..Stats::default() },
            announcement: String::new(),
            last_fit_percent: 100,
            scroll: Vec2::ZERO,
            pending_scroll: None,
            surface: None,
        }
    }

    /// Replace the displayed document. Everything tied to the previous one is dropped first.
    pub fn set_document(&mut self, ctx: &egui::Context, label: &str, source: Option<PdfSource>) {
        self.current = None;
        self.textures.clear();
        self.page = 0;
        self.zoom = Zoom::FitWidth;
        self.announcement = String::new();
        self.scroll = Vec2::ZERO;
        self.pending_scroll = None;
        self.surface = None;
        let Some(source) = source else { return };
        let id = DocId(self.next_id);
        self.next_id += 1;
        let digest = source.digest();
        let short_digest = source.short_digest();
        let repaint = ctx.clone();
        let worker = PreviewWorker::spawn(id, source, Arc::new(move || repaint.request_repaint()));
        self.current = Some(Loaded {
            id,
            digest,
            label: label.to_owned(),
            short_digest,
            worker,
            pages: None,
            failed: None,
            requested: None,
            page_error: None,
            last_shown: None,
            limited: false,
        });
    }

    pub fn status(&self) -> Status {
        match &self.current {
            None => Status::NoDocument,
            Some(c) => match (&c.failed, &c.pages) {
                (Some(e), _) => Status::Failed(e.clone()),
                (None, Some(p)) => Status::Ready { pages: p.len() },
                (None, None) => Status::Loading,
            },
        }
    }

    pub fn page(&self) -> usize {
        self.page
    }

    pub fn zoom(&self) -> Zoom {
        self.zoom
    }

    pub fn stats(&self) -> Stats {
        Stats { cache_bytes: self.textures.used(), cache_entries: self.textures.len(), ..self.stats }
    }

    /// The digest of the document currently loaded, for the caller to compare with its own.
    pub fn document_digest(&self) -> Option<[u8; 32]> {
        self.current.as_ref().map(|c| c.digest)
    }

    /// True when a rendered image for the current page is on screen.
    pub fn shows_image(&self) -> bool {
        self.current.as_ref().is_some_and(|c| c.last_shown.as_ref().is_some_and(|(p, _)| *p == self.page))
    }

    fn page_count(&self) -> Option<usize> {
        self.current.as_ref()?.pages.as_ref().map(Vec::len)
    }

    fn percent_now(&self) -> u16 {
        match self.zoom {
            Zoom::Percent(p) => p,
            Zoom::FitWidth => self.last_fit_percent,
        }
    }

    pub fn page_metadata(&self) -> Option<&[Result<PageGeometry, PreviewError>]> {
        self.current.as_ref()?.pages.as_deref()
    }

    pub fn surface(&self) -> Option<&PageSurface> {
        self.surface.as_ref()
    }

    pub fn go_to(&mut self, page: usize) {
        let Some(count) = self.page_count() else { return };
        let page = page.min(count.saturating_sub(1));
        if page != self.page {
            self.page = page;
            if let Some(c) = &mut self.current {
                c.last_shown = None;
                c.page_error = None;
            }
            self.announcement = format!("Page {} of {}", page + 1, count);
        }
    }

    pub fn next_page(&mut self) {
        self.go_to(self.page + 1);
    }

    pub fn previous_page(&mut self) {
        self.go_to(self.page.saturating_sub(1));
    }

    pub fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
        self.announcement = match zoom {
            Zoom::FitWidth => "Zoom: fit width".to_owned(),
            Zoom::Percent(p) => format!("Zoom: {p}%"),
        };
    }

    pub fn zoom_in(&mut self) {
        let now = self.percent_now();
        if let Some(next) = ZOOM_STEPS.iter().find(|s| **s > now) {
            self.set_zoom(Zoom::Percent(*next));
        }
    }

    pub fn zoom_out(&mut self) {
        let now = self.percent_now();
        if let Some(prev) = ZOOM_STEPS.iter().rev().find(|s| **s < now) {
            self.set_zoom(Zoom::Percent(*prev));
        }
    }

    /// Process one worker event. Events from other documents are dropped and counted.
    pub fn ingest(&mut self, ctx: &egui::Context, event: Event) {
        let Some(c) = &mut self.current else {
            self.stats.stale_events_dropped += 1;
            return;
        };
        let event_doc = event_doc(&event);
        if event_doc != c.id {
            self.stats.stale_events_dropped += 1;
            return;
        }
        match event {
            Event::Opened { pages, .. } => c.pages = Some(pages),
            Event::OpenFailed { error, .. } => {
                self.announcement = error.to_string();
                c.failed = Some(error);
            }
            Event::WorkerGone { .. } => {
                if c.failed.is_none() {
                    self.announcement = PreviewError::Backend.to_string();
                    c.failed = Some(PreviewError::Backend);
                }
            }
            Event::RenderFailed { key, error, .. } => {
                let cache_key = CacheKey { doc: event_doc, key };
                if c.requested == Some(cache_key) {
                    c.requested = None;
                }
                if key.page == self.page {
                    self.announcement = error.to_string();
                    c.page_error = Some((key.page, error));
                }
            }
            Event::Rendered { key, image, .. } => {
                let cache_key = CacheKey { doc: event_doc, key };
                if c.requested == Some(cache_key) {
                    c.requested = None;
                }
                self.stats.renders += 1;
                self.stats.last_render_ms = image.render_ms;
                let color = egui::ColorImage::from_rgba_premultiplied([image.width as usize, image.height as usize], &image.rgba);
                let name = format!("pdf-preview-{}-{}-{}", event_doc.0, key.page, key.width_px);
                let texture = ctx.load_texture(name, color, TextureOptions::LINEAR);
                if key.page == self.page {
                    // Keep the first field: the page index for the current page.
                    if let Some(c2) = &mut self.current {
                        c2.last_shown = Some((self.page, texture.clone()));
                    }
                }
                if !self.textures.insert(cache_key, texture, image.bytes()) {
                    self.stats.evictions_refused += 1;
                }
            }
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let events = self.current.as_mut().map(|c| c.worker.poll()).unwrap_or_default();
        for event in events {
            self.ingest(ctx, event);
        }
    }

    fn handle_navigation_keys(&mut self, ui: &egui::Ui) {
        let focused = ui.ctx().memory(|memory| memory.focused());
        if ui.ctx().egui_wants_keyboard_input() && focused != self.surface.as_ref().map(|surface| surface.id) {
            return;
        }
        let (next, prev, first, last, dx, dy) = ui.input_mut(|i| {
            let dx = {
                let r = if i.consume_key(Modifiers::NONE, Key::ArrowRight) { ARROW_STEP } else { 0.0 };
                let l = if i.consume_key(Modifiers::NONE, Key::ArrowLeft) { ARROW_STEP } else { 0.0 };
                r - l
            };
            let dy = {
                let d = if i.consume_key(Modifiers::NONE, Key::ArrowDown) { ARROW_STEP } else { 0.0 };
                let u = if i.consume_key(Modifiers::NONE, Key::ArrowUp) { ARROW_STEP } else { 0.0 };
                d - u
            };
            (
                i.consume_key(Modifiers::NONE, Key::PageDown),
                i.consume_key(Modifiers::NONE, Key::PageUp),
                i.consume_key(Modifiers::NONE, Key::Home),
                i.consume_key(Modifiers::NONE, Key::End),
                dx,
                dy,
            )
        });
        if next {
            self.next_page();
        }
        if prev {
            self.previous_page();
        }
        if first {
            self.go_to(0);
        }
        if last {
            self.go_to(usize::MAX);
        }
        if dx != 0.0 || dy != 0.0 {
            let new_offset = (self.scroll + Vec2::new(dx, dy)).max(Vec2::ZERO);
            self.pending_scroll = Some(new_offset);
        }
    }

    fn handle_zoom_keys(&mut self, ui: &egui::Ui) {
        let (zin, zout, fit) = ui.input_mut(|i| {
            let zin = i.consume_key(Modifiers::COMMAND, Key::Equals) | i.consume_key(Modifiers::COMMAND, Key::Plus);
            let zout = i.consume_key(Modifiers::COMMAND, Key::Minus);
            let fit = i.consume_key(Modifiers::COMMAND, Key::Num0);
            (zin, zout, fit)
        });
        if zin {
            self.zoom_in();
        }
        if zout {
            self.zoom_out();
        }
        if fit {
            self.set_zoom(Zoom::FitWidth);
        }
    }

    /// Draw the toolbar and status before giving the remaining space to the page canvas.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.poll(ui.ctx());
        self.handle_navigation_keys(ui);
        self.handle_zoom_keys(ui);
        if !self.announcement.is_empty() {
            announce(ui.ctx(), &self.announcement, Politeness::Polite);
        }
        self.surface = None;
        self.toolbar(ui);
        self.footer(ui);
        self.page_area(ui);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let page_count = self.page_count();
        let count = page_count.unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            let prev = Button::new(text::PREV_PAGE).enabled(page_count.is_some() && self.page > 0).show(ui);
            if prev.clicked() {
                self.previous_page();
            }
            let page_label = if count > 0 { format!("Page {} of {}", self.page + 1, count) } else { text::NO_PAGES.to_owned() };
            ui.label(page_label);
            let next_en = page_count.is_some() && self.page + 1 < count;
            let next = Button::new(text::NEXT_PAGE).enabled(next_en).show(ui);
            if next.clicked() {
                self.next_page();
            }
            ui.separator();
            let zout = Button::new(text::ZOOM_OUT).enabled(page_count.is_some()).show(ui);
            if zout.clicked() {
                self.zoom_out();
            }
            let zoom_label = match self.zoom {
                Zoom::FitWidth => format!("Fit width ({}%)", self.last_fit_percent),
                Zoom::Percent(p) => format!("{p}%"),
            };
            ui.label(zoom_label);
            let zin = Button::new(text::ZOOM_IN).enabled(page_count.is_some()).show(ui);
            if zin.clicked() {
                self.zoom_in();
            }
            let fit_en = page_count.is_some() && self.zoom != Zoom::FitWidth;
            let fit = Button::new(text::FIT_WIDTH).enabled(fit_en).show(ui);
            if fit.clicked() {
                self.set_zoom(Zoom::FitWidth);
            }
        });
    }

    fn page_area(&mut self, ui: &mut egui::Ui) {
        let tokens = Env::of(ui).tokens.clone();
        let surround = crate::theme::color(tokens.color.surface.canvas);
        let height = ui.available_height().max(80.0);
        egui::Frame::new().fill(surround).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(height);
            let mut area = egui::ScrollArea::both().max_height(height).auto_shrink([false, false]);
            if let Some(offset) = self.pending_scroll.take() {
                area = area.scroll_offset(offset);
            }
            let out = area.show(ui, |ui| self.page_view(ui));
            self.scroll = out.state.unclamped_offset();
        });
    }

    /// Classify the current page state without rendering. Used to pick the right notice.
    fn classify_page(&self) -> PageState {
        let Some(c) = &self.current else {
            return PageState::NoDocument;
        };
        if let Some(error) = &c.failed {
            return PageState::Failed(error.to_string());
        }
        let Some(pages) = &c.pages else {
            return PageState::Loading(c.label.clone());
        };
        match pages.get(self.page) {
            Some(Ok(g)) => PageState::Ready(g.clone()),
            Some(Err(e)) => PageState::PageError(e.to_string()),
            None => PageState::PageError(PreviewError::PageOutOfRange.to_string()),
        }
    }

    fn page_view(&mut self, ui: &mut egui::Ui) {
        let ppp = ui.ctx().pixels_per_point();
        match self.classify_page() {
            PageState::NoDocument => {
                show_fallback_notice(ui, None);
            }
            PageState::Failed(msg) => {
                show_fallback_notice(ui, Some(&msg));
            }
            PageState::Loading(label) => {
                ui.add_space(MARGIN);
                ui.horizontal(|ui| {
                    ui.add_space(MARGIN);
                    Text::new(format!("Opening {label}…")).shade(Shade::Muted).show(ui);
                });
                ui.add_space(MARGIN);
                ui.horizontal(|ui| {
                    ui.add_space(MARGIN);
                    Notice::new(craft_theme::variant::Tone::Info, crate::ui::text::PREVIEW_FALLBACK).show(ui);
                });
            }
            PageState::PageError(msg) => {
                show_fallback_notice(ui, Some(&msg));
            }
            PageState::Ready(geometry) => {
                self.draw_ready_page(ui, &geometry, ppp);
            }
        }
    }

    fn draw_ready_page(&mut self, ui: &mut egui::Ui, geometry: &PageGeometry, ppp: f32) {
        let avail = ui.available_width();
        let page_count = self.page_count().unwrap_or(0);
        let width_pt = match self.zoom {
            Zoom::FitWidth => (avail - 2.0 * MARGIN).max(120.0),
            Zoom::Percent(p) => geometry.width_pt * f32::from(p) / 100.0,
        };
        self.last_fit_percent = ((width_pt / geometry.width_pt) * 100.0).round().clamp(1.0, 9999.0) as u16;
        let size = egui::Vec2::new(width_pt, width_pt * geometry.height_pt / geometry.width_pt);
        let plan = plan_render(geometry, width_pt, ppp);
        if let Some(c) = &mut self.current {
            c.limited = plan.limited;
        }
        let doc_id = self.current.as_ref().map(|c| c.id);
        let cache_key = doc_id.map(|id| CacheKey { doc: id, key: RenderKey { page: self.page, width_px: plan.width_px } });
        if plan.limited {
            ui.add_space(MARGIN);
            ui.horizontal(|ui| {
                ui.add_space(MARGIN);
                Text::new(text::ZOOM_LIMITED).shade(Shade::Muted).show(ui);
            });
        }
        // Determine what to show: cached image, stale image, or placeholder.
        let page_error = self.current.as_ref().and_then(|c| c.page_error.as_ref().filter(|(p, _)| *p == self.page).map(|(_, e)| e.to_string()));
        if let Some(ref msg) = page_error {
            show_fallback_notice(ui, Some(msg));
            return;
        }
        // Look up cache or request a new render.
        let texture = cache_key.and_then(|k| {
            let hit = self.textures.get(&k).cloned();
            if hit.is_none() {
                self.request_render(k, plan);
            }
            hit
        });
        // Update last_shown when we have a fresh texture.
        if let Some(ref tex) = texture
            && let Some(c) = &mut self.current
        {
            c.last_shown = Some((self.page, tex.clone()));
        }
        // Prefer the sharp cache hit; fall back to the stale last_shown.
        let shown =
            texture.or_else(|| self.current.as_ref().and_then(|c| c.last_shown.as_ref().filter(|(p, _)| *p == self.page)).map(|(_, t)| t.clone()));
        if shown.is_none() {
            show_fallback_notice(ui, None);
        }
        let pad = ((avail - size.x) / 2.0).max(MARGIN);
        ui.add_space(MARGIN);
        ui.horizontal(|ui| {
            ui.add_space(pad);
            let label = current_page_accessible_label(self.current.as_ref().map(|c| c.label.as_str()).unwrap_or(""), self.page, page_count);
            match shown {
                Some(texture) => {
                    let tokens = Env::of(ui).tokens.clone();
                    let border = egui::Stroke::new(tokens.stroke.thin, crate::theme::color(tokens.color.line.border));
                    let response = ui.add(egui::Image::new(&texture).fit_to_exact_size(size).alt_text(label).sense(egui::Sense::click()));
                    self.surface = Some(PageSurface { rect: response.rect, clip: ui.clip_rect(), id: response.id, geometry: geometry.clone() });
                    ui.painter().rect_stroke(response.rect, 0.0, border, egui::StrokeKind::Outside);
                }
                None => {
                    let tokens = Env::of(ui).tokens.clone();
                    let border = egui::Stroke::new(tokens.stroke.thin, crate::theme::color(tokens.color.line.border));
                    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().rect(rect, 0.0, egui::Color32::WHITE, border, egui::StrokeKind::Inside);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Rendering page {}…", self.page + 1),
                        egui::FontId::proportional(tokens.typography.body.size),
                        crate::theme::color(tokens.color.text.muted),
                    );
                    ui.ctx().accesskit_node_builder(response.id, |n| n.set_label(format!("Rendering page {}…", self.page + 1)));
                }
            }
        });
        ui.add_space(MARGIN);
    }

    fn request_render(&mut self, cache_key: CacheKey, plan: RenderPlan) {
        let Some(c) = &mut self.current else { return };
        if c.requested == Some(cache_key) {
            return;
        }
        c.requested = Some(cache_key);
        c.worker.request(cache_key.key, plan);
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        let stats = self.stats();
        let mib = |b: usize| b as f32 / (1024.0 * 1024.0);
        let mut line = String::new();
        if let Some(c) = &self.current {
            line = format!("{} · {}", c.label, c.short_digest);
            if let Some(Ok(g)) = c.pages.as_ref().and_then(|p| p.get(self.page)) {
                line.push_str(&format!(" · {:.0}×{:.0} pt, {}°", g.width_pt, g.height_pt, g.rotation_degrees));
            }
            if c.requested.is_some() {
                line.push_str(" · rendering…");
            }
            line.push_str(&format!(
                " · {:.0} ms · cache {} page(s) {:.1}/{:.0} MiB",
                stats.last_render_ms,
                stats.cache_entries,
                mib(stats.cache_bytes),
                mib(stats.cache_budget),
            ));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(line);
            let live = ui.label(self.announcement.as_str());
            ui.ctx().accesskit_node_builder(live.id, |node| node.set_live(egui::accesskit::Live::Polite));
        });
    }
}

/// Extract the document ID from any event variant.
fn event_doc(event: &Event) -> DocId {
    match event {
        Event::Opened { doc, .. }
        | Event::OpenFailed { doc, .. }
        | Event::Rendered { doc, .. }
        | Event::RenderFailed { doc, .. }
        | Event::WorkerGone { doc } => *doc,
    }
}

/// Accessible label for a rendered page image.
fn current_page_accessible_label(doc_label: &str, page: usize, page_count: usize) -> String {
    format!("Page {} of {}: rendered preview image of {}. Document text is not available in this preview.", page + 1, page_count, doc_label,)
}

/// Shows an error or state detail followed by the standard PREVIEW_FALLBACK notice.
fn show_fallback_notice(ui: &mut egui::Ui, detail: Option<&str>) {
    ui.add_space(MARGIN);
    if let Some(msg) = detail {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            Text::new(msg.to_owned()).shade(Shade::Muted).show(ui);
        });
        let tokens = Env::of(ui).tokens.clone();
        ui.add_space(tokens.space.gap.item);
    }
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        Notice::new(craft_theme::variant::Tone::Info, crate::ui::text::PREVIEW_FALLBACK).show(ui);
    });
}
