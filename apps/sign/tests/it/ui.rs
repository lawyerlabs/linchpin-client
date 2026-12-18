//! Keyboard regression through the real eframe App and AccessKit tree.
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable},
};
use linchpin_sign::ui::{SignApp, text};

#[test]
fn recipient_keyboard_path_keeps_autosave_and_reopen_choice() {
    let dir = std::env::temp_dir().join(format!("sign-craft-keyboard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("keyboard.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic keyboard fixture\n%%EOF\n").expect("synthetic PDF");
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    assert!(h.get_by_label(text::SEND_LABEL).accesskit_node().is_disabled());
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).type_text("Synthetic recipient");
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(h.get_by_label(text::ADD_RECIPIENT).is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().prep().expect("open").recipients().len(), 1);
    assert!(h.state().prep().expect("open").autosave_error().is_none());
    assert!(h.query_by_label(text::PREVIEW_FALLBACK).is_some());
    // Reopen via the existing model-owned draft path, with the required explicit choice.
    h.state_mut().open_path(&pdf);
    h.run();
    assert!(h.get_by_label(text::RESUME_CHOICE).is_focused());
    assert!(h.get_by_label(text::REVIEW).accesskit_node().is_disabled());
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().prep().expect("reopened").recipients()[0].name, "Synthetic recipient");
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    assert!(h.get_by_label(text::CANCEL).is_focused());
    h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
    h.run();
    assert!(h.state().prep().is_none());
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn craft_actions_preserve_failed_save_close_protection_and_retry() {
    use linchpin_sign::preparation::local_draft_path;
    let dir = std::env::temp_dir().join(format!("sign-craft-failed-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("blocked.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic failed-save fixture\n%%EOF\n").expect("synthetic PDF");
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    let draft = local_draft_path(&pdf, h.state().prep().expect("open").pdf().digest()).expect("synthetic draft");
    std::fs::create_dir(&draft).expect("block save with directory at draft path");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).type_text("Synthetic failed save");
    h.run();
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    assert!(h.state().prep().expect("open").autosave_error().is_some());
    h.state_mut().open_path(&pdf);
    h.run();
    assert!(h.query_all_by_role(egui::accesskit::Role::Status).any(|node| node.accesskit_node().live() == egui::accesskit::Live::Polite
        && node.value().is_some_and(|state| state.contains(text::UNSAVED_OPEN_BLOCKED))));
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    assert!(h.query_all_by_role(egui::accesskit::Role::Status).any(|node| node.accesskit_node().live() == egui::accesskit::Live::Polite
        && node.value().is_some_and(|state| state.contains(text::UNSAVED_CLOSE_BLOCKED))));
    assert!(h.state().prep().is_some());
    assert!(h.query_by_label(text::CLOSE_CONFIRM_BUTTON).is_none());
    std::fs::remove_dir(&draft).expect("unblock synthetic save");
    h.get_by_label(text::RETRY_SAVE).click();
    h.run();
    assert!(h.state().prep().expect("open").autosave_error().is_none());
    assert!(h.query_by_label(text::RETRY_SAVE).is_none());
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
    h.run();
    assert!(h.state().prep().is_none());
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn rails_restore_real_focus_and_retain_inputs_and_field_kind_on_resize() {
    let dir = std::env::temp_dir().join(format!("sign-craft-rails-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("rails.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic rail fixture\n%%EOF\n").expect("synthetic PDF");
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    let initial_input_width = h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).rect().width();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).type_text("retained input");
    h.run();
    h.get_by_label(text::KIND_INITIALS).click();
    h.run();
    h.get_by_label(text::ADD_FIELD).click();
    h.run();
    assert!(h.get_by_label(text::COLLAPSE_TOOLS).is_focused());
    h.get_by_label(text::COLLAPSE_REQUEST).click();
    h.run();
    assert!(h.get_by_label(text::REQUEST_HEADING).is_focused());
    assert!(h.query_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).is_none());
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).value().as_deref(), Some("retained input"));
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, text::ADD_FIELDS).click();
    h.run();
    h.get_by_label(text::ADD_FIELD).click();
    h.run();
    let fields = h.state().prep().expect("open").fields();
    assert_eq!(fields.len(), 2);
    assert!(fields.iter().all(|field| field.kind == linchpin_sign::preparation::FieldKind::Initials && field.recipient.is_none()));
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.set_size(egui::vec2(640.0, 900.0));
    h.run();
    assert!(h.get_by_label(text::REQUEST_HEADING).is_focused());
    assert!(h.query_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).is_none());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.query_by_label(text::PREVIEW_FALLBACK).is_none());
    assert!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).rect().width() > initial_input_width);
    h.get_by_label(text::RETURN_DOCUMENT).click();
    h.run();
    assert!(h.query_by_label(text::PREVIEW_FALLBACK).is_some());
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, text::REQUEST_HEADING).is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(h.get_by_label("Settings").is_focused(), "the new footer remains keyboard reachable after pane restoration");
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::RadioButton, text::REQUEST_HEADING).is_focused());
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).is_focused());
    // Increased native scale keeps both supporting columns keyboard reachable.
    h.set_pixels_per_point(2.0);
    h.run();
    h.get_by_label(text::COLLAPSE_REQUEST).click();
    h.run();
    assert!(h.get_by_label(text::REQUEST_HEADING).is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).value().as_deref(), Some("retained input"));
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
    h.run();
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn document_identity_hides_diagnostics_and_reports_saved_only_after_a_write() {
    let dir = std::env::temp_dir().join(format!("sign-theme-details-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("Services agreement.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic theme details fixture\n%%EOF\n").expect("synthetic PDF");
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    assert!(h.query_by_label(text::READY_LOCAL).is_some());
    assert!(h.query_by_label(text::SAVED_LOCAL).is_none());
    let digest_label =
        format!("{}: {}", text::FILE_DIGEST, h.state().prep().expect("open").pdf().digest().iter().map(|b| format!("{b:02x}")).collect::<String>());
    assert!(h.query_by_label(&digest_label).is_none());
    h.get_by_label(text::DOCUMENT_DETAILS).click();
    h.run();
    assert!(h.query_by_label(&digest_label).is_some());
    h.get_by_label(text::DOCUMENT_DETAILS).click();
    h.run();
    assert!(h.query_by_label(&digest_label).is_none());
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, text::RECIPIENT_NAME).type_text("Synthetic recipient");
    h.run();
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    assert!(
        h.query_all_by_role(egui::accesskit::Role::Status).any(|node| node.value().is_some_and(|state| state.contains(text::SAVED_LOCAL))),
        "the header must retain saved state alongside operation feedback"
    );
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
    h.run();
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[cfg(not(target_arch = "wasm32"))]
fn tab_to_button(h: &mut Harness<'_, SignApp>, label: &str) {
    for _ in 0..24 {
        if h.get_by_label(label).is_focused() {
            break;
        }
        h.key_press(egui::Key::Tab);
        h.run();
    }
    assert!(h.get_by_label(label).is_focused(), "Tab must reach {label}");
}

#[cfg(not(target_arch = "wasm32"))]
fn wait_for_editable_preview(h: &mut Harness<'_, SignApp>) {
    use egui::accesskit::Role;
    use std::time::{Duration, Instant};
    let editable_preview = |h: &Harness<'_, SignApp>| {
        h.query_by_label("Edit preparation").is_none()
            && h.query_all_by_role(Role::Image)
                .any(|node| node.accesskit_node().label().is_some_and(|label| label.contains("rendered preview image")))
    };
    h.step();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !editable_preview(h) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    assert!(editable_preview(h), "actual editable preview required");
    h.run();
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn request_and_field_destinations_preserve_assignment_and_review_invalidation() {
    use egui::accesskit::Role;
    let dir = std::env::temp_dir().join(format!("sign-composition-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("composition.pdf");
    std::fs::write(&pdf, crate::fixtures::portrait(1)).expect("synthetic PDF");
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    // Let the background preview finish first; its late repaint otherwise lands inside a later run() on slow runners.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    h.step();
    while !h.query_all_by_role(Role::Image).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains("rendered preview image")))
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.step();
    }
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).type_text("Synthetic signer");
    h.run();
    h.get_by_role_and_label(Role::RadioButton, text::DOCUMENT_INFO).click();
    h.run();
    assert!(h.query_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).is_none());
    h.get_by_role_and_label(Role::RadioButton, text::REQUEST_HEADING).click();
    h.run();
    assert_eq!(h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).value().as_deref(), Some("Synthetic signer"));
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    tab_to_button(&mut h, text::ADD_FIELD);
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.get_by_label(&format!("{} Synthetic signer", text::ASSIGN_TO)).is_focused());
    assert!(h.state().prep().expect("open").fields()[0].recipient.is_none());
    h.get_by_label(&format!("{} Synthetic signer", text::ASSIGN_TO)).click();
    h.run();
    assert!(h.state().prep().expect("open").fields()[0].recipient.is_some());
    h.get_by_label("Place field").click();
    h.run();
    assert!(h.state().prep().expect("open").fields()[0].placement.is_some());
    h.get_by_role_and_label(Role::RadioButton, text::ADD_FIELDS).click();
    h.run();
    tab_to_button(&mut h, text::ADD_FIELD);
    h.key_press(egui::Key::Enter);
    h.run();
    let assignment_label = format!("{} Synthetic signer", text::ASSIGN_TO);
    let assignments: Vec<_> = h.query_all_by_label(&assignment_label).collect();
    assert!(!assignments[0].is_focused());
    assert!(assignments[1].is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    let fields = h.state().prep().expect("open").fields();
    assert_eq!(fields.len(), 2);
    assert!(fields.iter().all(|field| field.recipient == Some(1)));
    h.get_by_label("Place field").click();
    h.run();
    assert!(h.state().prep().expect("open").fields().iter().all(|field| field.placement.is_some()));
    h.get_by_label("Message and destination (optional)").click();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, text::MESSAGE).click();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, text::MESSAGE).type_text("Please review");
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::DESTINATION).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::DESTINATION).type_text("Local preparation");
    h.run();
    h.get_by_label(text::REVIEW).click();
    h.run();
    assert!(h.query_all_by_role(Role::Status).any(|node| node.value().is_some_and(|state| state.contains(text::REVIEW_READY))));
    assert!(h.query_by_role_and_label(Role::TextInput, text::DESTINATION).is_none(), "review is read-only");
    h.get_by_label("Edit preparation").click();
    wait_for_editable_preview(&mut h);
    h.get_by_role_and_label(Role::TextInput, text::DESTINATION).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::DESTINATION).type_text(" updated");
    h.run();
    assert!(h.state().prep().expect("open").review_snapshot().is_none(), "editing invalidates the read-only snapshot");
    // Newly created rows remain visible when the field list overflows the panel.
    for _ in 0..16 {
        h.get_by_role_and_label(Role::RadioButton, text::ADD_FIELDS).click();
        h.run();
        h.get_by_label(text::ADD_FIELD).click();
        h.run();
    }
    let assignments: Vec<_> = h.query_all_by_label(&assignment_label).collect();
    let newest = assignments.last().expect("new field assignment");
    assert!(newest.is_focused());
    let bounds = newest.rect();
    assert!(bounds.top() > 0.0 && bounds.bottom() < 1000.0, "new field focus must be visible: {bounds:?}");

    assert!(
        h.query_all_by_role(Role::Image)
            .find(|node| node.accesskit_node().label().is_some_and(|label| label.contains("rendered preview image")))
            .is_some(),
        "the same rendered document remains visible while fields are edited"
    );
    assert!(h.query_by_label(text::PREVIEW_FALLBACK).is_none());
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
    h.run();
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn settings_preserves_pending_input_and_exposes_save_recovery() {
    use egui::accesskit::Role;
    use linchpin_sign::preparation::local_draft_path;
    let dir = std::env::temp_dir().join(format!("sign-task-navigation-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("task.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic navigation fixture\n%%EOF\n").expect("synthetic PDF");
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).type_text("Retained sender");
    h.run();
    assert!(h.query_by_label("Workspace navigation").is_none());
    h.get_by_label("Settings").click();
    h.run();
    assert!(h.query_by_role_and_label(Role::Slider, "Start pane width").is_some());
    assert!(h.query_by_role_and_label(Role::Slider, "End pane width").is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).value().as_deref(), Some("Retained sender"));
    h.get_by_role_and_label(Role::Button, text::REQUEST_STATUS).click();
    h.run();
    assert!(h.query_by_label(text::ADD_FIELD).is_none());
    h.get_by_role_and_label(Role::Button, text::TOOLS_HEADING).click();
    h.run();
    assert!(h.query_by_label(text::ADD_FIELD).is_some());
    let draft = local_draft_path(&pdf, h.state().prep().expect("open").pdf().digest()).expect("draft path");
    std::fs::create_dir(&draft).expect("block actual save");
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    assert!(h.state().prep().expect("open").autosave_error().is_some());
    assert!(h.query_by_label(text::RETRY_SAVE).is_some());
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    assert!(h.state().prep().is_some());
    assert!(h.get_by_label(text::RETRY_SAVE).is_focused());
    assert!(h.query_by_label(text::CLOSE_CONFIRM_BUTTON).is_none());
    std::fs::remove_dir(&draft).expect("unblock save");
    h.get_by_label(text::RETRY_SAVE).click();
    h.run();
    assert!(h.state().prep().expect("open").autosave_error().is_none());
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    assert!(h.get_by_label(text::CANCEL).is_focused());
    h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
    h.run();
    assert!(h.state().prep().is_none());
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn short_full_task_reveals_keyboard_form_focus_below_header() {
    use egui::accesskit::Role;
    let dir = std::env::temp_dir().join(format!("sign-task-scroll-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("scroll.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic scroll fixture\n%%EOF\n").expect("synthetic PDF");
    let mut h = Harness::builder().with_size(egui::vec2(720.0, 500.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    h.get_by_role_and_label(Role::Button, text::REQUEST_HEADING).click();
    h.run();
    for _ in 0..20 {
        if h.get_by_label("Message and destination (optional)").is_focused() {
            break;
        }
        h.key_press(egui::Key::Tab);
        h.run();
    }
    assert!(h.get_by_label("Message and destination (optional)").is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    for _ in 0..20 {
        if h.get_by_role_and_label(Role::TextInput, text::DESTINATION).is_focused() {
            break;
        }
        h.key_press(egui::Key::Tab);
        h.run();
    }
    let destination = h.get_by_role_and_label(Role::TextInput, text::DESTINATION);
    assert!(destination.is_focused());
    let input = destination.rect();
    let footer = h.get_by_label(text::REVIEW).rect();
    let strip = h.get_by_role_and_label(Role::RadioButton, text::REQUEST_HEADING).rect();
    assert!(
        input.top() >= strip.bottom() && input.top() >= footer.bottom() && input.bottom() <= h.ctx.input(|i| i.content_rect().bottom()),
        "focus must be inside the scroll body: {input:?}"
    );
    let review_height = footer.height();
    h.set_size(egui::vec2(720.0, 400.0));
    h.run();
    let destination = h.get_by_role_and_label(Role::TextInput, text::DESTINATION);
    assert!(destination.is_focused());
    let input = destination.rect();
    let footer = h.get_by_label(text::REVIEW).rect();
    assert!(footer.height() >= review_height, "height-only resize must preserve the complete Review target");
    assert!(
        input.top() >= strip.bottom() && input.top() >= footer.bottom() && input.bottom() <= h.ctx.input(|i| i.content_rect().bottom()),
        "retained focus must follow a height-only resize: {input:?}"
    );
    for _ in 0..20 {
        if h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).is_focused() {
            break;
        }
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        h.run();
    }
    let recipient = h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME);
    assert!(recipient.is_focused());
    let input = recipient.rect();
    assert!(
        input.top() >= strip.bottom() && input.top() >= footer.bottom() && input.bottom() <= h.ctx.input(|i| i.content_rect().bottom()),
        "Craft text-part focus must also be revealed: {input:?}"
    );
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    assert!(h.state().prep().is_none());
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn discarded_legacy_draft_reopen_retains_the_owned_path_and_blocks_another_opener() {
    use linchpin_sign::preparation::{Error, Pdf, Preparation, local_draft_path, local_draft_path_in, lock_local_draft};
    use std::path::Path;

    let dir = std::env::temp_dir().join(format!("sign-legacy-discard-reopen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("legacy.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic legacy reopen fixture\n%%EOF\n").expect("synthetic PDF");
    let loaded = Pdf::load(&pdf).expect("load synthetic PDF");
    let new = local_draft_path(&pdf, loaded.digest()).expect("new draft path");
    let data_dir = new.parent().and_then(Path::parent).and_then(Path::parent).expect("draft data root");
    let legacy = local_draft_path_in(&data_dir.join("LinchpinSign").join("drafts"), &pdf, loaded.digest()).expect("legacy draft path");
    Preparation::new(loaded).save(&legacy).expect("save legacy draft");

    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    assert!(h.state().has_draft_choice());
    h.get_by_label(text::DISCARD_CHOICE).click();
    h.run();
    assert!(!legacy.exists());

    h.state_mut().open_path(&pdf);
    h.run();
    assert!(!h.state().is_blocked(), "the window must not block on its own retained legacy lock");
    assert!(h.state().prep().is_some());
    assert!(matches!(lock_local_draft(&pdf, Pdf::load(&pdf).expect("reload synthetic PDF").digest()), Err(Error::Locked)));
    assert!(h.state_mut().add_probe_recipient());
    let saved = Preparation::reopen(Pdf::load(&pdf).expect("reload synthetic PDF"), &legacy).expect("reopen retained legacy draft");
    assert_eq!(saved.recipients()[0].name, "Probe");
    assert!(!new.exists(), "same-window reopen must not switch to the competing new path");

    drop(h);
    std::fs::remove_file(&legacy).expect("clean synthetic legacy draft");
    let mut sidecar = legacy.as_os_str().to_os_string();
    sidecar.push(".lock");
    std::fs::remove_file(sidecar).expect("clean synthetic legacy lock");
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn blocked_second_opener_spares_the_owner_draft_and_retries_after_release() {
    use egui::accesskit::Role;
    use linchpin_sign::preparation::{DraftLock, Pdf, local_draft_path};

    let dir = std::env::temp_dir().join(format!("sign-draft-ownership-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("owned.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic ownership fixture\n%%EOF\n").expect("synthetic PDF");

    let digest = Pdf::load(&pdf).expect("synthetic PDF accepts").digest();
    let draft = local_draft_path(&pdf, digest).expect("draft path");
    let owner_bytes = b"{ \"owner\": true }";
    std::fs::write(&draft, owner_bytes).expect("owner draft");
    let owner = DraftLock::acquire(&draft).expect("owner lock");

    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    assert!(h.state().prep().is_none(), "blocked state has no preparation");
    assert!(h.query_all_by_label(text::DRAFT_BLOCKED).next().is_some(), "blocked message is visible");
    assert!(
        h.query_all(
            egui_kittest::kittest::By::new()
                .predicate(|node| { node.live() == egui::accesskit::Live::Polite && node.value().as_deref() == Some(text::DRAFT_BLOCKED) })
        )
        .next()
        .is_some(),
        "blocked message is announced politely"
    );
    assert!(h.get_by_label(text::TRY_AGAIN).is_focused(), "Try again takes focus");
    assert!(h.query_by_label(text::RESUME_CHOICE).is_none());
    assert!(h.query_by_label(text::DISCARD_CHOICE).is_none());
    assert!(h.query_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).is_none());
    assert_eq!(std::fs::read(&draft).expect("owner draft intact"), owner_bytes);
    assert!(draft.exists());

    drop(owner);
    h.get_by_label(text::TRY_AGAIN).click();
    h.run();
    assert!(h.state().prep().is_some(), "ownership becomes available");
    assert!(h.get_by_label(text::RESUME_CHOICE).is_focused(), "explicit choice, not auto resume");
    assert!(h.state().prep().expect("open").recipients().is_empty());

    h.get_by_label(text::DISCARD_CHOICE).click();
    h.run();
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    assert!(h.state().prep().is_none());
    assert!(!draft.exists(), "discarded draft is removed");
    // Test cleanup, not app behaviour: the app never deletes the `.lock` sidecar.
    // All locks are dropped here, so the sidecar can be removed.
    let mut sidecar = draft.as_os_str().to_os_string();
    sidecar.push(".lock");
    std::fs::remove_file(sidecar).expect("test cleanup of lock sidecar");
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn saved_request_counts_wait_for_resume_and_status_collapse_names_its_destination() {
    use egui::accesskit::Role;
    let dir = std::env::temp_dir().join(format!("sign-status-review-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("status.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic saved-status fixture\n%%EOF\n").expect("synthetic PDF");
    let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(egui::vec2(1440.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).type_text("Saved sender");
    h.run();
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    h.get_by_label(text::ADD_FIELD).click();
    h.run();
    assert_eq!(h.state().prep().expect("open").recipients().len(), 1);
    assert_eq!(h.state().prep().expect("open").fields().len(), 1);
    h.state_mut().open_path(&pdf);
    h.run();
    h.get_by_role_and_label(Role::Button, text::REQUEST_STATUS).click();
    h.run();
    assert!(h.query_all_by_label(text::DRAFT_COUNTS_PENDING).next().is_some());
    assert!(h.query_by_label(&format!("{}: 0", text::RECIPIENTS_HEADING)).is_none());
    assert!(h.query_by_label(text::NO_RECIPIENTS).is_none());
    h.get_by_label(text::RESUME_CHOICE).click();
    h.run();
    assert!(h.query_by_label(text::DRAFT_COUNTS_PENDING).is_none());
    assert!(h.query_by_label(&format!("{}: 1", text::RECIPIENTS_HEADING)).is_some());
    h.get_by_label(text::COLLAPSE_STATUS).click();
    // Read the transient live region before run() settles past its hold interval.
    h.run_steps(2);
    assert!(h.query_by_label_contains(text::STATUS_COLLAPSED).is_some());
    h.run();
    assert!(h.get_by_role_and_label(Role::Button, text::REQUEST_STATUS).is_focused());
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
    h.run();
    std::fs::remove_dir_all(dir).expect("clean synthetic directory");
}

#[test]
fn constrained_layout_preserves_explicit_desktop_pane_choices() {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("theme");
        SignApp::new()
    });
    h.run();
    h.get_by_label(text::COLLAPSE_TOOLS).click();
    h.run();
    h.set_size(egui::vec2(640.0, 900.0));
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, text::REQUEST_HEADING).click();
    h.run();
    h.get_by_label("Settings").click();
    h.run();
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::Slider, "Start pane width").is_some(),
        "layout recovery remains reachable when constrained"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    h.set_size(egui::vec2(1440.0, 900.0));
    h.run();
    assert!(h.query_by_label(text::COLLAPSE_REQUEST).is_some(), "Request was explicitly kept open");
    assert!(h.query_by_label(text::COLLAPSE_TOOLS).is_none(), "the explicitly collapsed End pane stays collapsed");
    assert!(h.query_by_label(text::TOOLS_HEADING).is_some());
}

#[test]
fn mobile_destinations_retain_pending_input_fields_and_desktop_layout() {
    use egui::accesskit::Role;
    let dir = std::env::temp_dir().join(format!("sign-mobile-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("mobile.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% synthetic mobile fixture\n%%EOF\n").expect("PDF");
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 950.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("theme");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    let full_input_height = h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).rect().height();
    h.get_by_label(text::COLLAPSE_TOOLS).click();
    h.run();
    h.ctx.set_zoom_factor(1.5);
    h.run();
    h.set_size(egui::vec2(390.0, 700.0));
    h.run();
    assert!(h.query_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).is_some());
    assert!(h.get_by_role_and_label(Role::Button, "Prepare").is_focused());

    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).type_text("Pending mobile recipient");
    h.run();
    let input = h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME);
    assert!(input.rect().height() >= full_input_height, "the focused form control must remain fully visible");
    h.get_by_role_and_label(Role::RadioButton, text::FIELDS_HEADING).click();
    h.run();
    h.get_by_label(text::KIND_INITIALS).click();
    h.run();
    h.get_by_label(text::ADD_FIELD).click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Document").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Prepare").click();
    h.run();
    h.get_by_role_and_label(Role::RadioButton, text::RECIPIENTS_HEADING).click();
    h.run();
    assert_eq!(h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).value().as_deref(), Some("Pending mobile recipient"));
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    assert_eq!(h.state().prep().expect("open").recipients().len(), 1);
    assert_eq!(h.state().prep().expect("open").fields()[0].kind, linchpin_sign::preparation::FieldKind::Initials);
    h.get_by_role_and_label(Role::Button, "Prepare").click();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.get_by_role_and_label(Role::Button, "Document").is_focused(), "{:#?}", h.queryable_node());
    assert!(h.query_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).is_none(), "Document hides Prepare inputs");
    h.set_size(egui::vec2(1500.0, 950.0));
    h.run();
    assert!(h.query_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).is_some());
    assert!(h.query_by_label(text::COLLAPSE_TOOLS).is_none(), "desktop End pane stays collapsed");
    assert!(h.query_by_label(text::TOOLS_RAIL).is_some());
    std::fs::remove_dir_all(dir).expect("cleanup synthetic files");
}

#[test]
fn mobile_failed_save_remains_recoverable_from_tools_and_blocks_close() {
    use egui::accesskit::Role;
    use linchpin_sign::preparation::local_draft_path;
    let dir = std::env::temp_dir().join(format!("sign-mobile-recovery-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("recovery.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% synthetic recovery fixture\n%%EOF\n").expect("PDF");
    let mut h = Harness::builder().with_size(egui::vec2(390.0, 760.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("theme");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    let draft = local_draft_path(&pdf, h.state().prep().expect("open").pdf().digest()).expect("draft");
    std::fs::create_dir(&draft).expect("block actual filesystem write");
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).type_text("Synthetic unsaved recipient");
    h.run();
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    assert!(h.state().prep().expect("open").autosave_error().is_some());
    h.get_by_role_and_label(Role::Button, "Review").click();
    h.run();
    assert!(h.query_by_label(text::RETRY_SAVE).is_some());
    h.get_by_label("Document actions").click();
    h.run();
    h.get_by_label(text::CLOSE_DOCUMENT).click();
    h.run();
    assert!(h.state().prep().is_some());
    assert!(h.get_by_label(text::RETRY_SAVE).is_focused());
    assert!(h.query_by_label(text::CLOSE_CONFIRM_BUTTON).is_none());
    std::fs::remove_dir(&draft).expect("unblock save");
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state().prep().expect("open").autosave_error().is_none());
    assert_eq!(h.state().prep().expect("open").recipients().len(), 1);
    assert!(draft.is_file());
    h.state_mut().open_path(&pdf);
    h.run();
    assert!(h.get_by_label(text::RESUME_CHOICE).is_focused());
    assert!(h.get_by_role_and_label(Role::Button, "Document").accesskit_node().is_disabled());
    assert!(h.get_by_role_and_label(Role::Button, "Review").accesskit_node().is_disabled());
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().prep().expect("resumed").recipients().len(), 1);
    assert!(!h.get_by_role_and_label(Role::Button, "Document").accesskit_node().is_disabled());
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn mobile_destinations_fit_short_windows_with_enlarged_text_in_both_themes() {
    use egui::accesskit::Role;
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut h = Harness::builder().with_theme(theme).with_size(egui::vec2(320.0, 600.0)).build_eframe(|cc| {
            cc.egui_ctx.set_theme(theme);
            SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("theme");
            SignApp::new()
        });
        h.run();
        for zoom in [1.0, 1.5] {
            h.ctx.set_zoom_factor(zoom);
            h.run();
            for label in ["Prepare", "Document", "Review"] {
                let node = h.get_by_role_and_label(Role::Button, label);
                let window = h.ctx.content_rect();
                assert!(window.contains_rect(node.rect()), "{label} is clipped at {zoom}x: {:?} / {window:?}", node.rect());
            }
            h.get_by_role_and_label(Role::Button, "Document").click();
            h.run();
            assert!(h.query_by_label(text::NO_DOCUMENT_PICKED).is_some());
            h.get_by_role_and_label(Role::Button, "Prepare").click();
            h.run();
            assert!(h.query_by_label(text::NO_DOCUMENT_PICKED).is_none());
        }
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn placed_fields_keep_keyboard_focus_review_invalidation_and_reopen_geometry() {
    use egui::accesskit::Role;
    let cases = [("page-two", crate::fixtures::portrait(2), true), ("rotated-crop", crate::fixtures::rotated_cropped_offset(), false)];
    for (name, bytes, second_page) in cases {
        let dir = crate::temp_dir(&format!("placement-keyboard-{name}"));
        let path = dir.join("synthetic.pdf");
        std::fs::write(&path, bytes).expect("synthetic PDF");
        let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1100.0)).build_eframe(|cc| {
            SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("theme");
            let mut app = SignApp::new();
            app.open_path(&path);
            app
        });
        wait_for_editable_preview(&mut h);
        if second_page {
            h.get_by_label("Next page").click();
            h.run();
        }
        h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).click();
        h.run();
        h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).type_text("Synthetic signer");
        h.run();
        h.get_by_label(text::ADD_RECIPIENT).click();
        h.run();
        h.get_by_label(text::ADD_FIELD).click();
        h.run();
        assert!(h.get_by_label("Assign to Synthetic signer").is_focused());
        h.key_press(egui::Key::Enter);
        h.run();
        for _ in 0..32 {
            if h.get_by_label("Place field").is_focused() {
                break;
            }
            h.key_press(egui::Key::Tab);
            h.run();
        }
        assert!(h.get_by_label("Place field").is_focused(), "keyboard can reach numeric placement without a drag");
        h.key_press(egui::Key::Enter);
        h.run();
        let field = h.state().prep().expect("preparation").fields()[0].clone();
        assert!(field.placement.is_some());
        assert_eq!(field.page, if second_page { 2 } else { 1 });
        h.get_by_role_and_label(Role::SpinButton, "Left (pt)").click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        h.get_by_role_and_label(Role::SpinButton, "Left (pt)").type_text("24");
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        let p = h.state().prep().expect("preparation");
        assert!(
            p.page_geometry(field.page).expect("geometry").to_display(p.field_rect(field.id).expect("rect")).x > 0.0,
            "numeric entry changes actual placement"
        );
        let label = format!("Signature #{} · Synthetic signer", field.id);
        let display = |app: &SignApp| {
            let p = app.prep().expect("preparation");
            p.page_geometry(field.page).expect("page geometry").to_display(p.field_rect(field.id).expect("field rect"))
        };
        h.get_by_role_and_label(Role::Button, &label).click();
        h.run();
        assert!(h.get_by_role_and_label(Role::Button, &label).is_focused());
        let before = display(h.state());
        h.key_press(egui::Key::ArrowRight);
        h.run();
        assert!(display(h.state()).x > before.x, "arrow key moves the field rather than scrolling the page");
        let before = display(h.state());
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
        h.run();
        assert!(
            display(h.state()).w > before.w,
            "{name}: Shift+arrow resizes the focused field: before={before:?}, after={:?}, focused={}, fields={:?}",
            display(h.state()),
            h.get_by_role_and_label(Role::Button, &label).is_focused(),
            h.state().prep().expect("preparation").fields()
        );
        h.key_press(egui::Key::Tab);
        h.run();
        h.key_press(egui::Key::Tab);
        h.run();
        assert!(!h.get_by_role_and_label(Role::Button, &label).is_focused(), "Tab leaves field controls");
        h.get_by_label(text::REVIEW).click();
        h.run();
        assert!(h.state().prep().expect("preparation").review_snapshot().is_some());
        assert!(h.query_by_role_and_label(Role::Button, &label).is_none(), "review hides editable overlays");
        h.get_by_label("Edit preparation").click();
        wait_for_editable_preview(&mut h);
        h.get_by_role_and_label(Role::Button, &label).click();
        h.run();
        h.key_press(egui::Key::ArrowDown);
        h.run();
        assert!(h.state().prep().expect("preparation").review_snapshot().is_none());
        let saved = h.state().prep().expect("preparation").fields()[0].placement.clone();
        h.state_mut().open_path(&path);
        h.run();
        assert!(h.get_by_label(text::RESUME_CHOICE).is_focused());
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.state().prep().expect("reopened").fields()[0].placement, saved);
        h.get_by_label(text::REVIEW).click();
        h.run();
        assert!(h.state().prep().expect("reopened").review_snapshot().is_some());
        h.get_by_label("Edit preparation").click();
        wait_for_editable_preview(&mut h);
        h.get_by_role_and_label(Role::Button, &label).click();
        h.run();
        h.key_press(egui::Key::Delete);
        h.run();
        assert!(h.state().prep().expect("preparation").fields().is_empty());
        assert!(
            h.query_all_by_role(Role::Image)
                .find(|node| node.accesskit_node().label().is_some_and(|label| label.contains("rendered preview image")))
                .expect("rendered page")
                .is_focused(),
            "deleting a field restores actual focus to the page"
        );
        h.get_by_label(text::CLOSE_DOCUMENT).click();
        h.run();
        h.get_by_label(text::CLOSE_CONFIRM_BUTTON).click();
        h.run();
        std::fs::remove_dir_all(dir).expect("cleanup");
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn reviewed_development_app(name: &str) -> (Harness<'static, SignApp>, std::path::PathBuf, std::net::TcpListener, std::path::PathBuf) {
    use egui::accesskit::Role;
    use std::time::{Duration, Instant};
    let root = crate::temp_dir(name);
    let pdf = root.join("synthetic.pdf");
    std::fs::write(&pdf, crate::fixtures::portrait(1)).expect("PDF");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let service = crate::submission::config(&listener);
    let opened = pdf.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1100.0)).build_eframe(move |cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("theme");
        let mut app = SignApp::new().with_development_service(service);
        app.open_path(&opened);
        app
    });
    let until = Instant::now() + Duration::from_secs(10);
    let rendered_preview = |h: &Harness<'_, SignApp>| {
        h.query_all_by_role(Role::Image).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains("rendered preview image")))
    };
    while !rendered_preview(&h) && Instant::now() < until {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(rendered_preview(&h), "actual rendered page required for the development submission");
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).type_text("Synthetic signer");
    h.run();
    h.get_by_label(text::ADD_RECIPIENT).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Email for Synthetic signer (#1)").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Email for Synthetic signer (#1)").type_text("signer@example.test");
    h.run();
    h.get_by_label(text::ADD_FIELD).click();
    h.run();
    h.get_by_label("Assign to Synthetic signer").click();
    h.run();
    h.get_by_label("Place field").click();
    h.run();
    h.get_by_label(text::REVIEW).click();
    h.run();
    let draft = linchpin_sign::preparation::local_draft_path(&pdf, h.state().prep().expect("prep").pdf().digest()).expect("draft path");
    (h, root, listener, linchpin_sign::submission::journal_path(&draft))
}
#[cfg(not(target_arch = "wasm32"))]
fn cleanup_development_app(h: Harness<'static, SignApp>, root: std::path::PathBuf, journal: std::path::PathBuf) {
    let draft = journal.to_string_lossy().strip_suffix(".submission.json").map(std::path::PathBuf::from).expect("draft journal suffix");
    drop(h);
    for path in [draft, journal] {
        if path.exists() {
            std::fs::remove_file(&path).expect("synthetic state cleanup");
        }
        let mut lock = path.as_os_str().to_owned();
        lock.push(".lock");
        if std::path::Path::new(&lock).exists() {
            std::fs::remove_file(lock).expect("synthetic lock cleanup");
        }
    }
    std::fs::remove_dir_all(root).expect("PDF cleanup");
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn confirmed_send_cancels_with_focus_and_rechecks_changed_review_without_http() {
    use egui::accesskit::Role;
    let (mut h, root, listener, journal) = reviewed_development_app("send-confirm-focus");
    listener.set_nonblocking(true).expect("nonblocking");
    assert!(!h.get_by_role_and_label(Role::Button, "Send (development)").accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::Button, "Send (development)").click();
    h.run();
    assert!(h.query_by_role_and_label(Role::Dialog, "Confirm Send").is_some());
    assert!(h.get_by_label("Keep preparing").is_focused());
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(h.get_by_role_and_label(Role::Button, "Confirm Send").is_focused(), "Tab stays in the modal");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_role_and_label(Role::Dialog, "Confirm Send").is_none());
    assert!(h.get_by_role_and_label(Role::Button, "Send (development)").is_focused());
    assert!(!journal.exists(), "opening/canceling confirmation creates no submission intent");
    h.get_by_role_and_label(Role::Button, "Send (development)").click();
    h.run();
    let field = h.state().prep().expect("prep").fields()[0].id;
    h.state_mut().field_command(linchpin_sign::preparation::FieldCommand::Unplace { field }).expect("automation edit");
    h.run();
    h.get_by_role_and_label(Role::Button, "Confirm Send").click();
    h.run();
    assert!(h.state().submission_state().is_none());
    assert!(!journal.exists());
    assert!(matches!(listener.accept(),Err(error) if error.kind()==std::io::ErrorKind::WouldBlock));
    cleanup_development_app(h, root, journal);
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn development_ui_recovers_acceptance_by_get_and_offers_no_resend() {
    use egui::accesskit::Role;
    use linchpin_sign::submission::State;
    use std::time::{Duration, Instant};
    let (mut h, root, listener, journal) = reviewed_development_app("send-ui-recovery");
    let record = journal.clone();
    let server = crate::submission::server(listener, 2, move |index, request| {
        assert_eq!(request.method, if index == 0 { "POST" } else { "GET" });
        (200, crate::submission::accepted(&record).to_string())
    });
    h.get_by_role_and_label(Role::Button, "Send (development)").click();
    h.run();
    assert!(h.get_by_label("Keep preparing").is_focused());
    h.key_press(egui::Key::Tab);
    h.run();
    h.key_press(egui::Key::Enter);
    // The worker repaints on completion. Drive frames to the actual result
    // instead of asking the synchronous harness to settle during the request.
    let until = Instant::now() + Duration::from_secs(10);
    while h.state().submission_state() != Some(State::Accepted) && Instant::now() < until {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.state().submission_state(), Some(State::Accepted));
    assert!(h.get_by_role_and_label(Role::Button, "Send (development)").accesskit_node().is_disabled());
    assert!(h.query_by_label("The provider accepted this package. Email delivery is not confirmed.").is_some());
    assert!(h.query_by_label(text::SAVED_LOCAL).is_none(), "a submitted request must not claim nothing was uploaded");
    h.state_mut().open_path(&root.join("synthetic.pdf"));
    h.run();
    h.get_by_label(text::RESUME_CHOICE).click();
    h.run();
    assert_eq!(h.state().submission_state(), Some(State::Unknown));
    assert!(h.get_by_role_and_label(Role::Button, "Send (development)").accesskit_node().is_disabled());
    h.get_by_label("Check submission status").click();
    let until = Instant::now() + Duration::from_secs(10);
    while h.state().submission_state() != Some(State::Accepted) && Instant::now() < until {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.state().submission_state(), Some(State::Accepted));
    assert!(h.query_by_label("Retry send").is_none() && h.query_by_label("Clear submission").is_none());
    server.join().expect("fake adapter");
    cleanup_development_app(h, root, journal);
}

/// #186: the account panel is reachable, validates the server locally and never enables Send.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn sign_in_panel_rejects_bad_server_and_keeps_send_disabled() {
    use linchpin_sign::ui::account::{Account, text as account};
    let dir = std::env::temp_dir().join(format!("sign-186-account-{}", std::process::id()));
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("fresh context");
        let mut app = SignApp::new();
        app.account = Account::with_environment(dir.clone(), Default::default(), Some("unix:path=/nonexistent/sign-186".into()));
        app
    });
    h.run();
    h.get_by_label(text::REQUEST_STATUS).click();
    h.run();
    if !linchpin_auth_client::PLATFORM_QUALIFIED {
        assert!(h.query_by_label(account::UNSUPPORTED).is_some());
        return;
    }
    assert!(h.query_by_label(account::NO_SERVER).is_some());
    assert!(h.get_by_label(account::SIGN_IN).accesskit_node().is_disabled());
    h.state_mut().account.set_server_text("http://auth.example.test");
    tab_to_button(&mut h, account::CONNECT);
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state().account.message().is_some_and(|m| m.contains("https://")));
    assert!(h.get_by_label(account::SIGN_IN).accesskit_node().is_disabled());
    h.state_mut().account.set_server_text("https://auth.example.test");
    tab_to_button(&mut h, account::CONNECT);
    h.key_press(egui::Key::Enter);
    // Keyboard activation and announcement occur on separate frames.
    for _ in 0..6 {
        h.run_steps(1);
        if h.query_all(egui_kittest::kittest::By::new().predicate(|node| {
            node.live() == egui::accesskit::Live::Polite && node.label().as_deref().is_some_and(|label| label.contains(account::CONNECTED))
        }))
        .next()
        .is_some()
        {
            break;
        }
    }
    assert_eq!(h.state().account.status(), account::CONNECTED);
    let live_nodes: Vec<_> = h
        .query_all(egui_kittest::kittest::By::new().predicate(|node| node.live() == egui::accesskit::Live::Polite))
        .map(|node| (node.accesskit_node().label(), node.accesskit_node().value()))
        .collect();
    assert!(
        h.query_all(egui_kittest::kittest::By::new().predicate(|node| {
            node.live() == egui::accesskit::Live::Polite && node.label().as_deref().is_some_and(|label| label.contains(account::CONNECTED))
        }))
        .next()
        .is_some(),
        "connection status is announced: {live_nodes:?}"
    );
    assert!(h.query_by_label(account::CHECK).is_some(), "saved credentials can be rechecked without restarting");
    assert!(!h.get_by_label(account::SIGN_IN).accesskit_node().is_disabled());
    assert_eq!(linchpin_auth_client::load_server(&dir).map(|s| s.as_str().to_owned()).as_deref(), Some("https://auth.example.test/"));
    // Storage is unavailable here, so sign-in fails closed in the background without a browser.
    tab_to_button(&mut h, account::SIGN_IN);
    h.key_press(egui::Key::Enter);
    for _ in 0..50 {
        h.run();
        if !h.state().account.busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(h.state().account.signed_in().is_none());
    assert!(h.state().account.message().is_some_and(|m| m.contains("Protected credential storage unavailable")));
    assert!(h.get_by_label(text::SEND_LABEL).accesskit_node().is_disabled());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn mobile_keyboard_focus_reveals_the_whole_field_above_settings() {
    use egui::accesskit::Role;
    let dir = std::env::temp_dir().join(format!("sign-mobile-footer-focus-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("synthetic directory");
    let pdf = dir.join("focus.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% own synthetic focus fixture\n%%EOF\n").expect("synthetic PDF");
    let size = egui::vec2(390.0, 650.0);
    let mut h = Harness::builder().with_size(size).build_eframe(|cc| {
        SignApp::install_with_system(&cc.egui_ctx, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("theme");
        let mut app = SignApp::new();
        app.open_path(&pdf);
        app
    });
    h.run();
    let full_height = h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).rect().height();
    // Same logical viewport as the native 390x650 capture at 150% interface scale.
    h.set_size(size / 1.5);
    h.run();
    for _ in 0..24 {
        if h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME).is_focused() {
            break;
        }
        h.key_press(egui::Key::Tab);
        h.run();
    }
    let field = h.get_by_role_and_label(Role::TextInput, text::RECIPIENT_NAME);
    assert!(field.is_focused());
    assert!(field.rect().height() >= full_height, "the entire focused field must be visible: {:?}, full height {full_height}", field.rect());
    assert!(field.rect().bottom() <= h.get_by_label("Settings").rect().top());
    drop(h);
    std::fs::remove_dir_all(dir).expect("cleanup");
}
