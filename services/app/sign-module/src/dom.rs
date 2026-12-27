//! The browser half: wires the `/app/sign` page to [`crate::render`] and [`crate::placement`].
//!
//! A dedicated worker keeps the parsed document open between page flips (`PageCache`)
//! and stores up to 4 rendered pages in an LRU cache. The page only paints returned pixels.
//!
//! Fields are DOM overlay elements in `sign-overlay`, each with a `data-field-id` attribute
//! that maps to the in-memory [`PlacedField`] vec. A single delegated click listener on the
//! overlay handles both "click to place" and "click to select" — no per-element listeners needed.
//!
//! The recipient list uses one delegated listener on `#sign-recip-list` that reads
//! `data-action` and `data-idx` from the clicked button — no closure is created per rebuild.
//!
//! Coordinates are page percentages matching Signing's canonical package shape.

mod workspace;

use crate::placement::{FieldKind, PlacedField, STEP_NORMAL, STEP_SHIFT, pointer_delta_percent};
use crate::recipient::{self, MAX_RECIPIENTS, RecipError};
use crate::render::{self, RenderError};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen::{Clamped, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    CanvasRenderingContext2d, Document, Element, Event, EventTarget, HtmlButtonElement, HtmlCanvasElement, HtmlElement, HtmlInputElement,
    HtmlSelectElement, ImageData, KeyboardEvent, MouseEvent, PointerEvent,
};

#[wasm_bindgen(js_namespace = signWorker)]
extern "C" {
    #[wasm_bindgen(js_name = open)]
    fn worker_open_request(bytes: &js_sys::Uint8Array) -> js_sys::Promise;
    #[wasm_bindgen(js_name = render)]
    fn worker_render_request(index: usize, width_px: u32) -> js_sys::Promise;
    #[wasm_bindgen(js_name = reset)]
    fn worker_reset_request();
}

// ── Recipients ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
struct Recipient {
    name: String,
    email: String,
}

// ── Shared state ──────────────────────────────────────────────────────────────

struct Open {
    index: usize,
    page_count: usize,
    bytes: std::sync::Arc<Vec<u8>>,
}

struct State {
    recipients: Vec<Recipient>,
    fields: Vec<PlacedField>,
    selected: Option<usize>,
    next_kind: FieldKind,
    next_recipient: usize,
    signing_order: SigningOrder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SigningOrder {
    Parallel,
    Sequential,
}

impl State {
    fn new() -> Self {
        Self {
            recipients: Vec::new(),
            fields: Vec::new(),
            selected: None,
            next_kind: FieldKind::Signature,
            next_recipient: 0,
            signing_order: SigningOrder::Parallel,
        }
    }
}

// ── Page elements ─────────────────────────────────────────────────────────────

struct Page {
    needs_js: HtmlElement,
    workspace: HtmlElement,
    file: HtmlInputElement,
    viewer: HtmlElement,
    canvas: HtmlCanvasElement,
    overlay: HtmlElement,
    prev: HtmlButtonElement,
    next: HtmlButtonElement,
    page_label: HtmlElement,
    page_numbers: HtmlElement,
    thumbnails: HtmlElement,
    page_list: HtmlElement,
    thumb_label: HtmlElement,
    thumb_prev: HtmlButtonElement,
    thumb_next: HtmlButtonElement,
    status: HtmlElement,
    // Package metadata (title and message are read on package export, not during placement).
    pkg_order: HtmlSelectElement,
    // Recipients.
    recip_name: HtmlInputElement,
    recip_email: HtmlInputElement,
    recip_open: HtmlButtonElement,
    recip_form: HtmlElement,
    recip_add: HtmlButtonElement,
    recip_cancel: HtmlButtonElement,
    recip_list: HtmlElement,
    recip_error: HtmlElement,
    // Field controls: `field_recip` and `field_add` make new fields; the rest change the selected one.
    field_recip: HtmlSelectElement,
    field_add: HtmlElement,
    selected: HtmlElement,
    field_kind: HtmlSelectElement,
    selected_recip: HtmlSelectElement,
    field_delete: HtmlButtonElement,
    doc: Document,
    open: RefCell<Option<Open>>,
    /// The open PDF and its fields while a chosen file is opened to replace them.
    kept: RefCell<Option<(Open, Vec<PlacedField>)>>,
    state: RefCell<State>,
    /// Incremented each time `show()` starts; lets a concurrent show() detect staleness.
    render_gen: Cell<u32>,
    signed_out: Cell<bool>,
    /// Pointer drag in progress on a placed field.
    drag: Cell<Option<Drag>>,
    /// Set after a drag that moved; swallows the click the browser fires on release.
    suppress_click: Cell<bool>,
}

/// A pointer drag on a placed field: which field, and where the pointer was last seen.
#[derive(Clone, Copy)]
struct Drag {
    field_id: usize,
    pointer_id: i32,
    last_x: i32,
    last_y: i32,
    moved: bool,
}

/// Pointer travel (px) before a press counts as a drag rather than a click.
const DRAG_THRESHOLD_PX: i32 = 3;

fn by<T: JsCast>(doc: &Document, id: &str) -> Option<T> {
    doc.get_element_by_id(id)?.dyn_into::<T>().ok()
}

fn listen(target: &EventTarget, event: &str, f: impl FnMut(Event) + 'static) -> Result<(), JsValue> {
    let cb = Closure::<dyn FnMut(Event)>::new(f);
    target.add_event_listener_with_callback(event, cb.as_ref().unchecked_ref())?;
    cb.forget();
    Ok(())
}

/// The page index of the page button that a delegated click hit.
fn clicked_page(event: &Event) -> Option<usize> {
    let target = event.target()?.dyn_into::<Element>().ok()?;
    target.closest("button[data-page]").ok()??.get_attribute("data-page")?.parse().ok()
}

fn listen_key(target: &EventTarget, event: &str, f: impl FnMut(KeyboardEvent) + 'static) -> Result<(), JsValue> {
    let cb = Closure::<dyn FnMut(KeyboardEvent)>::new(f);
    target.add_event_listener_with_callback(event, cb.as_ref().unchecked_ref())?;
    cb.forget();
    Ok(())
}

fn listen_pointer(target: &EventTarget, event: &str, f: impl FnMut(PointerEvent) + 'static) -> Result<(), JsValue> {
    let cb = Closure::<dyn FnMut(PointerEvent)>::new(f);
    target.add_event_listener_with_callback(event, cb.as_ref().unchecked_ref())?;
    cb.forget();
    Ok(())
}

fn listen_mouse(target: &EventTarget, event: &str, f: impl FnMut(MouseEvent) + 'static) -> Result<(), JsValue> {
    let cb = Closure::<dyn FnMut(MouseEvent)>::new(f);
    target.add_event_listener_with_callback(event, cb.as_ref().unchecked_ref())?;
    cb.forget();
    Ok(())
}

async fn yield_once() {
    let _ = JsFuture::from(js_sys::Promise::resolve(&JsValue::UNDEFINED)).await;
}

fn worker_error(value: &JsValue) -> RenderError {
    match js_sys::Reflect::get(value, &JsValue::from_str("error")).ok().and_then(|value| value.as_string()).as_deref() {
        Some("Encrypted") => RenderError::Encrypted,
        Some("TooLarge") => RenderError::TooLarge,
        Some("NoPages") => RenderError::NoPages,
        Some("InvalidPage") => RenderError::InvalidPage,
        Some("PageOutOfRange") => RenderError::PageOutOfRange,
        Some("PageTooLarge") => RenderError::PageTooLarge,
        Some("Backend") => RenderError::Backend,
        _ => RenderError::Unreadable,
    }
}

fn worker_number(value: &JsValue, name: &str) -> Result<f64, RenderError> {
    js_sys::Reflect::get(value, &JsValue::from_str(name)).ok().and_then(|value| value.as_f64()).ok_or(RenderError::Backend)
}

pub(super) async fn worker_open(bytes: js_sys::Uint8Array) -> Result<usize, RenderError> {
    let value = JsFuture::from(worker_open_request(&bytes)).await.map_err(|_| RenderError::Backend)?;
    if js_sys::Reflect::get(&value, &JsValue::from_str("ok")).ok().and_then(|value| value.as_bool()) != Some(true) {
        return Err(worker_error(&value));
    }
    let page_count = worker_number(&value, "page_count")?;
    if !page_count.is_finite() || page_count < 1.0 || page_count > usize::MAX as f64 {
        return Err(RenderError::Backend);
    }
    Ok(page_count as usize)
}

pub(super) fn worker_reset() {
    worker_reset_request();
}

async fn worker_render(index: usize, width_px: u32) -> Result<render::Page, RenderError> {
    let value = JsFuture::from(worker_render_request(index, width_px)).await.map_err(|_| RenderError::Backend)?;
    if js_sys::Reflect::get(&value, &JsValue::from_str("ok")).ok().and_then(|value| value.as_bool()) != Some(true) {
        return Err(worker_error(&value));
    }
    let rgba = js_sys::Reflect::get(&value, &JsValue::from_str("rgba"))
        .ok()
        .map(|value| js_sys::Uint8Array::new(&value).to_vec())
        .ok_or(RenderError::Backend)?;
    let width = worker_number(&value, "width")?;
    let height = worker_number(&value, "height")?;
    let width_pt = worker_number(&value, "width_pt")?;
    let height_pt = worker_number(&value, "height_pt")?;
    if !width.is_finite()
        || !height.is_finite()
        || width < 1.0
        || height < 1.0
        || width > u32::MAX as f64
        || height > u32::MAX as f64
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err(RenderError::Backend);
    }
    Ok(render::Page { width: width as u32, height: height as u32, rgba, width_pt: width_pt as f32, height_pt: height_pt as f32 })
}

/// Set an element's position/size via CSSOM (not `setAttribute("style",…)`) so the
/// `style-src 'self'` CSP is never triggered. Only called with simple numeric values.
fn set_field_style(el: &HtmlElement, x: f64, y: f64, w: f64, h: f64) {
    let s = el.style();
    let _ = s.set_property("position", "absolute");
    let _ = s.set_property("left", &format!("{x:.2}%"));
    let _ = s.set_property("top", &format!("{y:.2}%"));
    let _ = s.set_property("width", &format!("{w:.2}%"));
    let _ = s.set_property("height", &format!("{h:.2}%"));
    let _ = s.set_property("box-sizing", "border-box");
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let Some(page) = Page::load() else {
        return Ok(());
    };
    let page = Rc::new(page);
    workspace::start(page.clone())?;
    page.needs_js.set_hidden(true);
    page.workspace.set_hidden(false);

    // Page navigation.
    let p = page.clone();
    listen(&page.prev, "click", move |_| p.step(-1))?;
    let p = page.clone();
    listen(&page.next, "click", move |_| p.step(1))?;
    let p = page.clone();
    listen(&page.thumb_prev, "click", move |_| p.step(-1))?;
    let p = page.clone();
    listen(&page.thumb_next, "click", move |_| p.step(1))?;
    let p = page.clone();
    listen(&page.page_list, "click", move |event| {
        if let Some(index) = clicked_page(&event) {
            p.select_page(index);
        }
    })?;

    // Page-number buttons in the viewer toolbar (delegated).
    let p = page.clone();
    listen(&page.page_numbers, "click", move |event| {
        if let Some(index) = clicked_page(&event) {
            p.select_page(index);
        }
    })?;

    // Signing order selector.
    let p = page.clone();
    listen(&page.pkg_order, "change", move |_| {
        let v = p.pkg_order.value();
        p.state.borrow_mut().signing_order = if v == "sequential" { SigningOrder::Sequential } else { SigningOrder::Parallel };
        // The buttons that change the order show only when the order matters.
        p.rebuild_recip_list();
    })?;

    // Recipients: single delegated listener on the list.  Each button carries
    // `data-action` ("up" | "down" | "remove") and `data-idx` (recipient index).
    // No closure is created per rebuild.
    {
        let p = page.clone();
        listen(&page.recip_open, "click", move |_| p.open_recip_form())?;
        let p = page.clone();
        listen(&page.recip_add, "click", move |_| p.add_recipient())?;
        let p = page.clone();
        listen_key(&page.recip_form, "keydown", move |e| {
            let in_field = e.target().is_some_and(|t| t.has_type::<HtmlInputElement>());
            if e.key() == "Enter" && in_field {
                e.prevent_default();
                p.add_recipient();
            }
        })?;
        let p = page.clone();
        listen(&page.recip_cancel, "click", move |_| {
            p.close_recip_form();
            let _ = p.recip_open.focus();
        })?;
    }
    {
        let p = page.clone();
        listen(&page.recip_list, "click", move |e| {
            let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|el| el.closest("button[data-action]").ok()).flatten()
            else {
                return;
            };
            let action = el.get_attribute("data-action").unwrap_or_default();
            let idx: usize = el.get_attribute("data-idx").and_then(|s| s.parse().ok()).unwrap_or(0);
            match action.as_str() {
                "up" => p.move_recipient_up(idx),
                "down" => p.move_recipient_down(idx),
                "remove" => p.remove_recipient(idx),
                _ => {}
            }
        })?;
    }

    // Add field (keyboard / button path): one button for each kind.
    let p = page.clone();
    listen(&page.field_add, "click", move |e| {
        let button = e.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|el| el.closest("button[data-kind]").ok()).flatten();
        let Some(kind) = button.and_then(|b| b.get_attribute("data-kind")) else { return };
        p.state.borrow_mut().next_kind = FieldKind::from_value(&kind);
        p.place_field(50.0, 50.0);
    })?;

    // Delete selected field.
    let p = page.clone();
    listen(&page.field_delete, "click", move |_| p.delete_selected())?;

    // Overlay: delegated click — place or select.
    let p = page.clone();
    listen_mouse(&page.overlay, "click", move |e| {
        if !workspace::editor_enabled(&p.doc) {
            return;
        }
        // The click that ends a drag must neither select nor place anything.
        if p.suppress_click.replace(false) {
            return;
        }
        let target: Element = match e.target().and_then(|t| t.dyn_into().ok()) {
            Some(el) => el,
            None => return,
        };
        if let Some(id) = target.get_attribute("data-field-id").and_then(|s| s.parse::<usize>().ok()) {
            p.select_field(id);
            return;
        }
        // Otherwise place a new field at the pointer position.
        p.add_field_at_pointer(&e);
    })?;

    // Overlay: drag a placed field with a mouse, pen or finger. Keyboard moves stay the
    // accessible path; pointer capture keeps the drag on the field if the pointer outruns it.
    let p = page.clone();
    listen_pointer(&page.overlay, "pointerdown", move |e| p.drag_start(&e))?;
    let p = page.clone();
    listen_pointer(&page.overlay, "pointermove", move |e| p.drag_move(&e))?;
    let p = page.clone();
    listen_pointer(&page.overlay, "pointerup", move |e| p.drag_end(&e))?;
    let p = page.clone();
    listen_pointer(&page.overlay, "pointercancel", move |e| p.drag_end(&e))?;

    // Overlay keyboard.
    let p = page.clone();
    listen_key(&page.overlay, "keydown", move |e| {
        if workspace::editor_enabled(&p.doc) {
            p.overlay_keydown(&e);
        }
    })?;

    // The kind and the recipient of the selected field.
    let p = page.clone();
    listen(&page.field_kind, "change", move |_| {
        let kind = FieldKind::from_value(&p.field_kind.value());
        p.change_selected(|f| f.kind = kind);
    })?;
    let p = page.clone();
    listen(&page.selected_recip, "change", move |_| {
        let Ok(i) = p.selected_recip.value().parse::<usize>() else { return };
        p.change_selected(|f| f.recipient = i);
        p.rebuild_recip_list();
    })?;

    // The recipient of new fields.
    let p = page.clone();
    listen(&page.field_recip, "change", move |_| {
        if let Ok(i) = p.field_recip.value().parse::<usize>() {
            p.state.borrow_mut().next_recipient = i;
        }
    })?;

    Ok(())
}

impl Page {
    fn load() -> Option<Self> {
        let doc = web_sys::window()?.document()?;
        Some(Self {
            needs_js: by(&doc, "sign-needs-js")?,
            workspace: by(&doc, "sign-workspace")?,
            file: by(&doc, "sign-file")?,
            viewer: by(&doc, "sign-viewer")?,
            canvas: by(&doc, "sign-page")?,
            overlay: by(&doc, "sign-overlay")?,
            prev: by(&doc, "sign-prev")?,
            next: by(&doc, "sign-next")?,
            page_label: by(&doc, "sign-page-label")?,
            page_numbers: by(&doc, "sign-page-numbers")?,
            thumbnails: by(&doc, "sign-thumbnails")?,
            page_list: by(&doc, "sign-page-list")?,
            thumb_label: by(&doc, "sign-thumb-label")?,
            thumb_prev: by(&doc, "sign-thumb-prev")?,
            thumb_next: by(&doc, "sign-thumb-next")?,
            status: by(&doc, "sign-status")?,
            pkg_order: by(&doc, "sign-pkg-order")?,
            recip_name: by(&doc, "sign-recip-name")?,
            recip_email: by(&doc, "sign-recip-email")?,
            recip_open: by(&doc, "sign-recip-open")?,
            recip_form: by(&doc, "sign-recip-form")?,
            recip_add: by(&doc, "sign-recip-add")?,
            recip_cancel: by(&doc, "sign-recip-cancel")?,
            recip_list: by(&doc, "sign-recip-list")?,
            recip_error: by(&doc, "sign-recip-error")?,
            field_kind: by(&doc, "sign-field-kind")?,
            field_recip: by(&doc, "sign-field-recip")?,
            field_add: by(&doc, "sign-field-add")?,
            selected: by(&doc, "sign-selected")?,
            selected_recip: by(&doc, "sign-selected-recip")?,
            field_delete: by(&doc, "sign-field-delete")?,
            open: RefCell::new(None),
            kept: RefCell::new(None),
            state: RefCell::new(State::new()),
            render_gen: Cell::new(0),
            signed_out: Cell::new(false),
            drag: Cell::new(None),
            suppress_click: Cell::new(false),
            doc,
        })
    }

    fn say(&self, text: &str) {
        let text = if self.signed_out.get() {
            "You are signed out. Sign is locked and unsaved changes were cleared. Sign in again to recover saved drafts and check any send status."
        } else {
            text
        };
        self.status.set_text_content(Some(text));
    }

    // ── File choose ───────────────────────────────────────────────────────────

    /// The newly chosen file, if it is to replace the open PDF. Placed fields belong to the open
    /// PDF and go with it, so ask first. In every other case the open PDF stays.
    fn accept_choice(&self) -> Option<web_sys::File> {
        let file = self.file.files().and_then(|f| f.get(0))?;
        if file.size() > render::MAX_PDF_BYTES as f64 {
            self.not_replaced(&RenderError::TooLarge.to_string());
            return None;
        }
        let question = match self.state.borrow().fields.len() {
            0 => return Some(file),
            1 => "Replacing the PDF removes the field you placed. Replace it?".to_owned(),
            n => format!("Replacing the PDF removes the {n} fields you placed. Replace it?"),
        };
        if web_sys::window().and_then(|w| w.confirm_with_message(&question).ok()).unwrap_or(false) {
            return Some(file);
        }
        self.file.set_value("");
        self.say("The PDF was not replaced.");
        None
    }

    fn not_replaced(&self, reason: &str) {
        self.outcome("failed");
        self.file.set_value("");
        if self.open.borrow().is_some() {
            self.say(&format!("{reason} The PDF you had open was not replaced."));
        } else {
            self.say(reason);
        }
    }

    async fn choose(&self, file: web_sys::File) {
        let token = self.render_gen.get().wrapping_add(1);
        self.render_gen.set(token);
        // The worker holds one document. Keep the open one here until the new one opens. A newer
        // choice that supersedes this one finds it still kept.
        if let Some(open) = self.open.borrow_mut().take() {
            let fields = std::mem::take(&mut self.state.borrow_mut().fields);
            *self.kept.borrow_mut() = Some((open, fields));
        }
        self.state.borrow_mut().selected = None;
        // Field counts on the recipient cards drop to zero with the fields.
        self.rebuild_recip_list();
        self.clear_overlay();
        self.viewer.set_hidden(true);
        let _ = self.viewer.remove_attribute("data-outcome");
        self.clear_thumbnail();
        self.sync_selected();
        self.say("Opening the PDF\u{2026}");
        let read = JsFuture::from(file.array_buffer()).await;
        // A newer choose() (or file change) started while reading: discard this result.
        if self.render_gen.get() != token {
            return;
        }
        let Ok(buffer) = read else { return self.restore_kept(RenderError::Unreadable).await };
        let bytes = std::sync::Arc::new(js_sys::Uint8Array::new(&buffer).to_vec());
        yield_once().await;
        if self.render_gen.get() != token {
            return;
        }
        let opened = worker_open(js_sys::Uint8Array::new(&buffer)).await;
        if self.render_gen.get() != token {
            return;
        }
        match opened {
            Ok(pages) => {
                *self.kept.borrow_mut() = None;
                *self.open.borrow_mut() = Some(Open { index: 0, page_count: pages, bytes });
                self.default_title(&file.name());
                self.show().await;
            }
            Err(e) => self.restore_kept(e).await,
        }
    }

    /// Puts back the PDF and fields that the chosen file did not replace.
    async fn restore_kept(&self, error: RenderError) {
        let token = self.render_gen.get();
        let kept = self.kept.borrow().as_ref().map(|(open, _)| open.bytes.clone());
        if let Some(bytes) = kept {
            let reopened = worker_open(js_sys::Uint8Array::from(bytes.as_slice())).await;
            if self.render_gen.get() != token {
                return;
            }
            let kept = self.kept.borrow_mut().take();
            if let (Ok(_), Some((open, fields))) = (reopened, kept) {
                *self.open.borrow_mut() = Some(open);
                self.state.borrow_mut().fields = fields;
                self.rebuild_recip_list();
                self.rebuild_overlay();
                self.show().await;
            }
        }
        self.not_replaced(&error.to_string());
    }

    /// Marks each render attempt on `#sign-viewer` as `painted` or `failed`, so the
    /// shell can act on the first outcome after a file change.
    fn outcome(&self, value: &str) {
        let _ = self.viewer.set_attribute("data-outcome", value);
    }

    /// An empty title takes the PDF file name. The bubbling `input` event lets the
    /// workspace mark the draft edited and the shell update the task title.
    fn default_title(&self, name: &str) {
        let Some(title) = by::<HtmlInputElement>(&self.doc, "sign-pkg-title") else { return };
        if !title.value().trim().is_empty() {
            return;
        }
        title.set_value(&name.chars().take(crate::package::MAX_TITLE_CHARS).collect::<String>());
        let init = web_sys::EventInit::new();
        init.set_bubbles(true);
        if let Ok(event) = Event::new_with_event_init_dict("input", &init) {
            let _ = title.dispatch_event(&event);
        }
    }

    // ── Page navigation ───────────────────────────────────────────────────────

    fn step(self: &Rc<Self>, delta: isize) {
        let next = {
            let open = self.open.borrow();
            let Some(o) = open.as_ref() else { return };
            o.index.saturating_add_signed(delta)
        };
        self.select_page(next);
    }

    // Shared navigation path for adjacent controls and a direct page selection.
    fn select_page(self: &Rc<Self>, index: usize) {
        {
            let mut open = self.open.borrow_mut();
            let Some(o) = open.as_mut() else { return };
            if index >= o.page_count || index == o.index {
                return;
            }
            o.index = index;
        }
        self.render_gen.set(self.render_gen.get().wrapping_add(1));
        self.state.borrow_mut().selected = None;
        self.sync_selected();
        self.rebuild_overlay();
        let p = self.clone();
        spawn_local(async move { p.show().await });
    }

    // ── Render ────────────────────────────────────────────────────────────────

    async fn show(&self) {
        // Bump the generation so a concurrent show() that is still awaiting will bail.
        let token = self.render_gen.get().wrapping_add(1);
        self.render_gen.set(token);

        self.viewer.set_hidden(false);
        yield_once().await;

        // A newer show() or a new file superseded this one while it waited: paint and say nothing.
        if self.render_gen.get() != token {
            return;
        }

        let (index, page_count, width_px) = {
            let open = self.open.borrow();
            let Some(o) = open.as_ref() else { return };
            let ratio = web_sys::window().map_or(1.0, |w| w.device_pixel_ratio()).clamp(1.0, 3.0);
            let css_w = self.viewer.client_width().max(320) as f64;
            (o.index, o.page_count, (css_w * ratio) as u32)
        };
        let result = worker_render(index, width_px).await;
        if self.render_gen.get() != token {
            return;
        }

        match result {
            Ok(page) => {
                if self.render_gen.get() != token {
                    return;
                }
                let painted = self.paint(&page);
                if painted.is_err() {
                    return self.page_failed(index, page_count, "This page could not be shown.");
                }
                let text = format!("Page {} of {}", index + 1, page_count);
                self.page_label.set_text_content(Some(&text));
                let _ = self.canvas.set_attribute("aria-label", &text);
                self.outcome("painted");
                let focused = self.doc.active_element().map(|element| element.id());
                self.prev.set_disabled(index == 0);
                self.next.set_disabled(index + 1 >= page_count);
                self.update_thumbnail(index, page_count, true);
                self.update_page_numbers(index, page_count);
                // Disabling the focused navigation button otherwise drops keyboard focus.
                // Do not move focus when the user has already moved elsewhere.
                match focused.as_deref() {
                    Some("sign-prev") if index == 0 && page_count > 1 => {
                        let _ = self.next.focus();
                    }
                    Some("sign-next") if index + 1 == page_count && page_count > 1 => {
                        let _ = self.prev.focus();
                    }
                    Some("sign-thumb-prev") if index == 0 && page_count > 1 && !self.thumbnails.hidden() => {
                        let _ = self.thumb_next.focus();
                    }
                    Some("sign-thumb-next") if index + 1 == page_count && page_count > 1 && !self.thumbnails.hidden() => {
                        let _ = self.thumb_prev.focus();
                    }
                    _ => {}
                }
                self.say(&text);
            }
            Err(e) => self.page_failed(index, page_count, &e.to_string()),
        }
    }

    fn page_failed(&self, index: usize, page_count: usize, error: &str) {
        let focus = self.doc.active_element();
        let in_viewer = focus.as_ref().is_some_and(|e| self.viewer.contains(Some(e)));
        self.viewer.set_hidden(true);
        self.outcome("failed");
        self.page_label.set_text_content(None);
        let _ = self.canvas.remove_attribute("aria-label");
        self.update_thumbnail(index, page_count, false);
        // Hidden or disabled controls cannot retain focus. Never steal unrelated focus.
        let focused_id = focus.as_ref().map(|e| e.id());
        if (in_viewer
            || (focused_id.as_deref() == Some("sign-thumb-prev") && index == 0)
            || (focused_id.as_deref() == Some("sign-thumb-next") && index + 1 == page_count))
            && let Ok(Some(button)) = self.page_list.query_selector(&format!("button[data-page=\"{index}\"]"))
            && let Ok(button) = button.dyn_into::<HtmlElement>()
        {
            let _ = button.focus();
        }
        self.say(error);
    }

    fn clear_thumbnail(&self) {
        self.thumbnails.set_hidden(true);
        self.page_list.set_inner_html("");
        self.thumb_label.set_text_content(None);
    }

    /// Returns the (start, end) window of page indices to show (5-page max).
    fn page_window(index: usize, page_count: usize) -> (usize, usize) {
        let start = index.saturating_sub(2).min(page_count.saturating_sub(5));
        let end = start.saturating_add(5).min(page_count);
        (start, end)
    }

    /// Rebuild the toolbar page buttons for the same window as the thumbnails.
    /// Focus stays on the same page's button when one had focus.
    fn update_page_numbers(&self, index: usize, page_count: usize) {
        let focused = self.doc.active_element().filter(|e| self.page_numbers.contains(Some(e))).and_then(|e| e.get_attribute("data-page"));
        let (start, end) = Self::page_window(index, page_count);
        let mut html = String::new();
        for page in start..end {
            let pressed = if page == index { "true" } else { "false" };
            html.push_str(&format!(
                "<button type=\"button\" data-page=\"{page}\" aria-pressed=\"{pressed}\"><span class=\"visually-hidden\">Page </span>{}</button>",
                page + 1
            ));
        }
        self.page_numbers.set_inner_html(&html);
        if let Some(focused) = focused
            && let Ok(Some(button)) = self.page_numbers.query_selector(&format!("button[data-page=\"{focused}\"]"))
            && let Ok(button) = button.dyn_into::<HtmlElement>()
        {
            let _ = button.focus();
        }
    }

    fn update_thumbnail(&self, index: usize, page_count: usize, painted: bool) {
        let (start, end) = Self::page_window(index, page_count);
        let key = format!("{start}:{end}");
        if self.page_list.get_attribute("data-window").as_deref() != Some(&key) || self.page_list.child_element_count() == 0 {
            let focused = self.doc.active_element().filter(|e| self.page_list.contains(Some(e))).and_then(|e| e.get_attribute("data-page"));
            let mut html = String::new();
            for page in start..end {
                html.push_str(&format!("<button type=\"button\" data-page=\"{page}\" aria-pressed=\"false\"><canvas aria-hidden=\"true\" width=\"0\" height=\"0\"></canvas>Page {}<small>Select page to show thumbnail</small></button>", page + 1));
            }
            self.page_list.set_inner_html(&html);
            let _ = self.page_list.set_attribute("data-window", &key);
            if let Some(focused) = focused
                && let Ok(Some(button)) = self.page_list.query_selector(&format!("button[data-page=\"{focused}\"]"))
                && let Ok(button) = button.dyn_into::<HtmlElement>()
            {
                let _ = button.focus();
            }
        }
        for page in start..end {
            if let Ok(Some(button)) = self.page_list.query_selector(&format!("button[data-page=\"{page}\"]")) {
                let _ = button.set_attribute("aria-pressed", if page == index { "true" } else { "false" });
                if let Ok(Some(canvas)) = button.query_selector("canvas") {
                    if page == index {
                        let _ = canvas.set_attribute("id", "sign-thumbnail");
                    } else {
                        let _ = canvas.remove_attribute("id");
                    }
                }
            }
        }
        self.thumb_label.set_text_content(Some(&format!("Page {} of {}", index + 1, page_count)));
        self.thumb_prev.set_text_content(Some(&format!("Page {}", index)));
        self.thumb_prev.set_disabled(index == 0);
        self.thumb_next.set_text_content(Some(&format!("Page {}", index + 2)));
        self.thumb_next.set_disabled(index + 1 >= page_count);
        self.thumbnails.set_hidden(false);
        // Copy the already-painted current page at thumbnail resolution.
        if painted && let Some(canvas) = by::<HtmlCanvasElement>(&self.doc, "sign-thumbnail") {
            let source_w = u64::from(self.canvas.width().max(1));
            let source_h = u64::from(self.canvas.height().max(1));
            let scale = (120.0 / source_w as f64).min(240.0 / source_h as f64);
            let width = (source_w as f64 * scale).floor().max(1.0) as u32;
            let height = (source_h as f64 * scale).floor().max(1.0) as u32;
            canvas.set_width(width);
            canvas.set_height(height);
            let ok =
                canvas.get_context("2d").ok().flatten().and_then(|c| c.dyn_into::<CanvasRenderingContext2d>().ok()).is_some_and(|c| {
                    c.draw_image_with_html_canvas_element_and_dw_and_dh(&self.canvas, 0.0, 0.0, width as f64, height as f64).is_ok()
                });
            self.thumbnail_result(index, ok);
        } else if !painted {
            self.thumbnail_result(index, false);
        }
    }

    fn thumbnail_result(&self, index: usize, ok: bool) {
        if let Ok(Some(button)) = self.page_list.query_selector(&format!("button[data-page=\"{index}\"]")) {
            let _ = button.set_attribute("data-rendered", if ok { "yes" } else { "failed" });
            if let Ok(Some(label)) = button.query_selector("small") {
                label.set_text_content(Some(if ok { "Thumbnail" } else { "Thumbnail unavailable" }));
            }
            if !ok
                && let Ok(Some(canvas)) = button.query_selector("canvas")
                && let Ok(canvas) = canvas.dyn_into::<HtmlCanvasElement>()
            {
                canvas.set_width(0);
                canvas.set_height(0);
            }
        }
    }

    fn paint(&self, page: &render::Page) -> Result<(), JsValue> {
        self.canvas.set_width(page.width);
        self.canvas.set_height(page.height);
        let ctx: CanvasRenderingContext2d = self.canvas.get_context("2d")?.ok_or(JsValue::NULL)?.dyn_into()?;
        let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&page.rgba), page.width, page.height)?;
        ctx.put_image_data(&data, 0.0, 0.0)
    }

    // ── Recipients ────────────────────────────────────────────────────────────

    /// Show `err` in the visible error paragraph, tie it to the bad input, announce it and
    /// keep focus in that input.
    fn set_recip_error(&self, err: &RecipError) {
        let (bad, ok) = if err.is_name() { (&self.recip_name, &self.recip_email) } else { (&self.recip_email, &self.recip_name) };
        self.clear_recip_errors();
        let _ = bad.set_attribute("aria-invalid", "true");
        let _ = bad.set_attribute("aria-describedby", "sign-recip-error");
        let _ = ok.set_attribute("aria-invalid", "false");
        self.recip_error.set_text_content(Some(err.message()));
        self.recip_error.set_hidden(false);
        self.say(err.message());
        let _ = bad.focus();
    }

    fn clear_recip_errors(&self) {
        for input in [&self.recip_name, &self.recip_email] {
            let _ = input.set_attribute("aria-invalid", "false");
            let _ = input.remove_attribute("aria-describedby");
        }
        self.recip_error.set_text_content(None);
        self.recip_error.set_hidden(true);
    }

    fn open_recip_form(&self) {
        self.recip_form.set_hidden(false);
        self.recip_open.set_hidden(true);
        let _ = self.recip_name.focus();
    }

    /// Clears the form and puts **Add recipient** back in its place.
    fn close_recip_form(&self) {
        self.recip_name.set_value("");
        self.recip_email.set_value("");
        self.clear_recip_errors();
        self.recip_form.set_hidden(true);
        self.recip_open.set_hidden(false);
    }

    fn add_recipient(&self) {
        if self.state.borrow().recipients.len() >= MAX_RECIPIENTS {
            self.say(&format!("Maximum {MAX_RECIPIENTS} recipients."));
            return;
        }
        let name = self.recip_name.value().trim().to_owned();
        let email = self.recip_email.value().trim().to_owned();
        let result = {
            let st = self.state.borrow();
            recipient::validate(&name, &email, st.recipients.iter().map(|r| r.email.as_str()))
        };
        if let Err(e) = result {
            self.set_recip_error(&e);
            return;
        }
        self.state.borrow_mut().recipients.push(Recipient { name: name.clone(), email: email.clone() });
        self.close_recip_form();
        let _ = self.recip_open.focus();
        self.rebuild_recip_list();
        self.rebuild_field_recip_options();
        self.say(&format!("Added recipient: {name} \u{2039}{email}\u{203a}"));
    }

    fn remove_recipient(&self, idx: usize) {
        let (n, removed_name) = {
            let st = self.state.borrow();
            let n = st.recipients.len();
            if idx >= n {
                return;
            }
            (n, st.recipients[idx].name.clone())
        };
        {
            let mut st = self.state.borrow_mut();
            if n == 1 {
                st.fields.clear();
            } else {
                for f in &mut st.fields {
                    if f.recipient == idx {
                        f.recipient = 0;
                    } else if f.recipient > idx {
                        f.recipient -= 1;
                    }
                }
            }
            st.recipients.remove(idx);
            let new_len = st.recipients.len();
            if new_len == 0 {
                st.next_recipient = 0;
            } else if st.next_recipient >= new_len {
                st.next_recipient = new_len - 1;
            }
            st.selected = None;
        }
        self.clear_overlay();
        self.rebuild_overlay();
        self.rebuild_recip_list();
        self.rebuild_field_recip_options();
        self.sync_selected();
        self.say(&format!("Removed recipient: {removed_name}"));
        self.focus_remaining_recip(idx);
    }

    fn move_recipient_up(&self, idx: usize) {
        if idx == 0 {
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            st.recipients.swap(idx - 1, idx);
            for f in &mut st.fields {
                if f.recipient == idx {
                    f.recipient = idx - 1;
                } else if f.recipient == idx - 1 {
                    f.recipient = idx;
                }
            }
            if st.next_recipient == idx {
                st.next_recipient = idx - 1;
            } else if st.next_recipient == idx - 1 {
                st.next_recipient = idx;
            }
        }
        self.rebuild_recip_list();
        self.rebuild_field_recip_options();
        let new_pos = idx - 1;
        // After moving up, focus the "Move up" button at the new position (or "Move down" if now at top).
        let action = if new_pos > 0 { "up" } else { "down" };
        self.focus_recip_button(new_pos, action);
        self.say(&format!("Recipient moved to position {}.", new_pos + 1));
    }

    fn move_recipient_down(&self, idx: usize) {
        let len = self.state.borrow().recipients.len();
        if idx + 1 >= len {
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            st.recipients.swap(idx, idx + 1);
            for f in &mut st.fields {
                if f.recipient == idx {
                    f.recipient = idx + 1;
                } else if f.recipient == idx + 1 {
                    f.recipient = idx;
                }
            }
            if st.next_recipient == idx {
                st.next_recipient = idx + 1;
            } else if st.next_recipient == idx + 1 {
                st.next_recipient = idx;
            }
        }
        self.rebuild_recip_list();
        self.rebuild_field_recip_options();
        let new_pos = idx + 1;
        // After moving down, focus the "Move down" button at the new position (or "Move up" if now at bottom).
        let n = self.state.borrow().recipients.len();
        let action = if new_pos + 1 < n { "down" } else { "up" };
        self.focus_recip_button(new_pos, action);
        self.say(&format!("Recipient moved to position {}.", new_pos + 1));
    }

    /// Focus a button with `data-action=action` and `data-idx=idx` in the recipient list.
    fn focus_recip_button(&self, idx: usize, action: &str) {
        // The list items are <li> children; buttons carry data-action and data-idx.
        let sel = format!("button[data-action=\"{action}\"][data-idx=\"{idx}\"]");
        if let Some(el) = self.recip_list.query_selector(&sel).ok().flatten().and_then(|el| el.dyn_into::<HtmlElement>().ok()) {
            let _ = el.focus();
        }
    }

    /// After removing the recipient at `idx`, focus the next one's remove button, else **Add recipient**.
    fn focus_remaining_recip(&self, idx: usize) {
        let n = self.state.borrow().recipients.len();
        // Try the same index (the recipient that shifted up), then the previous.
        for try_idx in [idx, idx.wrapping_sub(1)] {
            if try_idx < n {
                let sel = format!("button[data-action=\"remove\"][data-idx=\"{try_idx}\"]");
                if let Some(el) = self.recip_list.query_selector(&sel).ok().flatten().and_then(|el| el.dyn_into::<HtmlElement>().ok()) {
                    let _ = el.focus();
                    return;
                }
            }
        }
        let _ = self.recip_open.focus();
    }

    /// Rebuild `#sign-recip-list` without creating closures.
    ///
    /// Each button carries `data-action` and `data-idx`; a single delegated listener
    /// registered in `start()` handles all clicks. A button is an icon, so its name and its
    /// tooltip say "Move up: <name>" etc.
    fn rebuild_recip_list(&self) {
        self.recip_list.set_inner_html("");
        let st = self.state.borrow();
        let last = st.recipients.len().saturating_sub(1);
        let ordered = matches!(st.signing_order, SigningOrder::Sequential);
        for (i, r) in st.recipients.iter().enumerate() {
            let assigned = st.fields.iter().filter(|f| f.recipient == i).count();
            let fields = if assigned == 1 { "1 field assigned".to_owned() } else { format!("{assigned} fields assigned") };
            let _ = self.recip_row(i, r, &fields, ordered && i > 0, ordered && i < last).and_then(|li| self.recip_list.append_child(&li).map(|_| ()));
        }
    }

    fn recip_row(&self, i: usize, r: &Recipient, fields: &str, up: bool, down: bool) -> Result<Element, JsValue> {
        let add = |parent: &Element, tag: &str, class: &str, text: &str| -> Result<Element, JsValue> {
            let el = self.doc.create_element(tag)?;
            el.set_attribute("class", class)?;
            el.set_text_content(Some(text));
            parent.append_child(&el)?;
            Ok(el)
        };
        let li = self.doc.create_element("li")?;
        li.set_attribute("class", "row sign-recip-row")?;
        add(&li, "span", "avatar", &recipient::initials(&r.name))?.set_attribute("aria-hidden", "true")?;
        let text = add(&li, "span", "grow", "")?;
        add(&text, "strong", "", &r.name)?;
        add(&text, "small", "", &r.email)?;
        add(&text, "small", "", fields)?;
        let actions = add(&li, "span", "row-actions", "")?;
        for (show, action, label, path) in [
            (up, "up", "Move up", "M12 20V5M5.5 11.5 12 5l6.5 6.5"),
            (down, "down", "Move down", "M12 4v15M5.5 12.5 12 19l6.5-6.5"),
            (true, "remove", "Remove", "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5"),
        ] {
            if !show {
                continue;
            }
            let button = add(&actions, "button", "icon-button", "")?;
            let name = format!("{label}: {}", r.name);
            for (attribute, value) in
                [("type", "button"), ("data-action", action), ("data-idx", i.to_string().as_str()), ("aria-label", &name), ("title", &name)]
            {
                button.set_attribute(attribute, value)?;
            }
            // Fixed text from this program only.
            button.set_inner_html(&format!("<svg class=\"icon\" aria-hidden=\"true\" viewBox=\"0 0 24 24\"><path d=\"{path}\"></path></svg>"));
        }
        Ok(li)
    }

    /// Rebuild the options of both recipient selectors to match the current recipient list.
    fn rebuild_field_recip_options(&self) {
        let st = self.state.borrow();
        let selected = st.selected.and_then(|field_id| st.fields.get(field_id)).map_or(st.next_recipient, |field| field.recipient);
        for (select, current) in [(&self.field_recip, st.next_recipient), (&self.selected_recip, selected)] {
            select.set_inner_html("");
            for (i, r) in st.recipients.iter().enumerate() {
                let Ok(opt) = self.doc.create_element("option") else { continue };
                let _ = opt.set_attribute("value", &i.to_string());
                // Two people can have the same name. An email address is unique in a request.
                let twice = st.recipients.iter().filter(|other| other.name == r.name).count() > 1;
                opt.set_text_content(Some(&if twice { format!("{} ({})", r.name, r.email) } else { r.name.clone() }));
                if i == current {
                    let _ = opt.set_attribute("selected", "");
                }
                let _ = select.append_child(&opt);
            }
        }
    }

    // ── Field overlay ─────────────────────────────────────────────────────────

    fn add_field_at_pointer(&self, e: &MouseEvent) {
        let rect = self.overlay.get_bounding_client_rect();
        let w = rect.width();
        let h = rect.height();
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let cx = ((e.client_x() as f64 - rect.left()) / w * 100.0).clamp(0.0, 100.0);
        let cy = ((e.client_y() as f64 - rect.top()) / h * 100.0).clamp(0.0, 100.0);
        self.place_field(cx, cy);
    }

    fn drag_start(&self, e: &PointerEvent) {
        if !workspace::editor_enabled(&self.doc) || !e.is_primary() || e.button() != 0 {
            return;
        }
        let Some(target) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        let Some(field_id) = target.get_attribute("data-field-id").and_then(|s| s.parse::<usize>().ok()) else { return };
        let _ = target.set_pointer_capture(e.pointer_id());
        self.drag.set(Some(Drag { field_id, pointer_id: e.pointer_id(), last_x: e.client_x(), last_y: e.client_y(), moved: false }));
    }

    fn drag_move(&self, e: &PointerEvent) {
        let Some(mut d) = self.drag.get() else { return };
        if e.pointer_id() != d.pointer_id {
            return;
        }
        let (dx_px, dy_px) = (e.client_x() - d.last_x, e.client_y() - d.last_y);
        if !d.moved && dx_px.abs().max(dy_px.abs()) < DRAG_THRESHOLD_PX {
            return;
        }
        let rect = self.overlay.get_bounding_client_rect();
        let Some((dx, dy)) = pointer_delta_percent(f64::from(dx_px), f64::from(dy_px), rect.width(), rect.height()) else { return };
        if !d.moved {
            d.moved = true;
            self.select_field(d.field_id);
        }
        d.last_x = e.client_x();
        d.last_y = e.client_y();
        self.drag.set(Some(d));
        if let Some(f) = self.state.borrow_mut().fields.get_mut(d.field_id) {
            f.move_by(dx, dy);
        }
        self.sync_field_element(d.field_id);
    }

    fn drag_end(&self, e: &PointerEvent) {
        let Some(d) = self.drag.get() else { return };
        if e.pointer_id() != d.pointer_id {
            return;
        }
        self.drag.set(None);
        if d.moved {
            self.suppress_click.set(true);
            self.say(&self.field_announce(d.field_id));
        }
    }

    fn place_field(&self, cx: f64, cy: f64) {
        {
            let o = self.open.borrow();
            if o.is_none() {
                self.say("Open a PDF before adding fields.");
                return;
            }
        }
        {
            let st = self.state.borrow();
            if st.recipients.is_empty() {
                self.say("Add at least one recipient before placing fields.");
                return;
            }
        }
        let (page_index, kind, recipient) = {
            let o = self.open.borrow();
            let st = self.state.borrow();
            (o.as_ref().map_or(0, |o| o.index), st.next_kind.clone(), st.next_recipient.min(st.recipients.len().saturating_sub(1)))
        };
        let field = PlacedField::new(page_index, kind, recipient, cx, cy);
        let field_id = {
            let mut st = self.state.borrow_mut();
            st.fields.push(field);
            st.fields.len() - 1
        };
        self.render_field_element(field_id);
        self.rebuild_recip_list();
        self.select_field(field_id);
        let announce = self.field_announce(field_id);
        self.say(&announce);
    }

    fn field_elem_id(field_id: usize) -> String {
        format!("sf-{field_id}")
    }

    /// Create the DOM element for field `field_id` and append to overlay.
    /// Uses event delegation (no per-element listeners) to avoid closure-capture issues.
    /// Position is set through the CSSOM so the `style-src 'self'` CSP is satisfied.
    fn render_field_element(&self, field_id: usize) {
        let st = self.state.borrow();
        let Some(f) = st.fields.get(field_id) else { return };
        let Ok(el) = self.doc.create_element("button") else { return };
        let el: HtmlElement = match el.dyn_into() {
            Ok(e) => e,
            Err(_) => return,
        };
        el.set_id(&Self::field_elem_id(field_id));
        let _ = el.set_attribute("type", "button");
        if !workspace::editor_enabled(&self.doc) {
            let _ = el.set_attribute("disabled", "");
        }
        let _ = el.set_attribute("data-field-id", &field_id.to_string());
        let _ = el.set_attribute("aria-pressed", "false");
        let (text, label) = Self::field_labels(&st, f);
        let _ = el.set_attribute("aria-label", &label);
        let _ = el.set_attribute("title", &text);
        let (x, y, w, h) = f.canonical();
        set_field_style(&el, x, y, w, h);
        el.set_text_content(Some(&text));
        let _ = el.set_attribute("class", "sign-field");
        drop(st);
        let _ = self.overlay.append_child(&el);
    }

    fn select_field(&self, field_id: usize) {
        // Deselect previous.
        if let Some(el) = self.state.borrow().selected.and_then(|prev| self.doc.get_element_by_id(&Self::field_elem_id(prev))) {
            let _ = el.set_attribute("aria-pressed", "false");
            let _ = el.set_attribute("class", "sign-field");
        }
        // Copy field data out first: the immutable borrow must end before borrow_mut below.
        let field_data = self.state.borrow().fields.get(field_id).map(|f| (f.kind.clone(), f.recipient));
        self.state.borrow_mut().selected = Some(field_id);
        if let Some((kind, recipient)) = field_data {
            self.field_kind.set_value(kind.as_str());
            self.selected_recip.set_value(&recipient.to_string());
        }
        if let Some(el) = self.doc.get_element_by_id(&Self::field_elem_id(field_id)) {
            let _ = el.set_attribute("aria-pressed", "true");
            let _ = el.set_attribute("class", "sign-field sign-field--selected");
            if let Ok(el) = el.dyn_into::<HtmlElement>() {
                let _ = el.focus();
            }
        }
        self.sync_selected();
    }

    /// The **Selected field** area shows only while a field is selected.
    fn sync_selected(&self) {
        self.selected.set_hidden(self.state.borrow().selected.is_none());
    }

    fn change_selected(&self, change: impl FnOnce(&mut PlacedField)) {
        let Some(field_id) = self.state.borrow().selected else { return };
        if let Some(f) = self.state.borrow_mut().fields.get_mut(field_id) {
            change(f);
        }
        self.sync_field_element(field_id);
        self.say(&self.field_announce(field_id));
    }

    fn field_announce(&self, field_id: usize) -> String {
        let st = self.state.borrow();
        let Some(f) = st.fields.get(field_id) else { return String::new() };
        let (x, y, w, h) = f.canonical();
        let recip = st.recipients.get(f.recipient).map_or("?", |r| r.name.as_str());
        format!(
            "{} field for {} on page {}: left\u{a0}{:.2}\u{202f}%, top\u{a0}{:.2}\u{202f}%, width\u{a0}{:.2}\u{202f}%, height\u{a0}{:.2}\u{202f}%",
            f.kind.label(),
            recip,
            f.page + 1,
            x,
            y,
            w,
            h
        )
    }

    fn delete_selected(&self) {
        let idx = match self.state.borrow().selected {
            Some(i) => i,
            None => return,
        };
        {
            let mut st = self.state.borrow_mut();
            if idx < st.fields.len() {
                st.fields.remove(idx);
            }
            st.selected = None;
        }
        self.rebuild_recip_list();
        // Rebuild all overlay elements (ids shift after remove).
        self.clear_overlay();
        let page_index = self.open.borrow().as_ref().map_or(0, |o| o.index);
        let n = self.state.borrow().fields.len();
        for i in 0..n {
            if self.state.borrow().fields.get(i).is_some_and(|f| f.page == page_index) {
                self.render_field_element(i);
            }
        }
        self.sync_selected();
        // Focus: next surviving field on this page, else the previous, else the first button that adds one.
        let next_field = {
            let st = self.state.borrow();
            // Fields on this page, sorted by index.
            let on_page: Vec<usize> = (0..st.fields.len()).filter(|&i| st.fields.get(i).is_some_and(|f| f.page == page_index)).collect();
            // Prefer the field that now occupies `idx`, else the last one before it.
            on_page.iter().copied().find(|&i| i >= idx).or_else(|| on_page.last().copied())
        };
        if let Some(fid) = next_field {
            self.select_field(fid);
            self.say(&format!("Field deleted. {}", self.field_announce(fid)));
        } else {
            if let Some(add) = self.field_add.query_selector("button").ok().flatten().and_then(|el| el.dyn_into::<HtmlElement>().ok()) {
                let _ = add.focus();
            }
            self.say("Field deleted.");
        }
    }

    fn clear_overlay(&self) {
        // Field buttons follow the page canvas; keep the canvas in the DOM.
        while let Some(el) = self.overlay.last_element_child() {
            if el.id() == "sign-page" {
                break;
            }
            el.remove();
        }
    }

    fn rebuild_overlay(&self) {
        self.clear_overlay();
        let page_index = self.open.borrow().as_ref().map_or(0, |o| o.index);
        let n = self.state.borrow().fields.len();
        for i in 0..n {
            if self.state.borrow().fields.get(i).is_some_and(|f| f.page == page_index) {
                self.render_field_element(i);
            }
        }
    }

    // ── Keyboard control ──────────────────────────────────────────────────────

    fn overlay_keydown(&self, e: &KeyboardEvent) {
        // Determine which field to act on: either focused field (via data-field-id on the
        // event target) or the currently selected field.
        let field_id = {
            let from_target = e
                .target()
                .and_then(|t| t.dyn_into::<Element>().ok())
                .and_then(|el| el.get_attribute("data-field-id"))
                .and_then(|s| s.parse::<usize>().ok());
            from_target.or_else(|| self.state.borrow().selected)
        };
        let Some(field_id) = field_id else { return };

        let shifted = e.shift_key();
        let step = if shifted { STEP_SHIFT } else { STEP_NORMAL };
        let key = e.key();
        match key.as_str() {
            // Move: plain or Shift arrow keys.
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" if !e.ctrl_key() && !e.alt_key() => {
                e.prevent_default();
                let (dx, dy) = match key.as_str() {
                    "ArrowLeft" => (-step, 0.0),
                    "ArrowRight" => (step, 0.0),
                    "ArrowUp" => (0.0, -step),
                    _ => (0.0, step),
                };
                {
                    let mut st = self.state.borrow_mut();
                    if let Some(f) = st.fields.get_mut(field_id) {
                        f.move_by(dx, dy);
                    }
                }
                self.sync_field_element(field_id);
                self.select_field(field_id);
                self.say(&self.field_announce(field_id));
            }
            // Resize: Ctrl+arrow keys.
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" if e.ctrl_key() => {
                e.prevent_default();
                let (dw, dh) = match key.as_str() {
                    "ArrowLeft" => (-step, 0.0),
                    "ArrowRight" => (step, 0.0),
                    "ArrowUp" => (0.0, -step),
                    _ => (0.0, step),
                };
                {
                    let mut st = self.state.borrow_mut();
                    if let Some(f) = st.fields.get_mut(field_id) {
                        f.resize_by(dw, dh);
                    }
                }
                self.sync_field_element(field_id);
                self.say(&self.field_announce(field_id));
            }
            "Delete" | "Backspace" => {
                e.prevent_default();
                self.delete_selected();
            }
            _ => {}
        }
    }

    /// Visible text "Signature · Ada" and an accessible name that starts with it (rule 21).
    fn field_labels(st: &State, f: &PlacedField) -> (String, String) {
        let recip = st.recipients.get(f.recipient).map_or("?", |r| r.name.as_str());
        let text = format!("{} \u{b7} {}", f.kind.label(), recip);
        let label = format!("{text}, page {} \u{2014} select to edit", f.page + 1);
        (text, label)
    }

    fn sync_field_element(&self, field_id: usize) {
        let (x, y, w, h, kind, label) = {
            let st = self.state.borrow();
            let Some(f) = st.fields.get(field_id) else { return };
            let (x, y, w, h) = f.canonical();
            let (text, label) = Self::field_labels(&st, f);
            (x, y, w, h, text, label)
        };
        let Some(el) = self.doc.get_element_by_id(&Self::field_elem_id(field_id)) else {
            return;
        };
        if let Ok(el) = el.dyn_into::<HtmlElement>() {
            set_field_style(&el, x, y, w, h);
            let _ = el.set_attribute("aria-label", &label);
            let _ = el.set_attribute("title", &kind);
            el.set_text_content(Some(&kind));
        }
    }
}
