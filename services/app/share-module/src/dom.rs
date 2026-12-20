//! The browser half of the share module: it wires the `/app/share` page to [`crate::flow`]. Keys,
//! passwords and plaintext stay in this module's memory; only ciphertext and the share envelope
//! leave it, through linchpin-app's same-origin proxy. Status texts never carry a link, key,
//! password or file name.

use crate::flow::{self, Reply, Stop, Transport};
use crate::qr;
use crate::sent;
use linchpin_share_workflow::password;
use linchpin_share_workflow::workflow::{Options, SourceFile, Workflow};
use linchpin_share_workflow::{Error as WorkflowError, Result as WorkflowResult};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Element, Event, EventTarget, File, HtmlButtonElement, HtmlElement, HtmlFormElement, HtmlInputElement, HtmlSelectElement,
    HtmlTextAreaElement, Node, Request, RequestCache, RequestCredentials, RequestInit, RequestRedirect, Response,
};

/// Bounds every response body the module reads, to the same limit the sender API applies.
const MAX_RESPONSE: u64 = linchpin_share_workflow::wire::MAX_SHARE_LIST_BYTES as u64;
/// The sender's review limit: at most 100 MiB in total.
const MAX_TOTAL: u64 = linchpin_share_workflow::manifest::MAX_TOTAL;

thread_local! {
    /// The reviewed share, held between Review and Publish, and between a failed publish and Retry.
    static WORKFLOW: RefCell<Option<Workflow>> = const { RefCell::new(None) };
}

/// Every element of the page, loaded once. The module does nothing if one is missing.
struct Page {
    doc: Document,
    needs_js: HtmlElement,
    compose: HtmlElement,
    form: HtmlFormElement,
    files: HtmlInputElement,
    note: HtmlTextAreaElement,
    expiry: HtmlSelectElement,
    read_once: HtmlInputElement,
    password_on: HtmlInputElement,
    password_warning: HtmlElement,
    review: HtmlButtonElement,
    reviewed: HtmlElement,
    summary: HtmlElement,
    publish: HtmlButtonElement,
    back: HtmlButtonElement,
    retry: HtmlButtonElement,
    result: HtmlElement,
    link: HtmlInputElement,
    copy_link: HtmlButtonElement,
    qr: HtmlElement,
    qr_svg: HtmlElement,
    password_row: HtmlElement,
    password: HtmlInputElement,
    copy_password: HtmlButtonElement,
    new_share: HtmlButtonElement,
    leave: HtmlElement,
    leave_yes: HtmlButtonElement,
    leave_no: HtmlButtonElement,
    status: HtmlElement,
    origin: String,
}

fn by<T: JsCast>(doc: &Document, id: &str) -> Option<T> {
    doc.get_element_by_id(id)?.dyn_into::<T>().ok()
}

/// A random source over the browser's `crypto.getRandomValues`.
fn random(buf: &mut [u8]) -> WorkflowResult<()> {
    let crypto = web_sys::window().and_then(|w| w.crypto().ok()).ok_or(WorkflowError::Random)?;
    crypto.get_random_values_with_u8_array(buf).map(drop).map_err(|_| WorkflowError::Random)
}

fn listen(target: &EventTarget, event: &str, f: impl FnMut(Event) + 'static) -> Result<(), JsValue> {
    let callback = Closure::<dyn FnMut(Event)>::new(f);
    target.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref())?;
    callback.forget();
    Ok(())
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let Some(page) = Page::load() else { return Ok(()) };
    let page = Rc::new(page);
    page.needs_js.set_hidden(true);
    page.compose.set_hidden(false);
    page.wire()?;
    let Some(sent) = Sent::load(&page.doc).map(Rc::new) else { return Ok(()) };
    let Some(window) = web_sys::window() else { return Ok(()) };
    let transport = Rc::new(Browser { window });
    sent.wire(transport.clone())?;
    spawn_local(sent.clone().refresh(transport.clone(), false));
    SENT.with(|c| *c.borrow_mut() = Some((sent, transport)));
    Ok(())
}

thread_local! {
    /// Keeps the Sent controller alive and lets Publish refresh its list.
    static SENT: RefCell<Option<(Rc<Sent>, Rc<Browser>)>> = const { RefCell::new(None) };
}

/// Reloads the Sent list after a publish, if the Sent controller is wired.
fn refresh_sent() {
    let Some((sent, transport)) = SENT.with(|c| c.borrow().clone()) else { return };
    spawn_local(sent.refresh(transport, false));
}

impl Page {
    fn load() -> Option<Self> {
        let doc = web_sys::window()?.document()?;
        let compose: HtmlElement = by(&doc, "share-compose")?;
        let origin = compose.get_attribute("data-public-origin")?;
        Some(Self {
            needs_js: by(&doc, "share-needs-js")?,
            form: by(&doc, "share-form")?,
            files: by(&doc, "share-files")?,
            note: by(&doc, "share-note")?,
            expiry: by(&doc, "share-expiry")?,
            read_once: by(&doc, "share-read-once")?,
            password_on: by(&doc, "share-password-on")?,
            password_warning: by(&doc, "share-password-warning")?,
            review: by(&doc, "share-review")?,
            reviewed: by(&doc, "share-reviewed")?,
            summary: by(&doc, "share-summary")?,
            publish: by(&doc, "share-publish")?,
            back: by(&doc, "share-back")?,
            retry: by(&doc, "share-retry")?,
            result: by(&doc, "share-result")?,
            link: by(&doc, "share-link")?,
            copy_link: by(&doc, "share-copy-link")?,
            qr: by(&doc, "share-qr")?,
            qr_svg: by(&doc, "share-qr-svg")?,
            password_row: by(&doc, "share-password-row")?,
            password: by(&doc, "share-password")?,
            copy_password: by(&doc, "share-copy-password")?,
            new_share: by(&doc, "share-new")?,
            leave: by(&doc, "share-leave")?,
            leave_yes: by(&doc, "share-leave-yes")?,
            leave_no: by(&doc, "share-leave-no")?,
            status: by(&doc, "share-status")?,
            origin,
            compose,
            doc,
        })
    }

    fn wire(self: &Rc<Self>) -> Result<(), JsValue> {
        let page = self.clone();
        listen(self.form.as_ref(), "submit", move |e| {
            e.prevent_default();
            // One review at a time, so an older read cannot replace a newer one.
            if page.review.disabled() {
                return;
            }
            page.review.set_disabled(true);
            let page = page.clone();
            spawn_local(async move {
                page.review().await;
                page.review.set_disabled(false);
            });
        })?;
        let page = self.clone();
        listen(self.password_on.as_ref(), "change", move |_| page.password_warning.set_hidden(page.password_on.checked()))?;
        let page = self.clone();
        listen(self.publish.as_ref(), "click", move |_| spawn_local(page.clone().publish()))?;
        let page = self.clone();
        listen(self.retry.as_ref(), "click", move |_| spawn_local(page.clone().publish()))?;
        let page = self.clone();
        listen(self.back.as_ref(), "click", move |_| page.change())?;
        let page = self.clone();
        listen(self.copy_link.as_ref(), "click", move |_| spawn_local(page.clone().copy(page.link.value(), "Link copied.", true)))?;
        let page = self.clone();
        listen(self.copy_password.as_ref(), "click", move |_| spawn_local(page.clone().copy(page.password.value(), "Password copied.", false)))?;
        let page = self.clone();
        listen(self.new_share.as_ref(), "click", move |_| page.share_another())?;
        let page = self.clone();
        listen(self.leave_yes.as_ref(), "click", move |_| page.start_over())?;
        let page = self.clone();
        listen(self.leave_no.as_ref(), "click", move |_| {
            page.leave.set_hidden(true);
            let _ = page.new_share.focus();
        })
    }

    fn say(&self, text: &str) {
        self.status.set_text_content(Some(text));
    }

    /// `data-share-busy` tells the shell not to apply an update: an upload is running, or a link is
    /// shown that the person has not copied yet.
    fn mark_busy(&self, busy: bool) {
        if let Some(body) = self.doc.body() {
            if busy {
                let _ = body.dataset().set("shareBusy", "1");
            } else {
                body.dataset().delete("shareBusy");
            }
        }
    }

    fn set_busy(&self, busy: bool) {
        self.mark_busy(busy);
        for button in [&self.publish, &self.back, &self.retry, &self.new_share] {
            button.set_disabled(busy);
        }
    }

    /// Builds a fresh workflow from the selected files and shows the review. Nothing is sent.
    async fn review(&self) {
        let mut w = Workflow::new();
        if let Some(list) = self.files.files() {
            for i in 0..list.length() {
                let Some(file) = list.get(i) else { continue };
                match read_file(&file).await {
                    Some(source) => {
                        if w.add_file(source).is_err() {
                            return self.say(Stop::TooLarge.message());
                        }
                    }
                    None => return self.say(GENERIC_REVIEW),
                }
            }
        }
        let _ = w.set_note(self.note.value());
        let password = if self.password_on.checked() {
            match password::generate(&mut random) {
                Ok(p) => Some(p),
                Err(_) => return self.say(GENERIC_REVIEW),
            }
        } else {
            None
        };
        let Ok(expires_in_secs) = self.expiry.value().parse::<u64>() else {
            return self.say(GENERIC_REVIEW);
        };
        if linchpin_share_workflow::wire::expiry_label(expires_in_secs).is_none() {
            return self.say(GENERIC_REVIEW);
        }
        let options = Options { expires_in_secs, read_once: self.read_once.checked(), password };
        if w.set_options(options).is_err() {
            return self.say(GENERIC_REVIEW);
        }
        match w.review(MAX_TOTAL) {
            Ok(_) => {}
            Err(WorkflowError::Limit(_)) => return self.say(Stop::TooLarge.message()),
            Err(_) => return self.say(GENERIC_REVIEW),
        }
        self.fill_summary(&w);
        WORKFLOW.with(|c| *c.borrow_mut() = Some(w));
        self.compose.set_hidden(true);
        self.publish.set_disabled(false);
        self.reviewed.set_hidden(false);
        let _ = self.publish.focus();
        self.say("Review the share, then publish it.");
    }

    fn fill_summary(&self, w: &Workflow) {
        self.summary.set_text_content(Some(""));
        for file in w.files() {
            self.item(&format!("{} ({})", file.name, flow::size_label(file.bytes.len() as u64)));
        }
        if !w.note().is_empty() {
            self.item("Note included");
        }
        let expiry = linchpin_share_workflow::wire::expiry_label(w.options().expires_in_secs)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{} seconds", w.options().expires_in_secs));
        self.item(&format!("Link expires after {expiry}"));
        self.item(if w.options().read_once { "The recipient can open it only once" } else { "The recipient can open it more than once" });
        self.item(if w.options().password.is_some() { "Password: generated" } else { "Password: none" });
    }

    fn item(&self, text: &str) {
        if let Ok(li) = self.doc.create_element("li") {
            li.set_text_content(Some(text));
            let _ = self.summary.append_child(&li);
        }
    }

    /// Returns to the compose form. The reviewed workflow is dropped.
    fn change(&self) {
        WORKFLOW.with(|c| *c.borrow_mut() = None);
        self.reviewed.set_hidden(true);
        self.retry.set_hidden(true);
        self.compose.set_hidden(false);
        let _ = self.files.focus();
        self.say("");
    }

    /// "Share something else": while the link is uncopied (`data-share-busy`), ask first.
    fn share_another(&self) {
        let uncopied = self.doc.body().is_some_and(|b| b.dataset().get("shareBusy").is_some());
        if uncopied {
            self.leave.set_hidden(false);
            let _ = self.leave_no.focus();
        } else {
            self.start_over();
        }
    }

    fn start_over(&self) {
        self.leave.set_hidden(true);
        self.qr.set_hidden(true);
        self.qr_svg.set_inner_html("");
        WORKFLOW.with(|c| *c.borrow_mut() = None);
        self.result.set_hidden(true);
        self.password_row.set_hidden(true);
        self.link.set_value("");
        self.password.set_value("");
        self.set_busy(false);
        self.compose.set_hidden(false);
        let _ = self.files.focus();
        self.say("");
    }

    /// Publishes the reviewed share, or repeats a failed one. The workflow is taken out for the
    /// call and put back afterwards, so Retry has the same plan.
    async fn publish(self: Rc<Self>) {
        let Some(mut w) = WORKFLOW.with(|c| c.borrow_mut().take()) else { return self.say(Stop::Retry.message()) };
        let Some(window) = web_sys::window() else { return self.say(Stop::Retry.message()) };
        self.set_busy(true);
        self.retry.set_hidden(true);
        let transport = Browser { window };
        let mut rng = random;
        let result = flow::publish(&mut w, &transport, &self.origin, &mut rng).await;
        let password = w.options().password.as_ref().map(|p| p.expose().to_owned());
        WORKFLOW.with(|c| *c.borrow_mut() = Some(w));
        match result {
            Ok(done) => {
                self.link.set_value(&done.link);
                // The link only; the password never reaches the QR code.
                self.qr_svg.set_inner_html(&qr::svg(&done.link).unwrap_or_default());
                self.qr.set_hidden(self.qr_svg.child_element_count() == 0);
                self.password_row.set_hidden(password.is_none());
                self.password.set_value(password.as_deref().unwrap_or(""));
                self.reviewed.set_hidden(true);
                self.result.set_hidden(false);
                self.form.reset();
                // Keep data-share-busy until the link is copied, but let the person act.
                self.new_share.set_disabled(false);
                let _ = self.link.focus();
                self.say("Published. Copy the link to send it.");
                refresh_sent();
            }
            Err(stop) => {
                self.say(stop.message());
                let retryable = stop.retryable();
                self.set_busy(false);
                self.retry.set_hidden(!retryable);
                // A stop that Retry cannot fix leaves only Change.
                self.publish.set_disabled(!retryable);
                let _ = if retryable { self.retry.focus() } else { self.back.focus() };
            }
        }
    }

    /// Copies a value to the clipboard. Only the fixed status text is shown, never the value.
    async fn copy(self: Rc<Self>, value: String, announce: &str, is_link: bool) {
        let Some(window) = web_sys::window() else { return };
        let promise = window.navigator().clipboard().write_text(&value);
        let copied = JsFuture::from(promise).await.is_ok();
        // Ignore a late completion: Share something else may have started another upload.
        let field = if is_link { &self.link } else { &self.password };
        if self.result.hidden() || field.value() != value {
            return;
        }
        if !copied {
            return self.say("Copy did not work. Select the text and copy it yourself.");
        }
        if is_link {
            self.mark_busy(false);
            self.leave.set_hidden(true);
        }
        self.say(announce);
    }
}

const GENERIC_REVIEW: &str = "These files could not be reviewed. Check them and try again.";

/// Reads one selected file. `None` means the browser could not read it.
async fn read_file(file: &File) -> Option<SourceFile> {
    let buffer = JsFuture::from(file.array_buffer()).await.ok()?;
    let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
    let media_type = file.type_();
    Some(SourceFile { name: file.name(), media_type: if media_type.is_empty() { "application/octet-stream".to_owned() } else { media_type }, bytes })
}

/// The Sent tab: lists the person's shares and deletes one after an in-page confirm.
struct Sent {
    doc: Document,
    empty: HtmlElement,
    list: HtmlElement,
    confirm: HtmlElement,
    confirm_yes: HtmlButtonElement,
    confirm_no: HtmlButtonElement,
    status: HtmlElement,
    /// The share id waiting for the confirm, if any.
    pending: RefCell<Option<String>>,
    /// Bumped by every refresh, so a stale reply cannot replace a newer list or status.
    generation: Cell<u64>,
}

impl Sent {
    fn load(doc: &Document) -> Option<Self> {
        Some(Self {
            doc: doc.clone(),
            empty: by(doc, "share-sent-empty")?,
            list: by(doc, "share-sent-list")?,
            confirm: by(doc, "share-delete-confirm")?,
            confirm_yes: by(doc, "share-delete-yes")?,
            confirm_no: by(doc, "share-delete-no")?,
            status: by(doc, "share-status")?,
            pending: RefCell::new(None),
            generation: Cell::new(0),
        })
    }

    /// Loads the list. A failed load shows retry text unless preserving a delete outcome.
    /// Each call takes the next generation; only the newest reply may touch the DOM, so an older
    /// success or failure cannot overwrite a newer one.
    async fn refresh(self: Rc<Self>, transport: Rc<Browser>, preserve_status_on_error: bool) {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let list = match transport.get(flow::SHARES).await {
            Ok(reply) if reply.status == 200 => sent::parse(&reply.body),
            _ => None,
        };
        // A newer refresh started while this one was in flight; it owns the list and the status.
        if self.generation.get() != generation {
            return;
        }
        let Some(list) = list else {
            if !preserve_status_on_error {
                self.status.set_text_content(Some("Could not load your sent shares. Try again."));
            }
            return;
        };
        self.list.set_inner_html("");
        // The empty text is wrong when the list is empty only because older shares were left out.
        self.empty.set_hidden(!list.rows.is_empty() || list.omitted > 0);
        for row in &list.rows {
            let item = self.doc.create_element("li").ok();
            let Some(item) = item else { continue };
            let mut line = format!("{} · {} · {}", row.title, row.state, row.expires);
            for flag in &row.flags {
                line.push_str(" · ");
                line.push_str(flag);
            }
            item.set_text_content(Some(&line));
            for opened in &row.opens {
                let note = self.doc.create_element("div").ok();
                if let Some(note) = note {
                    note.set_text_content(Some(&format!("Opened {opened}")));
                    let _ = item.append_child(&note);
                }
            }
            let button = self.doc.create_element("button").ok();
            if let Some(button) = button {
                button.set_attribute("type", "button").ok();
                // The one delegated listener in `wire` reads this id back.
                button.set_attribute("data-share-id", &row.id).ok();
                button.set_text_content(Some("Delete"));
                let _ = item.append_child(&button);
            }
            let _ = self.list.append_child(&item);
        }
        if list.omitted > 0
            && let Ok(item) = self.doc.create_element("li")
        {
            item.set_text_content(Some(&sent::omitted_note(list.omitted)));
            let _ = self.list.append_child(&item);
        }
    }

    fn wire(self: &Rc<Self>, transport: Rc<Browser>) -> Result<(), JsValue> {
        let page = self.clone();
        let t = transport.clone();
        listen(self.confirm_yes.as_ref(), "click", move |_| spawn_local(page.clone().delete(t.clone())))?;
        let page = self.clone();
        listen(self.confirm_no.as_ref(), "click", move |_| page.close())?;
        // One delegated listener for every Delete button, installed once. Each button carries
        // `data-share-id`; a click on the button or its text node bubbles here.
        let page = self.clone();
        listen(self.list.as_ref(), "click", move |e| {
            // The click may land on a text node, which is not an Element; fall back to its parent.
            let target = e.target();
            let element = target
                .as_ref()
                .and_then(|t| t.dyn_ref::<Element>().cloned())
                .or_else(|| target.as_ref().and_then(|t| t.dyn_ref::<Node>()).and_then(|n| n.parent_element()));
            let Some(button) = element.and_then(|el| el.closest("button[data-share-id]").ok().flatten()) else {
                return;
            };
            if let Some(id) = button.get_attribute("data-share-id") {
                page.ask(id);
            }
        })?;
        // shell.js turns the Sent section into a tabpanel and toggles `hidden` on every switch.
        // Refresh each time the panel that holds the list becomes visible; no generated id is used.
        let Some(panel) = self.list.closest("[role=tabpanel]").ok().flatten() else { return Ok(()) };
        let page = self.clone();
        let shown = panel.clone();
        let callback = Closure::<dyn FnMut(js_sys::Array)>::new(move |_: js_sys::Array| {
            if !shown.has_attribute("hidden") {
                spawn_local(page.clone().refresh(transport.clone(), false));
            }
        });
        let observer = web_sys::MutationObserver::new(callback.as_ref().unchecked_ref())?;
        callback.forget();
        let init = web_sys::MutationObserverInit::new();
        init.set_attributes(true);
        init.set_attribute_filter(&js_sys::Array::of1(&JsValue::from_str("hidden")));
        observer.observe_with_options(&panel, &init)?;
        // The observer lives for the page's life, like the other listeners.
        std::mem::forget(observer);
        Ok(())
    }

    fn ask(&self, id: String) {
        *self.pending.borrow_mut() = Some(id);
        self.confirm.set_hidden(false);
        let _ = self.confirm_no.focus();
    }

    fn close(&self) {
        *self.pending.borrow_mut() = None;
        self.confirm.set_hidden(true);
    }

    async fn delete(self: Rc<Self>, transport: Rc<Browser>) {
        let Some(id) = self.pending.borrow_mut().take() else { return };
        self.confirm.set_hidden(true);
        let path = format!("{}/{id}", flow::SHARES);
        let deleted = matches!(transport.delete(&path).await, Ok(reply) if reply.status == 204);
        self.status.set_text_content(Some(if deleted { "Share deleted." } else { "Could not delete the share. Try again." }));
        self.clone().refresh(transport, true).await;
    }
}

/// The proxy's HTTP calls. Same origin, no cache, no redirects; only the bounded body is read.
struct Browser {
    window: web_sys::Window,
}

impl Transport for Browser {
    fn post_json(&self, path: &str, body: &[u8]) -> impl Future<Output = Result<Reply, ()>> {
        exchange(self.window.clone(), "POST", path.to_owned(), "application/json", body.to_vec())
    }

    fn put_part(&self, path: &str, bytes: &[u8]) -> impl Future<Output = Result<Reply, ()>> {
        exchange(self.window.clone(), "PUT", path.to_owned(), "application/octet-stream", bytes.to_vec())
    }

    fn get(&self, path: &str) -> impl Future<Output = Result<Reply, ()>> {
        exchange(self.window.clone(), "GET", path.to_owned(), "", Vec::new())
    }

    fn delete(&self, path: &str) -> impl Future<Output = Result<Reply, ()>> {
        exchange(self.window.clone(), "DELETE", path.to_owned(), "", Vec::new())
    }
}

async fn exchange(window: web_sys::Window, method: &'static str, path: String, content_type: &'static str, body: Vec<u8>) -> Result<Reply, ()> {
    let init = RequestInit::new();
    init.set_method(method);
    init.set_cache(RequestCache::NoStore);
    init.set_credentials(RequestCredentials::SameOrigin);
    init.set_redirect(RequestRedirect::Error);
    // GET and DELETE carry no body, so they set neither a body nor a Content-Type.
    if !body.is_empty() {
        let array: JsValue = js_sys::Uint8Array::from(body.as_slice()).into();
        init.set_body(&array);
        let headers = web_sys::Headers::new().map_err(|_| ())?;
        headers.set("Content-Type", content_type).map_err(|_| ())?;
        let headers: JsValue = headers.into();
        init.set_headers(&headers);
    }
    let request = Request::new_with_str_and_init(&path, &init).map_err(|_| ())?;
    let response: Response = JsFuture::from(window.fetch_with_request(&request)).await.map_err(|_| ())?.dyn_into().map_err(|_| ())?;
    let status = response.status();
    let Some(stream) = response.body() else { return Ok(Reply { status, body: Vec::new() }) };
    let reader: web_sys::ReadableStreamDefaultReader = stream.get_reader().unchecked_into();
    let mut bytes = Vec::new();
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(|_| ())?;
        if js_sys::Reflect::get(&chunk, &JsValue::from_str("done")).map_err(|_| ())?.as_bool() == Some(true) {
            break;
        }
        let value = js_sys::Reflect::get(&chunk, &JsValue::from_str("value")).map_err(|_| ())?;
        let part = js_sys::Uint8Array::new(&value);
        if u64::from(part.length()) > MAX_RESPONSE.saturating_sub(bytes.len() as u64) {
            let _ = JsFuture::from(reader.cancel()).await;
            return Err(());
        }
        bytes.extend(part.to_vec());
    }
    reader.release_lock();
    Ok(Reply { status, body: bytes })
}
