use super::commands::Service;
use egui_kittest::{Harness, kittest::Queryable};
use linchpin_share::ui::ShareApp;

#[test]
fn keyboard_review_upload_and_copy_use_the_real_worker() {
    let service = Service::start();
    service.enrol();
    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 900.0)).build_eframe(|cc| {
        ShareApp::install_with_system(&cc.egui_ctx, service.credentials(), craft_ui_shell::runtime::env::SystemReader::unwatched()).unwrap()
    });
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").focus();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").type_text("Keyboard synthetic message");
    h.run();
    h.get_by_label("Review message").focus();
    h.run();
    assert!(h.get_by_label("Review message").is_focused());
    h.key_press(egui::Key::Enter);
    h.step();
    h.state_mut().controller.finish().unwrap();
    h.run();
    assert!(h.query_by_label("Review summary").is_some());
    h.get_by_label("Upload reviewed message").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.step();
    h.state_mut().controller.finish().unwrap();
    h.run();
    h.get_by_label("Settings").focus();
    h.step();
    h.key_press(egui::Key::Enter);
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Device settings").focus();
    h.step();
    h.key_press(egui::Key::Enter);
    h.step();
    h.step();
    assert!(h.get_by_label("Back to message").is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.get_by_label("Copy link").is_focused());
    h.get_by_label("Copy link").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Status, "Link copied. Send the password through another channel.").is_some());
    h.get_by_label("Copy password").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Status, "Password copied. Send it by text or phone.").is_some());
}

#[test]
fn narrow_panes_retain_the_draft_and_unsent_discard_is_explicit() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = Harness::builder().with_theme(theme).with_size(egui::vec2(1320.0, 900.0)).build_eframe(|cc| {
            cc.egui_ctx.set_theme(theme);
            ShareApp::install_with_system(&cc.egui_ctx, dir.path().join("device.json"), craft_ui_shell::runtime::env::SystemReader::unwatched())
                .unwrap()
        });
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").focus();
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").type_text("Retain this unsent draft");
        h.run();
        h.ctx.set_zoom_factor(2.0);
        h.run();
        h.set_size(egui::vec2(520.0, 820.0));
        h.run();
        assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Expand Options").is_focused());
        h.key_press(egui::Key::Enter);
        h.run();
        assert!(h.query_by_label("Expires after").is_some());
        assert!(h.query_by_label("Note").is_none());
        h.key_press(egui::Key::Enter);
        h.run();
        assert!(h.query_by_label("Note").is_some());
        assert_eq!(h.state().controller.view.note, "Retain this unsent draft");
        h.get_by_label("Message actions").focus();
        h.step();
        h.key_press(egui::Key::Enter);
        h.step();
        h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "New message").focus();
        h.step();
        h.key_press(egui::Key::Enter);
        h.step();
        h.step();
        assert!(h.get_by_label("Keep editing").is_focused());
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(h.state().controller.has_unsent());
    }
}

#[test]
fn settings_and_narrow_views_preserve_review_and_restore_message_focus() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 900.0)).build_eframe(|cc| {
        ShareApp::install_with_system(&cc.egui_ctx, dir.path().join("device.json"), craft_ui_shell::runtime::env::SystemReader::unwatched()).unwrap()
    });
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").focus();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").type_text("Synthetic retained review");
    h.run();
    h.get_by_label("Review message").click();
    h.step();
    h.state_mut().controller.finish().unwrap();
    h.run();
    assert!(h.state().controller.view.review.is_some());
    assert!(h.query_by_label("No enrolled device verified. Open Settings to enrol or check this device.").is_some());
    h.get_by_label("Settings").click();
    h.run();
    h.get_by_label("Device settings").click();
    h.run();
    assert!(h.get_by_label("Back to message").is_focused());
    assert!(h.query_by_label("Note").is_none());
    assert!(h.query_by_label("Server URL").is_some());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").is_focused());
    assert!(h.state().controller.view.review.is_some());
    assert_eq!(h.state().controller.view.note, "Synthetic retained review");
    h.set_size(egui::vec2(390.0, 650.0));
    h.run();
    h.get_by_label("Expand My shares").click();
    h.run();
    assert!(h.query_by_label("No shares loaded. Refresh to check the server.").is_some());
    h.get_by_label("Back to message").click();
    h.run();
    assert!(h.state().controller.view.review.is_some());
    h.get_by_label("Message actions").click();
    h.run();
    h.get_by_label("Settings").click();
    h.run();
    assert!(h.get_by_label("Back to message").is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").is_focused());
    assert!(h.state().controller.view.review.is_some());
    h.get_by_label("Message actions").click();
    h.run();
    h.get_by_label("Settings").click();
    h.run();
    h.get_by_label("Message actions").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "New message").click();
    h.run();
    assert!(h.get_by_label("Keep editing").is_focused());
    h.get_by_label("Discard unsent message").click();
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").is_focused());
    assert!(h.state().controller.view.note.is_empty());
    assert!(h.query_by_label("Back to message").is_none());
}

#[test]
fn collapsed_start_keeps_settings_reachable_and_busy_return_focus_visible() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 900.0)).build_eframe(|cc| {
        ShareApp::install_with_system(&cc.egui_ctx, dir.path().join("device.json"), craft_ui_shell::runtime::env::SystemReader::unwatched()).unwrap()
    });
    h.run();
    h.get_by_label("Collapse Options").click();
    h.run();
    // A pending worker snapshot is intentionally not settled by Harness::run.
    h.state_mut().controller.busy = true;
    h.state_mut().controller.status = "Synthetic worker task is pending.".into();
    h.step();
    h.get_by_label("Settings").click();
    h.step();
    h.step();
    assert!(h.get_by_label("Back to message").is_focused());
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Status, "Synthetic worker task is pending.").is_some());
    h.key_press(egui::Key::Enter);
    h.step();
    h.step();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Expand Options").is_focused());
    assert!(h.state().controller.busy);
}

#[test]
fn sixth_free_publication_reports_refusal_and_retains_reviewed_draft() {
    use linchpin_share::commands::{Command, Controller};

    let service = Service::start();
    service.enrol();
    let mut sender = Controller::new(service.credentials()).unwrap();
    for _ in 0..5 {
        sender.dispatch(Command::SetNote("Synthetic quota test".into())).unwrap();
        sender.dispatch(Command::Review).unwrap();
        sender.finish().unwrap();
        sender.dispatch(Command::Upload).unwrap();
        sender.finish().unwrap();
        sender.dispatch(Command::CopyLink).unwrap();
        sender.dispatch(Command::NewDraft { discard: true }).unwrap();
    }
    assert_eq!(service.store.plan_usage().unwrap().used, 5);

    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 900.0)).build_eframe(|cc| {
        ShareApp::install_with_system(&cc.egui_ctx, service.credentials(), craft_ui_shell::runtime::env::SystemReader::unwatched()).unwrap()
    });
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").focus();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").type_text("Sixth synthetic draft");
    h.run();
    h.get_by_label("Review message").click();
    h.step();
    h.state_mut().controller.finish().unwrap();
    h.run();
    h.get_by_label("Upload reviewed message").click();
    h.step();
    assert!(h.state_mut().controller.finish().is_err());
    h.run();

    assert!(h.state().controller.status.contains("Share creation allowance"));
    assert_eq!(h.state().controller.view.note, "Sixth synthetic draft");
    assert!(h.state().controller.has_unsent());
    assert_eq!(service.store.plan_usage().unwrap().used, 5);
}

#[test]
fn review_rows_keep_full_hash_accessible_and_inside_narrow_view() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = Harness::builder().with_theme(theme).with_size(egui::vec2(1320.0, 900.0)).build_eframe(|cc| {
            cc.egui_ctx.set_theme(theme);
            ShareApp::install_with_system(&cc.egui_ctx, dir.path().join("device.json"), craft_ui_shell::runtime::env::SystemReader::unwatched())
                .unwrap()
        });
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").focus();
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").type_text("Synthetic review");
        h.run();
        let attachment = dir.path().join("attachment.txt");
        std::fs::write(&attachment, b"synthetic attachment bytes 30\n").unwrap();
        h.state_mut().controller.dispatch(linchpin_share::commands::Command::AddFile(attachment)).unwrap();
        h.run();
        h.get_by_label("Review message").click();
        h.step();
        h.state_mut().controller.finish().unwrap();
        for _ in 0..4 {
            h.run();
        }
        h.ctx.set_zoom_factor(2.0);
        h.run();
        h.set_size(egui::vec2(520.0, 900.0));
        h.run();

        let review = h.state().controller.view.review.clone().unwrap();
        let file = &review.manifest.files[0];
        let sha_label = format!("{} — {} bytes\nSHA-256: {}", file.name, file.size, file.sha256);
        let expiry_label =
            format!("Expiry: {} seconds · Read once: {} · Password: {}", review.expires_in_secs, review.read_once, review.has_password);
        let sha = h.get_by_label(&sha_label).rect();
        let expiry = h.get_by_label(&expiry_label).rect();
        let note = h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Note").rect();
        let screen_right = h.ctx.input(|i| i.content_rect().max.x);
        assert!(sha.max.x <= screen_right + 0.5, "SHA-256 row exceeds screen: {} > {screen_right}", sha.max.x);
        assert!(expiry.max.x <= screen_right + 0.5, "expiry row exceeds screen: {} > {screen_right}", expiry.max.x);
        assert!(sha.max.x <= note.max.x + 0.5, "SHA-256 row exceeds Note field: {} > {}", sha.max.x, note.max.x);
        assert!(expiry.max.x <= note.max.x + 0.5, "expiry row exceeds Note field: {} > {}", expiry.max.x, note.max.x);
    }
}
