use crate::plan_connection::{self as plan, Action, Connection, Observation, PRODUCTS};
use crate::ui::{live_read_status, section_heading};
use craft_ui_shell::{
    buttons::Button,
    contract::{Props, Show},
    display::Text,
    runtime::env::Word,
};
use linchpin_auth_client::{Error, admission::PlanProduct};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

/// Fixture-only state for the partial-bundle scenario; advances on each activation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BundleFixtureStage {
    /// Next activation: Sign succeeds, Share fails.
    Partial,
    /// Next activation (the retry): both succeed.
    BothActive,
}

pub(crate) struct PlanPanel {
    connection: Option<Connection>,
    pending: Option<mpsc::Receiver<Finished>>,
    cancel: Arc<AtomicBool>,
    result: Option<([Observation; 2], Instant)>,
    message: &'static str,
    activation: Option<PlanProduct>,
    receipt: Zeroizing<String>,
    focus_receipt: bool,
    focus_check: bool,
    /// True when the last action was a bundle activation (not per-product).
    bundle_activation: bool,
    /// Dynamic summary string for a bundle activation result.
    bundle_message: Option<String>,
    /// Receipt kept for retry after a partial bundle result; cleared on success, cancel, leave, drop.
    retry_receipt: Zeroizing<String>,
    focus_retry: bool,
    /// True when the annual entry field is open.
    annual_entry: bool,
    focus_annual_receipt: bool,
    /// Fixture-only: drives synthetic partial-bundle → retry-success path.
    bundle_fixture: Option<BundleFixtureStage>,
}

enum Finished {
    SignedIn(Result<(), Error>),
    Observed(Box<[Observation; 2]>, bool, Instant),
}

impl PlanPanel {
    pub(crate) fn new(connection: Connection) -> Self {
        Self {
            connection: Some(connection),
            pending: None,
            cancel: Arc::default(),
            result: None,
            message: "Check plan and usage for this firm.",
            activation: None,
            receipt: Zeroizing::default(),
            focus_receipt: false,
            focus_check: false,
            bundle_activation: false,
            bundle_message: None,
            retry_receipt: Zeroizing::default(),
            focus_retry: false,
            annual_entry: false,
            focus_annual_receipt: false,
            bundle_fixture: None,
        }
    }

    /// Synthetic fixture with no live service: the first annual activation is partial
    /// (Sign only) and the retry succeeds.
    pub(crate) fn new_partial_bundle_fixture() -> Self {
        Self {
            connection: None,
            pending: None,
            cancel: Arc::default(),
            result: None,
            message: "Synthetic fixture. No firm services contacted.",
            activation: None,
            receipt: Zeroizing::default(),
            focus_receipt: false,
            focus_check: false,
            bundle_activation: false,
            bundle_message: None,
            retry_receipt: Zeroizing::default(),
            focus_retry: false,
            annual_entry: false,
            focus_annual_receipt: false,
            bundle_fixture: Some(BundleFixtureStage::Partial),
        }
    }

    pub(crate) fn clear_receipt(&mut self) {
        self.activation = None;
        self.receipt.zeroize();
        self.annual_entry = false;
        self.retry_receipt.zeroize();
        self.bundle_message = None;
        self.focus_retry = false;
    }

    fn start(&mut self, action: Action, ctx: &egui::Context) {
        self.result = None;
        self.focus_check = true;
        self.clear_receipt();
        self.cancel = Arc::default();
        self.message = match action {
            Action::SignIn => "Finish signing in in your browser.",
            Action::Read => "Checking plan and usage…",
            Action::Activate(..) => "Checking receipt activation…",
            Action::ActivateBundle(_) => "Activating annual plan for Sign and Share…",
        };
        let Some(connection) = self.connection.clone() else {
            // Fixture mode: no live connection. The fixture state drives the result.
            return;
        };
        let (send, recv) = mpsc::channel();
        self.pending = Some(recv);
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();
        self.bundle_activation = matches!(action, Action::ActivateBundle(_));
        std::thread::spawn(move || {
            let started = Instant::now();
            let finished = match action {
                Action::SignIn => Finished::SignedIn(connection.sign_in(&cancel)),
                _ => {
                    let is_activation = !matches!(&action, Action::Read);
                    Finished::Observed(Box::new(connection.run(&action)), is_activation, started)
                }
            };
            let _ = send.send(finished);
            ctx.request_repaint();
        });
    }

    /// Start a bundle activation keeping the receipt for retry.
    fn start_bundle(&mut self, receipt: Zeroizing<String>, ctx: &egui::Context) {
        // Fixture mode: advance the fixture state directly without a thread.
        if let Some(stage) = self.bundle_fixture {
            match stage {
                BundleFixtureStage::Partial => {
                    self.bundle_message = Some(
                        "Activated for Sign only. Share: Service unavailable. Check the connection and refresh. \
                         Retry activation to finish; a retry does not count twice."
                            .to_owned(),
                    );
                    self.message = "Synthetic fixture. Annual plan partially activated. Use Retry annual activation to finish.";
                    self.retry_receipt = receipt;
                    self.annual_entry = false;
                    self.bundle_fixture = Some(BundleFixtureStage::BothActive);
                    self.focus_retry = true;
                }
                BundleFixtureStage::BothActive if self.retry_receipt.trim().is_empty() => {
                    // Already active; idempotent.
                    self.message = "Synthetic fixture. Annual plan activated for Sign and Share.";
                    self.focus_check = true;
                }
                BundleFixtureStage::BothActive => {
                    // shortcut: fixture date is static; a real panel formats from live entitlement_expires_at.
                    self.bundle_message = Some("Annual plan active for Sign and Share until 2027-12-14 (UTC).".to_owned());
                    self.message = "Synthetic fixture. Annual plan activated for Sign and Share.";
                    self.retry_receipt.zeroize();
                    self.focus_check = true;
                }
            }
            return;
        }
        // Live mode: `start` clears retry state, so keep the copy for retry after it.
        self.start(Action::ActivateBundle(receipt.clone()), ctx);
        self.retry_receipt = receipt;
    }

    fn poll(&mut self) {
        let Some(pending) = &self.pending else { return };
        match pending.try_recv() {
            Ok(Finished::SignedIn(result)) => {
                self.pending = None;
                self.message = match result {
                    Ok(()) => "Signed in. Check plan and usage.",
                    Err(Error::Cancelled) => "Sign-in cancelled.",
                    Err(Error::Unsupported) => "Firm sign-in is unavailable on this platform.",
                    Err(Error::StorageUnavailable(_)) => "Protected credential storage is unavailable.",
                    Err(_) => "Sign-in could not be verified. Try again.",
                };
            }
            Ok(Finished::Observed(result, activation, started)) => {
                self.pending = None;
                if self.bundle_activation {
                    let partial = plan::bundle_is_partial(&result);
                    let success = plan::bundle_both_active(&result);
                    self.bundle_message = Some(plan::bundle_summary(*result));
                    self.result = None;
                    self.message = if success {
                        "Annual plan activated for Sign and Share."
                    } else if partial {
                        "Annual plan partially activated. Use Retry annual activation to finish."
                    } else {
                        "Annual plan activation failed. Check the details below."
                    };
                    if success {
                        // Clear retry receipt on full success.
                        self.retry_receipt.zeroize();
                    }
                    if partial {
                        self.focus_retry = true;
                    } else {
                        self.focus_check = true;
                    }
                } else {
                    self.result = Some((*result, started));
                    self.message = if activation {
                        "Check the service results below. Refresh to verify the plan after an interrupted activation."
                    } else {
                        "Plan and usage check finished."
                    };
                    self.retry_receipt.zeroize();
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                self.message = "The check failed. Try again.";
                // On thread failure during bundle, keep retry_receipt for retry.
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui, task_sign_in: bool) {
        self.poll();
        live_read_status(ui, self.message);
        // Show dynamic bundle summary with live-region accessibility.
        if let Some(summary) = &self.bundle_message {
            let status = ui.label(summary.as_str());
            ui.ctx().accesskit_node_builder(status.id, |node| {
                node.set_label(summary.as_str());
                node.set_live(egui::accesskit::Live::Polite);
            });
        }
        let ready = self.pending.is_none();
        let check = Button::new(Word::plain("Check plan and usage")).enabled(ready).show(ui);
        if ready && std::mem::take(&mut self.focus_check) && ui.memory(|memory| memory.focused().is_none()) {
            check.request_focus();
            check.scroll_to_me(None);
        }
        if check.clicked() {
            self.start(Action::Read, ui.ctx());
        }
        if task_sign_in && Button::new(Word::plain("Sign in to your firm")).enabled(ready).show(ui).clicked() {
            self.start(Action::SignIn, ui.ctx());
        }
        if self.message == "Finish signing in in your browser." && Button::new(Word::plain("Cancel sign-in")).show(ui).clicked() {
            self.cancel.store(true, Ordering::SeqCst);
        }

        // ---- Annual bundle entry (above per-product entries) ----
        section_heading(ui, "Annual plan");
        // Show Retry when a bundle activation completed with partial success (retry_receipt kept).
        let can_retry = !self.retry_receipt.trim().is_empty() && self.bundle_message.is_some();
        let annual_entry_btn = Button::new(Word::plain("Enter annual receipt")).enabled(ready && !self.annual_entry).show(ui);
        if annual_entry_btn.clicked() {
            self.clear_receipt();
            self.annual_entry = true;
            self.focus_annual_receipt = true;
        }
        if can_retry && ready {
            let retry_btn = Button::new(Word::plain("Retry annual activation")).show(ui);
            if std::mem::take(&mut self.focus_retry) {
                retry_btn.request_focus();
                retry_btn.scroll_to_me(None);
            }
            if retry_btn.clicked() {
                let receipt = self.retry_receipt.clone();
                self.start_bundle(receipt, ui.ctx());
            }
        }
        if self.annual_entry {
            let label = Text::new(Word::plain("Annual licence receipt")).show(ui);
            let field = ui.add(egui::TextEdit::singleline(&mut *self.receipt).password(true).char_limit(4096)).labelled_by(label.id);
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), field.id) {
                // Receipts must not remain available via widget undo after submission.
                state.clear_undoer();
                egui::TextEdit::store_state(ui.ctx(), field.id, state);
            }
            if std::mem::take(&mut self.focus_annual_receipt) {
                field.request_focus();
                field.scroll_to_me(Some(egui::Align::Center));
            } else if field.gained_focus() {
                field.scroll_to_me(Some(egui::Align::Center));
            }
            if Button::new(Word::plain("Activate annual plan")).enabled(!self.receipt.trim().is_empty()).show(ui).clicked() {
                let receipt = std::mem::take(&mut self.receipt);
                self.start_bundle(receipt, ui.ctx());
            }
            if Button::new(Word::plain("Cancel receipt entry")).show(ui).clicked() {
                self.annual_entry = false;
                self.receipt.zeroize();
                annual_entry_btn.request_focus();
                annual_entry_btn.scroll_to_me(None);
            }
        }

        // ---- Per-product entries (legacy LP1 receipts) ----
        for (index, product) in PRODUCTS.into_iter().enumerate() {
            ui.push_id(index, |ui| {
                section_heading(ui, plan::name(product));
                if let Some((result, started)) = &self.result {
                    match &result[index] {
                        Ok(snapshot) => {
                            let elapsed = started.elapsed();
                            let expiry = snapshot
                                .entitlement_expires_at
                                .filter(|expiry| *expiry > snapshot.observed_at)
                                .map(|expiry| Duration::from_secs(expiry.abs_diff(snapshot.observed_at)));
                            let fresh_for = expiry.unwrap_or(Duration::from_secs(30)).min(Duration::from_secs(30));
                            if elapsed < fresh_for {
                                ui.ctx().request_repaint_after(fresh_for - elapsed);
                                ui.label(plan::describe(snapshot.clone()));
                                if let Some(modules) = plan::describe_modules(snapshot) {
                                    ui.label(modules);
                                }
                            } else {
                                live_read_status(ui, "This observation is stale. Check plan and usage again.");
                            }
                        }
                        Err(error) => live_read_status(ui, plan::status(*error)),
                    }
                } else {
                    Text::new(Word::plain("Usage unavailable")).show(ui);
                }
                let editing = self.activation.is_some_and(|selected| selected.audience() == product.audience());
                let edit_label = match product {
                    PlanProduct::Sign => "Enter Sign receipt",
                    PlanProduct::Share => "Enter Share receipt",
                };
                let entry = Button::new(Word::plain(edit_label)).enabled(ready && !editing).show(ui);
                if entry.clicked() {
                    self.clear_receipt();
                    self.activation = Some(product);
                    self.focus_receipt = true;
                }
                if editing {
                    let label = Text::new(Word::plain("Licence receipt")).show(ui);
                    let field = ui.add(egui::TextEdit::singleline(&mut *self.receipt).password(true).char_limit(4096)).labelled_by(label.id);
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), field.id) {
                        // Receipts must not remain available via widget undo after submission.
                        state.clear_undoer();
                        egui::TextEdit::store_state(ui.ctx(), field.id, state);
                    }
                    if std::mem::take(&mut self.focus_receipt) {
                        field.request_focus();
                        field.scroll_to_me(Some(egui::Align::Center));
                    } else if field.gained_focus() {
                        field.scroll_to_me(Some(egui::Align::Center));
                    }
                    let activate = match product {
                        PlanProduct::Sign => "Activate Sign receipt",
                        PlanProduct::Share => "Activate Share receipt",
                    };
                    if Button::new(Word::plain(activate)).enabled(!self.receipt.trim().is_empty()).show(ui).clicked() {
                        let receipt = std::mem::take(&mut self.receipt);
                        self.start(Action::Activate(product, receipt), ui.ctx());
                    }
                    if Button::new(Word::plain("Cancel receipt entry")).show(ui).clicked() {
                        self.clear_receipt();
                        entry.request_focus();
                        entry.scroll_to_me(None);
                    }
                }
            });
        }
    }
}

impl Drop for PlanPanel {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.clear_receipt();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The live `start_bundle` path, but `start` returns before spawning work: no connection.
    fn live_path_panel() -> PlanPanel {
        let mut panel = PlanPanel::new_partial_bundle_fixture();
        panel.bundle_fixture = None;
        panel
    }

    #[test]
    fn live_bundle_retry_receipt_survives_start() {
        let mut panel = live_path_panel();
        let ctx = egui::Context::default();
        panel.start_bundle(Zeroizing::new("SYNTHETIC".to_owned()), &ctx);
        assert_eq!(panel.retry_receipt.as_str(), "SYNTHETIC");
    }
}
