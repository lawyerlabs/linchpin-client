//! Read-only presentation of prerequisite and release evidence.
//!
//! The caller owns checking, verification, recording, and translation. Pass
//! English keys through the same Craft translation resolver used by other apps.

use crate::host::{Assessment, Check, Status};

/// A role-bound image reference from already verified or recorded metadata.
pub struct Image<'a> {
    pub role: &'a str,
    pub reference: &'a str,
}

/// Display data only: constructing this does not verify or accept a release.
pub struct Metadata<'a> {
    pub release_id: &'a str,
    pub revision: u64,
    pub images: &'a [Image<'a>],
}

/// The caller must only use `Verified` or `Withdrawn` after verification.
pub enum Candidate<'a> {
    Unavailable,
    Invalid,
    Withdrawn(Metadata<'a>),
    Verified(Metadata<'a>),
}

/// Loading failure is distinct from the absence of a record.
pub enum Recorded<'a> {
    None,
    Unavailable,
    Present(Metadata<'a>),
}

pub struct View<'a> {
    pub candidate: Candidate<'a>,
    pub recorded: Recorded<'a>,
}

/// Draw the status within the caller's themed UI. `None` means checking.
/// The caller should request a repaint when asynchronous results change and
/// supply `translate` using Craft's English-key translation resolver.
pub fn show(ui: &mut egui::Ui, assessment: Option<&Assessment>, view: &View<'_>, translate: &impl Fn(&'static str) -> String) {
    ui.heading(translate("Firm setup status"));
    ui.label(translate("A checked or recorded release is not an installed or running stack."));

    // Explicit scroll controls make the entire read-only content reachable by
    // keyboard even when the viewport is shorter than a single section.
    let mut scroll = 0.0;
    ui.horizontal_wrapped(|ui| {
        if ui.button(translate("Scroll status up")).clicked() {
            scroll += ui.available_height().max(1.0) * 0.8;
        }
        if ui.button(translate("Scroll status down")).clicked() {
            scroll -= ui.available_height().max(1.0) * 0.8;
        }
    });
    egui::ScrollArea::vertical().id_salt("firm-setup-status").auto_shrink([false, false]).show(ui, |ui| {
        if scroll != 0.0 {
            ui.scroll_with_delta(egui::vec2(0.0, scroll));
        }
        ui.heading(translate("Host prerequisites"));
        match assessment {
            None => live_status(ui, translate("Checking host prerequisites")),
            Some(assessment) => {
                live_status(ui, format!("{}: {}", translate("Overall"), translate(status_key(assessment.overall()))));
                for (label, check) in [
                    ("Windows", &assessment.windows),
                    ("WSL 2", &assessment.wsl2),
                    ("WSL container CLI", &assessment.wslc),
                    ("Tailscale", &assessment.tailscale),
                    ("Storage", &assessment.storage),
                    ("Write permissions", &assessment.permissions),
                ] {
                    show_check(ui, label, check, translate);
                }
                if let Some(bytes) = assessment.local_free_bytes {
                    field(ui, translate("Free bytes on LOCALAPPDATA volume"), &bytes.to_string());
                }
            }
        }
        ui.separator();
        ui.heading(translate("Release candidate"));
        match &view.candidate {
            Candidate::Unavailable => live_status(ui, translate("Candidate unavailable")),
            Candidate::Invalid => live_status(ui, translate("Candidate invalid; verification failed")),
            Candidate::Withdrawn(metadata) => {
                live_status(ui, translate("Candidate withdrawn"));
                show_metadata(ui, metadata, translate);
            }
            Candidate::Verified(metadata) => {
                live_status(ui, translate("Candidate verified"));
                show_metadata(ui, metadata, translate);
            }
        }
        ui.separator();
        ui.heading(translate("Last recorded release"));
        match &view.recorded {
            Recorded::None => live_status(ui, translate("No release recorded")),
            Recorded::Unavailable => live_status(ui, translate("Recorded release unavailable or invalid")),
            Recorded::Present(metadata) => {
                live_status(ui, translate("Release metadata recorded"));
                show_metadata(ui, metadata, translate);
            }
        }
    });
}

/// The background worker stopped before it could deliver any result.
pub fn show_unavailable(ui: &mut egui::Ui, translate: &impl Fn(&'static str) -> String) {
    ui.heading(translate("Firm setup status"));
    live_status(ui, translate("Status checks stopped before completing. Close and reopen Firm Setup to try again."));
}

fn status_key(status: Status) -> &'static str {
    match status {
        Status::Confirmed => "Confirmed",
        Status::Missing => "Missing",
        Status::Unsupported => "Unsupported",
        Status::Unknown => "Unknown",
    }
}

fn live_status(ui: &mut egui::Ui, text: String) {
    let response = ui.label(&text);
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Status);
        node.set_label(text);
        node.set_live(egui::accesskit::Live::Polite);
    });
}

fn show_check(ui: &mut egui::Ui, label: &'static str, check: &Check, translate: &impl Fn(&'static str) -> String) {
    field(ui, translate(label), &translate(status_key(check.status)));
    ui.label(translate(check.guidance));
}

fn show_metadata(ui: &mut egui::Ui, metadata: &Metadata<'_>, translate: &impl Fn(&'static str) -> String) {
    field(ui, translate("Release ID"), metadata.release_id);
    field(ui, translate("Revision"), &metadata.revision.to_string());
    for image in metadata.images {
        field(ui, translate("Image role"), image.role);
        field(ui, translate("Image reference"), image.reference);
    }
}

fn field(ui: &mut egui::Ui, label: String, value: &str) {
    ui.label(format!("{label}: {value}"));
}

#[cfg(test)]
mod tests {
    use super::{Candidate, Metadata, Recorded, View, show};
    use egui_kittest::{Harness, kittest::Queryable};

    fn translate(key: &'static str) -> String {
        key.to_owned()
    }

    #[test]
    fn candidate_and_record_remain_distinct_in_the_accessibility_tree() {
        let mut h = Harness::builder().with_size(egui::vec2(500.0, 900.0)).build_ui(|ui| {
            let view = View {
                candidate: Candidate::Invalid,
                recorded: Recorded::Present(Metadata { release_id: "synthetic-record", revision: 7, images: &[] }),
            };
            show(ui, None, &view, &translate);
        });
        h.run();
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Status, "Candidate invalid; verification failed").is_some());
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Status, "Release metadata recorded").is_some());
        assert!(h.query_by_label("Release ID: synthetic-record").is_some());
        assert!(h.query_by_label("A checked or recorded release is not an installed or running stack.").is_some());
    }

    #[test]
    fn host_status_names_the_distro_engine_compose_and_network() {
        let unknown = crate::host::Check { status: crate::host::Status::Unknown, guidance: "Not checked" };
        let assessment = crate::host::Assessment {
            windows: unknown.clone(),
            wsl2: unknown.clone(),
            wslc: unknown.clone(),
            tailscale: unknown.clone(),
            storage: unknown.clone(),
            permissions: unknown,
            local_free_bytes: None,
            local_data_drive_type: None,
        };
        let wslc_label = format!("WSL container CLI: {}", super::status_key(assessment.wslc.status));
        let tailscale_label = format!("Tailscale: {}", super::status_key(assessment.tailscale.status));
        let mut h = Harness::builder().with_size(egui::vec2(700.0, 1200.0)).build_ui(|ui| {
            let view = View { candidate: Candidate::Unavailable, recorded: Recorded::None };
            show(ui, Some(&assessment), &view, &translate);
        });
        h.run();
        assert!(h.query_by_label(&wslc_label).is_some());
        assert!(h.query_by_label(&tailscale_label).is_some());
    }

    #[test]
    fn scroll_controls_are_keyboard_operable() {
        let mut h = Harness::builder().with_size(egui::vec2(400.0, 200.0)).build_ui(|ui| {
            let view = View { candidate: Candidate::Unavailable, recorded: Recorded::None };
            show(ui, None, &view, &translate);
        });
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Scroll status down").focus();
        h.run();
        assert!(h.get_by_label("Scroll status down").is_focused());
        let before = h.get_by_label("Last recorded release").rect().top();
        h.key_press(egui::Key::Enter);
        h.run();
        let after = h.get_by_label("Last recorded release").rect().top();
        assert!(after < before, "keyboard activation should scroll toward the recorded release");
    }
}
