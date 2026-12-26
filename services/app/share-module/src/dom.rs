//! The browser half of the share module: it wires the `/app/share` page to [`crate::flow`]. Keys,
//! passwords and plaintext stay in this module's memory; only ciphertext and the share envelope
//! leave it, through linchpin-app's same-origin proxy. Status texts never carry a link, key,
//! password or file name.

use crate::flow::{self, Reply, Stop, Transport};
use crate::qr;
use linchpin_share_workflow::password;
use linchpin_share_workflow::workflow::{Options, SourceFile, Workflow};
use linchpin_share_workflow::{Error as WorkflowError, Result as WorkflowResult};
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Event, EventTarget, File, HtmlButtonElement, HtmlElement, HtmlFormElement, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement,
    Request, RequestCache, RequestCredentials, RequestInit, RequestRedirect, Response,
};

/// Bounds every response body the module reads, to the same limit the sender API applies.
const MAX_RESPONSE: u64 = linchpin_share_workflow::wire::MAX_SHARE_LIST_BYTES as u64;
/// The sender's review limit: at most 100 MiB in total.
const MAX_TOTAL: u64 = linchpin_share_workflow::manifest::MAX_TOTAL;

thread_local! {
    /// The reviewed share, held between Review and Publish, and between a failed publish and Retry.
    static WORKFLOW: RefCell<Option<(Workflow, bool)>> = const { RefCell::new(None) };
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
    /// The parts of the left panel that only a draft may change.
    setup: [HtmlElement; 2],
    draft: HtmlElement,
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
    page.show(Step::Draft);
    Ok(())
}

/// The one step the workspace shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Draft,
    Review,
    Result,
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
            setup: [by(&doc, "share-setup-fields")?, by(&doc, "share-file-fields")?],
            draft: by(&doc, "share-draft")?,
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
                page.review.set_disabled(page.draft.hidden());
            });
        })?;
        let page = self.clone();
        listen(self.password_on.as_ref(), "change", move |_| page.password_warning.set_hidden(page.password_on.checked()))?;
        let page = self.clone();
        listen(self.publish.as_ref(), "click", move |_| spawn_local(page.clone().publish()))?;
        let page = self.clone();
        listen(self.back.as_ref(), "click", move |_| page.clone().change())?;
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

    /// Shows one step in the workspace, with its own actions in the header. The setup beside it
    /// can change only while the share is a draft. A disabled Review also stops Enter in another
    /// field from submitting the form.
    fn show(&self, step: Step) {
        self.draft.set_hidden(step != Step::Draft);
        self.reviewed.set_hidden(step != Step::Review);
        self.result.set_hidden(step != Step::Result);
        self.review.set_hidden(step != Step::Draft);
        self.review.set_disabled(step != Step::Draft);
        self.back.set_hidden(step != Step::Review);
        self.publish.set_hidden(step != Step::Review);
        self.publish.set_text_content(Some("Publish"));
        for fields in &self.setup {
            let _ = fields.toggle_attribute_with_force("disabled", step != Step::Draft);
        }
        let _ = self.compose.dataset().set("step", if step == Step::Result { "result" } else { "edit" });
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
        for button in [&self.publish, &self.back, &self.new_share] {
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
        WORKFLOW.with(|c| *c.borrow_mut() = Some((w, false)));
        self.show(Step::Review);
        self.publish.set_disabled(false);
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

    /// Returns to the compose form. The reviewed workflow is dropped, and a failed publish is
    /// cancelled.
    fn change(self: Rc<Self>) {
        let dropped = WORKFLOW.with(|c| c.borrow_mut().take());
        self.show(Step::Draft);
        let _ = self.review.focus();
        self.say("");
        if let (Some((w, commit_open)), Some(window)) = (dropped, web_sys::window()) {
            spawn_local(async move {
                let told = flow::abandon(&w, commit_open, &Browser { window }).await;
                // A new review has its own status.
                if let Some(text) = told.filter(|_| !self.draft.hidden()) {
                    self.say(text);
                }
            });
        }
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
        self.password_row.set_hidden(true);
        self.link.set_value("");
        self.password.set_value("");
        self.set_busy(false);
        self.show(Step::Draft);
        let _ = self.files.focus();
        self.say("");
    }

    /// Publishes the reviewed share, or repeats a failed one. The workflow is taken out for the
    /// call and put back afterwards, so Retry has the same plan.
    async fn publish(self: Rc<Self>) {
        let Some((mut w, mut commit_open)) = WORKFLOW.with(|c| c.borrow_mut().take()) else { return self.say(Stop::Retry.message()) };
        let Some(window) = web_sys::window() else { return self.say(Stop::Retry.message()) };
        self.set_busy(true);
        let transport = Browser { window };
        let mut rng = random;
        let result = flow::publish(&mut w, &transport, &self.origin, &mut rng, &mut commit_open).await;
        let password = w.options().password.as_ref().map(|p| p.expose().to_owned());
        WORKFLOW.with(|c| *c.borrow_mut() = Some((w, commit_open)));
        match result {
            Ok(done) => {
                // The link fields are in this form, so clear the draft before they are filled.
                self.form.reset();
                self.link.set_value(&done.link);
                // The link only; the password never reaches the QR code.
                self.qr_svg.set_inner_html(&qr::svg(&done.link).unwrap_or_default());
                self.qr.set_hidden(self.qr_svg.child_element_count() == 0);
                self.password_row.set_hidden(password.is_none());
                self.password.set_value(password.as_deref().unwrap_or(""));
                self.show(Step::Result);
                // Keep data-share-busy until the link is copied, but let the person act.
                self.new_share.set_disabled(false);
                let _ = self.link.focus();
                self.say("Published. Copy the link to send it.");
            }
            Err(stop) => {
                self.say(stop.message());
                let retryable = stop.retryable();
                self.set_busy(false);
                // A stop that Retry cannot fix leaves only Change.
                self.publish.set_disabled(!retryable);
                self.publish.set_text_content(Some(if retryable { "Retry" } else { "Publish" }));
                let _ = if retryable { self.publish.focus() } else { self.back.focus() };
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

    fn delete(&self, path: &str) -> impl Future<Output = Result<Reply, ()>> {
        exchange(self.window.clone(), "DELETE", path.to_owned(), "application/json", Vec::new())
    }
}

async fn exchange(window: web_sys::Window, method: &'static str, path: String, content_type: &'static str, body: Vec<u8>) -> Result<Reply, ()> {
    let init = RequestInit::new();
    init.set_method(method);
    init.set_cache(RequestCache::NoStore);
    init.set_credentials(RequestCredentials::SameOrigin);
    init.set_redirect(RequestRedirect::Error);
    let array: JsValue = js_sys::Uint8Array::from(body.as_slice()).into();
    init.set_body(&array);
    let headers = web_sys::Headers::new().map_err(|_| ())?;
    headers.set("Content-Type", content_type).map_err(|_| ())?;
    let headers: JsValue = headers.into();
    init.set_headers(&headers);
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
