//! The browser half: wires the `/app/convert` page to [`crate::result`], [`crate::problem`] and the page drawing.
//!
//! The page has three views: the start with the chosen file, a PDF result with its pages, and a Word result. The
//! markup of repeated parts comes from the page's `<template>`, so the server's shared functions write all of it.

use crate::problem::{self, MAX_FILE_BYTES, Problem};
use crate::result::{Answer, State};
use linchpin_pdf_pages::client::{self, Worker};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Document, DragEvent, Element, Event, EventTarget, File, FileList, HtmlAnchorElement, HtmlButtonElement, HtmlCanvasElement,
    HtmlDialogElement, HtmlElement, HtmlInputElement, HtmlTemplateElement, Request, RequestCache, RequestCredentials, RequestInit, RequestRedirect,
    Response,
};

/// Draws the pages of the open PDF. `module-boot.js` makes this global.
const WORKER: Worker = Worker::named("convertWorker");
/// When to say that a file is long. The host can take about a minute, after the upload.
const LONG_WAIT_MS: i32 = 60_000;
const ZOOM: std::ops::RangeInclusive<u32> = 50..=300;
const ZOOM_STEP: u32 = 25;
const NO_PICTURE: &str = "Linchpin cannot show this page here. Open your own copy of the file to compare it.";

fn by<T: JsCast>(doc: &Document, id: &str) -> Option<T> {
    doc.get_element_by_id(id)?.dyn_into::<T>().ok()
}

fn listen(target: &EventTarget, event: &str, f: impl FnMut(Event) + 'static) -> Result<(), JsValue> {
    let callback = Closure::<dyn FnMut(Event)>::new(f);
    target.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref())?;
    callback.forget();
    Ok(())
}

/// The header of a result. A PDF and a Word file each have one.
struct Head {
    view: HtmlElement,
    name: HtmlElement,
    count: HtmlElement,
    note: HtmlElement,
    /// The outcome of a copy or a download.
    done: HtmlElement,
    again: HtmlButtonElement,
    copy: HtmlButtonElement,
    download: HtmlButtonElement,
}

impl Head {
    fn load(doc: &Document, prefix: &str) -> Option<Self> {
        let id = |part: &str| format!("{prefix}-{part}");
        Some(Self {
            view: by(doc, prefix)?,
            name: by(doc, &id("name"))?,
            count: by(doc, &id("count"))?,
            note: by(doc, &id("note"))?,
            done: by(doc, &id("done"))?,
            again: by(doc, &id("again"))?,
            copy: by(doc, &id("copy"))?,
            download: by(doc, &id("download"))?,
        })
    }
}

/// Every element of the page, loaded once. The module does nothing if one is missing.
struct Page {
    doc: Document,
    needs_js: HtmlElement,
    app: HtmlElement,
    parts: HtmlTemplateElement,
    start: HtmlElement,
    problem: HtmlElement,
    choose: HtmlElement,
    drop: HtmlElement,
    drop_words: HtmlElement,
    input: HtmlInputElement,
    file_row: HtmlElement,
    file_name: HtmlElement,
    file_size: HtmlElement,
    remove: HtmlButtonElement,
    go: HtmlButtonElement,
    waiting: HtmlElement,
    waiting_name: HtmlElement,
    waiting_note: HtmlElement,
    cancel: HtmlButtonElement,
    pdf: Head,
    word: Head,
    word_text: HtmlElement,
    list: HtmlElement,
    list_words: HtmlElement,
    next_check: HtmlButtonElement,
    prev: HtmlButtonElement,
    next: HtmlButtonElement,
    page_label: HtmlElement,
    page_spoken: HtmlElement,
    smaller: HtmlButtonElement,
    larger: HtmlButtonElement,
    zoom_label: HtmlElement,
    scroll: HtmlElement,
    canvas: HtmlCanvasElement,
    no_picture: HtmlElement,
    text_heading: HtmlElement,
    text_state: HtmlElement,
    text_notes: HtmlElement,
    text: HtmlElement,
    copy_page: HtmlButtonElement,
    show_original: HtmlButtonElement,
    ask: HtmlDialogElement,
    ask_stay: HtmlButtonElement,
    ask_leave: HtmlButtonElement,
    chosen: RefCell<Option<File>>,
    request: RefCell<Option<AbortController>>,
    answer: RefCell<Option<Answer>>,
    index: Cell<usize>,
    zoom: Cell<u32>,
    /// The PDF opened in the worker.
    drawable: Cell<bool>,
    /// Goes up with each new file, cancel or result, so that late work can see that it is late.
    turn: Cell<u32>,
    /// Goes up with each drawing.
    drawing: Cell<u32>,
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let Some(page) = Page::load() else { return Ok(()) };
    let page = Rc::new(page);
    page.wire()?;
    page.needs_js.set_hidden(true);
    page.app.set_hidden(false);
    Ok(())
}

impl Page {
    fn load() -> Option<Self> {
        let doc = web_sys::window()?.document()?;
        Some(Self {
            needs_js: by(&doc, "convert-needs-js")?,
            app: by(&doc, "convert-app")?,
            parts: by(&doc, "convert-parts")?,
            start: by(&doc, "convert-start")?,
            problem: by(&doc, "convert-problem")?,
            choose: by(&doc, "convert-choose")?,
            drop: by(&doc, "convert-drop")?,
            drop_words: by(&doc, "convert-drop-words")?,
            input: by(&doc, "convert-input")?,
            file_row: by(&doc, "convert-file")?,
            file_name: by(&doc, "convert-file-name")?,
            file_size: by(&doc, "convert-file-size")?,
            remove: by(&doc, "convert-remove")?,
            go: by(&doc, "convert-go")?,
            waiting: by(&doc, "convert-waiting")?,
            waiting_name: by(&doc, "convert-waiting-name")?,
            waiting_note: by(&doc, "convert-waiting-note")?,
            cancel: by(&doc, "convert-cancel")?,
            pdf: Head::load(&doc, "convert-pdf")?,
            word: Head::load(&doc, "convert-word")?,
            word_text: by(&doc, "convert-word-text")?,
            list: by(&doc, "convert-page-list")?,
            list_words: by(&doc, "convert-page-words")?,
            next_check: by(&doc, "convert-next-check")?,
            prev: by(&doc, "convert-prev")?,
            next: by(&doc, "convert-next")?,
            page_label: by(&doc, "convert-page-label")?,
            page_spoken: by(&doc, "convert-page-spoken")?,
            smaller: by(&doc, "convert-smaller")?,
            larger: by(&doc, "convert-larger")?,
            zoom_label: by(&doc, "convert-zoom")?,
            scroll: by(&doc, "convert-original")?,
            canvas: by(&doc, "convert-page")?,
            no_picture: by(&doc, "convert-no-picture")?,
            text_heading: by(&doc, "convert-text-heading")?,
            text_state: by(&doc, "convert-text-state")?,
            text_notes: by(&doc, "convert-text-notes")?,
            text: by(&doc, "convert-text")?,
            copy_page: by(&doc, "convert-copy-page")?,
            show_original: by(&doc, "convert-show-original")?,
            ask: by(&doc, "convert-ask")?,
            ask_stay: by(&doc, "convert-ask-stay")?,
            ask_leave: by(&doc, "convert-ask-leave")?,
            chosen: RefCell::new(None),
            request: RefCell::new(None),
            answer: RefCell::new(None),
            index: Cell::new(0),
            zoom: Cell::new(100),
            drawable: Cell::new(false),
            turn: Cell::new(0),
            drawing: Cell::new(0),
            doc,
        })
    }

    /// Runs `f` with the page on a click.
    fn click(self: &Rc<Self>, target: &EventTarget, f: impl Fn(&Rc<Self>) + 'static) -> Result<(), JsValue> {
        let page = self.clone();
        listen(target, "click", move |_| f(&page))
    }

    fn wire(self: &Rc<Self>) -> Result<(), JsValue> {
        let page = self.clone();
        listen(&self.input, "change", move |_| {
            page.take(page.input.files());
            // The same file can then be chosen again.
            page.input.set_value("");
        })?;
        self.wire_drop()?;
        self.click(&self.remove, |page| {
            page.forget_file();
            page.clear_problem();
            let _ = page.input.focus();
        })?;
        self.click(&self.go, |page| spawn_local(page.clone().convert()))?;
        self.click(&self.cancel, |page| page.cancel())?;
        for head in [&self.pdf, &self.word] {
            self.click(&head.again, |page| page.ask_for_new())?;
            self.click(&head.copy, |page| {
                let text = page.answer.borrow().as_ref().map(Answer::all_text);
                spawn_local(page.clone().copy(text, "All text is copied.", true));
            })?;
            self.click(&head.download, |page| page.download())?;
        }
        self.click(&self.copy_page, |page| {
            let index = page.index.get();
            let text = page.answer.borrow().as_ref().and_then(|answer| answer.page_text(index));
            spawn_local(page.clone().copy(text, "The text of this page is copied.", false));
        })?;
        self.click(&self.show_original, |page| {
            let close = page.pdf.view.query_selector(".product-tools .product-panel-heading button").ok().flatten();
            if let Some(close) = close.and_then(|close| close.dyn_into::<HtmlElement>().ok()) {
                close.click();
            }
        })?;
        self.click(&self.prev, |page| page.open(page.index.get().wrapping_sub(1)))?;
        self.click(&self.next, |page| page.open(page.index.get().wrapping_add(1)))?;
        self.click(&self.next_check, |page| {
            let index = page.answer.borrow().as_ref().and_then(|answer| answer.next_to_check(page.index.get()));
            if let Some(index) = index {
                page.open(index);
            }
        })?;
        self.click(&self.smaller, |page| page.resize(page.zoom.get().saturating_sub(ZOOM_STEP)))?;
        self.click(&self.larger, |page| page.resize(page.zoom.get().saturating_add(ZOOM_STEP)))?;
        // One listener for the list of pages and for the page that a message names.
        for target in [&self.list, &self.pdf.note] {
            let page = self.clone();
            listen(target, "click", move |event| {
                let button = event.target().and_then(|at| at.dyn_into::<Element>().ok()).and_then(|at| at.closest("button[data-page]").ok()?);
                if let Some(index) = button.and_then(|button| button.get_attribute("data-page")?.parse().ok()) {
                    page.open(index);
                    page.show_text_on_a_phone();
                }
            })?;
        }
        self.click(&self.ask_stay, |page| page.ask.close())?;
        self.click(&self.ask_leave, |page| {
            page.ask.close();
            page.start_again();
        })
    }

    fn wire_drop(self: &Rc<Self>) -> Result<(), JsValue> {
        for (name, over) in [("dragenter", true), ("dragover", true), ("dragleave", false), ("drop", false)] {
            let page = self.clone();
            listen(&self.choose, name, move |event| {
                let Some(files) = event.dyn_ref::<DragEvent>().and_then(DragEvent::data_transfer) else { return };
                if !files.types().includes(&JsValue::from_str("Files"), 0) {
                    return;
                }
                event.prevent_default();
                let _ = page.drop.class_list().toggle_with_force("is-dragging", over);
                if event.type_() == "drop" {
                    page.take(files.files());
                }
            })?;
        }
        Ok(())
    }

    // ── The page's parts ──────────────────────────────────────────────────────

    /// A copy of one part of the template.
    fn part(&self, selector: &str) -> Option<HtmlElement> {
        self.parts.content().query_selector(selector).ok()??.clone_node_with_deep(true).ok()?.dyn_into().ok()
    }

    fn element(&self, tag: &str, words: &str) -> Option<HtmlElement> {
        let element: HtmlElement = self.doc.create_element(tag).ok()?.dyn_into().ok()?;
        element.set_text_content(Some(words));
        Some(element)
    }

    /// Puts a message in `place`, which is a live region or gets the focus. `extra` goes below the words.
    fn message(&self, place: &HtmlElement, tone: &str, title: &str, lines: &[&str], extra: Option<HtmlElement>) {
        place.set_text_content(None);
        let Some(message) = self.part(&format!(".message[data-tone=\"{tone}\"]")) else { return };
        // `place` announces it. Two live regions would say it twice.
        let _ = message.remove_attribute("role");
        let Some(body) = message.last_element_child() else { return };
        body.set_text_content(None);
        let title = (!title.is_empty()).then(|| self.element("strong", title)).flatten();
        for line in title.into_iter().chain(lines.iter().filter_map(|words| self.element("p", words))) {
            let _ = body.append_child(&line);
        }
        if let Some(extra) = extra {
            let _ = body.append_child(&extra);
        }
        let _ = place.append_child(&message);
    }

    /// Work that would be lost if the tab closed. The shell warns, and marks Convert in the rail.
    fn mark_busy(&self, busy: bool) {
        let Some(body) = self.doc.body() else { return };
        if busy {
            let _ = body.dataset().set("convertBusy", "1");
        } else {
            body.dataset().delete("convertBusy");
        }
    }

    fn is_busy(&self) -> bool {
        self.doc.body().is_some_and(|body| body.dataset().get("convertBusy").is_some())
    }

    fn next_turn(&self) -> u32 {
        self.turn.set(self.turn.get().wrapping_add(1));
        self.turn.get()
    }

    // ── Choose a file ─────────────────────────────────────────────────────────

    fn take(&self, files: Option<FileList>) {
        let Some(files) = files.filter(|files| files.length() > 0) else { return };
        if files.length() > 1 {
            return self.refuse(&problem::more_than_one());
        }
        let Some(file) = files.get(0) else { return };
        if let Some(problem) = problem::before_upload(&file.name(), file.size()) {
            return self.refuse(&problem);
        }
        self.clear_problem();
        self.file_name.set_text_content(Some(&file.name()));
        self.file_size.set_text_content(Some(&problem::size_words(file.size())));
        self.file_row.set_hidden(false);
        self.drop_words.set_text_content(Some("Choose a different file"));
        self.go.set_disabled(false);
        *self.chosen.borrow_mut() = Some(file);
    }

    fn forget_file(&self) {
        *self.chosen.borrow_mut() = None;
        self.file_name.set_text_content(None);
        self.file_row.set_hidden(true);
        self.drop_words.set_text_content(Some("Choose a file"));
        self.go.set_disabled(true);
    }

    fn clear_problem(&self) {
        self.problem.set_text_content(None);
    }

    /// Says why there is no text. A file that can never work is not kept.
    fn refuse(&self, problem: &Problem) {
        if !problem.again {
            self.forget_file();
        }
        let sign_in = problem.sign_in.then(|| self.part("a[data-sign-in]")).flatten();
        self.message(&self.problem, "bad", problem.title, &[&problem.text], sign_in);
        let _ = self.problem.focus();
    }

    // ── Wait ──────────────────────────────────────────────────────────────────

    fn show_waiting(&self, waiting: bool) {
        self.waiting.set_hidden(!waiting);
        self.choose.set_hidden(waiting);
        self.go.set_hidden(waiting);
        self.mark_busy(waiting);
    }

    async fn convert(self: Rc<Self>) {
        let Some(file) = self.chosen.borrow().clone() else { return };
        let Ok(controller) = AbortController::new() else { return };
        let turn = self.next_turn();
        self.clear_problem();
        self.waiting_name.set_text_content(Some(&format!("Reading {}", file.name())));
        self.waiting_note.set_text_content(None);
        self.show_waiting(true);
        let _ = self.waiting_name.focus();
        *self.request.borrow_mut() = Some(controller.clone());
        self.say_when_long(turn);
        let outcome = send(&file, &controller).await;
        if self.turn.get() != turn {
            return;
        }
        *self.request.borrow_mut() = None;
        self.show_waiting(false);
        match outcome {
            Ok(answer) => self.show(answer, file, turn).await,
            Err(problem) => self.refuse(&problem),
        }
    }

    fn say_when_long(self: &Rc<Self>, turn: u32) {
        let page = self.clone();
        let late = Closure::once_into_js(move || {
            if page.turn.get() == turn && !page.waiting.hidden() {
                page.waiting_note.set_text_content(Some("This takes longer than usual. The server still has the file."));
            }
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(late.unchecked_ref(), LONG_WAIT_MS);
        }
    }

    /// The host stops the work when the request ends.
    fn cancel(&self) {
        self.next_turn();
        if let Some(request) = self.request.borrow_mut().take() {
            request.abort();
        }
        self.show_waiting(false);
        self.message(&self.problem, "info", "", &["Cancelled. Linchpin did not keep the file."], None);
        let _ = self.problem.focus();
    }

    // ── The result ────────────────────────────────────────────────────────────

    async fn show(self: &Rc<Self>, answer: Answer, file: File, turn: u32) {
        let word = answer.is_word();
        let head = if word { &self.word } else { &self.pdf };
        head.name.set_text_content(Some(&file.name()));
        head.count.set_text_content(Some(&answer.count_words()));
        let (long, short) = answer.download_label();
        for (class, words) in [(".long-name", long), (".short-name", short)] {
            if let Ok(Some(label)) = head.download.query_selector(class) {
                label.set_text_content(Some(&words));
            }
        }
        if word {
            if let Some(only) = answer.pages.first() {
                self.word_text.set_text_content(Some(only.body()));
            }
        } else {
            self.fill_list(&answer);
        }
        *self.answer.borrow_mut() = Some(answer);
        self.say_summary(head);
        self.start.set_hidden(true);
        head.view.set_hidden(false);
        self.mark_busy(true);
        let _ = head.name.focus();
        if word {
            return;
        }
        self.zoom.set(100);
        self.index.set(0);
        self.show_page();
        self.no_picture.set_text_content(Some("Opening the original page\u{2026}"));
        self.no_picture.set_hidden(false);
        let opened = match JsFuture::from(file.array_buffer()).await {
            Ok(buffer) if self.turn.get() == turn => WORKER.open(js_sys::Uint8Array::new(&buffer), MAX_FILE_BYTES).await.is_ok(),
            _ => false,
        };
        if self.turn.get() == turn {
            self.drawable.set(opened);
            self.no_picture.set_hidden(opened);
            self.no_picture.set_text_content(Some(NO_PICTURE));
            self.draw();
        }
    }

    /// What the person must know about the whole text. For an incomplete PDF, a button opens the first page to check.
    fn say_summary(&self, head: &Head) {
        let answer = self.answer.borrow();
        let Some(answer) = answer.as_ref() else { return };
        let summary = answer.summary();
        let mut lines = vec![summary.as_str()];
        if answer.is_word() {
            lines.extend(answer.pages.iter().flat_map(|page| &page.notes).map(String::as_str));
        }
        let first = if answer.is_word() { None } else { answer.first_to_open() };
        let open = first.and_then(|index| {
            let button = self.part("[data-open-page]")?;
            button.set_text_content(Some(&format!("Open page {}", index + 1)));
            button.set_attribute("data-page", &index.to_string()).ok()?;
            Some(button)
        });
        let tone = if answer.complete { "info" } else { "warn" };
        self.message(&head.note, tone, "", &lines, open);
    }

    fn fill_list(&self, answer: &Answer) {
        self.list.set_text_content(None);
        for (index, page) in answer.pages.iter().enumerate() {
            let Some(row) = self.part(&format!("li[data-row=\"{}\"]", page.state.key())) else { continue };
            let Ok(Some(button)) = row.query_selector("button") else { continue };
            let _ = button.set_attribute("data-page", &index.to_string());
            if let Ok(Some(name)) = row.query_selector("[data-name]") {
                name.set_text_content(Some(&format!("Page {}", page.number)));
            }
            let _ = self.list.append_child(&row);
        }
        let words = answer.check_words();
        self.next_check.set_hidden(words.is_empty() || answer.pages.len() == 1);
        self.list_words.set_text_content(Some(if words.is_empty() { "Linchpin read the text of each page." } else { &words }));
    }

    fn open(self: &Rc<Self>, index: usize) {
        let total = self.answer.borrow().as_ref().map_or(0, |answer| answer.pages.len());
        if index >= total || index == self.index.get() {
            return;
        }
        self.index.set(index);
        self.show_page();
        self.draw();
        let _ = self.scroll.scroll_to_with_x_and_y(0.0, 0.0);
    }

    /// The text and the marks of the open page. The picture comes later, from the worker.
    fn show_page(&self) {
        let answer = self.answer.borrow();
        let (index, Some(answer)) = (self.index.get(), answer.as_ref()) else { return };
        let Some(page) = answer.pages.get(index) else { return };
        let label = format!("Page {} of {}", page.number, answer.pages.len());
        self.page_label.set_text_content(Some(&label));
        self.page_spoken.set_text_content(Some(&format!(". {}.", page.state.words())));
        let _ = self.canvas.set_attribute("aria-label", &format!("{label} of the original file"));
        self.text_heading.set_text_content(Some(&format!("Page {}", page.number)));
        self.text_state.set_text_content(None);
        if let Some(state) = self.part(&format!("[data-state=\"{}\"] > .state", page.state.key())) {
            let _ = self.text_state.append_child(&state);
        }
        self.text.set_text_content(Some(page.body()));
        let mut lines: Vec<&str> = page.notes.iter().map(String::as_str).collect();
        if page.state == State::NotRead {
            lines.push("The download has a mark where this page belongs.");
        }
        if lines.is_empty() {
            self.text_notes.set_text_content(None);
        } else {
            self.message(&self.text_notes, "warn", "", &lines, None);
        }
        self.select_row(index);
        self.set_steps(index, answer.pages.len());
    }

    fn select_row(&self, index: usize) {
        if let Ok(Some(old)) = self.list.query_selector("[aria-pressed=\"true\"]") {
            let _ = old.set_attribute("aria-pressed", "false");
        }
        let Ok(Some(row)) = self.list.query_selector(&format!("[data-page=\"{index}\"]")) else { return };
        let _ = row.set_attribute("aria-pressed", "true");
        // Only the panel scrolls. A list on a phone is part of the page, so there it must not move the page.
        let panel = self.list.closest(".product-panel").ok().flatten();
        if let Some(panel) = panel.filter(|panel| panel.scroll_height() > panel.client_height() && panel.client_height() > 0) {
            let (row, view) = (row.get_bounding_client_rect(), panel.get_bounding_client_rect());
            let heading = 64.0;
            if row.top() < view.top() + heading {
                panel.set_scroll_top(panel.scroll_top() + (row.top() - view.top() - heading) as i32);
            } else if row.bottom() > view.bottom() {
                panel.set_scroll_top(panel.scroll_top() + (row.bottom() - view.bottom()) as i32);
            }
        }
    }

    fn set_steps(&self, index: usize, total: usize) {
        let focused = self.doc.active_element();
        let on = |button: &HtmlButtonElement| focused.as_ref().is_some_and(|at| at.is_same_node(Some(button)));
        let (on_prev, on_next) = (on(&self.prev), on(&self.next));
        self.prev.set_disabled(index == 0);
        self.next.set_disabled(index + 1 >= total);
        // A button that is disabled loses the focus.
        if on_prev && index == 0 && total > 1 {
            let _ = self.next.focus();
        } else if on_next && index + 1 >= total && total > 1 {
            let _ = self.prev.focus();
        }
    }

    /// On a phone the panels stand before the page, one at a time, and only there the header has a button for each.
    fn show_text_on_a_phone(&self) {
        let opener = self.pdf.view.query_selector(".product-panel-open[aria-controls=\"convert-tools-body\"]").ok().flatten();
        if let Some(opener) = opener.and_then(|opener| opener.dyn_into::<HtmlElement>().ok()).filter(|opener| opener.offset_width() > 0) {
            opener.click();
        }
    }

    // ── The original page ─────────────────────────────────────────────────────

    fn resize(self: &Rc<Self>, zoom: u32) {
        let zoom = zoom.clamp(*ZOOM.start(), *ZOOM.end());
        self.zoom.set(zoom);
        self.draw();
    }

    fn draw(self: &Rc<Self>) {
        let zoom = self.zoom.get();
        self.zoom_label.set_text_content(Some(&format!("{zoom}%")));
        self.smaller.set_disabled(!self.drawable.get() || zoom <= *ZOOM.start());
        self.larger.set_disabled(!self.drawable.get() || zoom >= *ZOOM.end());
        self.scroll.set_hidden(!self.drawable.get());
        let turn = self.drawing.get().wrapping_add(1);
        self.drawing.set(turn);
        if !self.drawable.get() {
            return;
        }
        let style = self.canvas.style();
        let _ = style.set_property("width", &format!("{zoom}%"));
        let _ = style.set_property("max-width", "none");
        let ratio = web_sys::window().map_or(1.0, |window| window.device_pixel_ratio()).clamp(1.0, 3.0);
        let width = f64::from(self.scroll.client_width().max(320)) * ratio * f64::from(zoom) / 100.0;
        let index = self.index.get();
        let page = self.clone();
        spawn_local(async move {
            let drawn = WORKER.render(index, width as u32).await;
            if page.drawing.get() != turn {
                return;
            }
            let shown = drawn.is_ok_and(|drawn| client::paint(&page.canvas, &drawn).is_ok());
            // The page before this one must not stay beside this text.
            page.scroll.set_hidden(!shown);
            page.no_picture.set_hidden(shown);
        });
    }

    // ── Take the text ─────────────────────────────────────────────────────────

    /// The text of a failed copy stays on the screen, so the person can select it.
    async fn copy(self: Rc<Self>, text: Option<String>, done: &str, all: bool) {
        let (Some(text), Some(window)) = (text, web_sys::window()) else { return };
        let turn = self.turn.get();
        let copied = JsFuture::from(window.navigator().clipboard().write_text(&text)).await.is_ok();
        if self.turn.get() != turn {
            return;
        }
        if copied && all {
            self.mark_busy(false);
        }
        let (tone, words) = if copied { ("good", done) } else { ("bad", "Copy did not work. Select the text and copy it yourself.") };
        self.message(&self.head().done, tone, "", &[words], None);
    }

    fn head(&self) -> &Head {
        if self.word.view.hidden() { &self.pdf } else { &self.word }
    }

    fn download(&self) {
        let saved = self.answer.borrow().as_ref().zip(self.chosen.borrow().as_ref()).map(|(answer, file)| {
            let name = answer.file_name(&file.name());
            self.save(&name, &answer.all_text()).map(|()| name)
        });
        match saved {
            Some(Ok(name)) => {
                self.mark_busy(false);
                self.message(&self.head().done, "good", "", &[&format!("Your browser saves {name}.")], None);
            }
            Some(Err(_)) => self.message(&self.head().done, "bad", "", &["The download did not start. Copy all text instead."], None),
            None => {}
        }
    }

    fn save(&self, name: &str, text: &str) -> Result<(), JsValue> {
        let kind = web_sys::BlobPropertyBag::new();
        kind.set_type("text/markdown;charset=utf-8");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&js_sys::Array::of1(&JsValue::from_str(text)), &kind)?;
        let address = web_sys::Url::create_object_url_with_blob(&blob)?;
        let link: HtmlAnchorElement = self.doc.create_element("a")?.dyn_into()?;
        link.set_href(&address);
        link.set_download(name);
        link.click();
        // The browser reads the address after this task, so it goes a little later.
        let free = Closure::once_into_js(move || {
            let _ = web_sys::Url::revoke_object_url(&address);
        });
        if let Some(window) = web_sys::window() {
            window.set_timeout_with_callback_and_timeout_and_arguments_0(free.unchecked_ref(), 60_000)?;
        }
        Ok(())
    }

    // ── A new file ────────────────────────────────────────────────────────────

    fn ask_for_new(&self) {
        if !self.is_busy() || self.ask.show_modal().is_err() {
            self.start_again();
        }
    }

    fn start_again(&self) {
        self.next_turn();
        self.drawing.set(self.drawing.get().wrapping_add(1));
        WORKER.reset();
        self.drawable.set(false);
        *self.answer.borrow_mut() = None;
        self.canvas.set_width(0);
        self.canvas.set_height(0);
        for place in [&self.list, &self.text, &self.text_notes, &self.word_text, &self.pdf.note, &self.word.note, &self.pdf.done, &self.word.done] {
            place.set_text_content(None);
        }
        self.pdf.view.set_hidden(true);
        self.word.view.set_hidden(true);
        self.no_picture.set_hidden(true);
        self.forget_file();
        self.clear_problem();
        self.mark_busy(false);
        self.start.set_hidden(false);
        let _ = self.input.focus();
    }
}

/// Sends the file and reads the answer.
async fn send(file: &File, controller: &AbortController) -> Result<Answer, Problem> {
    let lost = |_: JsValue| problem::no_connection();
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_cache(RequestCache::NoStore);
    init.set_credentials(RequestCredentials::SameOrigin);
    init.set_redirect(RequestRedirect::Error);
    init.set_signal(Some(&controller.signal()));
    init.set_body(file);
    let headers = web_sys::Headers::new().map_err(lost)?;
    headers.set("Content-Type", "application/octet-stream").map_err(lost)?;
    init.set_headers(&headers);
    let request = Request::new_with_str_and_init("/app/convert/api/files", &init).map_err(lost)?;
    let window = web_sys::window().ok_or_else(problem::no_connection)?;
    let response: Response = JsFuture::from(window.fetch_with_request(&request)).await.map_err(lost)?.dyn_into().map_err(lost)?;
    let status = response.status();
    let body = JsFuture::from(response.text().map_err(lost)?).await.map_err(lost)?.as_string().unwrap_or_default();
    if status == 200 {
        return Answer::read(&body).ok_or_else(|| problem::from_host("failed"));
    }
    Err(problem::from_host(&problem::code(status, &body)))
}
