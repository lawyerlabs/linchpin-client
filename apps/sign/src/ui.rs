//! egui shell over `preparation`. It only calls model methods and shows their results.
//!
//! The retained Unified shell hosts native PDF preview and editable field overlays.
//! Pointer, keyboard and numeric edits share preparation commands and review invalidation.
//! English labels remain in feature text modules until a Sign translation harness exists.

use crate::preparation::{
    DraftLock, Error, FieldCommand, FieldKind, Pdf, Preparation, Recipient, local_draft_path, local_draft_paths, lock_local_draft,
};

#[cfg(not(target_arch = "wasm32"))]
pub mod account;
mod placement;
#[cfg(not(target_arch = "wasm32"))]
mod sending;
use crate::theme::{LinchpinTheme, WorkspaceMetrics};

use craft_ui_shell::buttons::{Button, IconButton};
use craft_ui_shell::choice::Segmented;
use craft_ui_shell::contract::{Bind, Entry, Props as _, Show as _, Sizing};
use craft_ui_shell::display::{Badge, BadgeShape, Text};
use craft_ui_shell::notices::Notice;
use craft_ui_shell::runtime::{
    env::{Env, Word},
    frame::FrameInput,
};
use craft_ui_shell::text::TextField;
use linchpin_workspace::{self as workspace, Layout, Region, Shell, Side, icon};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Every English label and fixed sentence in the UI. One place, for a later translation pass.
pub mod text {
    pub const APP_NAME: &str = "Linchpin Sign";
    pub const LAYOUT_UNAVAILABLE: &str = "Layout preferences unavailable. Session layout is retained.";
    pub const SENDER_WORKSPACE: &str = "Sender workspace";
    pub const DOCUMENT_DETAILS: &str = "Document details";
    pub const REVIEW_DETAILS: &str = "Reviewed document details";
    pub const LOCAL_DRAFT_BADGE: &str = "Local draft";
    pub const LOCAL_DRAFT: &str = "Local draft · on this device";
    pub const READY_LOCAL: &str = "Ready to prepare locally. Nothing uploaded.";
    pub const SAVED_LOCAL: &str = "Saved on this device. Nothing uploaded.";
    pub const DRAFT_AVAILABLE: &str = "Local draft found. Choose Resume or Discard.";
    pub const DRAFT_BLOCKED: &str = "This draft is open in another Linchpin Sign window.";
    pub const TRY_AGAIN: &str = "Try again";
    pub const THEME_UNAVAILABLE: &str = "The Linchpin theme is not installed. Close and restart this window.";
    pub const COLLAPSE_REQUEST: &str = "Collapse Request";
    pub const COLLAPSE_TOOLS: &str = "Collapse Field tools";
    pub const TOOLS_RAIL: &str = "Field tools";
    pub const REQUEST_COLLAPSED: &str = "Request collapsed. Use Request to expand.";
    pub const REQUEST_EXPANDED: &str = "Request expanded.";
    pub const TOOLS_COLLAPSED: &str = "Field tools collapsed. Use Field tools to expand.";
    pub const TOOLS_EXPANDED: &str = "Field tools expanded.";
    pub const STATUS_EXPANDED: &str = "Request status expanded.";
    pub const STATUS_COLLAPSED: &str = "Request status collapsed. Use Request status to expand.";
    pub const DRAFT_COUNTS_PENDING: &str = "Resume the saved draft to view recipients and fields.";
    pub const NARROW_LAYOUT: &str = "Supporting panes collapsed for the available space. Request, Field tools and Request status remain available.";
    pub const LOCAL_BANNER: &str = "On this device. Not submitted.";
    pub const SEND_UNAVAILABLE: &str = "Sending is not available in local preparation.";
    pub const SEND_LABEL: &str = "Send (not available)";
    pub const ADD_DOCUMENT: &str = "Add document…";
    pub const NO_DOCUMENT: &str = "No document open. Add a PDF to start.";
    pub const REQUEST_STATUS: &str = "Request status";
    pub const COLLAPSE_STATUS: &str = "Collapse Request status";
    pub const RETURN_DOCUMENT: &str = "Return to document";
    pub const REQUEST_HEADING: &str = "Request";
    pub const DOCUMENT_INFO: &str = "Details";
    pub const REQUEST_VIEWS: &str = "Request views";
    pub const FIELD_VIEWS: &str = "Field views";
    pub const ADD_FIELDS: &str = "Add fields";
    pub const FIELD_TYPE: &str = "Field type";
    pub const PAGE_LIMIT: &str = "Page number is not checked against a rendered PDF.";
    pub const DESTINATION_LIMIT: &str = "Preparation note only; no firm repository is configured.";
    pub const NO_FIELDS: &str = "No fields yet. Add a field, then assign its recipient.";
    pub const NO_RECIPIENTS: &str = "No recipients added yet.";
    pub const PAGES_HEADING: &str = "Pages";
    pub const OUTLINE_HEADING: &str = "Outline";
    pub const OUTLINE_UNAVAILABLE: &str = "Outline is not available in this build.";
    pub const PAGES_UNAVAILABLE: &str = "Page count is not read in this build.";
    pub const PREVIEW_HEADING: &str = "Preview";
    pub const PREVIEW_FALLBACK: &str = "Preview metadata only — PDF rendering is not available in this build";
    pub const FILE_NAME: &str = "File name";
    pub const FILE_SIZE: &str = "File size (bytes)";
    pub const FILE_DIGEST: &str = "SHA-256";
    pub const TOOLS_HEADING: &str = "Field tools";
    pub const RECIPIENT_NAME: &str = "Recipient name";
    pub const ADD_RECIPIENT: &str = "Add recipient";
    pub const PAGE_NUMBER: &str = "Page";
    pub const KIND_SIGNATURE: &str = "Signature";
    pub const KIND_INITIALS: &str = "Initials";
    pub const KIND_DATE: &str = "Date";
    pub const ADD_FIELD: &str = "Add field";
    pub const FIELDS_HEADING: &str = "Fields";
    pub const UNASSIGNED: &str = "unassigned";
    pub const ASSIGN_TO: &str = "Assign to";
    pub const MESSAGE: &str = "Message to recipients";
    pub const DESTINATION: &str = "Destination note";
    pub const DRAFT_PATH: &str = "Local draft file";
    pub const DRAFT_FOUND: &str = "A local draft exists for this document. Editing is paused until you choose.";
    pub const RESUME_CHOICE: &str = "Resume draft";
    pub const DISCARD_CHOICE: &str = "Discard draft and start new";
    pub const AUTOSAVE_FAILED: &str = "Autosave failed. Your latest edit is not saved on this device";
    pub const CLOSE_DOCUMENT: &str = "Close document";
    pub const CLOSE_CONFIRM: &str = "This document has a local draft. Closing deletes the draft.";
    pub const CLOSE_CONFIRM_BUTTON: &str = "Delete draft and close";
    pub const UNSAVED_OPEN_BLOCKED: &str = "Unsaved edits are not on disk. Resolve them before opening another document.";
    pub const UNSAVED_CLOSE_BLOCKED: &str = "Unsaved edits are not on disk. The draft is kept. Resolve them before closing.";
    pub const RETRY_SAVE: &str = "Retry save";
    pub const RETRY_SAVED: &str = "Autosave succeeded. Draft saved on this device.";
    pub const RESUME_FAILED: &str = "The draft could not be reopened. Discard it to start a new draft.";
    pub const LOCAL_UNSENT: &str = "Local only. Not sent.";
    pub const CANCEL: &str = "Cancel";
    pub const REVIEW: &str = "Review draft";
    pub const REVIEW_HEADING: &str = "Review (this device)";
    pub const REVIEW_STALE: &str = "Edits after review: review again.";
    pub const NO_REVIEW: &str = "No review yet.";
    pub const REOPENED: &str = "Draft reopened on this device. Review again before sending.";
    pub const DISCARDED: &str = "Local draft deleted.";
    pub const REVIEW_READY: &str = "Review ready on this device. Not submitted.";
    pub const EDITED: &str = "Draft changed. Review again before sending.";
    pub const NO_DOCUMENT_PICKED: &str = "No file selected.";
    pub const RECIPIENTS_HEADING: &str = "Recipients";
    pub const PLACEMENT_UNVERIFIED: &str = "Field placement cannot be visually verified: PDF rendering is not available in this build.";
}

/// Picks a PDF with the native dialog. Returns `None` on cancel. Never uploads.
#[cfg(not(target_arch = "wasm32"))]
fn pick_pdf() -> Option<PathBuf> {
    rfd::FileDialog::new().add_filter("PDF", &["pdf"]).pick_file()
}

#[cfg(target_arch = "wasm32")]
fn pick_pdf() -> Option<PathBuf> {
    None
}

/// The original PDF path and loaded bytes, so Try again re-resolves without another disk read.
struct Blocked {
    path: PathBuf,
    pdf: Pdf,
    message: String,
}

#[derive(Default)]
pub struct SignApp {
    layout_store: Option<workspace::preferences::LayoutStore>,
    layout_error: bool,
    prep: Option<Preparation>,
    /// OS-held ownership of the open draft. Dropped only after the normal close protections.
    lock: Option<DraftLock>,
    /// A draft that could not be locked. Nothing is editable until Try again succeeds.
    blocked: Option<Blocked>,
    focus_try_again: bool,
    workspace: WorkspaceView,
    field_tools: placement::FieldTools,
    #[cfg(not(target_arch = "wasm32"))]
    sending: sending::Sending,
    /// Autosave path of the open document. Set on open, cleared on close.
    doc_draft: Option<PathBuf>,
    /// Live preview pane for the open document. Replaced when the document digest changes.
    #[cfg(not(target_arch = "wasm32"))]
    preview_pane: Option<crate::preview::pane::PreviewPane>,
    /// A draft file existed at open. Editing waits for Resume or Discard, so no edit overwrites it.
    draft_choice: bool,
    focus_choice: bool,
    /// Resume failed. Shows the failure and moves focus to Discard.
    resume_failed: bool,
    focus_discard: bool,
    /// A review existed and an edit dropped it. Tells "review again" apart from "no review yet".
    review_invalidated: bool,
    /// Status text set by a Retry save. A later successful autosave clears it.
    save_status: Option<String>,
    draft_saved: bool,
    confirm_close: bool,
    focus_close: bool,
    focus_retry: bool,
    draft_path: String,
    recipient_name: String,
    page: u32,
    kind_index: usize,
    message: String,
    destination: String,
    status: String,
    /// Staff sign-in (#186). Grants no permission: Send stays unavailable.
    #[cfg(not(target_arch = "wasm32"))]
    pub account: account::Account,
}

/// Presentation state only: hiding a column never changes the preparation or its input buffers.
struct WorkspaceView {
    open: [bool; 2],
    wide_open: [bool; 2],
    mobile: workspace::responsive::MobileView,
    prepare_section: usize,
    review_open: bool,
    focus_review: bool,
    selected: [usize; 2],
    focus_field: Option<u32>,
    actions_enabled: bool,
    context: usize,
    narrow: bool,
    focused_column: Option<usize>,
    restore: Option<usize>,
}

impl Default for WorkspaceView {
    fn default() -> Self {
        Self {
            open: [true, true],
            wide_open: [true, true],
            mobile: workspace::responsive::MobileView::default(),
            prepare_section: 0,
            review_open: false,
            focus_review: false,
            selected: [0, 0],
            focus_field: None,
            actions_enabled: true,
            context: 0,
            narrow: false,
            focused_column: None,
            restore: None,
        }
    }
}

impl WorkspaceView {
    fn fit(&mut self, ui: &egui::Ui) {
        let narrow = !Shell::of(ui).fits_both(ui, 0);
        if narrow && !self.narrow {
            self.wide_open = self.open;
            self.open = [false, false];
            self.restore = self.focused_column;
            craft_ui_shell::runtime::access::announce(ui.ctx(), text::NARROW_LAYOUT, craft_ui_shell::runtime::access::Politeness::Polite);
        }
        if !narrow && self.narrow {
            self.open = self.wide_open;
        }
        self.narrow = narrow;
        self.focused_column = None;
    }

    fn visibility_message(&self, column: usize) -> &'static str {
        match (column, self.open[column], self.context) {
            (0, true, _) => text::REQUEST_EXPANDED,
            (0, false, _) => text::REQUEST_COLLAPSED,
            (_, true, 1) => text::STATUS_EXPANDED,
            (_, false, 1) => text::STATUS_COLLAPSED,
            (_, true, _) => text::TOOLS_EXPANDED,
            (_, false, _) => text::TOOLS_COLLAPSED,
        }
    }

    fn toggle(&mut self, ui: &mut egui::Ui, column: usize) {
        let expanded = self.open[column];
        let label = match (column, expanded) {
            (0, true) => text::COLLAPSE_REQUEST,
            (0, false) => text::REQUEST_HEADING,
            (_, true) if self.context == 1 => text::COLLAPSE_STATUS,
            (_, true) => text::COLLAPSE_TOOLS,
            (_, false) => text::TOOLS_RAIL,
        };
        let side = if column == 0 { Side::Start } else { Side::End };
        let restore = self.restore == Some(column);
        if restore {
            self.restore = None;
        }
        let mut return_clicked = false;
        let mut toggle_clicked = false;
        let trailing = |ui: &mut egui::Ui| {
            if expanded && self.narrow {
                return_clicked = Button::new(text::RETURN_DOCUMENT).show(ui).clicked();
            }
            toggle_clicked = workspace::pane_toggle(ui, egui::Id::unique(("sign-column-toggle", column)), side, label, expanded, restore, None);
        };
        if column == 0 && expanded {
            workspace::start_header(ui, "Sign", trailing);
        } else {
            workspace::pane_header(
                ui,
                |ui| {
                    if expanded {
                        let title = if self.context == 1 { text::REQUEST_STATUS } else { text::TOOLS_HEADING };
                        workspace::pane_title(ui, title);
                        let (label, glyph, next) =
                            if self.context == 1 { (text::TOOLS_HEADING, "pen_tool", 0) } else { (text::REQUEST_STATUS, "info", 1) };
                        if IconButton::new(icon(glyph)).label(label).tooltip(label).show(ui).clicked() {
                            self.context = next;
                            craft_ui_shell::runtime::access::announce(ui.ctx(), label, craft_ui_shell::runtime::access::Politeness::Polite);
                        }
                    }
                },
                trailing,
            );
        }
        if return_clicked || toggle_clicked {
            self.open[column] = !expanded;
            self.wide_open[column] = self.open[column];
            if self.narrow && self.open[column] {
                self.open[1 - column] = false;
            }
            self.restore = Some(column);
            let message = if return_clicked { text::RETURN_DOCUMENT } else { self.visibility_message(column) };
            craft_ui_shell::runtime::access::announce(ui.ctx(), message, craft_ui_shell::runtime::access::Politeness::Polite);
        }
    }

    fn strip(&mut self, ui: &mut egui::Ui, column: usize) {
        let (name, choices) = if column == 0 {
            (text::REQUEST_VIEWS, [(text::REQUEST_HEADING, "list"), (text::DOCUMENT_INFO, "info")])
        } else {
            (text::FIELD_VIEWS, [(text::ADD_FIELDS, "pen_tool"), (text::FIELDS_HEADING, "list")])
        };
        workspace::compact_strip(ui, name, &mut self.selected[column], choices);
    }

    fn track_focus(&mut self, ctx: &egui::Context, mark: &egui::PassMark, column: usize) {
        if workspace::contains_focus(ctx, mark) {
            self.focused_column = Some(column);
        }
    }
}

/// Maximum texture cache for the PDF preview pane: 128 MiB.
#[cfg(not(target_arch = "wasm32"))]
const PREVIEW_CACHE_BYTES: usize = 128 * 1024 * 1024;

const KINDS: [(FieldKind, &str); 3] =
    [(FieldKind::Signature, text::KIND_SIGNATURE), (FieldKind::Initials, text::KIND_INITIALS), (FieldKind::Date, text::KIND_DATE)];

fn kind_label(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Signature => text::KIND_SIGNATURE,
        FieldKind::Initials => text::KIND_INITIALS,
        FieldKind::Date => text::KIND_DATE,
    }
}

/// Bridge focus from Craft/egui controls into the host's egui ScrollArea once, without
/// overriding later manual scrolling. A changed body clip reveals retained focus once too. The embedded host does not install a Craft scroll owner.
fn reveal_focus(ui: &egui::Ui, response: &egui::Response) {
    // Craft text parts keep their focus in Craft's service, not the outer egui response.
    let focused = response.has_focus() || craft_ui_shell::runtime::focus::is_focused(&response.ctx, response.id);
    let clip = ui.clip_rect();
    let (was_focused, previous_clip) = response.ctx.data_mut(|data| {
        let key = response.id.with("sign-scroll-focus");
        let previous = data.get_temp::<(bool, egui::Rect)>(key).unwrap_or((false, clip));
        data.insert_temp(key, (focused, clip));
        previous
    });
    if focused && (!was_focused || previous_clip != clip) {
        response.scroll_to_me(None);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn assignee(recipient: Option<u32>, recipients: &[Recipient]) -> &str {
    recipient.and_then(|r| recipients.iter().find(|x| x.id == r)).map_or(text::UNASSIGNED, |r| r.name.as_str())
}

impl SignApp {
    /// Installs the pinned Craft runtime, preserving eframe ownership of the native window.
    pub fn install(ctx: &egui::Context) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let repaint = ctx.clone();
        let system = craft_ui_shell::runtime::env::SystemReader::start(move || repaint.request_repaint());
        Self::install_with_system(ctx, system)
    }

    /// Installs the app with the host's appearance reader; tests can supply an unwatched reader.
    pub fn install_with_system(
        ctx: &egui::Context,
        system: craft_ui_shell::runtime::env::SystemReader,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let theme = LinchpinTheme::load()?;
        craft_ui_shell::install(
            ctx,
            craft_ui_shell::InstallSpec::new(craft_host::target::ShellInfo::current(), Arc::new(craft_window::system::NoWindows)).system(system),
        )?;
        LinchpinTheme::install_fonts(ctx);
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("linchpin-sign-theme"), theme));
        Ok(())
    }

    pub fn new() -> Self {
        Self { page: 1, ..Self::default() }
    }

    /// Reveals the existing status pane, including staff sign-in, for native automation.
    pub fn show_request_status(&mut self) {
        self.workspace.context = 1;
        self.workspace.open[1] = true;
        self.workspace.wide_open[1] = true;
        self.status = text::STATUS_EXPANDED.to_owned();
    }

    pub fn enable_layout_preferences(&mut self, ctx: &egui::Context) {
        match workspace::preferences::load_for_app("sign") {
            Ok(store) => {
                let saved = store.get("prepare");
                self.workspace.open = saved.open;
                self.workspace.wide_open = saved.open;
                workspace::set_preferred_widths(ctx, saved.widths);
                self.layout_store = Some(store);
            }
            Err(_) => self.layout_error = true,
        }
    }

    fn persist_layout(&mut self, ctx: &egui::Context) {
        if self.workspace.narrow || ctx.input(|input| input.pointer.any_down()) {
            return;
        }
        if let Some(store) = &mut self.layout_store {
            let saved = workspace::preferences::PanePreferences { open: self.workspace.open, widths: workspace::preferred_widths(ctx) };
            self.layout_error = store.save("prepare", saved).is_err();
        }
    }

    /// Opens a local PDF. Loads bytes only; nothing is sent.
    /// Ownership is acquired before an existing draft is looked at. An existing draft file then
    /// pauses editing until Resume or Discard; a failed lock blocks the document.
    pub fn open_path(&mut self, path: &Path) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.sending.is_busy() {
            self.status = sending::text::SUBMITTING.to_owned();
            return;
        }
        if self.has_unsaved_edits() {
            self.status = text::UNSAVED_OPEN_BLOCKED.to_owned();
            return;
        }
        match Pdf::load(path) {
            Ok(pdf) => {
                let candidates = match local_draft_paths(path, pdf.digest()) {
                    Ok(candidates) => candidates,
                    Err(error) => {
                        self.status = error.to_string();
                        return;
                    }
                };
                // Discard can remove the file whose path and lock this window still owns.
                if let Some(draft) = self.doc_draft.as_ref().filter(|draft| candidates.contains(*draft)).cloned()
                    && let Some(lock) = self.lock.take()
                {
                    self.open_owned(pdf, draft, lock);
                    return;
                }
                match lock_local_draft(path, pdf.digest()) {
                    Ok((draft, lock)) => self.open_owned(pdf, draft, lock),
                    Err(error) => self.block_draft(path.to_path_buf(), pdf, &error),
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    /// Starts an editable document while the lock is held. Editing still waits for the explicit
    /// Resume or Discard choice when a saved draft exists.
    fn open_owned(&mut self, pdf: Pdf, draft: PathBuf, lock: DraftLock) {
        self.lock = Some(lock);
        self.blocked = None;
        self.focus_try_again = false;
        self.draft_choice = draft.exists();
        self.focus_choice = self.draft_choice;
        self.confirm_close = false;
        self.draft_path = draft.to_string_lossy().into_owned();
        self.prep = Some(Preparation::new(pdf).with_autosave(draft.clone()));
        self.doc_draft = Some(draft);
        self.message.clear();
        self.destination.clear();
        self.status.clear();
        self.reset_document_state();
    }

    /// Enters the blocked state. No preparation, draft path or ownership is retained for editing.
    fn block_draft(&mut self, path: PathBuf, pdf: Pdf, error: &Error) {
        let message = match error {
            Error::Locked => text::DRAFT_BLOCKED.to_owned(),
            _ => error.to_string(),
        };
        self.close();
        self.status = message.clone();
        // This lookup only labels the blocked screen; lock_local_draft owns the actual selection.
        let draft = local_draft_path(&path, pdf.digest()).unwrap_or_else(|_| path.clone());
        self.draft_path = draft.to_string_lossy().into_owned();
        self.blocked = Some(Blocked { path, pdf, message });
        self.focus_try_again = true;
    }

    /// Retries ownership only on an explicit Try again. Success enters the normal owned flow.
    fn try_again(&mut self) {
        let Some(Blocked { path, pdf, .. }) = self.blocked.take() else { return };
        match lock_local_draft(&path, pdf.digest()) {
            Ok((draft, lock)) => self.open_owned(pdf, draft, lock),
            Err(error) => self.block_draft(path, pdf, &error),
        }
    }

    /// Clears state that belongs to one document. Called on open, close, resume and discard.
    fn reset_document_state(&mut self) {
        self.workspace.review_open = false;
        self.workspace.focus_review = false;
        self.workspace.mobile.select(workspace::responsive::Surface::Workspace);
        self.workspace.prepare_section = 0;
        self.field_tools = placement::FieldTools::default();
        #[cfg(not(target_arch = "wasm32"))]
        self.reset_submission();
        self.resume_failed = false;
        self.focus_discard = false;
        self.review_invalidated = false;
        self.save_status = None;
        self.focus_retry = false;
        self.draft_saved = false;
    }

    /// Reopens the open document's draft. Keeps the choice if the draft cannot be reopened.
    fn resume(&mut self) {
        let (Some(prep), Some(draft)) = (self.prep.as_ref(), self.doc_draft.clone()) else { return };
        match Preparation::reopen(prep.pdf().clone(), &draft) {
            Ok(p) => {
                self.message = p.message().to_owned();
                self.destination = p.destination().to_owned();
                self.prep = Some(p);
                self.draft_choice = false;
                self.reset_document_state();
                self.draft_saved = true;
                self.status = text::REOPENED.to_owned();
            }
            Err(e) => {
                self.status = e.to_string();
                self.resume_failed = true;
                self.focus_discard = true;
            }
        }
    }

    /// Retries the autosave of the open draft and reports the result.
    fn retry_save(&mut self) {
        let result = match self.prep.as_mut() {
            Some(p) => p.retry_autosave(),
            None => return,
        };
        match result {
            Ok(()) => {
                self.save_status = None;
                self.draft_saved = true;
                self.status = text::RETRY_SAVED.to_owned();
            }
            Err(e) => {
                self.status = e.to_string();
                self.save_status = Some(self.status.clone());
            }
        }
    }

    /// Deletes the open document's draft, then starts a new autosaving draft. Keeps the choice on failure.
    fn discard_for_choice(&mut self) {
        let (Some(prep), Some(draft)) = (self.prep.as_ref(), self.doc_draft.clone()) else { return };
        let pdf = prep.pdf().clone();
        match Preparation::discard(&draft) {
            Err(e) if draft.exists() => self.status = e.to_string(),
            _ => {
                self.prep = Some(Preparation::new(pdf).with_autosave(draft));
                self.draft_choice = false;
                self.reset_document_state();
                self.message.clear();
                self.destination.clear();
                self.status = text::DISCARDED.to_owned();
            }
        }
    }

    /// Closes at once when no draft file exists. Otherwise asks first: close deletes the draft.
    fn request_close(&mut self) {
        if self.has_unsaved_edits() {
            self.status = text::UNSAVED_CLOSE_BLOCKED.to_owned();
            self.focus_retry = true;
            return;
        }
        match self.doc_draft.as_ref() {
            Some(draft) if draft.exists() => {
                self.confirm_close = true;
                self.focus_close = true;
            }
            _ => self.close(),
        }
    }

    /// Deletes the open document's draft, then closes. Called only after the user confirms.
    fn delete_and_close(&mut self) {
        if self.has_unsaved_edits() {
            self.confirm_close = false;
            self.status = text::UNSAVED_CLOSE_BLOCKED.to_owned();
            return;
        }
        let Some(draft) = self.doc_draft.clone() else { return };
        if draft.exists()
            && let Err(e) = Preparation::discard(&draft)
        {
            self.status = e.to_string();
            return;
        }
        self.close();
    }

    fn close(&mut self) {
        self.prep = None;
        self.lock = None;
        self.blocked = None;
        self.focus_try_again = false;
        self.doc_draft = None;
        self.draft_choice = false;
        self.confirm_close = false;
        self.draft_path.clear();
        self.message.clear();
        self.destination.clear();
        self.status.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.preview_pane = None;
        }
        self.reset_document_state();
    }

    pub fn prep(&self) -> Option<&Preparation> {
        self.prep.as_ref()
    }

    /// True when a draft-lock acquisition failed and the app is in blocked state.
    /// Used by examples to detect state without reading private fields.
    pub fn is_blocked(&self) -> bool {
        self.blocked.is_some()
    }

    /// True when an existing draft is waiting for Resume or Discard.
    /// Used by examples to detect state without reading private fields.
    pub fn has_draft_choice(&self) -> bool {
        self.draft_choice
    }

    /// Adds a placeholder recipient to trigger an autosave. Returns true when saved.
    /// Only for use in examples; not called by any production code path.
    pub fn add_probe_recipient(&mut self) -> bool {
        let Some(result) = self.edit(|p| p.add_recipient("Probe")) else {
            return false;
        };
        result.is_ok()
    }

    /// True when the last autosave failed. The latest edit is then not on disk.
    fn has_unsaved_edits(&self) -> bool {
        self.prep.as_ref().is_some_and(|p| p.autosave_error().is_some())
    }

    fn report(&mut self, result: Result<(), Error>, ok: &str) {
        self.status = match result {
            Ok(()) => ok.to_owned(),
            Err(e) => e.to_string(),
        };
    }

    /// Runs one draft change. An accepted change drops any review and clears a stale save status.
    fn edit<T>(&mut self, change: impl FnOnce(&mut Preparation) -> Result<T, Error>) -> Option<Result<T, Error>> {
        let prep = self.prep.as_mut()?;
        let had_review = prep.review_snapshot().is_some();
        let out = change(prep);
        if out.is_ok() {
            self.after_edit(had_review);
        }
        Some(out)
    }

    fn after_edit(&mut self, had_review: bool) {
        if had_review {
            self.review_invalidated = true;
            if self.status == text::REVIEW_READY {
                self.status = text::EDITED.to_owned();
            }
        }
        let saved = self.prep.as_ref().is_some_and(|p| p.autosave_error().is_none());
        self.draft_saved = saved && self.doc_draft.is_some();
        if saved
            && let Some(failed) = self.save_status.take()
            && self.status == failed
        {
            self.status.clear();
        }
    }

    fn add_recipient(&mut self) {
        let name = self.recipient_name.clone();
        let Some(result) = self.edit(|p| p.add_recipient(&name).map(|_| ())) else { return };
        if result.is_ok() {
            self.recipient_name.clear();
        }
        self.report(result, "Recipient added.");
    }

    fn add_field(&mut self) -> Option<u32> {
        let kind = KINDS[self.kind_index].0;
        let page = self.page;
        let result = self.edit(|p| p.add_field(page, kind))?;
        match result {
            Ok(id) => {
                self.field_tools.select(id, false);
                self.status = "Field added. Assign a recipient and place it on the page.".to_owned();
                Some(id)
            }
            Err(error) => {
                self.status = error.to_string();
                None
            }
        }
    }

    fn assign(&mut self, field: u32, recipient: u32) {
        let Some(result) = self.edit(|p| p.assign(field, recipient)) else { return };
        self.report(result, "Field assigned.");
    }

    fn review(&mut self) {
        let result = match self.prep.as_mut() {
            Some(p) => p.review().map(|_| ()),
            None => return,
        };
        if result.is_ok() {
            self.review_invalidated = false;
            if self.workspace.mobile.active() {
                self.workspace.mobile.select(workspace::responsive::Surface::Tools);
            } else {
                self.workspace.review_open = true;
                self.workspace.focus_review = true;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let ready = if self.sending.has_record() { sending::text::REVIEW_LOCAL } else { text::REVIEW_READY };
        #[cfg(target_arch = "wasm32")]
        let ready = text::REVIEW_READY;
        self.report(result, ready);
    }

    fn save_label(&self) -> &'static str {
        #[cfg(not(target_arch = "wasm32"))]
        if self.sending.has_record() {
            return sending::text::RECORDED;
        }
        if self.draft_choice {
            text::DRAFT_AVAILABLE
        } else if self.has_unsaved_edits() {
            text::AUTOSAVE_FAILED
        } else if self.draft_saved {
            text::SAVED_LOCAL
        } else {
            text::READY_LOCAL
        }
    }

    fn header_state(&self) -> String {
        if let Some(error) = self.prep.as_ref().and_then(|p| p.autosave_error()) {
            let failure = format!("{}: {error}", text::AUTOSAVE_FAILED);
            if matches!(self.status.as_str(), text::UNSAVED_CLOSE_BLOCKED | text::UNSAVED_OPEN_BLOCKED) {
                format!("{failure} · {}", self.status)
            } else {
                failure
            }
        } else if !self.status.is_empty() && self.prep.is_some() {
            format!("{} · {}", self.status, self.save_label())
        } else if !self.status.is_empty() {
            self.status.clone()
        } else {
            self.save_label().to_owned()
        }
    }

    fn header_actions(&mut self, ui: &mut egui::Ui, compact: bool) {
        let reviewing =
            self.workspace.review_open || (self.workspace.mobile.active() && self.workspace.mobile.surface == workspace::responsive::Surface::Tools);
        if reviewing {
            let mut edit = Button::new(Word::plain("Edit preparation")).variant(craft_theme::Variant::GHOST).size(craft_theme::ControlSize::Sm);
            if self.workspace.focus_review {
                edit = edit.request_focus(craft_ui_shell::runtime::focus::FocusRequest::Take);
                self.workspace.focus_review = false;
            }
            if edit.show(ui).clicked() {
                self.workspace.review_open = false;
                self.workspace.mobile.select(workspace::responsive::Surface::Workspace);
                self.workspace.restore = Some(0);
            }
        } else {
            let enabled = self.prep.is_some() && !self.draft_choice && !self.confirm_close && self.blocked.is_none();
            let review = Button::new(Word::plain(text::REVIEW))
                .variant(craft_theme::Variant::PRIMARY)
                .size(craft_theme::ControlSize::Sm)
                .enabled(enabled)
                .show(ui);
            let reason = craft_ui_shell::runtime::env::Label::from(Word::plain(
                "Open a document and resolve any pending draft or close choice before review.",
            ))
            .resolved(&Env::of(ui).words);
            review.response.clone().on_disabled_hover_text(reason.as_str());
            if review.clicked() {
                self.review();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.send_action(ui, !compact);
        if compact {
            let actions = IconButton::new(icon("menu"))
                .id(egui::Id::unique("sign-request-open"))
                .label("Document actions")
                .tooltip("Document actions")
                .popup(craft_ui_shell::contract::PopupKind::Menu)
                .show(ui);
            #[cfg(not(target_arch = "wasm32"))]
            if self.sending.take_focus(actions.response.id) {
                actions.request_focus();
            }
            egui::Popup::menu(&actions.response).show(|ui| self.document_actions(ui, true));
        } else {
            self.document_actions(ui, false);
        }
    }

    fn document_actions(&mut self, ui: &mut egui::Ui, menu: bool) {
        let add = Button::new(Word::plain(text::ADD_DOCUMENT))
            .variant(craft_theme::Variant::GHOST)
            .size(craft_theme::ControlSize::Sm)
            .id(egui::Id::unique(if menu { "sign-request-open-menu" } else { "sign-request-open" }))
            .show(ui);
        #[cfg(not(target_arch = "wasm32"))]
        if self.sending.take_focus(add.response.id) {
            add.request_focus();
        }
        if add.clicked() {
            if menu {
                ui.close();
            }
            if let Some(path) = pick_pdf() {
                self.open_path(&path);
            }
        }
        if (self.prep.is_some() || self.blocked.is_some())
            && Button::new(Word::plain(text::CLOSE_DOCUMENT))
                .variant(craft_theme::Variant::GHOST)
                .size(craft_theme::ControlSize::Sm)
                .show(ui)
                .clicked()
        {
            if menu {
                ui.close();
            }
            self.request_close();
        }
        #[cfg(target_arch = "wasm32")]
        {
            let send = Button::new(Word::plain(text::SEND_LABEL))
                .variant(craft_theme::Variant::GHOST)
                .size(craft_theme::ControlSize::Sm)
                .enabled(false)
                .show(ui);
            let reason = craft_ui_shell::runtime::env::Label::from(Word::plain(text::SEND_UNAVAILABLE)).resolved(&Env::of(ui).words);
            send.response.on_disabled_hover_text(reason.as_str());
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let name = self.prep.as_ref().map_or("No document", |prep| prep.pdf().name()).to_owned();
        let state = self.header_state();
        let compact = Shell::of(ui).is_mobile(ui);
        workspace::centre_header(ui, &name, Some(&state), |ui| self.header_actions(ui, compact));
        ui.ctx().accesskit_node_builder(egui::Id::unique("sign-header-state"), |node| {
            node.set_role(egui::accesskit::Role::Status);
            node.set_live(egui::accesskit::Live::Polite);
            node.set_value(state);
        });
        #[cfg(not(target_arch = "wasm32"))]
        self.submission_status(ui);
        if self.prep.as_ref().is_some_and(|p| p.autosave_error().is_some()) {
            let retry = Button::new(text::RETRY_SAVE).show(ui);
            if self.focus_retry {
                retry.request_focus();
                self.focus_retry = false;
            }
            if retry.clicked() {
                self.retry_save();
            }
        }
        if self.confirm_close {
            Text::new(text::CLOSE_CONFIRM).role(craft_theme::TypeRole::BodyStrong).show(ui);
            ui.horizontal_wrapped(|ui| {
                let cancel = Button::new(text::CANCEL).show(ui);
                if self.focus_close {
                    cancel.request_focus();
                    self.focus_close = false;
                }
                if cancel.clicked() {
                    self.confirm_close = false;
                }
                if Button::new(text::CLOSE_CONFIRM_BUTTON).show(ui).clicked() {
                    self.delete_and_close();
                }
            });
        }
        if self.draft_choice {
            self.draft_choice_view(ui);
        }
        if self.blocked.is_some() {
            self.blocked_view(ui);
        }
    }

    /// The blocked state: a visible message and a focused Try again. Everything else stays read-only.
    fn blocked_view(&mut self, ui: &mut egui::Ui) {
        let Some(message) = self.blocked.as_ref().map(|blocked| blocked.message.clone()) else { return };
        Text::new(message).role(craft_theme::TypeRole::BodyStrong).show(ui);
        ui.horizontal_wrapped(|ui| {
            let retry = Button::new(text::TRY_AGAIN).show(ui);
            if self.focus_try_again {
                retry.request_focus();
                self.focus_try_again = false;
            }
            if retry.clicked() {
                self.try_again();
            }
        });
    }

    /// Asks Resume or Discard for an existing draft. Resume has focus so Enter picks it.
    fn draft_choice_view(&mut self, ui: &mut egui::Ui) {
        Text::new(text::DRAFT_FOUND).role(craft_theme::TypeRole::BodyStrong).show(ui);
        if self.resume_failed {
            Notice::new(craft_theme::variant::Tone::Bad, text::RESUME_FAILED).show(ui);
        }
        ui.horizontal_wrapped(|ui| {
            let resume = Button::new(text::RESUME_CHOICE).show(ui);
            if self.focus_choice {
                resume.request_focus();
                self.focus_choice = false;
            }
            if resume.clicked() {
                self.resume();
            }
            let discard = Button::new(text::DISCARD_CHOICE).show(ui);
            if self.focus_discard {
                discard.request_focus();
                self.focus_discard = false;
            }
            if discard.clicked() {
                self.discard_for_choice();
            }
        });
    }

    fn request_column(&mut self, ui: &mut egui::Ui) {
        if self.workspace.selected[0] == 1 {
            Text::new(text::DOCUMENT_INFO).role(craft_theme::TypeRole::Heading).show(ui);
            if let Some(prep) = &self.prep {
                Text::new(prep.pdf().name().to_owned()).show(ui);
            }
            Text::new(text::PAGES_UNAVAILABLE).shade(craft_ui_shell::display::Shade::Muted).show(ui);
            Text::new(text::OUTLINE_UNAVAILABLE).shade(craft_ui_shell::display::Shade::Muted).show(ui);
            return;
        }
        Text::new(text::RECIPIENTS_HEADING).role(craft_theme::TypeRole::Heading).show(ui);
        if let Some(prep) = &self.prep
            && prep.recipients().is_empty()
        {
            Text::new(text::NO_RECIPIENTS).shade(craft_ui_shell::display::Shade::Muted).show(ui);
        }
        self.recipient_contacts(ui);
        Text::new(text::RECIPIENT_NAME).role(craft_theme::TypeRole::Caption).show(ui);
        let recipient = TextField::new(text::RECIPIENT_NAME, Bind::bound(&mut self.recipient_name)).sizing(Sizing::FillWidth).show(ui);
        reveal_focus(ui, &recipient.response);
        let add = Button::new(text::ADD_RECIPIENT).variant(craft_theme::Variant::GHOST).show(ui);
        reveal_focus(ui, &add.response);
        if add.clicked() {
            self.add_recipient();
        }
        ui.add_space(Env::of(ui).tokens.space.gap.section);
        let details = craft_ui_shell::runtime::env::Label::from(craft_ui_shell::runtime::env::Word::plain("Message and destination (optional)"))
            .resolved(&Env::of(ui).words);
        let details = ui.collapsing(details.as_str(), |ui| self.drafts(ui));
        reveal_focus(ui, &details.header_response);
    }

    fn recipient_contacts(&mut self, ui: &mut egui::Ui) {
        let recipients = self.prep.as_ref().map(|prep| prep.recipients().to_vec()).unwrap_or_default();
        for recipient in recipients {
            Text::new(format!("#{} {}", recipient.id, recipient.name)).show(ui);
            let label = format!("Email for {} (#{})", recipient.name, recipient.id);
            Text::new(label.clone()).role(craft_theme::TypeRole::Caption).show(ui);
            let mut email = recipient.email.clone();
            let contact = TextField::new(label, Bind::bound(&mut email)).sizing(Sizing::FillWidth).show(ui);
            reveal_focus(ui, &contact.response);
            if email != recipient.email
                && let Some(result) = self.edit(|prep| prep.set_recipient_email(recipient.id, &email))
            {
                self.report(result, "Recipient email updated. Review before Send.");
            }
        }
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let tokens = Env::of(ui).tokens.clone();
        // Pre-extract to avoid borrow conflicts in closures.
        let has_prep = self.prep.is_some();
        let doc_meta = self.prep.as_ref().map(|p| {
            let pdf = p.pdf();
            (pdf.name().to_owned(), pdf.size(), pdf.digest())
        });
        let draft_path = self.draft_path.clone();
        if !has_prep {
            // No document: show the metadata-only fallback.
            egui::Frame::new().inner_margin(tokens.space.pad.roomy as i8).show(ui, |ui| {
                ui.set_width(ui.available_width());
                Notice::new(craft_theme::variant::Tone::Info, text::PREVIEW_FALLBACK).show(ui);
            });
            return;
        }
        // Document metadata (compact, above the pane so it stays accessible).
        if let Some((meta_name, meta_size, meta_digest)) = doc_meta {
            egui::Frame::new().inner_margin(tokens.space.pad.roomy as i8).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.collapsing(text::DOCUMENT_DETAILS, |ui| {
                    Text::new(format!("{}: {}", text::FILE_NAME, meta_name)).show(ui);
                    Text::new(format!("{}: {}", text::FILE_SIZE, meta_size)).show(ui);
                    Text::new(format!("{}: {}", text::FILE_DIGEST, hex(&meta_digest))).show(ui);
                    if !draft_path.is_empty() {
                        Text::new(format!("{}: {}", text::DRAFT_PATH, draft_path)).show(ui);
                    }
                });
            });
        }
        // PDF preview pane (native) or static fallback (wasm).
        #[cfg(not(target_arch = "wasm32"))]
        self.sync_and_show_pane(ui);
        #[cfg(target_arch = "wasm32")]
        {
            egui::Frame::new().inner_margin(tokens.space.pad.roomy as i8).show(ui, |ui| {
                ui.set_width(ui.available_width());
                Notice::new(craft_theme::variant::Tone::Info, text::PREVIEW_FALLBACK).show(ui);
            });
        }
    }

    /// Ensures the preview pane matches the open document, then renders it.
    #[cfg(not(target_arch = "wasm32"))]
    fn sync_and_show_pane(&mut self, ui: &mut egui::Ui) {
        self.sync_preview_pane(ui.ctx());
        self.field_keyboard(ui);
        let surface = if let Some(pane) = self.preview_pane.as_mut() {
            pane.show(ui);
            self.page = u32::try_from(pane.page() + 1).unwrap_or(1);
            pane.surface().cloned()
        } else {
            None
        };
        self.bind_page_metadata();
        if let Some(surface) = surface {
            self.field_overlays(ui, surface);
        }
    }

    /// Replaces the preview pane when the open document's digest changes.
    #[cfg(not(target_arch = "wasm32"))]
    fn sync_preview_pane(&mut self, ctx: &egui::Context) {
        // Extract what we need before any mutation.
        let pane_data = self.prep.as_ref().map(|prep| {
            let pdf = prep.pdf();
            (pdf.digest(), pdf.name().to_owned(), Arc::clone(pdf.bytes()))
        });
        match pane_data {
            None => {
                self.preview_pane = None;
            }
            Some((digest, name, bytes)) => {
                let needs_new = self.preview_pane.as_ref().is_none_or(|p| p.document_digest() != Some(digest));
                if needs_new {
                    use crate::preview::pane::PreviewPane;
                    use crate::preview::source::PdfSource;
                    let source = PdfSource::from_arc(digest, bytes);
                    let mut pane = PreviewPane::new(PREVIEW_CACHE_BYTES);
                    pane.set_document(ctx, &name, Some(source));
                    self.preview_pane = Some(pane);
                }
            }
        }
    }

    fn tools(&mut self, ui: &mut egui::Ui) {
        if !self.workspace.mobile.active() && self.workspace.selected[1] == 1 {
            self.fields(ui);
            return;
        }
        Text::new(text::ADD_FIELDS).role(craft_theme::TypeRole::Heading).show(ui);
        Text::new(text::PAGE_NUMBER).role(craft_theme::TypeRole::Caption).show(ui);
        #[cfg(not(target_arch = "wasm32"))]
        let maximum_page =
            self.preview_pane.as_ref().and_then(|pane| pane.page_metadata()).and_then(|pages| u32::try_from(pages.len().max(1)).ok()).unwrap_or(9999);
        #[cfg(target_arch = "wasm32")]
        let maximum_page = 9999;
        let page = ui.add(egui::DragValue::new(&mut self.page).range(1..=maximum_page));
        reveal_focus(ui, &page);
        if page.changed() {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(pane) = self.preview_pane.as_mut() {
                pane.go_to(self.page.saturating_sub(1) as usize);
            }
        }
        ui.ctx().accesskit_node_builder(page.id, |node| node.set_label(text::PAGE_NUMBER));
        Text::new(placement::text::ASSUMED_SIZE).role(craft_theme::TypeRole::Caption).shade(craft_ui_shell::display::Shade::Muted).show(ui);
        ui.add_space(Env::of(ui).tokens.space.gap.section);
        let entries: Vec<_> = KINDS.iter().enumerate().map(|(i, (_, label))| Entry::new(i, *label)).collect();
        let kinds = Segmented::new(text::FIELD_TYPE, Bind::bound(&mut self.kind_index), &entries).sizing(Sizing::FillWidth).show(ui);
        reveal_focus(ui, &kinds.response);
        let add = Button::new(text::ADD_FIELD).variant(craft_theme::Variant::GHOST).show(ui);
        reveal_focus(ui, &add.response);
        if add.clicked()
            && let Some(id) = self.add_field()
        {
            self.workspace.selected[1] = 1;
            if self.prep.as_ref().is_some_and(|p| !p.recipients().is_empty()) {
                self.workspace.focus_field = Some(id);
            } else {
                self.workspace.restore = Some(1);
            }
            craft_ui_shell::runtime::access::announce(ui.ctx(), text::FIELDS_HEADING, craft_ui_shell::runtime::access::Politeness::Polite);
        }
    }

    fn fields(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.prep.as_ref() else { return };
        Text::new(text::FIELDS_HEADING).role(craft_theme::TypeRole::Heading).show(ui);
        if p.fields().is_empty() {
            Text::new(text::NO_FIELDS).show(ui);
        }
        let recipients = p.recipients().to_vec();
        let rows: Vec<_> = p
            .fields()
            .iter()
            .map(|f| {
                (
                    f.id,
                    f.page,
                    f.kind,
                    f.recipient,
                    if f.placement.is_none() {
                        "Not placed"
                    } else if p.field_rect(f.id).is_ok() {
                        "Placed"
                    } else {
                        "Placement needs checking"
                    },
                )
            })
            .collect();
        let mut assign: Option<(u32, u32)> = None;
        for (id, page, kind, assigned, placement) in rows {
            ui.horizontal_wrapped(|ui| {
                let who = assignee(assigned, &recipients);
                Text::new(format!("#{id} p{page}: {}: {who} · {placement}", kind_label(kind))).show(ui);
                if Button::new(format!("{} #{id}", placement::text::EDIT_FIELD)).show(ui).clicked() {
                    self.field_tools.select(id, true);
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(pane) = self.preview_pane.as_mut() {
                        pane.go_to(page.saturating_sub(1) as usize);
                    }
                }
                for r in &recipients {
                    let mut button = Button::new(format!("{} {}", text::ASSIGN_TO, r.name));
                    if self.workspace.focus_field == Some(id) {
                        button = button.request_focus(craft_ui_shell::runtime::focus::FocusRequest::Take);
                    }
                    let response = button.show(ui);
                    reveal_focus(ui, &response.response);
                    if self.workspace.focus_field == Some(id) && craft_ui_shell::runtime::focus::is_focused(ui.ctx(), response.id) {
                        response.scroll_to_me(None);
                        self.workspace.focus_field = None;
                    }
                    if response.clicked() {
                        assign = Some((id, r.id));
                    }
                }
            });
        }
        if let Some((field, recipient)) = assign {
            self.assign(field, recipient);
        }
        self.field_properties(ui);
    }

    fn drafts(&mut self, ui: &mut egui::Ui) {
        Text::new(text::MESSAGE).show(ui);
        let message = ui.add(egui::TextEdit::multiline(&mut self.message).desired_width(f32::INFINITY));
        reveal_focus(ui, &message);
        ui.ctx().accesskit_node_builder(message.id, |node| node.set_label(text::MESSAGE));
        if message.changed() {
            let text = self.message.clone();
            self.edit(|p| {
                p.set_message(text);
                Ok(())
            });
        }
        Text::new(text::DESTINATION).show(ui);
        let destination = ui.add(egui::TextEdit::singleline(&mut self.destination).desired_width(f32::INFINITY));
        reveal_focus(ui, &destination);
        ui.ctx().accesskit_node_builder(destination.id, |node| node.set_label(text::DESTINATION));
        if destination.changed() {
            let text = self.destination.clone();
            self.edit(|p| {
                p.set_destination(text);
                Ok(())
            });
        }
        Text::new(text::DESTINATION_LIMIT).role(craft_theme::TypeRole::Caption).shade(craft_ui_shell::display::Shade::Muted).show(ui);
    }

    fn review_view(&self, ui: &mut egui::Ui) {
        Text::new(text::REVIEW_HEADING).role(craft_theme::TypeRole::Heading).show(ui);
        let Some(p) = self.prep.as_ref() else { return };
        match p.review_snapshot() {
            Some(r) => {
                Text::new(format!("{}: {}", text::FILE_NAME, r.name)).show(ui);
                ui.collapsing(text::REVIEW_DETAILS, |ui| {
                    Text::new(format!("{}: {}", text::FILE_SIZE, r.size)).show(ui);
                    Text::new(format!("{}: {}", text::FILE_DIGEST, hex(&r.digest))).show(ui);
                });
                Text::new(format!("{}:", text::RECIPIENTS_HEADING)).show(ui);
                for rc in &r.recipients {
                    Text::new(format!("#{} {} · {}", rc.id, rc.name, rc.email)).show(ui);
                }
                Text::new(format!("{}:", text::FIELDS_HEADING)).show(ui);
                for f in &r.fields {
                    let who = assignee(f.recipient, &r.recipients);
                    Text::new(format!("#{} p{}: {}: {who}", f.id, f.page, kind_label(f.kind))).show(ui);
                    if let (Ok(page), Ok(rect)) = (p.page_geometry(f.page), p.field_rect(f.id)) {
                        let display = page.to_display(rect);
                        Text::new(format!(
                            "Left {:.2} pt, top {:.2} pt, width {:.2} pt, height {:.2} pt",
                            display.x, display.y, display.w, display.h
                        ))
                        .show(ui);
                    }
                }
                Text::new(format!("{}: {}", text::MESSAGE, r.message)).show(ui);
                Text::new(format!("{}: {}", text::DESTINATION, r.destination)).show(ui);
                #[cfg(target_arch = "wasm32")]
                Text::new(text::PLACEMENT_UNVERIFIED).show(ui);
                Text::new(placement::text::ASSUMED_SIZE).show(ui);
                #[cfg(not(target_arch = "wasm32"))]
                if self.sending.has_record() {
                    Text::new(sending::text::EXISTING_REVIEW).show(ui);
                } else {
                    Text::new(text::LOCAL_UNSENT).show(ui);
                }
                #[cfg(target_arch = "wasm32")]
                Text::new(text::LOCAL_UNSENT).show(ui);
            }
            None if self.review_invalidated => {
                Text::new(text::REVIEW_STALE).show(ui);
            }
            None => {
                Text::new(text::NO_REVIEW).show(ui);
            }
        }
    }
    fn request_pane(&mut self, ui: &mut egui::Ui) {
        let metrics = WorkspaceMetrics::of(ui);
        if !self.workspace.mobile.active() {
            self.workspace.toggle(ui, 0);
        }
        if self.workspace.mobile.active() || self.workspace.open[0] {
            if self.workspace.mobile.active() {
                workspace::start_header(ui, "Sign", |_| {});
            }
            workspace::start_footer(ui, None, |_| {});
            workspace::pane_body(ui, "sign-request-content", |ui| {
                self.workspace.strip(ui, 0);
                ui.add_space(metrics.body_padding.y);
                egui::ScrollArea::vertical().id_salt("request-body").min_scrolled_height(0.0).auto_shrink([false, false]).show(ui, |ui| {
                    if self.draft_choice && self.workspace.selected[0] == 0 {
                        Text::new(text::DRAFT_COUNTS_PENDING).show(ui);
                    } else if self.blocked.is_none() {
                        ui.add_enabled_ui(self.prep.is_some() && !self.draft_choice, |ui| self.request_column(ui));
                    }
                });
            });
        }
    }

    fn field_pane(&mut self, ui: &mut egui::Ui) {
        let metrics = WorkspaceMetrics::of(ui);
        if self.workspace.mobile.active() {
            workspace::compact_strip(
                ui,
                "Tool destinations",
                &mut self.workspace.context,
                [(text::TOOLS_HEADING, "pen_tool"), (text::REQUEST_STATUS, "info")],
            );
        } else {
            self.workspace.toggle(ui, 1);
        }
        if (self.workspace.mobile.active() || self.workspace.open[1]) && self.workspace.context == 1 {
            egui::ScrollArea::vertical().id_salt("request-status-body").show(ui, |ui| {
                workspace::pane_body(ui, "sign-status-content", |ui| self.request_status(ui));
            });
        } else if self.workspace.mobile.active() || self.workspace.open[1] {
            workspace::pane_body(ui, "sign-tools-content", |ui| {
                self.workspace.strip(ui, 1);
                ui.add_space(metrics.body_padding.y);
                egui::ScrollArea::vertical().id_salt("tools-body").show(ui, |ui| {
                    if self.draft_choice {
                        Text::new(text::DRAFT_COUNTS_PENDING).show(ui);
                    } else if self.blocked.is_none() {
                        ui.add_enabled_ui(self.prep.is_some(), |ui| self.tools(ui));
                    }
                });
            });
        }
    }

    fn request_rail(&mut self, ui: &mut egui::Ui) {
        let expanded = self.workspace.open[0];
        let button = IconButton::new(icon("list"))
            .label(text::REQUEST_HEADING)
            .tooltip(text::REQUEST_HEADING)
            .id(egui::Id::unique("sign-request-rail"))
            .expanded(expanded)
            .selected(expanded)
            .show(ui);
        if self.workspace.restore == Some(0) && !expanded {
            button.request_focus();
            self.workspace.restore = None;
        }
        if button.clicked() {
            self.workspace.open[0] = !self.workspace.open[0];
            self.workspace.wide_open[0] = self.workspace.open[0];
            if self.workspace.narrow && self.workspace.open[0] {
                self.workspace.open[1] = false;
            }
            self.workspace.restore = Some(0);
            craft_ui_shell::runtime::access::announce(
                ui.ctx(),
                self.workspace.visibility_message(0),
                craft_ui_shell::runtime::access::Politeness::Polite,
            );
        }
    }

    fn contextual_rail(&mut self, ui: &mut egui::Ui) {
        for (index, label, glyph) in [(0, text::TOOLS_HEADING, "pen_tool"), (1, text::REQUEST_STATUS, "info")] {
            let selected = self.workspace.open[1] && self.workspace.context == index;
            let button = IconButton::new(icon(glyph))
                .label(label)
                .tooltip(label)
                .selected(selected)
                .expanded(selected)
                .id(egui::Id::unique(("sign-context", index)))
                .show(ui);
            if self.workspace.restore == Some(1) && !self.workspace.open[1] && self.workspace.context == index {
                button.request_focus();
                self.workspace.restore = None;
            }
            if button.clicked() {
                self.workspace.open[1] = !selected;
                self.workspace.wide_open[1] = self.workspace.open[1];
                self.workspace.context = index;
                if self.workspace.narrow && self.workspace.open[1] {
                    self.workspace.open[0] = false;
                }
                self.workspace.restore = self.workspace.open[1].then_some(1);
                craft_ui_shell::runtime::access::announce(
                    ui.ctx(),
                    self.workspace.visibility_message(1),
                    craft_ui_shell::runtime::access::Politeness::Polite,
                );
            }
        }
    }

    fn request_status(&mut self, ui: &mut egui::Ui) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.account.show(ui);
            ui.add_space(Env::of(ui).tokens.space.gap.section);
        }
        let Some(prep) = &self.prep else {
            Text::new(text::NO_DOCUMENT).show(ui);
            return;
        };
        Text::new(prep.pdf().name().to_owned()).show(ui);
        Badge::new(text::LOCAL_DRAFT_BADGE).shape(BadgeShape::Tag).show(ui);
        Text::new(self.save_label()).show(ui);
        if self.draft_choice {
            Text::new(text::DRAFT_COUNTS_PENDING).show(ui);
            return;
        }
        Text::new(format!("{}: {}", text::RECIPIENTS_HEADING, prep.recipients().len())).show(ui);
        Text::new(format!(
            "{}: {} · {}: {}",
            text::FIELDS_HEADING,
            prep.fields().len(),
            text::UNASSIGNED,
            prep.fields().iter().filter(|f| f.recipient.is_none()).count()
        ))
        .show(ui);
        Text::new(text::SEND_UNAVAILABLE).show(ui);
    }

    fn prepare_body(&mut self, ui: &mut egui::Ui) {
        workspace::start_header(ui, "Sign", |_| {});
        workspace::start_footer(ui, None, |_| {});
        workspace::pane_body(ui, "sign-prepare", |ui| {
            let entries = [Entry::new(0, text::RECIPIENTS_HEADING), Entry::new(1, text::FIELDS_HEADING)];
            Segmented::new("Preparation section", Bind::bound(&mut self.workspace.prepare_section), &entries).sizing(Sizing::FillWidth).show(ui);
            ui.add_space(Env::of(ui).tokens.space.gap.section);
            egui::ScrollArea::vertical().id_salt("prepare-body").show(ui, |ui| {
                if self.draft_choice {
                    Text::new(text::DRAFT_COUNTS_PENDING).show(ui);
                } else if self.blocked.is_none() {
                    ui.add_enabled_ui(self.prep.is_some() && !self.confirm_close, |ui| {
                        if self.workspace.prepare_section == 0 {
                            // The old desktop document-context selector does not own mobile task state.
                            let selected = self.workspace.selected[0];
                            self.workspace.selected[0] = 0;
                            self.request_column(ui);
                            self.workspace.selected[0] = selected;
                        } else {
                            self.tools(ui);
                            ui.add_space(Env::of(ui).tokens.space.gap.section);
                            self.fields(ui);
                        }
                    });
                }
            });
        });
    }

    fn document_body(&mut self, ui: &mut egui::Ui) {
        self.preview(ui);
        if self.prep.is_none() {
            Text::new(text::NO_DOCUMENT_PICKED).show(ui);
        }
    }
}

impl eframe::App for SignApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
        let Some(theme) = ctx.data(|data| data.get_temp::<LinchpinTheme>(egui::Id::unique("linchpin-sign-theme"))) else {
            self.status = text::THEME_UNAVAILABLE.to_owned();
            return;
        };
        craft_ui_shell::shell::embed::before_input(ctx, |_| FrameInput::new(theme.root_env(ctx)));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        craft_ui_shell::shell::embed::before_ui(ui.ctx(), _frame);
        LinchpinTheme::apply_egui(ui);
        #[cfg(not(target_arch = "wasm32"))]
        self.account.update(ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.sync_preview_pane(ui.ctx());
            if let Some(pane) = self.preview_pane.as_mut() {
                pane.poll(ui.ctx());
            }
            self.bind_page_metadata();
            self.poll_submission(ui.ctx());
        }
        if ui.ctx().input(|input| input.viewport().close_requested()) && self.has_unsaved_edits() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.focus_retry = true;
            self.status = text::UNSAVED_CLOSE_BLOCKED.to_owned();
        }
        let was_mobile = self.workspace.mobile.active();
        if self.workspace.mobile.fit(ui) {
            if was_mobile {
                self.workspace.review_open = self.workspace.mobile.surface == workspace::responsive::Surface::Tools;
            } else if self.workspace.review_open {
                self.workspace.mobile.select(workspace::responsive::Surface::Tools);
                self.workspace.review_open = false;
            }
        }
        self.workspace.fit(ui);
        self.workspace.actions_enabled = !self.draft_choice && !self.confirm_close;
        if self.workspace.mobile.active() {
            let before = self.workspace.mobile.surface;
            let surface = self.workspace.mobile.navigation(
                ui,
                "sign",
                self.workspace.actions_enabled,
                self.prep.is_some(),
                [("Prepare", "pen_tool"), ("Document", "file"), ("Review", "check")],
            );
            if surface == workspace::responsive::Surface::Tools
                && before != surface
                && self.prep.as_ref().is_some_and(|p| p.review_snapshot().is_none())
            {
                self.review();
            }
            Shell::of(ui).show_mobile(ui, surface, |ui| {
                self.header(ui);
                if self.layout_error {
                    Text::new("Layout preferences unavailable. Session layout is retained.").show(ui);
                }
                match surface {
                    workspace::responsive::Surface::Workspace => self.prepare_body(ui),
                    workspace::responsive::Surface::Navigate => {
                        egui::ScrollArea::vertical().id_salt("preview-body").show(ui, |ui| self.document_body(ui));
                    }
                    workspace::responsive::Surface::Tools => {
                        workspace::pane_body(ui, "sign-review", |ui| {
                            egui::ScrollArea::vertical().id_salt("review-body").show(ui, |ui| {
                                self.review_view(ui);
                                if self.prep.as_ref().is_some_and(|p| p.review_snapshot().is_none()) {
                                    Text::new(self.status.clone()).show(ui);
                                    if Button::new("Resolve in Fields").show(ui).clicked() {
                                        self.workspace.prepare_section = 1;
                                        self.workspace.mobile.select(workspace::responsive::Surface::Workspace);
                                    }
                                }
                            });
                        });
                    }
                }
            });
            return;
        }
        let mut layout = Layout {
            rails: self.workspace.open.map(|open| !open || self.workspace.narrow),
            panes: self.workspace.open.map(|open| open && !self.workspace.narrow),
            supporting_center: self.workspace.narrow && self.workspace.open.iter().any(|open| *open),
        };
        if self.workspace.review_open {
            layout.rails = [false; 2];
            layout.panes = [false; 2];
            layout.supporting_center = false;
        }
        let shell = Shell::of(ui);
        shell.show(ui, "sign-workspace", layout, |ui, region| match region {
            Region::Rail(Side::Start) => self.request_rail(ui),
            Region::Rail(Side::End) => self.contextual_rail(ui),
            Region::Pane(side) => {
                let mark = ui.ctx().pass_mark();
                let column = if side == Side::Start {
                    self.request_pane(ui);
                    0
                } else {
                    self.field_pane(ui);
                    1
                };
                self.workspace.track_focus(ui.ctx(), &mark, column);
            }
            Region::Center => {
                self.header(ui);
                if self.layout_error {
                    Text::new(text::LAYOUT_UNAVAILABLE).show(ui);
                }
                let supporting = !self.workspace.review_open && self.workspace.narrow && self.workspace.open.iter().any(|open| *open);
                if supporting {
                    let column = usize::from(self.workspace.open[1]);
                    let mark = ui.ctx().pass_mark();
                    if column == 0 {
                        self.request_pane(ui);
                    } else {
                        self.field_pane(ui);
                    }
                    self.workspace.track_focus(ui.ctx(), &mark, column);
                } else {
                    egui::ScrollArea::vertical().id_salt("preview-body").show(ui, |ui| {
                        if self.workspace.review_open {
                            self.review_view(ui);
                        } else {
                            self.document_body(ui);
                        }
                    });
                }
            }
        });
        self.persist_layout(ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        self.submission_confirmation(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preparation::{FieldKind, Pdf};
    use std::fs;

    fn pdf() -> Pdf {
        Pdf::from_bytes("doc.pdf".to_owned(), b"%PDF-1.4\n%%EOF\n".to_vec()).expect("synthetic PDF accepted")
    }

    /// A draft with one assigned field and a current review.
    fn reviewed_app() -> SignApp {
        let mut prep = Preparation::new(pdf());
        let who = prep.add_recipient("Hana").expect("recipient");
        let field = prep.add_field(1, FieldKind::Signature).expect("field");
        prep.assign(field, who).expect("assign");
        prep.set_placement(
            field,
            crate::geometry::PageBox::new([0.0, 0.0, 612.0, 792.0], 0, 1.0).expect("page"),
            crate::geometry::PdfRect { x0: 72.0, y0: 700.0, x1: 192.0, y1: 736.0 },
        )
        .expect("placement");
        prep.review().expect("review");
        SignApp { prep: Some(prep), status: text::REVIEW_READY.to_owned(), ..SignApp::new() }
    }

    #[test]
    fn document_reset_clears_document_scoped_flags() {
        let mut app = SignApp { resume_failed: true, focus_discard: true, review_invalidated: true, save_status: Some("x".into()), ..SignApp::new() };
        app.close();
        assert!(!app.resume_failed && !app.focus_discard && !app.review_invalidated);
        assert!(app.save_status.is_none());
    }

    #[test]
    fn edit_after_review_marks_review_stale_and_replaces_ready_status() {
        let mut app = reviewed_app();
        app.set_message_for_test("changed");
        assert!(app.review_invalidated);
        assert_eq!(app.status, text::EDITED);
        assert!(app.prep().expect("doc").review_snapshot().is_none());
    }

    #[test]
    fn edit_without_review_keeps_neutral_state() {
        let mut app = SignApp { prep: Some(Preparation::new(pdf())), ..SignApp::new() };
        app.set_message_for_test("changed");
        assert!(!app.review_invalidated);
        assert!(app.status.is_empty());
    }

    #[test]
    fn edit_does_not_erase_unrelated_error_status() {
        let mut app = reviewed_app();
        app.status = "Recipient name is empty.".to_owned();
        app.set_message_for_test("changed");
        assert_eq!(app.status, "Recipient name is empty.");
        assert!(app.review_invalidated);
    }

    #[test]
    fn successful_autosave_clears_retry_failure_status() {
        let dir = std::env::temp_dir().join(format!("linchpin-sign-ui-{}-retry", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("blocking directory");
        let prep = Preparation::new(pdf()).with_autosave(dir.clone());
        let mut app = SignApp { prep: Some(prep), ..SignApp::new() };
        app.set_message_for_test("unsaved");
        app.retry_save();
        assert!(app.save_status.is_some());
        assert!(!app.status.is_empty());

        fs::remove_dir_all(&dir).expect("unblock");
        app.set_message_for_test("saved");
        assert!(app.save_status.is_none());
        assert!(app.status.is_empty());
    }

    impl SignApp {
        fn set_message_for_test(&mut self, text: &str) {
            let text = text.to_owned();
            self.message = text.clone();
            self.edit(|p| {
                p.set_message(text);
                Ok(())
            });
        }
    }
}
