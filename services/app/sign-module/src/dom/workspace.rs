//! Same-origin draft and deliberate-send workflow. All document data stays in memory here.
use super::{MAX_PDF_BYTES, Open, Page, Recipient, SigningOrder, WORKER, by, listen, listen_key};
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
    seal_acknowledgment_required: bool,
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
    #[serde(default)]
    pdf_rejection: Option<String>,
    pdf: String,
    package: Value,
}

struct Workspace {
    page: Rc<Page>,
    editor: HtmlFieldSetElement,
    field_editor: HtmlFieldSetElement,
    title: HtmlInputElement,
    message: HtmlTextAreaElement,
    destination_label: HtmlElement,
    save: HtmlButtonElement,
    review: HtmlButtonElement,
    delete: HtmlButtonElement,
    reviewed: HtmlElement,
    seal_notice: HtmlElement,
    seal_accept: HtmlButtonElement,
    seal_back: HtmlButtonElement,
    seal_acknowledged: Cell<bool>,
    summary: HtmlElement,
    technical: HtmlElement,
    send: HtmlButtonElement,
    edit: HtmlButtonElement,
    check: HtmlButtonElement,
    invitations: HtmlButtonElement,
    lifecycle: HtmlElement,
    copy_resend: HtmlButtonElement,
    invite_again: HtmlButtonElement,
    mail_label: HtmlElement,
    /// Shown in place of the request when the requested draft does not open.
    unopened: HtmlElement,
    unopened_reason: HtmlElement,
    reopen: HtmlButtonElement,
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
        title: by(doc, "sign-pkg-title").ok_or_else(missing)?,
        message: by(doc, "sign-pkg-message").ok_or_else(missing)?,
        destination_label: by(doc, "sign-destination").ok_or_else(missing)?,
        save: by(doc, "sign-save").ok_or_else(missing)?,
        review: by(doc, "sign-review").ok_or_else(missing)?,
        delete: by(doc, "sign-delete").ok_or_else(missing)?,
        reviewed: by(doc, "sign-reviewed").ok_or_else(missing)?,
        seal_notice: by(doc, "sign-seal-notice").ok_or_else(missing)?,
        seal_accept: by(doc, "sign-seal-accept").ok_or_else(missing)?,
        seal_back: by(doc, "sign-seal-back").ok_or_else(missing)?,
        seal_acknowledged: Cell::new(false),
        summary: by(doc, "sign-summary").ok_or_else(missing)?,
        technical: by(doc, "sign-summary-technical").ok_or_else(missing)?,
        send: by(doc, "sign-send").ok_or_else(missing)?,
        edit: by(doc, "sign-edit").ok_or_else(missing)?,
        check: by(doc, "sign-check").ok_or_else(missing)?,
        invitations: by(doc, "sign-invitations").ok_or_else(missing)?,
        lifecycle: by(doc, "sign-lifecycle").ok_or_else(missing)?,
        copy_resend: by(doc, "sign-copy-resend").ok_or_else(missing)?,
        invite_again: by(doc, "sign-invite-again").ok_or_else(missing)?,
        mail_label: by(doc, "sign-mail-state").ok_or_else(missing)?,
        unopened: by(doc, "sign-unopened").ok_or_else(missing)?,
        unopened_reason: by(doc, "sign-unopened-reason").ok_or_else(missing)?,
        reopen: by(doc, "sign-reopen").ok_or_else(missing)?,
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
        // Even a choice that is then cancelled ends the review.
        p.close_review();
        if let Some(file) = p.page.accept_choice() {
            p.flow.borrow_mut().edited();
            p.sync();
            let page = p.page.clone();
            spawn_local(async move { page.choose(file).await });
        }
    })?;
    for editor in [&w.editor, &w.field_editor] {
        for event in ["input", "change"] {
            let p = w.clone();
            listen(editor.as_ref(), event, move |_| p.changed())?;
        }
        let p = w.clone();
        listen(editor.as_ref(), "click", move |e| {
            let Some(target) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
            if target.closest("#sign-recip-add, #sign-recip-list button, #sign-field-add button, #sign-field-delete").ok().flatten().is_some() {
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
    listen(w.save.as_ref(), "click", move |_| {
        let p = p.clone();
        spawn_local(async move {
            p.save().await;
        });
    })?;
    let p = w.clone();
    listen(w.review.as_ref(), "click", move |_| spawn_local(p.clone().save_and_review()))?;
    let p = w.clone();
    listen(w.delete.as_ref(), "click", move |_| spawn_local(p.clone().delete()))?;
    let p = w.clone();
    listen(w.send.as_ref(), "click", move |_| spawn_local(p.clone().send()))?;
    let p = w.clone();
    listen(w.seal_accept.as_ref(), "click", move |_| {
        p.seal_acknowledged.set(true);
        p.sync();
        let _ = p.send.focus();
    })?;
    let p = w.clone();
    listen(w.seal_back.as_ref(), "click", move |_| {
        p.close_review();
        let _ = p.review.focus();
    })?;
    let p = w.clone();
    listen(w.check.as_ref(), "click", move |_| spawn_local(p.clone().check_status()))?;
    let p = w.clone();
    listen(w.invitations.as_ref(), "click", move |_| spawn_local(p.clone().invitations()))?;
    let p = w.clone();
    listen(w.copy_resend.as_ref(), "click", move |_| spawn_local(p.clone().resend_copy()))?;
    let p = w.clone();
    listen(w.invite_again.as_ref(), "click", move |_| spawn_local(p.clone().invite_again()))?;
    let p = w.clone();
    listen(w.reopen.as_ref(), "click", move |_| {
        if let Some(id) = requested_draft() {
            spawn_local(p.clone().open(id));
        }
    })?;
    let p = w.clone();
    listen(w.edit.as_ref(), "click", move |_| {
        p.close_review();
        let _ = p.review.focus();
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
    spawn_local(w.begin());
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
        WORKER.reset();
        self.page.workspace.set_hidden(true);
        self.page.viewer.set_hidden(true);
        self.page.clear_thumbnail();
        *self.page.open.borrow_mut() = None;
        *self.page.kept.borrow_mut() = None;
        *self.page.state.borrow_mut() = super::State::new();
        self.page.canvas.set_width(0);
        self.page.canvas.set_height(0);
        let _ = self.page.canvas.remove_attribute("aria-label");
        self.page.page_label.set_text_content(None);
        self.page.clear_overlay();
        self.page.file.set_value("");
        self.title.set_value("");
        self.message.set_value("");
        self.page.close_recip_form();
        self.page.rebuild_recip_list();
        self.page.rebuild_field_recip_options();
        self.summary.set_text_content(None);
        self.technical.set_text_content(None);
        self.destination_label.set_text_content(None);
        self.mail_label.set_text_content(None);
        *self.saved_package.borrow_mut() = None;
        *self.destination.borrow_mut() = None;
        *self.mail.borrow_mut() = None;
        self.reviewing.set(false);
        self.seal_acknowledged.set(false);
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
        self.page.file.set_hidden(reviewing || f.unopened);
        if let Ok(buttons) = self.page.overlay.query_selector_all("button[data-field-id]") {
            for index in 0..buttons.length() {
                if let Some(button) = buttons.item(index).and_then(|node| node.dyn_into::<HtmlButtonElement>().ok()) {
                    button.set_disabled(!f.editable() || reviewing);
                }
            }
        }
        if f.signed_out {
            self.page.prev.set_disabled(true);
            self.page.next.set_disabled(true);
        }
        self.save.set_disabled(!f.editable() || reviewing || self.save_uncertain.get());
        let ready = f.saved.is_some() && !f.dirty;
        self.review.set_disabled(!(if ready { f.reviewable() } else { f.editable() }) || reviewing || self.save_uncertain.get());
        // The button also has a short name, which a phone shows.
        if let Ok(Some(name)) = self.review.query_selector(".long-name") {
            name.set_text_content(Some(if ready { "Review request" } else { "Save and review" }));
        }
        self.delete.set_disabled(!f.editable() || f.saved.is_none() || reviewing || self.save_uncertain.get());
        // The header shows the actions for the current step, with one main action.
        self.save.set_hidden(reviewing || ready || f.unopened);
        self.review.set_hidden(reviewing || !f.review_is_next());
        self.delete.set_hidden(reviewing || f.saved.is_none());
        let awaiting_ack =
            reviewing && self.destination.borrow().as_ref().is_some_and(|d| d.seal_acknowledgment_required) && !self.seal_acknowledged.get();
        self.seal_notice.set_hidden(!awaiting_ack);
        self.seal_accept.set_disabled(f.signed_out || f.busy);
        self.seal_back.set_disabled(f.signed_out || f.busy);
        self.edit.set_hidden(!reviewing || awaiting_ack);
        self.send.set_hidden(!reviewing || awaiting_ack);
        self.send.set_disabled(f.signed_out || f.busy);
        self.edit.set_disabled(f.signed_out || f.busy);
        self.check.set_disabled(f.signed_out || f.busy);
        self.check.set_hidden(f.saved.is_none());
        let accepted = f.saved.as_ref().is_some_and(|s| s.status == "send_accepted");
        self.invitations.set_hidden(!accepted || self.mail.borrow().as_deref() != Some("pending"));
        self.copy_resend.set_hidden(!f.copy_available());
        self.copy_resend.set_disabled(f.busy);
        self.invite_again.set_hidden(f.refused_invitations().is_empty());
        self.invite_again.set_disabled(f.busy);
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
    fn close_review(&self) {
        self.flow.borrow_mut().invalidate_review();
        self.reviewing.set(false);
        self.seal_acknowledged.set(false);
        self.reviewed.set_hidden(true);
        self.sync();
    }
    fn busy(&self, on: bool) {
        self.flow.borrow_mut().busy = on;
        self.sync();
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
    /// Loads the destination, then opens the saved draft this page was asked for.
    async fn begin(self: Rc<Self>) {
        self.busy(true);
        let dest = self.request("GET", &format!("{ROOT}/destination"), None).await;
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
        self.busy(false);
        if self.flow.borrow().signed_out {
            return;
        }
        if let Some(id) = requested_draft() {
            self.open(id).await;
        }
    }
    /// Saves a new or changed request first, because only a saved revision can be sent.
    async fn save_and_review(self: Rc<Self>) {
        let ready = {
            let f = self.flow.borrow();
            f.saved.is_some() && !f.dirty
        };
        if ready || self.clone().save().await {
            self.review().await;
        }
    }
    /// Returns whether the request was saved.
    async fn save(self: Rc<Self>) -> bool {
        if !self.flow.borrow().editable() || self.reviewing.get() || self.save_uncertain.get() {
            return false;
        }
        if self.flow.borrow().saved.as_ref().is_some_and(|s| matches!(s.status.as_str(), "rejected" | "allowance_exhausted"))
            && !self.flow.borrow().dirty
        {
            self.page.say("Edit the request before saving a fresh revision.");
            return false;
        }
        let (draft, bytes, pages) = match self.snapshot() {
            Ok(x) => x,
            Err(e) => {
                self.page.say(e);
                return false;
            }
        };
        let snap = match draft.snapshot(&bytes, pages) {
            Ok(x) => x,
            Err(e) => {
                self.page.say(&format!("Cannot save draft: {e}"));
                return false;
            }
        };
        let package = match serde_json::to_value(&snap) {
            Ok(x) => x,
            Err(_) => {
                self.page.say("Cannot prepare draft.");
                return false;
            }
        };
        let current = self.flow.borrow().saved.clone();
        if current.as_ref().is_some_and(|s| matches!(s.status.as_str(), "rejected" | "allowance_exhausted"))
            && self.saved_package.borrow().as_ref() == Some(&package)
        {
            self.page.say("Change the request before saving a fresh revision.");
            return false;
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
        let mut just_saved = false;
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
                    self.page.say("Draft saved. Review it before sending.");
                    just_saved = true;
                }
                _ => self.page.say("Save outcome is unknown. Check Drafts before trying again."),
            },
            Ok((507, _)) => {
                self.save_uncertain.set(false);
                self.page.say("Draft not saved. Your storage for drafts is full. Delete drafts that you do not need, then save again.");
            }
            _ => self.page.say("Draft was not confirmed saved. Check Drafts before trying again."),
        }
        self.busy(false);
        if just_saved {
            // Save leaves the header now; keep keyboard focus on the next action.
            let _ = self.review.focus();
        }
        just_saved
    }
    /// Accepted requests are status-only; release any previously displayed document.
    fn clear_accepted_document(&self) {
        // Any default fetch started before this clear must not fill the replaced form.
        self.draft_gen.set(self.draft_gen.get().wrapping_add(1));
        self.page.render_gen.set(self.page.render_gen.get().wrapping_add(1));
        WORKER.reset();
        *self.page.open.borrow_mut() = None;
        *self.page.kept.borrow_mut() = None;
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
        self.page.close_recip_form();
        self.page.rebuild_recip_list();
        self.page.rebuild_field_recip_options();
        self.summary.set_text_content(None);
        self.technical.set_text_content(None);
        self.reviewing.set(false);
        self.seal_acknowledged.set(false);
        self.reviewed.set_hidden(true);
        *self.saved_package.borrow_mut() = None;
    }
    /// Start a replacement request after releasing the document owned by the worker.
    fn clear_for_replacement(&self) {
        self.clear_accepted_document();
        *self.flow.borrow_mut() = Flow::default();
        self.set_mail(None);
        // A fault of the earlier request must not stay beside the next one.
        self.lifecycle.set_text_content(None);
        self.editor.set_hidden(false);
        self.unopened.set_hidden(true);
    }
    /// Says that the requested draft is not open. An empty form here would look like a new request,
    /// and saving it would make a second one.
    fn open_failed(&self, reason: &str) {
        self.flow.borrow_mut().unopened = true;
        self.busy(false);
        self.page.say(reason);
        if self.flow.borrow().signed_out {
            return;
        }
        self.editor.set_hidden(true);
        self.unopened_reason.set_text_content(Some(reason));
        self.unopened.set_hidden(false);
        let _ = self.reopen.focus();
    }
    async fn open(self: Rc<Self>, id: String) {
        if !valid_id(&id) || self.flow.borrow().busy || self.reviewing.get() {
            return;
        }
        // A worker can hold only one parsed document. Clear A before opening B.
        self.clear_for_replacement();
        self.busy(true);
        let response = self.request("GET", &format!("{ROOT}/drafts/{id}"), None).await;
        let result = response.ok().filter(|(status, _)| *status == 200).and_then(|(_, v)| serde_json::from_value::<Stored>(v).ok());
        let Some(stored) = result else {
            return self.open_failed("Draft could not be opened. Check your connection, then try again.");
        };
        if stored.id != id || stored.revision.is_empty() {
            return self.open_failed("The draft response was invalid.");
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
        let rejection = (stored.status == "rejected").then(|| {
            status_message(match stored.pdf_rejection.as_deref() {
                Some(code @ ("signed_pdf" | "unsupported_pdf_form")) => code,
                _ => "rejected",
            })
        });
        let Ok(bytes) = STANDARD.decode(stored.pdf) else {
            return self.open_failed("The saved PDF could not be read.");
        };
        let bytes = std::sync::Arc::new(bytes);
        let open_generation = self.page.render_gen.get().wrapping_add(1);
        self.page.render_gen.set(open_generation);
        let opened = WORKER.open_for_sign(js_sys::Uint8Array::from(bytes.as_slice()), MAX_PDF_BYTES).await;
        if self.page.render_gen.get() != open_generation {
            self.busy(false);
            return;
        }
        let pages = match opened {
            Ok(pages) => pages,
            Err(linchpin_pdf_pages::render::RenderError::UnsupportedForm) => {
                return self.open_failed(rejection.unwrap_or(linchpin_pdf_pages::render::UNSUPPORTED_FORM_MESSAGE));
            }
            Err(_) => return self.open_failed("The saved PDF could not be opened."),
        };
        let Ok(draft) = PackageDraft::from_json(stored.package, &bytes, pages) else {
            WORKER.reset();
            return self.open_failed("The saved package does not match its PDF or is invalid.");
        };
        let Ok(saved_package) = draft
            .snapshot(&bytes, pages)
            .and_then(|snapshot| serde_json::to_value(snapshot).map_err(|_| crate::package::PackageError::InvalidStoredPackage))
        else {
            WORKER.reset();
            return self.open_failed("The saved package could not be read.");
        };
        *self.saved_package.borrow_mut() = Some(saved_package);
        self.editor.set_hidden(false);
        self.page.file.set_value("");
        self.title.set_value(&draft.title);
        self.message.set_value(&draft.message);
        self.page.pkg_order.set_value(if draft.order == PackageOrder::Parallel { "parallel" } else { "sequential" });
        self.page.close_recip_form();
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
        self.page.sync_selected();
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
        self.page.say(rejection.unwrap_or("Saved draft opened. Check its status before sending."));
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
        self.technical.set_text_content(None);
        if let Some(saved) = &self.flow.borrow().saved {
            self.line(&self.technical, &format!("Saved draft: {} (revision {})", saved.id, saved.revision));
        }
        self.line(&self.summary, &format!("Destination: {}", dest.destination_name));
        self.line(&self.technical, &format!("PDF SHA-256: {}", snap.sha256()));
        self.line(&self.summary, &format!("Title: {}", draft.title.trim()));
        self.line(&self.summary, &format!("Message: {}", draft.message));
        self.line(&self.summary, if draft.order == PackageOrder::Parallel { "Signing order: all at once" } else { "Signing order: one at a time" });
        for (i, r) in draft.recipients.iter().enumerate() {
            self.line(&self.summary, &format!("Recipient {}: {} <{}>", i + 1, r.name, r.email));
        }
        self.line(&self.summary, &format!("Fields placed: {}", draft.fields.len()));
        for f in &draft.fields {
            let (x, y, w, h) = f.canonical();
            self.line(
                &self.technical,
                &format!("{} for recipient {}, page {}: left {x}%, top {y}%, width {w}%, height {h}%", f.kind.label(), f.recipient + 1, f.page + 1),
            );
        }
        let awaiting_ack = dest.seal_acknowledgment_required;
        *self.destination.borrow_mut() = Some(dest);
        self.seal_acknowledged.set(false);
        self.reviewing.set(true);
        self.reviewed.set_hidden(false);
        self.sync();
        if awaiting_ack {
            let _ = self.seal_accept.focus();
            self.page.say("Review the saved request and read the seal notice before sending.");
        } else {
            let _ = self.send.focus();
            self.page.say("Review the saved request and destination, then choose Send.");
        }
        self.reviewed.scroll_into_view_with_bool(true);
    }
    fn line(&self, list: &HtmlElement, text: &str) {
        if let Ok(p) = self.page.doc.create_element("p") {
            p.set_text_content(Some(text));
            let _ = list.append_child(&p);
        }
    }
    async fn send(self: Rc<Self>) {
        let Some(dest) = self.destination.borrow().clone() else { return };
        if !self.reviewing.get()
            || !self.flow.borrow().can_send(&dest.destination_id)
            || (dest.seal_acknowledgment_required && !self.seal_acknowledged.get())
        {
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
                Some(json!({"revision":saved.revision,"destination_id":dest.destination_id,"seal_acknowledged":self.seal_acknowledged.get()})),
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
        self.seal_acknowledged.set(false);
        self.reviewed.set_hidden(true);
        self.busy(false);
        if code.as_deref() == Some("allowance_exhausted") {
            let renewal = result.as_ref().ok().and_then(|(_, value)| value.get("resets_at")?.as_i64()).map(local_time);
            self.page.say(&crate::flow::allowance_message(renewal.as_deref()));
        } else {
            self.page.say(status_message(code.as_deref().unwrap_or("outcome_unknown")));
        }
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
        if let Ok((_, value)) = &result {
            self.flow.borrow_mut().observed_invitations(value);
            if let Some(text) = crate::flow::lifecycle_text(value) {
                self.lifecycle.set_text_content(Some(&text));
            }
        }
        // An unavailable or unrecognized status is not proof that no send occurred.
        let accepted = self.flow.borrow().saved.as_ref().is_some_and(|s| s.status == "send_accepted");
        if code.is_some() || !accepted {
            self.flow.borrow_mut().observed(code.as_deref().unwrap_or("outcome_unknown"));
        }
        if self.flow.borrow().saved.as_ref().is_some_and(|s| s.status == "send_accepted") && code.is_some() {
            self.clear_accepted_document();
        }
        self.set_mail(mail);
        if mail.is_none() && code.as_deref().is_some_and(|c| c != "send_accepted") {
            self.mail_label.set_text_content(None); // the lifecycle text shows each invitation
        }
        self.busy(false);
        if accepted && code.is_none() {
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
            Some("failed") => "Invitations: at least one message was refused by the firm's mail service. The app tries again up to 3 times.",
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
    async fn invite_again(self: Rc<Self>) {
        let Some(saved) = self.flow.borrow().saved.clone() else { return };
        if self.flow.borrow().busy {
            return;
        }
        let slots = self.flow.borrow().refused_invitations().to_vec();
        self.busy(true);
        for slot in slots {
            let body = json!({"kind": "invitation", "slot": slot});
            if self.request("POST", &format!("{ROOT}/drafts/{}/invitations", saved.id), Some(body)).await.is_err() {
                break;
            }
        }
        self.busy(false);
        // The status reply, not the POST reply, says what happened to each invitation.
        self.clone().check_status().await;
        if self.flow.borrow().signed_out {
            return;
        }
        if self.flow.borrow().refused_invitations().is_empty() {
            self.page.say("The refused invitations were tried again. The status of each invitation is shown separately.");
            let _ = self.check.focus();
        } else {
            self.page.say("At least one invitation was not sent. Ask your administrator to check the firm's email, then try again.");
            let _ = self.invite_again.focus();
        }
    }
    async fn resend_copy(self: Rc<Self>) {
        let Some(saved) = self.flow.borrow().saved.clone() else { return };
        if self.flow.borrow().busy
            || !web_sys::window().and_then(|w| w.confirm_with_message("Send another completed copy to the sender?").ok()).unwrap_or(false)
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
        match result {
            Ok((200, _)) => self.page.say("The mail server accepted the completed copy for the sender."),
            Ok((413, body)) if body["error"] == "copy_incomplete" => {
                self.page.say("Email could not carry all the files. Download them from Filed records and share them securely.");
            }
            _ => self.page.say("The completed copy was not confirmed. Check status before retrying."),
        }
        let _ = self.copy_resend.focus();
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
            self.busy(false);
            let _ = self.save.focus();
            return;
        } else {
            self.page.say("Deletion was not confirmed. Check Drafts before trying again.");
        }
        self.busy(false);
    }
}

/// The saved draft named in this page's address, as the Drafts list links it.
fn requested_draft() -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    search.strip_prefix("?draft=").filter(|id| valid_id(id)).map(str::to_owned)
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
/// A time in the reader's own time zone, such as "December 31, 2026 at 7:00 p.m.".
fn local_time(seconds: i64) -> String {
    let options = js_sys::Object::new();
    for (name, value) in [("dateStyle", "long"), ("timeStyle", "short")] {
        let _ = js_sys::Reflect::set(&options, &name.into(), &value.into());
    }
    js_sys::Date::new(&(seconds as f64 * 1000.0).into()).to_locale_string("en-CA", &options).into()
}
fn status_message(code: &str) -> &'static str {
    match code {
        "draft" | "not_sent" => "Not sent. Review the saved request before a deliberate Send.",
        "send_accepted" => "Send accepted by the service. This does not confirm delivery or signing.",
        "in_progress" => "Sent. Waiting for signatures.",
        "completed" => "Signed by all signers. Not yet filed. Check status again in a few minutes.",
        "filed" => "Signed by all signers and filed. Open Filed records to download the document.",
        "declined" => "A signer declined. This request is closed.",
        "expired" => "The signing link expired. This request is closed.",
        "cancelled" => "The signing request was cancelled. This request is closed.",
        "allowance_exhausted" => {
            "Your firm has used its monthly Sign allowance. After it renews, save a fresh revision and review it before sending."
        }
        "sending_suspended" => "Nothing was sent. Sign is not ready. Ask your administrator.",
        "owner_required" => "Nothing was sent. Only the draft owner can send this request.",
        "unsupported_pdf_form" => linchpin_pdf_pages::render::UNSUPPORTED_FORM_MESSAGE,
        "signed_pdf" => {
            "Nothing was sent. This PDF already contains a digital signature. Keep the signed copy and choose the unsigned original for a new request."
        }
        "seal_acknowledgment_required" => "Nothing was sent. Review the request and acknowledge the seal notice before sending.",
        "rejected" => {
            "Nothing was sent. Sign could not accept this request. The PDF may be damaged or too large to check. Choose another copy of the PDF, or ask your administrator."
        }
        "service_busy" => "Nothing was sent. Sign is busy. Review the request and try again in a few minutes.",
        "sequential_unavailable" => "Sequential sending for multiple recipients is unavailable. Edit the request and save before review.",
        "plan_check_unavailable" => "The plan check did not finish. Nothing was sent. Review the request and try again.",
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
