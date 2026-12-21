//! Same-origin draft and deliberate-send workflow. All document data stays in memory here.
use super::{Open, Page, Recipient, SigningOrder, by, listen, listen_key, worker_open, worker_reset};
use crate::flow::Flow;
use crate::package::{PackageDraft, Recipient as PackageRecipient, SigningOrder as PackageOrder};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    BeforeUnloadEvent, Document, Element, HtmlButtonElement, HtmlElement, HtmlFieldSetElement, HtmlInputElement, HtmlTextAreaElement, Request,
    RequestCache, RequestCredentials, RequestInit, RequestRedirect, Response,
};

const ROOT: &str = "/app/sign/api";
const MAX_REPLY: usize = 15 * 1024 * 1024;

#[derive(Clone, Deserialize)]
struct Destination {
    destination_id: String,
    destination_name: String,
    firm_mail_ready: bool,
}
#[derive(Clone, Deserialize)]
struct DraftMeta {
    id: String,
    revision: String,
    status: String,
}
#[derive(Deserialize)]
struct Stored {
    id: String,
    revision: String,
    status: String,
    pdf: String,
    package: Value,
}

struct Workspace {
    page: Rc<Page>,
    editor: HtmlFieldSetElement,
    field_editor: HtmlFieldSetElement,
    draft_controls: HtmlFieldSetElement,
    title: HtmlInputElement,
    message: HtmlTextAreaElement,
    destination_label: HtmlElement,
    drafts: HtmlElement,
    refresh: HtmlButtonElement,
    save: HtmlButtonElement,
    review: HtmlButtonElement,
    delete: HtmlButtonElement,
    reviewed: HtmlElement,
    summary: HtmlElement,
    send: HtmlButtonElement,
    edit: HtmlButtonElement,
    check: HtmlButtonElement,
    invitations: HtmlButtonElement,
    lifecycle: HtmlElement,
    records: HtmlElement,
    records_refresh: HtmlButtonElement,
    copy_resend: HtmlButtonElement,
    mail_label: HtmlElement,
    mail: RefCell<Option<String>>,
    flow: RefCell<Flow>,
    destination: RefCell<Option<Destination>>,
    reviewing: Cell<bool>,
    save_uncertain: Cell<bool>,
    saved_package: RefCell<Option<Value>>,
    /// Firm default message for a new draft; empty until fetched or when the fetch fails.
    default_message: RefCell<String>,
    /// Bumped when a stored draft replaces the form or the page locks. A default fetch
    /// from an older value may still fill `default_message`, but never the form.
    draft_gen: Cell<u32>,
}

pub(super) fn editor_enabled(doc: &Document) -> bool {
    by::<HtmlFieldSetElement>(doc, "sign-editor").is_some_and(|e| !e.disabled())
}

pub(super) fn start(page: Rc<Page>) -> Result<(), JsValue> {
    let doc = &page.doc;
    let missing = || JsValue::from_str("Sign workspace elements are missing");
    let w = Rc::new(Workspace {
        editor: by(doc, "sign-editor").ok_or_else(missing)?,
        field_editor: by(doc, "sign-field-editor").ok_or_else(missing)?,
        draft_controls: by(doc, "sign-draft-controls").ok_or_else(missing)?,
        title: by(doc, "sign-pkg-title").ok_or_else(missing)?,
        message: by(doc, "sign-pkg-message").ok_or_else(missing)?,
        destination_label: by(doc, "sign-destination").ok_or_else(missing)?,
        drafts: by(doc, "sign-drafts").ok_or_else(missing)?,
        refresh: by(doc, "sign-refresh").ok_or_else(missing)?,
        save: by(doc, "sign-save").ok_or_else(missing)?,
        review: by(doc, "sign-review").ok_or_else(missing)?,
        delete: by(doc, "sign-delete").ok_or_else(missing)?,
        reviewed: by(doc, "sign-reviewed").ok_or_else(missing)?,
        summary: by(doc, "sign-summary").ok_or_else(missing)?,
        send: by(doc, "sign-send").ok_or_else(missing)?,
        edit: by(doc, "sign-edit").ok_or_else(missing)?,
        check: by(doc, "sign-check").ok_or_else(missing)?,
        invitations: by(doc, "sign-invitations").ok_or_else(missing)?,
        lifecycle: by(doc, "sign-lifecycle").ok_or_else(missing)?,
        records: by(doc, "sign-records").ok_or_else(missing)?,
        records_refresh: by(doc, "sign-records-refresh").ok_or_else(missing)?,
        copy_resend: by(doc, "sign-copy-resend").ok_or_else(missing)?,
        mail_label: by(doc, "sign-mail-state").ok_or_else(missing)?,
        mail: RefCell::new(None),
        flow: RefCell::new(Flow::default()),
        destination: RefCell::new(None),
        reviewing: Cell::new(false),
        save_uncertain: Cell::new(false),
        saved_package: RefCell::new(None),
        default_message: RefCell::new(String::new()),
        draft_gen: Cell::new(0),
        page: page.clone(),
    });
    // The picker is outside the editor fieldset, so its change must invalidate
    // review even when a synthetic event bypasses the disabled control.
    let p = w.clone();
    listen(&w.page.file, "change", move |_| {
        p.file_changed();
        let page = p.page.clone();
        spawn_local(async move { page.choose().await });
    })?;
    for editor in [&w.editor, &w.field_editor] {
        for event in ["input", "change"] {
            let p = w.clone();
            listen(editor.as_ref(), event, move |_| p.changed())?;
        }
        let p = w.clone();
        listen(editor.as_ref(), "click", move |e| {
            let Some(target) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
            if target.closest("#sign-recip-add, #sign-recip-list button, #sign-field-add, #sign-field-delete").ok().flatten().is_some() {
                p.changed();
            }
        })?;
    }
    let p = w.clone();
    listen(w.page.overlay.as_ref(), "click", move |_| p.changed())?;
    let p = w.clone();
    listen_key(w.page.overlay.as_ref(), "keydown", move |e| {
        if matches!(e.key().as_str(), "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Delete" | "Backspace")
            && e.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|el| el.closest("#sign-overlay").ok().flatten()).is_some()
        {
            p.changed();
        }
    })?;
    let p = w.clone();
    listen(w.refresh.as_ref(), "click", move |_| spawn_local(p.clone().refresh()))?;
    let p = w.clone();
    listen(w.save.as_ref(), "click", move |_| spawn_local(p.clone().save()))?;
    let p = w.clone();
    listen(w.review.as_ref(), "click", move |_| spawn_local(p.clone().review()))?;
    let p = w.clone();
    listen(w.delete.as_ref(), "click", move |_| spawn_local(p.clone().delete()))?;
    let p = w.clone();
    listen(w.send.as_ref(), "click", move |_| spawn_local(p.clone().send()))?;
    let p = w.clone();
    listen(w.check.as_ref(), "click", move |_| spawn_local(p.clone().check_status()))?;
    let p = w.clone();
    listen(w.invitations.as_ref(), "click", move |_| spawn_local(p.clone().invitations()))?;
    let p = w.clone();
    listen(w.records_refresh.as_ref(), "click", move |_| spawn_local(p.clone().refresh_records()))?;
    let p = w.clone();
    listen(w.copy_resend.as_ref(), "click", move |_| spawn_local(p.clone().resend_copy()))?;
    let p = w.clone();
    listen(w.records.as_ref(), "click", move |e| {
        let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        let Some(id) = el.get_attribute("data-delete") else { return };
        spawn_local(p.clone().delete_record(id));
    })?;
    let p = w.clone();
    listen(w.edit.as_ref(), "click", move |_| {
        p.close_review();
        let _ = p.title.focus();
    })?;
    let p = w.clone();
    listen(w.drafts.as_ref(), "click", move |e| {
        let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        let Some(id) = el.get_attribute("data-open") else { return };
        spawn_local(p.clone().open(id));
    })?;
    let p = w.clone();
    let cb = Closure::<dyn FnMut(BeforeUnloadEvent)>::new(move |e: BeforeUnloadEvent| {
        let f = p.flow.borrow();
        if f.dirty || f.busy {
            e.prevent_default();
            e.set_return_value("");
        }
    });
    web_sys::window().ok_or_else(missing)?.add_event_listener_with_callback("beforeunload", cb.as_ref().unchecked_ref())?;
    cb.forget();
    w.sync();
    spawn_local(w.clone().load_default_message());
    spawn_local(w.refresh());
    Ok(())
}

impl Workspace {
    /// A confirmed signed-out reply locks this page until a fresh authenticated load.
    async fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value), ()> {
        if self.flow.borrow().signed_out {
            return Err(());
        }
        let response = request(method, path, body).await?;
        // Judge the reply after the await: an earlier 401 may have locked the page while it was pending.
        if !self.flow.borrow_mut().accepts_reply(response.0, &response.1) {
            if self.flow.borrow().signed_out && !self.page.signed_out.get() {
                self.lock_signed_out();
            }
            return Err(());
        }
        Ok(response)
    }

    fn lock_signed_out(&self) {
        self.draft_gen.set(self.draft_gen.get().wrapping_add(1));
        self.default_message.borrow_mut().clear();
        self.page.signed_out.set(true);
        self.page.render_gen.set(self.page.render_gen.get().wrapping_add(1));
        worker_reset();
        self.page.workspace.set_hidden(true);
        self.page.viewer.set_hidden(true);
        self.page.clear_thumbnail();
        *self.page.open.borrow_mut() = None;
        *self.page.state.borrow_mut() = super::State::new();
        self.page.canvas.set_width(0);
        self.page.canvas.set_height(0);
        let _ = self.page.canvas.remove_attribute("aria-label");
        self.page.page_label.set_text_content(None);
        self.page.clear_overlay();
        self.page.file.set_value("");
        self.title.set_value("");
        self.message.set_value("");
        self.page.recip_name.set_value("");
        self.page.recip_email.set_value("");
        self.page.rebuild_recip_list();
        self.page.rebuild_field_recip_options();
        self.page.clear_recip_errors();
        self.summary.set_text_content(None);
        self.drafts.set_text_content(None);
        self.destination_label.set_text_content(None);
        self.mail_label.set_text_content(None);
        *self.saved_package.borrow_mut() = None;
        *self.destination.borrow_mut() = None;
        *self.mail.borrow_mut() = None;
        self.reviewing.set(false);
        self.reviewed.set_hidden(true);
        self.sync();
        self.page.say("");
        self.page.status.set_tab_index(-1);
        let _ = self.page.status.focus();
    }

    fn sync(&self) {
        let f = self.flow.borrow();
        let reviewing = self.reviewing.get();
        self.editor.set_disabled(!f.editable() || reviewing);
        self.field_editor.set_disabled(!f.editable() || reviewing);
        // The picker lives in the preview, outside the disabled editor fieldset:
        // replacing the PDF mid-review must not leave the old review sendable.
        self.page.file.set_disabled(!f.editable() || reviewing);
        self.page.file.set_hidden(reviewing);
        if let Ok(buttons) = self.page.overlay.query_selector_all("button[data-field-id]") {
            for index in 0..buttons.length() {
                if let Some(button) = buttons.item(index).and_then(|node| node.dyn_into::<HtmlButtonElement>().ok()) {
                    button.set_disabled(!f.editable() || reviewing);
                }
            }
        }
        self.draft_controls.set_disabled(f.signed_out || f.busy || reviewing);
        if f.signed_out {
            self.page.prev.set_disabled(true);
            self.page.next.set_disabled(true);
        }
        self.save.set_disabled(!f.editable() || reviewing || self.save_uncertain.get());
        self.review.set_disabled(!f.reviewable() || reviewing || self.save_uncertain.get());
        self.delete.set_disabled(!f.editable() || f.saved.is_none() || reviewing || self.save_uncertain.get());
        self.refresh.set_disabled(f.signed_out || f.busy || reviewing);
        self.send.set_disabled(f.signed_out || f.busy);
        self.edit.set_disabled(f.signed_out || f.busy);
        self.check.set_disabled(f.signed_out || f.busy);
        self.check.set_hidden(f.saved.is_none());
        let accepted = f.saved.as_ref().is_some_and(|s| s.status == "send_accepted");
        self.invitations.set_hidden(!accepted || self.mail.borrow().as_deref() != Some("pending"));
        self.copy_resend.set_hidden(true); // shown by check_status when a record is filed
        self.records_refresh.set_disabled(f.signed_out || f.busy);
        self.invitations.set_disabled(f.signed_out || f.busy);
        if let Some(body) = self.page.doc.body() {
            if f.busy || f.dirty || reviewing {
                let _ = body.dataset().set("signBusy", "1");
            } else {
                body.dataset().delete("signBusy");
            }
        }
    }
    fn changed(&self) {
        if !self.editor.disabled() {
            self.flow.borrow_mut().edited();
            self.sync();
        }
    }
    fn file_changed(&self) {
        self.flow.borrow_mut().edited();
        self.reviewing.set(false);
        self.reviewed.set_hidden(true);
        self.sync();
    }
    fn close_review(&self) {
        self.flow.borrow_mut().invalidate_review();
        self.reviewing.set(false);
        self.reviewed.set_hidden(true);
        self.sync();
    }
    fn busy(&self, on: bool) {
        self.flow.borrow_mut().busy = on;
        self.sync();
    }
    fn confirm_discard(&self) -> bool {
        !self.flow.borrow().dirty
            || web_sys::window().and_then(|w| w.confirm_with_message("Discard unsaved changes and open another draft?").ok()).unwrap_or(false)
    }
    fn snapshot(&self) -> Result<(PackageDraft, std::sync::Arc<Vec<u8>>, usize), &'static str> {
        let open = self.page.open.borrow();
        let o = open.as_ref().ok_or("Choose a PDF first.")?;
        if !self.page.recip_name.value().trim().is_empty() || !self.page.recip_email.value().trim().is_empty() {
            return Err("Add or clear the recipient being entered before saving or reviewing.");
        }
        let state = self.page.state.borrow();
        let draft = PackageDraft {
            title: self.title.value(),
            message: self.message.value(),
            order: if state.signing_order == SigningOrder::Parallel { PackageOrder::Parallel } else { PackageOrder::Sequential },
            recipients: state.recipients.iter().map(|r| PackageRecipient { name: r.name.clone(), email: r.email.clone() }).collect(),
            fields: state.fields.clone(),
        };
        Ok((draft, o.bytes.clone(), o.page_count))
    }
    /// Fetches the firm default message once. A failure keeps the field empty.
    /// A value the user already typed or a loaded draft message is never replaced.
    async fn load_default_message(self: Rc<Self>) {
        let generation = self.draft_gen.get();
        let Ok((200, v)) = self.request("GET", &format!("{ROOT}/defaults"), None).await else { return };
        let Some(text) = v.get("message").and_then(Value::as_str) else { return };
        // A same-session default may be cached for the next new draft, but never after a lock.
        if self.page.signed_out.get() {
            return;
        }
        *self.default_message.borrow_mut() = text.to_owned();
        if self.draft_gen.get() == generation && self.flow.borrow().untouched_new_draft() && self.message.value().is_empty() {
            self.message.set_value(text);
        }
    }
    async fn refresh(self: Rc<Self>) {
        if self.flow.borrow().busy || self.reviewing.get() {
            return;
        }
        self.busy(true);
        let dest = self.request("GET", &format!("{ROOT}/destination"), None).await;
        let list = self.request("GET", &format!("{ROOT}/drafts"), None).await;
        if let Ok((200, v)) = dest {
            if let Ok(d) = serde_json::from_value::<Destination>(v) {
                self.destination_label.set_text_content(Some(&format!(
                    "Destination: {}. {}",
                    d.destination_name,
                    if d.firm_mail_ready { "Firm mail is ready." } else { "Firm mail is unavailable." }
                )));
                *self.destination.borrow_mut() = Some(d);
            } else {
                *self.destination.borrow_mut() = None;
                self.destination_label.set_text_content(Some("Destination unavailable."));
            }
        } else {
            *self.destination.borrow_mut() = None;
            self.destination_label.set_text_content(Some("Destination unavailable."));
        }
        match list {
            Ok((200, value)) => match serde_json::from_value::<Vec<DraftMeta>>(value) {
                Ok(items) => {
                    self.list(&items);
                    self.page.say("Draft list refreshed.");
                }
                Err(_) => self.page.say("Draft list could not be read."),
            },
            _ => self.page.say("Draft list is unavailable. Reconnect and refresh."),
        }
        self.busy(false);
    }
    fn list(&self, items: &[DraftMeta]) {
        self.drafts.set_text_content(None);
        for item in items {
            if !valid_id(&item.id) || item.revision.is_empty() {
                continue;
            }
            let Ok(li) = self.page.doc.create_element("li") else { continue };
            let Ok(button) = self.page.doc.create_element("button") else { continue };
            let _ = button.set_attribute("type", "button");
            let _ = button.set_attribute("data-open", &item.id);
            button.set_text_content(Some(&format!("Open draft {} ({})", item.id, item.status)));
            let _ = li.append_child(&button);
            let _ = self.drafts.append_child(&li);
        }
    }
    async fn save(self: Rc<Self>) {
        if !self.flow.borrow().editable() || self.reviewing.get() || self.save_uncertain.get() {
            return;
        }
        if self.flow.borrow().saved.as_ref().is_some_and(|s| matches!(s.status.as_str(), "rejected" | "allowance_exhausted"))
            && !self.flow.borrow().dirty
        {
            return self.page.say("Edit the request before saving a fresh revision.");
        }
        let (draft, bytes, pages) = match self.snapshot() {
            Ok(x) => x,
            Err(e) => return self.page.say(e),
        };
        let snap = match draft.snapshot(&bytes, pages) {
            Ok(x) => x,
            Err(e) => return self.page.say(&format!("Cannot save draft: {e}")),
        };
        let package = match serde_json::to_value(&snap) {
            Ok(x) => x,
            Err(_) => return self.page.say("Cannot prepare draft."),
        };
        let current = self.flow.borrow().saved.clone();
        if current.as_ref().is_some_and(|s| matches!(s.status.as_str(), "rejected" | "allowance_exhausted"))
            && self.saved_package.borrow().as_ref() == Some(&package)
        {
            return self.page.say("Change the request before saving a fresh revision.");
        }
        let (method, path, body) = if let Some(s) = &current {
            (
                "PUT",
                format!("{ROOT}/drafts/{}", s.id),
                json!({"pdf":STANDARD.encode(bytes.as_slice()), "package":package.clone(), "revision":s.revision}),
            )
        } else {
            ("POST", format!("{ROOT}/drafts"), json!({"pdf":STANDARD.encode(bytes.as_slice()), "package":package.clone()}))
        };
        self.busy(true);
        self.save_uncertain.set(true);
        let response = self.request(method, &path, Some(body)).await;
        match response {
            Ok((status, value)) if (200..300).contains(&status) => match serde_json::from_value::<DraftMeta>(value) {
                Ok(meta)
                    if valid_id(&meta.id)
                        && !meta.revision.is_empty()
                        && meta.status == "draft"
                        && current.as_ref().is_none_or(|old| old.id == meta.id && old.revision != meta.revision) =>
                {
                    self.flow.borrow_mut().saved(meta.id, meta.revision, meta.status);
                    self.save_uncertain.set(false);
                    *self.saved_package.borrow_mut() = Some(package);
                    self.page.say("Draft saved to the Linchpin API. Review it before sending.");
                }
                _ => self.page.say("Save outcome is unknown. Refresh drafts before trying again."),
            },
            _ => self.page.say("Draft was not confirmed saved. Refresh drafts before trying again."),
        }
        self.busy(false);
    }
    /// Accepted requests are status-only; release any previously displayed document.
    fn clear_accepted_document(&self) {
        // Any default fetch started before this clear must not fill the replaced form.
        self.draft_gen.set(self.draft_gen.get().wrapping_add(1));
        self.page.render_gen.set(self.page.render_gen.get().wrapping_add(1));
        worker_reset();
        *self.page.open.borrow_mut() = None;
        *self.page.state.borrow_mut() = super::State::new();
        self.page.viewer.set_hidden(true);
        self.page.clear_thumbnail();
        self.editor.set_hidden(true);
        self.page.canvas.set_width(0);
        self.page.canvas.set_height(0);
        let _ = self.page.canvas.remove_attribute("aria-label");
        self.page.page_label.set_text_content(None);
        self.page.clear_overlay();
        self.page.file.set_value("");
        self.title.set_value("");
        self.message.set_value(&self.default_message.borrow());
        self.page.recip_name.set_value("");
        self.page.recip_email.set_value("");
        self.page.rebuild_recip_list();
        self.page.rebuild_field_recip_options();
        self.page.clear_recip_errors();
        self.summary.set_text_content(None);
        self.reviewing.set(false);
        self.reviewed.set_hidden(true);
        *self.saved_package.borrow_mut() = None;
    }
    /// Start a replacement request after releasing the document owned by the worker.
    fn clear_for_replacement(&self) {
        self.clear_accepted_document();
        *self.flow.borrow_mut() = Flow::default();
        self.set_mail(None);
        self.editor.set_hidden(false);
    }
    async fn open(self: Rc<Self>, id: String) {
        if !valid_id(&id) || self.flow.borrow().busy || self.reviewing.get() || !self.confirm_discard() {
            return;
        }
        // A worker can hold only one parsed document. Clear A before opening B so
        // a failed B restore leaves an empty, usable replacement request.
        self.clear_for_replacement();
        self.busy(true);
        let response = self.request("GET", &format!("{ROOT}/drafts/{id}"), None).await;
        let result = response.ok().filter(|(status, _)| *status == 200).and_then(|(_, v)| serde_json::from_value::<Stored>(v).ok());
        let Some(stored) = result else {
            self.busy(false);
            return self.page.say("Draft could not be opened. Refresh the list or check your connection.");
        };
        if stored.id != id || stored.revision.is_empty() {
            self.busy(false);
            return self.page.say("The draft response was invalid.");
        }
        if !crate::flow::requires_document(&stored.status) {
            self.clear_accepted_document();
            self.flow.borrow_mut().saved(stored.id, stored.revision, stored.status);
            self.save_uncertain.set(false);
            self.set_mail(None);
            self.busy(false);
            let _ = self.check.focus();
            self.clone().check_status().await;
            if !self.flow.borrow().signed_out {
                let _ = self.check.focus();
            }
            return;
        }
        let Ok(bytes) = STANDARD.decode(stored.pdf) else {
            self.busy(false);
            return self.page.say("The saved PDF could not be read.");
        };
        let bytes = std::sync::Arc::new(bytes);
        let open_generation = self.page.render_gen.get().wrapping_add(1);
        self.page.render_gen.set(open_generation);
        let opened = worker_open(js_sys::Uint8Array::from(bytes.as_slice())).await;
        if self.page.render_gen.get() != open_generation {
            self.busy(false);
            return;
        }
        let Ok(pages) = opened else {
            self.busy(false);
            return self.page.say("The saved PDF could not be opened.");
        };
        let Ok(draft) = PackageDraft::from_json(stored.package, &bytes, pages) else {
            worker_reset();
            self.busy(false);
            return self.page.say("The saved package does not match its PDF or is invalid.");
        };
        let Ok(saved_package) = draft
            .snapshot(&bytes, pages)
            .and_then(|snapshot| serde_json::to_value(snapshot).map_err(|_| crate::package::PackageError::InvalidStoredPackage))
        else {
            worker_reset();
            self.busy(false);
            return self.page.say("The saved package could not be read.");
        };
        *self.saved_package.borrow_mut() = Some(saved_package);
        self.editor.set_hidden(false);
        self.page.file.set_value("");
        self.title.set_value(&draft.title);
        self.message.set_value(&draft.message);
        self.page.pkg_order.set_value(if draft.order == PackageOrder::Parallel { "parallel" } else { "sequential" });
        self.page.recip_name.set_value("");
        self.page.recip_email.set_value("");
        {
            let mut st = self.page.state.borrow_mut();
            st.recipients = draft.recipients.into_iter().map(|r| Recipient { name: r.name, email: r.email }).collect();
            st.fields = draft.fields;
            st.selected = None;
            st.next_recipient = 0;
            st.signing_order = if draft.order == PackageOrder::Parallel { SigningOrder::Parallel } else { SigningOrder::Sequential };
        }
        self.page.clear_thumbnail();
        *self.page.open.borrow_mut() = Some(Open { index: 0, page_count: pages, bytes });
        self.page.field_delete.set_disabled(true);
        self.page.rebuild_recip_list();
        self.page.rebuild_field_recip_options();
        self.page.rebuild_overlay();
        self.flow.borrow_mut().saved(stored.id, stored.revision, stored.status);
        self.set_mail(None);
        self.save_uncertain.set(false);
        let show_generation = self.page.render_gen.get().wrapping_add(1);
        self.page.show().await;
        self.busy(false);
        if self.page.render_gen.get() != show_generation || self.page.viewer.hidden() {
            return;
        }
        self.page.say("Saved draft opened. Check its status before sending.");
        if self.editor.disabled() {
            let _ = self.check.focus();
        } else {
            let _ = self.title.focus();
        }
    }
    async fn review(self: Rc<Self>) {
        if self.flow.borrow().busy || self.flow.borrow().dirty || self.save_uncertain.get() {
            return self.page.say("Save changes or reopen the confirmed draft before review.");
        }
        let (draft, bytes, pages) = match self.snapshot() {
            Ok(x) => x,
            Err(e) => return self.page.say(e),
        };
        let snap = match draft.review(&bytes, pages) {
            Ok(x) => x,
            Err(e) => return self.page.say(&format!("Cannot review: {e}")),
        };
        let current = serde_json::to_value(&snap).ok();
        if current.is_none() || current != *self.saved_package.borrow() {
            self.changed();
            return self.page.say("The request differs from the saved revision. Save it before review.");
        }
        self.busy(true);
        let response = self.request("GET", &format!("{ROOT}/destination"), None).await;
        self.busy(false);
        let Some(dest) = response.ok().filter(|(s, _)| *s == 200).and_then(|(_, v)| serde_json::from_value::<Destination>(v).ok()) else {
            return self.page.say("Destination unavailable. Try again when connected.");
        };
        if !dest.firm_mail_ready {
            return self.page.say("Firm mail is unavailable; sending is blocked.");
        }
        if !self.flow.borrow_mut().review(dest.destination_id.clone(), true) {
            return self.page.say("This draft cannot be reviewed for sending. Check status or save a fresh revision.");
        }
        self.summary.set_text_content(None);
        if let Some(saved) = &self.flow.borrow().saved {
            self.line(&format!("Saved draft: {} (revision {})", saved.id, saved.revision));
        }
        self.line(&format!("Destination: {}", dest.destination_name));
        self.line(&format!("PDF SHA-256: {}", snap.sha256()));
        self.line(&format!("Title: {}", draft.title.trim()));
        self.line(&format!("Message: {}", draft.message));
        self.line(if draft.order == PackageOrder::Parallel { "Signing order: all at once" } else { "Signing order: one at a time" });
        for (i, r) in draft.recipients.iter().enumerate() {
            self.line(&format!("Recipient {}: {} <{}>", i + 1, r.name, r.email));
        }
        for f in &draft.fields {
            let (x, y, w, h) = f.canonical();
            self.line(&format!(
                "{} for recipient {}, page {}: left {x}%, top {y}%, width {w}%, height {h}%",
                f.kind.label(),
                f.recipient + 1,
                f.page + 1
            ));
        }
        *self.destination.borrow_mut() = Some(dest);
        self.reviewing.set(true);
        self.reviewed.set_hidden(false);
        self.sync();
        let _ = self.send.focus();
        self.page.say("Review the saved request and destination, then choose Send.");
    }
    fn line(&self, text: &str) {
        if let Ok(p) = self.page.doc.create_element("p") {
            p.set_text_content(Some(text));
            let _ = self.summary.append_child(&p);
        }
    }
    async fn send(self: Rc<Self>) {
        let Some(dest) = self.destination.borrow().clone() else { return };
        if !self.reviewing.get() || !self.flow.borrow().can_send(&dest.destination_id) {
            return self.page.say("Review the current saved request again.");
        }
        self.busy(true);
        let fresh = self.request("GET", &format!("{ROOT}/destination"), None).await;
        let current = fresh.ok().filter(|(s, _)| *s == 200).and_then(|(_, v)| serde_json::from_value::<Destination>(v).ok());
        if !current.is_some_and(|d| d.firm_mail_ready && d.destination_id == dest.destination_id && d.destination_name == dest.destination_name) {
            self.busy(false);
            self.close_review();
            return self.page.say("Destination changed or is unavailable. Review again before sending.");
        }
        let saved = self.flow.borrow().saved.clone();
        let Some(saved) = saved else {
            self.busy(false);
            return;
        };
        self.flow.borrow_mut().send_started();
        let result = self
            .request(
                "POST",
                &format!("{ROOT}/drafts/{}/send", saved.id),
                Some(json!({"revision":saved.revision,"destination_id":dest.destination_id})),
            )
            .await;
        let code = result.as_ref().ok().and_then(|(http, value)| crate::flow::send_code(*http, value)).map(str::to_owned);
        let mail = result.as_ref().ok().and_then(|(http, value)| crate::flow::mail_state(*http, value));
        self.flow.borrow_mut().observed(code.as_deref().unwrap_or("outcome_unknown"));
        if code.as_deref() == Some("send_accepted") {
            self.clear_accepted_document();
        }
        self.set_mail(mail);
        self.reviewing.set(false);
        self.reviewed.set_hidden(true);
        self.busy(false);
        self.page.say(status_message(code.as_deref().unwrap_or("outcome_unknown")));
        let _ = self.check.focus();
    }
    async fn check_status(self: Rc<Self>) {
        let Some(saved) = self.flow.borrow().saved.clone() else { return };
        if self.flow.borrow().busy {
            return;
        }
        self.close_review();
        self.busy(true);
        let result = self.request("GET", &format!("{ROOT}/drafts/{}/status", saved.id), None).await;
        let code = result.as_ref().ok().and_then(|(http, value)| crate::flow::status_code(*http, value)).map(str::to_owned);
        let mail = result.as_ref().ok().and_then(|(http, value)| crate::flow::mail_state(*http, value));
        if let Some((_, value)) = result.as_ref().ok() {
            if let Some(text) = crate::flow::lifecycle_text(value) {
                self.lifecycle.set_text_content(Some(&text));
            }
            let filed = value.get("lifecycle").and_then(|l| l.get("state")).and_then(Value::as_str) == Some("filed");
            self.copy_resend.set_hidden(!filed);
        }
        // An unavailable or unrecognized status is not proof that no send occurred.
        let accepted = self.flow.borrow().saved.as_ref().is_some_and(|s| s.status == "send_accepted");
        if code.is_some() || !accepted {
            self.flow.borrow_mut().observed(code.as_deref().unwrap_or("outcome_unknown"));
        }
        if code.as_deref() == Some("send_accepted") {
            self.clear_accepted_document();
        }
        self.set_mail(mail);
        self.busy(false);
        if accepted && code.as_deref() != Some("send_accepted") {
            self.page.say("Signing was previously accepted; the current status could not be confirmed. Check status again.");
        } else {
            self.page.say(status_message(code.as_deref().unwrap_or("outcome_unknown")));
        }
    }
    fn set_mail(&self, state: Option<&str>) {
        *self.mail.borrow_mut() = state.map(str::to_owned);
        let text = match state {
            Some("pending") => "Invitations: some have not been attempted. You may choose Send pending invitations.",
            Some("accepted") => "Invitations: the firm's mail service accepted all messages. Delivery is not confirmed.",
            Some("failed") => "Invitations: at least one message was refused by the firm's mail service. Check with your firm.",
            Some("uncertain") => "Invitations: the mail outcome is uncertain. Check status; do not retry blindly.",
            _ if self.flow.borrow().saved.as_ref().is_some_and(|s| s.status == "send_accepted") => {
                "Invitation status is not available. Check status for a confirmed signing request."
            }
            _ => "",
        };
        self.mail_label.set_text_content(Some(text));
    }
    async fn invitations(self: Rc<Self>) {
        let Some(saved) = self.flow.borrow().saved.clone() else { return };
        if self.flow.borrow().busy || saved.status != "send_accepted" || self.mail.borrow().as_deref() != Some("pending") {
            return;
        }
        self.set_mail(Some("uncertain"));
        self.busy(true);
        let result = self.request("POST", &format!("{ROOT}/drafts/{}/invitations", saved.id), Some(json!({}))).await;
        let mail = result.as_ref().ok().and_then(|(http, value)| crate::flow::mail_state(*http, value));
        self.set_mail(mail.or(Some("uncertain")));
        self.busy(false);
        if mail.is_some() {
            self.page.say("Signing was accepted. Invitation status is shown separately.");
        } else {
            self.page.say("The invitation outcome was not confirmed. Check status before another invitation action.");
        }
        let _ = self.check.focus();
    }
    async fn refresh_records(self: Rc<Self>) {
        if self.flow.borrow().busy || self.flow.borrow().signed_out {
            return;
        }
        self.busy(true);
        let result = self.request("GET", &format!("{ROOT}/records"), None).await;
        match result {
            Ok((200, value)) => match value.as_array() {
                Some(items) => {
                    self.records.set_text_content(None);
                    for item in items {
                        let (Some(id), Some(title)) = (item.get("id").and_then(Value::as_str), item.get("title").and_then(Value::as_str)) else {
                            continue;
                        };
                        if !valid_id(id) || title.is_empty() {
                            continue;
                        }
                        let Ok(li) = self.page.doc.create_element("li") else { continue };
                        let Ok(link) = self.page.doc.create_element("a") else { continue };
                        let _ = link.set_attribute("href", &format!("{ROOT}/records/{id}/signed"));
                        let _ = link.set_attribute("download", "");
                        link.set_text_content(Some(&format!("Download signed document: {title}")));
                        let Ok(button) = self.page.doc.create_element("button") else { continue };
                        let _ = button.set_attribute("type", "button");
                        let _ = button.set_attribute("data-delete", id);
                        button.set_text_content(Some("Delete record"));
                        let _ = li.append_child(&link);
                        let _ = li.append_child(&button);
                        let _ = self.records.append_child(&li);
                    }
                    self.page.say("Filed records refreshed.");
                }
                None => self.page.say("Filed records could not be read."),
            },
            _ => self.page.say("Filed records are unavailable. Reconnect and refresh."),
        }
        self.busy(false);
    }
    async fn resend_copy(self: Rc<Self>) {
        let Some(saved) = self.flow.borrow().saved.clone() else { return };
        if self.flow.borrow().busy
            || !web_sys::window().and_then(|w| w.confirm_with_message("Send another completed copy to the owner?").ok()).unwrap_or(false)
        {
            return;
        }
        self.busy(true);
        let result = self
            .request(
                "POST",
                &format!("{ROOT}/drafts/{}/invitations", saved.id),
                Some(json!({"kind": "completed_copy", "slot": "owner", "confirm_duplicate": true})),
            )
            .await;
        self.busy(false);
        if result.is_ok_and(|(status, _)| (200..300).contains(&status)) {
            self.page.say("Completed copy sent again to the owner.");
        } else {
            self.page.say("The completed copy was not confirmed. Check status before retrying.");
        }
    }
    async fn delete_record(self: Rc<Self>, id: String) {
        if self.flow.borrow().busy
            || !valid_id(&id)
            || !web_sys::window().and_then(|w| w.confirm_with_message("Delete this filed record? This cannot be undone.").ok()).unwrap_or(false)
        {
            return;
        }
        self.busy(true);
        let result = self.request("DELETE", &format!("{ROOT}/records/{id}"), Some(json!({"confirm": true}))).await;
        self.busy(false);
        if result.is_ok_and(|(status, _)| (200..300).contains(&status)) {
            self.page.say("Filed record deleted.");
            self.refresh_records().await;
        } else {
            self.page.say("The record was not deleted. Refresh the list before retrying.");
        }
    }
    async fn delete(self: Rc<Self>) {
        let Some(saved) = self.flow.borrow().saved.clone() else { return };
        if !self.flow.borrow().editable() || self.reviewing.get() || self.save_uncertain.get() {
            return;
        }
        if !web_sys::window().and_then(|w| w.confirm_with_message("Delete this saved, unsubmitted draft?").ok()).unwrap_or(false) {
            return;
        }
        self.busy(true);
        let result = self.request("DELETE", &format!("{ROOT}/drafts/{}", saved.id), Some(json!({"revision":saved.revision}))).await;
        if result.is_ok_and(|(status, _)| (200..300).contains(&status)) {
            self.draft_gen.set(self.draft_gen.get().wrapping_add(1));
            *self.flow.borrow_mut() = Flow::default();
            *self.saved_package.borrow_mut() = None;
            self.set_mail(None);
            self.flow.borrow_mut().edited();
            self.page.say("Saved draft deleted. The current request remains unsaved in this page.");
        } else {
            self.page.say("Deletion was not confirmed. Refresh drafts before trying again.");
        }
        self.busy(false);
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn status_message(code: &str) -> &'static str {
    match code {
        "draft" | "not_sent" => "Not sent. Review the saved request before a deliberate Send.",
        "send_accepted" => "Send accepted by the service. This does not confirm delivery or signing.",
        "rejected" | "allowance_exhausted" => "Sending was rejected. Edit and save a fresh revision before reviewing again.",
        "sequential_unavailable" => "Sequential sending for multiple recipients is unavailable. Edit the request and save before review.",
        _ => "Send outcome is unknown. Do not send again; use Check status.",
    }
}

async fn request(method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value), ()> {
    let window = web_sys::window().ok_or(())?;
    let init = RequestInit::new();
    init.set_method(method);
    init.set_cache(RequestCache::NoStore);
    init.set_credentials(RequestCredentials::SameOrigin);
    init.set_redirect(RequestRedirect::Error);
    if let Some(body) = body {
        let bytes = serde_json::to_vec(&body).map_err(|_| ())?;
        let array: JsValue = js_sys::Uint8Array::from(bytes.as_slice()).into();
        init.set_body(&array);
        let headers = web_sys::Headers::new().map_err(|_| ())?;
        headers.set("Content-Type", "application/json").map_err(|_| ())?;
        init.set_headers(&headers.into());
    }
    let request = Request::new_with_str_and_init(path, &init).map_err(|_| ())?;
    let response: Response = JsFuture::from(window.fetch_with_request(&request)).await.map_err(|_| ())?.dyn_into().map_err(|_| ())?;
    let status = response.status();
    let Some(stream) = response.body() else { return Ok((status, Value::Null)) };
    let reader: web_sys::ReadableStreamDefaultReader = stream.get_reader().unchecked_into();
    let mut bytes = Vec::new();
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(|_| ())?;
        if js_sys::Reflect::get(&chunk, &JsValue::from_str("done")).map_err(|_| ())?.as_bool() == Some(true) {
            break;
        }
        let value = js_sys::Reflect::get(&chunk, &JsValue::from_str("value")).map_err(|_| ())?;
        let part = js_sys::Uint8Array::new(&value);
        if part.length() as usize > MAX_REPLY.saturating_sub(bytes.len()) {
            let _ = JsFuture::from(reader.cancel()).await;
            return Err(());
        }
        bytes.extend(part.to_vec());
    }
    reader.release_lock();
    if bytes.is_empty() {
        return Ok((status, Value::Null));
    }
    Ok((status, serde_json::from_slice(&bytes).map_err(|_| ())?))
}
