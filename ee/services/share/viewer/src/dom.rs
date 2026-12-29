//! The browser half of the flow (spec §10.3): the page's elements, the `fetch` calls to the
//! public surface, and the sequence from **Open message** to the downloads. All crypto,
//! parsing, validation and the file-name sanitiser come from [`linchpin_share_workflow`]; this
//! module only moves bytes and speaks.
//!
//! Every status goes through the page's `aria-live` region (`p#status`), and no status ever
//! contains the link, a key, a password or a file name. The note is written with
//! `textContent` only; downloads are `blob:` URLs the page never navigates to.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use zeroize::Zeroizing;

use linchpin_share_workflow::keys::Password;
use linchpin_share_workflow::link::Link;
use linchpin_share_workflow::manifest::Manifest;
use linchpin_share_workflow::wire::{self, ClaimRequest, ClaimResponse, ErrorCode, InfoRequest, InfoResponse, Scheme};
use linchpin_share_workflow::workflow::Recipient;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};

use crate::flow::{self, Failure};

/// What one open attempt works with: the link from the fragment and the `info` response.
/// `claim_auth` is populated after a successful claim so a transient download failure
/// can retry without re-calling `/claim` (which the server allows only once for read-once shares).
#[derive(Clone)]
struct Ready {
    link: Link,
    info: InfoResponse,
    claim_auth: Option<String>,
}

/// The page's elements (spec §10.1, §6.4). The ids are the viewer page's contract.
struct Page {
    document: web_sys::Document,
    status: web_sys::Element,
    needs_js: web_sys::HtmlElement,
    start: web_sys::HtmlElement,
    open: web_sys::HtmlButtonElement,
    password_area: web_sys::HtmlElement,
    password: web_sys::HtmlInputElement,
    password_submit: web_sys::HtmlButtonElement,
    message: web_sys::HtmlElement,
    note: web_sys::Element,
    files: web_sys::Element,
    urls: RefCell<DownloadUrls>,
}

#[derive(Default)]
struct DownloadUrls(Vec<String>);

impl Drop for DownloadUrls {
    fn drop(&mut self) {
        for url in &self.0 {
            let _ = web_sys::Url::revoke_object_url(url);
        }
    }
}

impl Page {
    fn load() -> Option<Self> {
        let document = web_sys::window()?.document()?;
        let el = |id: &str| document.get_element_by_id(id);
        Some(Self {
            document: document.clone(),
            status: el("status")?,
            needs_js: el("needs-js")?.unchecked_into(),
            start: el("start")?.unchecked_into(),
            open: el("open")?.unchecked_into(),
            password_area: el("password-area")?.unchecked_into(),
            password: el("password")?.unchecked_into(),
            password_submit: el("password-submit")?.unchecked_into(),
            message: el("message")?.unchecked_into(),
            note: el("note")?,
            files: el("files")?,
            urls: RefCell::new(DownloadUrls::default()),
        })
    }

    /// Announces a state change through the live region.
    fn say(&self, text: &str) {
        self.status.set_text_content(Some(text));
    }
}

/// Wasm entry point (spec §10.2): reveals the start area and wires the handlers. The module
/// itself does nothing until the recipient presses **Open message** (§10.3 step 1).
#[wasm_bindgen(start)]
pub fn start() {
    // A page missing its elements cannot be announced to; it stays as it was served.
    let _ = wire_page();
}

fn wire_page() -> Option<()> {
    let page = Rc::new(Page::load()?);
    let state: Rc<RefCell<Option<Ready>>> = Rc::new(RefCell::new(None));
    let busy = Rc::new(Cell::new(false));

    let on_open = {
        let page = page.clone();
        let state = state.clone();
        Closure::wrap(Box::new(move || {
            page.open.set_disabled(true);
            let page = page.clone();
            let state = state.clone();
            wasm_bindgen_futures::spawn_local(async move { open_message(&page, &state).await });
        }) as Box<dyn FnMut()>)
    };
    page.open.add_event_listener_with_callback("click", on_open.as_ref().unchecked_ref()).ok()?;
    on_open.forget();

    let on_submit = {
        let page = page.clone();
        let state = state.clone();
        let busy = busy.clone();
        Closure::wrap(Box::new(move || {
            let page = page.clone();
            let state = state.clone();
            let busy = busy.clone();
            wasm_bindgen_futures::spawn_local(async move { submit_password(&page, &state, &busy).await });
        }) as Box<dyn FnMut()>)
    };
    page.password_submit.add_event_listener_with_callback("click", on_submit.as_ref().unchecked_ref()).ok()?;
    on_submit.forget();

    let on_key = {
        let page = page.clone();
        let state = state.clone();
        let busy = busy.clone();
        Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| {
            if event.key() != "Enter" {
                return;
            }
            let page = page.clone();
            let state = state.clone();
            let busy = busy.clone();
            wasm_bindgen_futures::spawn_local(async move { submit_password(&page, &state, &busy).await });
        }) as Box<dyn FnMut(web_sys::KeyboardEvent)>)
    };
    page.password.add_event_listener_with_callback("keydown", on_key.as_ref().unchecked_ref()).ok()?;
    on_key.forget();
    page.needs_js.set_hidden(true);
    page.start.set_hidden(false);
    Some(())
}

/// §10.3 step 2: reads the fragment into memory and at once out of the address bar, before any
/// network call; then derives `L` and calls `info`.
async fn open_message(page: &Page, state: &RefCell<Option<Ready>>) {
    let Some(window) = web_sys::window() else { return };
    let location = window.location();
    let hash = Zeroizing::new(location.hash().unwrap_or_default());
    let pathname = location.pathname().unwrap_or_default();
    let search = location.search().unwrap_or_default();

    // The fragment leaves the address bar before anything else happens.
    let removed = window
        .history()
        .and_then(|history| history.replace_state_with_url(&JsValue::NULL, "", Some(&flow::path_without_fragment(&pathname, &search))));
    if removed.is_err() {
        page.say(flow::GENERIC);
        return;
    }

    let link = match Link::parse(&flow::link_text(&location.origin().unwrap_or_default(), &pathname, &hash)) {
        Ok(link) => link,
        Err(_) => {
            page.say(flow::WRONG_LINK);
            return;
        }
    };
    page.start.set_hidden(true);

    let proof = match Recipient::link_proof(&link) {
        Ok(proof) => proof,
        Err(_) => {
            page.say(flow::GENERIC);
            return;
        }
    };
    let body = match serde_json::to_string(&InfoRequest { link_proof: proof.encode() }) {
        Ok(body) => body,
        Err(_) => {
            page.say(flow::GENERIC);
            return;
        }
    };
    let reply = match request_json(&window, "POST", &wire::route::info(&link.id), None, Some(&body)).await {
        Ok(reply) => reply,
        Err(failure) => {
            page.say(&failure.message());
            return;
        }
    };
    let info = match flow::decode_ok::<InfoResponse>(reply.status, 200, &reply.body) {
        Ok(info) => info,
        Err(failure) => {
            page.say(&failure.message());
            return;
        }
    };
    if info.has_password {
        // §10.3 step 3: the password field shows; derivation waits for it.
        page.password_area.set_hidden(false);
        let _ = page.password.focus();
        page.say(flow::ENTER_PASSWORD);
        state.borrow_mut().replace(Ready { link, info, claim_auth: None });
    } else {
        let recipient = match Recipient::new(&link, &info.header, None) {
            Ok(recipient) => recipient,
            Err(_) => {
                page.say(flow::GENERIC);
                return;
            }
        };
        if let Err(failure) = finish_open(page, &window, &recipient, &link, &info, &mut None).await {
            page.say(&failure.message());
        }
    }
}

/// The password path (§10.3 steps 3–4): runs Argon2id off the painted frame, claims, then opens.
/// A wrong password returns to the field; everything else stops.
async fn submit_password(page: &Page, state: &RefCell<Option<Ready>>, busy: &Cell<bool>) {
    if busy.replace(true) {
        return;
    }
    page.password_submit.set_disabled(true);
    open_with_password(page, state).await;
    page.password_submit.set_disabled(false);
    busy.set(false);
}

async fn open_with_password(page: &Page, state: &RefCell<Option<Ready>>) {
    let Some(window) = web_sys::window() else { return };
    let Some(ready) = (*state.borrow()).clone() else { return };
    let value = Zeroizing::new(page.password.value());
    page.password.set_value("");
    if value.is_empty() {
        let _ = page.password.focus();
        page.say(flow::ENTER_PASSWORD);
        return;
    }
    page.say(flow::CHECKING);
    // Let the browser paint the status before Argon2id blocks the thread.
    yield_to_browser().await;

    let parsed = Password::new(value.as_str());
    // `Password` keeps its own zeroized copy; the typed text is dropped at once.
    drop(value);
    let password = match parsed {
        Ok(password) => password,
        Err(_) => {
            page.say(flow::GENERIC);
            return;
        }
    };
    let recipient = match Recipient::new(&ready.link, &ready.info.header, Some(&password)) {
        Ok(recipient) => recipient,
        Err(_) => {
            page.say(flow::GENERIC);
            return;
        }
    };
    let mut claim_auth = ready.claim_auth.clone();
    let result = finish_open(page, &window, &recipient, &ready.link, &ready.info, &mut claim_auth).await;
    match result {
        // Opened: no further submissions mean anything.
        Ok(()) => {
            state.borrow_mut().take();
        }
        Err(failure) => {
            page.say(&failure.message());
            let mut slot = state.borrow_mut();
            match (&failure.code, claim_auth) {
                // Attempts remain: back to the field.
                (Some(ErrorCode::WrongProof), _) => {
                    drop(slot);
                    let _ = page.password.focus();
                }
                // Network or protocol failure with a claim held: keep it so the next submit
                // retries the download, not the claim. A server-coded failure ends the flow.
                (None, Some(auth)) => {
                    if let Some(ready) = slot.as_mut() {
                        ready.claim_auth = Some(auth);
                    }
                    drop(slot);
                    let _ = page.password.focus();
                }
                // Nothing left to retry: stop.
                _ => {
                    slot.take();
                }
            }
        }
    }
}

/// Lets the browser run one timer tick — a `setTimeout(0)` promise — so the checking status is
/// on screen before the password derivation blocks the thread. The executor is forgotten per
/// attempt: the server's attempt limit bounds how many there can be.
async fn yield_to_browser() {
    // The callback runs during Promise construction, so a plain closure is enough; the timeout
    // only holds the JS `resolve` function.
    let promise = js_sys::Promise::new(&mut |resolve: js_sys::Function, _reject: js_sys::Function| {
        if let Some(window) = web_sys::window() {
            if window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 0).is_err() {
                let _ = resolve.call0(&JsValue::NULL);
            }
        } else {
            let _ = resolve.call0(&JsValue::NULL);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// §10.3 steps 4–6 from a derived `Recipient`: claim, download and decrypt every object, show
/// the note and the files, then tell the server. The files stay shown even if the telling fails.
/// `claim_auth` holds the claim's `Authorization` value once the claim succeeds. A caller that
/// keeps the slot across a failure can retry the download without a second claim, which a
/// read-once share refuses.
async fn finish_open(
    page: &Page,
    window: &web_sys::Window,
    recipient: &Recipient,
    link: &Link,
    info: &InfoResponse,
    claim_auth: &mut Option<String>,
) -> Result<(), Failure> {
    if claim_auth.is_none() {
        let body = serde_json::to_string(&ClaimRequest { link_proof: recipient.link_proof.encode(), open_proof: recipient.open_proof.encode() })
            .map_err(|_| Failure::generic())?;
        let reply = request_json(window, "POST", &wire::route::claim(&link.id), None, Some(&body)).await?;
        let claim = flow::decode_ok::<ClaimResponse>(reply.status, 200, &reply.body)?;
        let token = wire::Token::parse(&claim.claim_token).map_err(|_| Failure::generic())?;
        *claim_auth = Some(wire::authorization(Scheme::Claim, &token));
    }
    let auth = claim_auth.clone().ok_or_else(Failure::generic)?;

    // The manifest is object 0.
    page.say(flow::OPENING);
    let bytes = fetch_object(window, &auth, link, 0, &info.header).await?;
    let manifest = recipient.manifest(&info.header, &bytes).map_err(|_| Failure::generic())?;

    let names = manifest.safe_names();
    let mut downloads = Vec::new();
    for k in 0..manifest.files.len() {
        let index = u32::try_from(k + 1).map_err(|_| Failure::generic())?;
        page.say(&flow::downloading(k + 1, manifest.files.len()));
        let bytes = fetch_object(window, &auth, link, index, &info.header).await?;
        let plain = recipient.file(&manifest, index, &bytes).map_err(|_| Failure::generic())?;
        let name = names.get(k).ok_or_else(Failure::generic)?.clone();
        downloads.push((name, plain.len() as u64, plain));
    }

    // §10.3 step 5: the note as text, each file as an octet-stream blob.
    show_message(page, &manifest, &downloads)?;
    drop(downloads);

    // §10.3 step 6: tell the server; whatever happens, the files stay shown.
    let told = matches!(
        request_json(window, "POST", &wire::route::complete(&link.id), Some(&auth), None).await,
        Ok(reply) if reply.status == 204
    );
    page.say(if told { if info.read_once { flow::OPENED_DELETED } else { flow::OPENED } } else { flow::OPENED_NOT_TOLD });
    Ok(())
}

/// The manifest object's ciphertext size from the header.
fn object_size(header: &linchpin_share_workflow::header::Header, index: u32) -> Result<u64, Failure> {
    header.objects.iter().find(|o| o.i == index).map(|o| o.size).ok_or_else(Failure::generic)
}

/// Downloads one object with the claim authorization and checks its length before decrypting.
async fn fetch_object(
    window: &web_sys::Window,
    auth: &str,
    link: &Link,
    index: u32,
    header: &linchpin_share_workflow::header::Header,
) -> Result<Vec<u8>, Failure> {
    let expected = object_size(header, index)?;
    let reply = request(window, "GET", &wire::route::object(&link.id, index), Some(auth), None, expected).await?;
    if reply.status != 200 {
        return Err(flow::error_failure(reply.status, &reply.body));
    }
    if reply.body.len() as u64 != expected {
        return Err(Failure::generic());
    }
    Ok(reply.body)
}

/// Writes the note and builds one download link per file (§10.3 step 5, §9.2).
fn show_message(page: &Page, manifest: &Manifest, downloads: &[(String, u64, Vec<u8>)]) -> Result<(), Failure> {
    let fragment = page.document.create_document_fragment();
    let mut urls = DownloadUrls::default();
    for (name, size, bytes) in downloads {
        let item = page.document.create_element("li").map_err(js_failure)?;
        let anchor: web_sys::HtmlAnchorElement = page.document.create_element("a").map_err(js_failure)?.unchecked_into();
        let parts = js_sys::Array::new();
        parts.push(&js_sys::Uint8Array::from(bytes.as_slice()));
        let bag = web_sys::BlobPropertyBag::new();
        bag.set_type("application/octet-stream");
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts.into(), &bag).map_err(js_failure)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(js_failure)?;
        anchor.set_href(&url);
        urls.0.push(url);
        anchor.set_download(name);
        anchor.set_text_content(Some(&format!("Download {name} ({})", wire::size_label(*size))));
        item.append_child(&anchor).map_err(js_failure)?;
        fragment.append_child(&item).map_err(js_failure)?;
    }
    page.files.set_text_content(None);
    page.files.append_child(&fragment).map_err(js_failure)?;
    page.urls.replace(urls);
    page.note.set_text_content(Some(manifest.note.as_str()));
    page.password_area.set_hidden(true);
    page.message.set_hidden(false);
    page.message.set_attribute("tabindex", "-1").map_err(js_failure)?;
    let _ = page.message.focus();
    Ok(())
}

fn js_failure(_: JsValue) -> Failure {
    Failure::generic()
}

/// One HTTP exchange with the public surface (share-v1 §2, §4): no credentials, no cache, no
/// redirects. A `body` goes out as JSON; the reply comes back with its status and raw bytes.
struct Reply {
    status: u16,
    body: Vec<u8>,
}

const MAX_JSON: u64 = 64 * 1024;

async fn request_json(window: &web_sys::Window, method: &str, url: &str, auth: Option<&str>, body: Option<&str>) -> Result<Reply, Failure> {
    request(window, method, url, auth, body, MAX_JSON).await
}

async fn request(window: &web_sys::Window, method: &str, url: &str, auth: Option<&str>, body: Option<&str>, limit: u64) -> Result<Reply, Failure> {
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    init.set_cache(web_sys::RequestCache::NoStore);
    init.set_credentials(web_sys::RequestCredentials::Omit);
    init.set_redirect(web_sys::RequestRedirect::Error);
    let headers = web_sys::Headers::new().map_err(js_failure)?;
    if let Some(body) = body {
        init.set_body(&JsValue::from_str(body));
        headers.set("Content-Type", "application/json").map_err(js_failure)?;
    }
    if let Some(auth) = auth {
        headers.set("Authorization", auth).map_err(js_failure)?;
    }
    let headers_value: JsValue = headers.into();
    init.set_headers(&headers_value);

    let request = web_sys::Request::new_with_str_and_init(url, &init).map_err(js_failure)?;
    let response = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&request)).await.map_err(js_failure)?;
    let response: web_sys::Response = response.unchecked_into();
    let status = response.status();
    let limit = if status >= 400 { MAX_JSON } else { limit };
    if let Some(length) = response.headers().get("Content-Length").map_err(js_failure)?
        && length.parse::<u64>().map_err(|_| Failure::generic())? > limit
    {
        return Err(Failure::generic());
    }
    if method == "GET" && status == 200 && response.headers().get("Content-Type").map_err(js_failure)?.as_deref() != Some("application/octet-stream")
    {
        return Err(Failure::generic());
    }
    let Some(stream) = response.body() else { return Ok(Reply { status, body: Vec::new() }) };
    let reader: web_sys::ReadableStreamDefaultReader = stream.get_reader().unchecked_into();
    let mut bytes = Vec::new();
    loop {
        let chunk = wasm_bindgen_futures::JsFuture::from(reader.read()).await.map_err(js_failure)?;
        if js_sys::Reflect::get(&chunk, &JsValue::from_str("done")).map_err(js_failure)?.as_bool() == Some(true) {
            break;
        }
        let value = js_sys::Reflect::get(&chunk, &JsValue::from_str("value")).map_err(js_failure)?;
        let chunk = js_sys::Uint8Array::new(&value);
        if u64::from(chunk.length()) > limit.saturating_sub(bytes.len() as u64) {
            let _ = wasm_bindgen_futures::JsFuture::from(reader.cancel()).await;
            return Err(Failure::generic());
        }
        bytes.extend(chunk.to_vec());
    }
    reader.release_lock();
    Ok(Reply { status, body: bytes })
}
