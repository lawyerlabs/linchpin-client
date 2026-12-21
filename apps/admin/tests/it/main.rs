use egui_kittest::{Harness, kittest::Queryable};
use linchpin_admin::{Availability, Command, Fixture, ServiceAvailability, ui::AdminApp};
use linchpin_auth_client::plan::{PlanError, PlanKind, PlanSnapshot};

/// Installs with an unwatched OS reader: a desktop watcher would request repaints outside the
/// harness step and make step counts nondeterministic (#251).
fn install(ctx: &egui::Context, fixture: Option<Fixture>) -> AdminApp {
    AdminApp::install_with_system(ctx, fixture, craft_ui_shell::runtime::env::SystemReader::unwatched()).expect("native theme")
}

#[test]
fn settings_remains_in_start_navigation_on_desktop_and_mobile() {
    use egui::accesskit::Role;

    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 820.0)).build_eframe(|cc| install(&cc.egui_ctx, None));
    h.run();
    let settings = h.get_by_role_and_label(Role::Button, "Settings");
    let start = h.get_by_role_and_label(Role::Heading, "Linchpin Admin");
    assert!(settings.rect().top() > start.rect().bottom());
    assert!(settings.rect().left() < h.get_by_role_and_label(Role::Heading, "Set up your firm").rect().left());
    settings.click();
    h.run();
    assert!(h.query_by_label("Reset pane widths").is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.get_by_role_and_label(Role::Button, "Settings").is_focused());

    h.set_size(egui::vec2(390.0, 650.0));
    h.run();
    assert!(h.query_by_label("Settings").is_none());
    h.get_by_role_and_label(Role::Button, "Navigate").click();
    h.run();
    assert!(h.query_by_label("Settings").is_some());
}

#[test]
fn setup_navigation_has_one_route_on_desktop_and_mobile() {
    use egui::accesskit::Role;

    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 820.0)).build_eframe(|cc| install(&cc.egui_ctx, None));
    h.run();
    assert!(h.query_by_label("Workspace views").is_none());
    assert_eq!(h.query_all_by_role_and_label(Role::Button, "Set up your firm").count(), 1);

    h.set_size(egui::vec2(390.0, 650.0));
    h.run();
    h.get_by_role_and_label(Role::Button, "Navigate").click();
    h.run();
    assert!(h.query_by_label("Workspace views").is_none());
    assert_eq!(h.query_all_by_role_and_label(Role::Button, "Set up your firm").count(), 1);
}

#[test]
fn availability_is_fail_closed_and_fixture_retry_recovers() {
    let mut unavailable = ServiceAvailability::new(None);
    assert!(!unavailable.dispatch(Command::Refresh));
    unavailable.finish();
    assert_eq!(unavailable.state(), Availability::Unavailable);

    let mut task = ServiceAvailability::new(Some(Fixture::Recover));
    assert!(!task.dispatch(Command::Retry));
    assert!(task.dispatch(Command::Refresh));
    assert_eq!(task.state(), Availability::Loading);
    assert!(!task.dispatch(Command::Refresh));
    task.finish();
    assert_eq!(task.state(), Availability::Failed);
    assert!(task.dispatch(Command::Retry));
    task.finish();
    assert_eq!(task.state(), Availability::FixtureReachable);

    for (fixture, expected) in [(Fixture::Empty, Availability::Empty), (Fixture::Denied, Availability::Denied)] {
        let mut task = ServiceAvailability::new(Some(fixture));
        assert!(task.dispatch(Command::Refresh));
        task.finish();
        assert_eq!(task.state(), expected);
        assert!(!task.dispatch(Command::Retry));
    }
}

#[test]
fn narrow_navigation_restores_focus_and_retains_task_results() {
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 600.0)).build_eframe(|cc| install(&cc.egui_ctx, Some(Fixture::Recover)));
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Navigate").click();
    h.run();
    h.get_by_label("System & backups").scroll_to_me();
    h.run();
    h.get_by_label("System & backups").click();
    h.run();
    assert!(h.query_all_by_label("System & backups").any(|node| node.is_focused()), "{:#?}", h.queryable_node());
    h.get_by_label("Check service availability").click();
    h.run();
    assert!(h.query_by_label(Availability::Failed.label()).is_some());
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Navigate").click();
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Navigate").is_focused(), "{:#?}", h.queryable_node());
    assert!(h.query_by_label("Retry").is_none());
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Task").click();
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Task").is_focused());
    assert!(h.query_by_label(Availability::Failed.label()).is_some());
    h.get_by_label("Retry").click();
    h.run();
    assert!(h.query_by_label(Availability::FixtureReachable.label()).is_some());
    assert!(h.query_by_label("Unverified. No backup evidence is connected.").is_some());
}

#[test]
fn checklist_uses_the_selected_task_and_resizes_in_both_appearances() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut h = Harness::builder().with_theme(theme).with_size(egui::vec2(1050.0, 760.0)).build_eframe(|cc| {
            cc.egui_ctx.set_theme(theme);
            install(&cc.egui_ctx, None)
        });
        h.run();
        let checklist_link =
            h.query_all_by_label("People & access").max_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("checklist link");
        checklist_link.click();
        h.run();
        assert!(h.get_by_role_and_label(egui::accesskit::Role::Heading, "People & access").is_focused());
        assert!(h.query_by_label("Membership and device management require firm sign-in.").is_some());

        h.ctx.set_zoom_factor(1.5);
        h.run();
        h.set_size(egui::vec2(390.0, 650.0));
        h.run();
        assert!(h.query_by_label("Membership and device management require firm sign-in.").is_some());
        assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Task").is_focused());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Navigate").click();
        h.run();
        assert!(h.query_by_label("Membership and device management require firm sign-in.").is_none());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Task").click();
        h.run();
        assert!(h.query_by_label("Membership and device management require firm sign-in.").is_some());
    }
}

#[test]
fn unified_end_pane_retains_its_view_and_leaves_the_task_unchanged() {
    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 820.0)).build_eframe(|cc| install(&cc.egui_ctx, None));
    h.run();
    h.query_all_by_label("System & backups").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("navigation row").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, "Backup evidence").click();
    h.run();
    let explanation = "Backup readiness requires evidence from the component that owns backups. A service response cannot verify recovery.";
    assert!(h.query_by_label(explanation).is_some());
    h.get_by_label("Collapse task details").click();
    h.run();
    assert!(h.get_by_label("Expand task details").is_focused());
    assert!(h.query_by_label(explanation).is_none());
    assert!(h.query_by_label(Availability::Unavailable.label()).is_some());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.query_by_label(explanation).is_some());
    assert!(h.query_by_label(Availability::Unavailable.label()).is_some());

    assert!(h.get_by_label("Collapse task details").is_focused());
    h.set_size(egui::vec2(850.0, 740.0));
    h.run();
    assert!(h.get_by_label("Open task details").is_focused());
    assert!(h.query_by_label(explanation).is_none());

    // This width used to leave the Start pane expanded before Admin adopted the shared minimum.
    h.set_size(egui::vec2(620.0, 740.0));
    h.run();
    assert!(h.query_by_label(Availability::Unavailable.label()).is_none());
    h.get_by_label("Collapse navigation").click();
    h.run();
    h.get_by_label("Open task details").click();
    h.run();
    assert!(h.query_by_label(explanation).is_some());
    assert!(h.query_by_label(Availability::Unavailable.label()).is_none());
    h.get_by_label("Return to task").click();
    h.run();
    assert!(h.get_by_label("Open task details").is_focused());
    assert!(h.query_by_label(Availability::Unavailable.label()).is_some());
}

#[test]
fn mobile_tools_and_navigation_keep_service_recovery_and_desktop_pane_choices() {
    use egui::accesskit::Role;
    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 820.0)).build_eframe(|cc| install(&cc.egui_ctx, Some(Fixture::Recover)));
    h.run();
    h.query_all_by_label("System & backups").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("navigation").click();
    h.run();
    h.get_by_label("Check service availability").click();
    h.run();
    h.get_by_label("Collapse task details").click();
    h.run();
    h.set_size(egui::vec2(390.0, 700.0));
    h.run();
    assert!(h.query_by_label("Expand navigation").is_none(), "mobile must not reserve desktop rails");
    assert!(h.query_by_label(Availability::Failed.label()).is_some());
    h.get_by_role_and_label(Role::Button, "Evidence").click();
    h.run();
    h.get_by_role_and_label(Role::RadioButton, "Backup evidence").click();
    h.run();
    assert!(h.query_by_label("Retry").is_none(), "hidden workspace must leave the tree");
    h.get_by_role_and_label(Role::Button, "Task").click();
    h.run();
    h.get_by_label("Retry").click();
    h.run();
    assert!(h.query_by_label(Availability::FixtureReachable.label()).is_some());
    h.set_size(egui::vec2(1320.0, 820.0));
    h.run();
    assert!(h.query_by_label("Expand task details").is_some(), "mobile tools did not overwrite collapsed desktop preference");
    assert!(h.query_by_role_and_label(Role::Button, "Task").is_none());
}

#[test]
fn ai_activity_is_reached_from_audit_and_unavailable_without_shared_auth() {
    let mut h = Harness::builder().with_size(egui::vec2(1050.0, 760.0)).build_eframe(|cc| install(&cc.egui_ctx, None));
    h.run();
    h.query_all_by_label("Activity & audit").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("navigation row").click();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "AI activity").is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Heading, "AI activity").is_focused());
    assert!(h.query_by_label("AI activity is unavailable until firm sign-in and the AI service are connected.").is_some());
    h.get_by_label("Back to Activity & audit").click();
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Heading, "Activity & audit").is_focused());
}

#[test]
fn synthetic_ai_activity_distinguishes_denial_empty_and_failed_then_recovers() {
    for (fixture, outcome) in [
        (Fixture::Empty, "The synthetic ledger contains no AI activity."),
        (Fixture::Denied, "The synthetic activity request was denied."),
        (Fixture::Recover, "The synthetic activity could not be loaded. Try again."),
    ] {
        let mut h = Harness::builder().with_size(egui::vec2(1050.0, 760.0)).build_eframe(|cc| install(&cc.egui_ctx, Some(fixture)));
        h.run();
        h.query_all_by_label("Activity & audit").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("navigation row").click();
        h.run();
        h.get_by_label("AI activity").click();
        h.run();
        assert!(h.query_by_label("Synthetic fixture. No firm services contacted.").is_some());
        h.get_by_label("Load AI activity").click();
        h.run();
        assert!(h.query_by_label(outcome).is_some());
        assert!(h.query_by_label("OpenAI connected").is_none());
        if fixture != Fixture::Recover {
            continue;
        }

        assert!(h.get_by_label("Retry AI activity").is_focused());
        h.key_press(egui::Key::Enter);
        h.run();
        assert!(h.get_by_label("Load AI activity").is_focused());
        assert!(h.query_by_label("OpenAI connected").is_some());
        assert!(h.query_by_label("OpenAI rewrite succeeded").is_some());
        h.get_by_label("Back to Activity & audit").click();
        h.run();
        h.get_by_label("AI activity").click();
        h.run();
        assert!(h.query_by_label("OpenAI rewrite succeeded").is_some());
        h.set_size(egui::vec2(570.0, 740.0));
        h.run();
        assert!(h.get_by_label("Collapse navigation").is_focused());
        h.key_press(egui::Key::Enter);
        h.run();
        assert!(h.query_by_label("OpenAI rewrite succeeded").is_some());
    }
}

#[test]
fn mobile_ai_activity_finishes_and_retries_without_losing_the_task() {
    use egui::accesskit::Role;
    let mut h = Harness::builder().with_size(egui::vec2(390.0, 760.0)).build_eframe(|cc| install(&cc.egui_ctx, Some(Fixture::Recover)));
    h.run();
    h.get_by_role_and_label(Role::Button, "Navigate").click();
    h.run();
    h.get_by_label("Activity & audit").click();
    h.run();
    h.get_by_label("AI activity").click();
    h.run();
    h.get_by_label("Load AI activity").click();
    h.run();
    assert!(h.query_by_label("The synthetic activity could not be loaded. Try again.").is_some());
    assert!(h.get_by_label("Retry AI activity").is_focused());
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.query_by_label("OpenAI rewrite succeeded").is_some());
    h.get_by_role_and_label(Role::Button, "Navigate").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Task").click();
    h.run();
    assert!(h.query_by_label("OpenAI rewrite succeeded").is_some());
}

#[test]
fn ai_activity_wire_projects_only_known_metadata() {
    use linchpin_admin::ai_activity::{Activity, ConnectionAction, Provider};

    let records = Activity::decode(
        br#"{
            "events":[{"at":"2026-12-12T21:00:00.123456789+06:00","action":"rotate","provider":"openrouter"}],
            "synthetic_runs":[{"at":"2026-12-12T15:01:00Z","provider":"openai","succeeded":false}]
        }"#,
    )
    .expect("service response");
    assert_eq!(records.events[0].action, ConnectionAction::Rotate);
    assert_eq!(records.events[0].provider, Provider::OpenRouter);
    assert_eq!(records.events[0].at.to_rfc3339(), "2026-12-12T15:00:00.123456789+00:00");
    assert!(!records.synthetic_runs[0].succeeded);
    assert!(Activity::decode(br#"{"events":[]}"#).expect("absent synthetic runs").synthetic_runs.is_empty());

    let accepted = r#"{"at":"2026-12-12T15:00:00Z","action":"connect","provider":"openai"}"#;
    for body in [
        format!(r#"{{"events":[{}]}}"#, accepted.replace("connect", "other")),
        format!(r#"{{"events":[{}]}}"#, accepted.replace("openai", "other")),
        format!(r#"{{"events":[{}]}}"#, accepted.replace("2026-12-12T15:00:00Z", "yesterday")),
        format!(r#"{{"events":[{}]}}"#, accepted.replace(r#""openai""#, r#""openai","credential":"synthetic""#)),
        r#"{"events":[],"synthetic_runs":[{"at":"2026-12-12T15:00:00Z","provider":"openai"}]}"#.into(),
        r#"{"events":[],"events":[]}"#.into(),
        r#"{"events":[],"cost_usd":0}"#.into(),
        r#"{"events":null}"#.into(),
        r#"{"events":[],"synthetic_runs":null}"#.into(),
        r#"{"events":[]}{"events":[]}"#.into(),
        format!(r#"{{"events":[{}]}}"#, vec![accepted; 1025].join(",")),
    ] {
        assert!(Activity::decode(body.as_bytes()).is_err());
    }
    assert!(Activity::decode(&vec![b' '; 512 * 1024 + 1]).is_err());
}

#[test]
fn activity_client_keeps_credentials_on_a_fixed_https_origin() {
    use linchpin_admin::ai_activity::{ActivityReadError, AiReadClient};
    for invalid in [
        "http://127.0.0.1",
        "https://user@admin.example.test",
        "https://admin.example.test/staff",
        "https://admin.example.test/?path=staff",
        "https://admin.example.test/#staff",
    ] {
        assert!(matches!(AiReadClient::new(invalid), Err(ActivityReadError::InvalidOrigin)));
    }
    let client = AiReadClient::new("https://admin.example.test:9443/").expect("HTTPS origin");
    for invalid in ["", "first second", "secret,other", "token\n", "non-ASCII-é"] {
        assert!(matches!(client.read(invalid), Err(ActivityReadError::SignInRequired)));
    }
}

#[test]
fn model_configuration_requires_explicit_assignment_state_and_safe_metadata() {
    use linchpin_admin::ai_activity::ModelConfiguration;

    let body = br#"{"synthetic":true,"catalog":[{"id":"approved","label":"Synthetic","model":"test-model"}],
        "surfaces":[{"id":"docs","granted":["approved"],"assignment":{"model_id":"approved","connection_available":false}}]}"#;
    let configuration = ModelConfiguration::decode(body).expect("model response");
    let assignment = configuration.surfaces[0].assignment.as_ref().expect("retained assignment");
    assert_eq!(assignment.model_id, "approved");
    assert!(!assignment.connection_available);
    let empty = br#"{"synthetic":true,"catalog":[],"surfaces":[{"id":"docs","granted":[],"assignment":null}]}"#;
    assert!(ModelConfiguration::decode(empty).expect("explicit unassigned state").surfaces[0].assignment.is_none());
    for invalid in [
        br#"{"synthetic":true,"catalog":[],"surfaces":[{"id":"docs","granted":[]}]}"#.as_slice(),
        br#"{"synthetic":true,"catalog":[{"id":"approved","label":"Synthetic","model":"test-model","connection":"synthetic"}],"surfaces":[]}"#,
    ] {
        assert!(ModelConfiguration::decode(invalid).is_err());
    }
}

#[test]
fn share_verification_separates_connection_recipient_and_recovery() {
    use linchpin_admin::{SyntheticShareResult, ai_activity::ActivityReadError};
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };

    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 820.0)).build_eframe(|cc| {
        let mut app = install(&cc.egui_ctx, None);
        let attempts = AtomicUsize::new(0);
        app.set_synthetic_share_check(move || match attempts.fetch_add(1, Ordering::Relaxed) {
            0 => Err(ActivityReadError::Transport),
            1 => Ok(SyntheticShareResult::RecipientFailed),
            _ => Ok(SyntheticShareResult::RecipientVerified),
        });
        app
    });
    h.run();
    h.query_all_by_label("Secure sharing").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("navigation task").click();
    h.run();
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Heading, "Secure sharing").is_focused());

    for (action, status) in [
        ("Run synthetic Share check", "The synthetic service could not be reached."),
        ("Retry Share verification", SyntheticShareResult::RecipientFailed.label()),
        ("Retry Share verification", SyntheticShareResult::RecipientVerified.label()),
    ] {
        h.get_by_label(action).click();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            h.run();
            if h.query_by_label(status).is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "missing Share result {status}");
            std::thread::yield_now();
        }
    }
    h.get_by_label("System & backups").click();
    h.run();
    assert!(h.query_by_label(SyntheticShareResult::RecipientVerified.label()).is_some());
    assert!(h.query_by_label("Last successful Share backup: Unverified").is_some());
    assert!(h.query_by_label("Last verified Share restore: Unverified").is_some());
}

#[test]
fn add_signing_fixture_reviews_then_resumes_only_the_failed_check() {
    use egui::accesskit::Role;

    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 900.0)).build_eframe(|cc| install(&cc.egui_ctx, Some(Fixture::Recover)));
    h.run();
    h.query_all_by_label("Signing setup").max_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("checklist link").click();
    h.run();
    h.get_by_label("Add signing").click();
    h.run();
    for action in ["Check prerequisites", "Use synthetic connection", "Run synthetic checks"] {
        assert!(h.get_by_role_and_label(Role::Button, action).is_focused());
        h.key_press(egui::Key::Enter);
        h.run();
    }
    assert!(h.query_by_label("Synthetic connection verified. The test invitation check failed.").is_some());
    h.get_by_label("Set up your firm").click();
    h.run();
    h.query_all_by_label("Signing setup").max_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("checklist link").click();
    h.run();
    h.get_by_label("Retry invitation check").click();
    h.run();
    assert!(h.query_by_label("Synthetic connection verified. The stub captured the test invitation.").is_some());
    assert!(h.query_by_label("Signing completion: Unverified").is_some());
    assert!(h.query_by_label("Recovery: Unverified").is_some());
    h.get_by_label("Change prerequisites").click();
    h.run();
    assert!(h.query_by_label("Synthetic connection verified. The stub captured the test invitation.").is_none());
    assert!(h.query_by_label("Run synthetic checks").is_none());
    assert!(h.get_by_label("Use synthetic connection").is_focused());
}

#[test]
fn every_firm_setup_link_opens_its_task_without_completing_setup() {
    use egui::accesskit::Role;

    let mut h = Harness::builder().with_size(egui::vec2(1320.0, 1000.0)).build_eframe(|cc| install(&cc.egui_ctx, Some(Fixture::Recover)));
    h.run();
    for task in ["People & access", "Signing setup", "Secure sharing", "Email delivery", "Activity & audit", "System & backups"] {
        for reason in [
            "Unverified: firm membership has not been checked.",
            "Unverified: signing readiness has not been confirmed.",
            "Unverified: firm sharing readiness has not been confirmed.",
            "Unverified: email delivery is unavailable.",
            "Unverified: firm audit history is unavailable.",
            "Unverified: no backup evidence is connected.",
        ] {
            assert!(h.query_by_label(reason).is_some());
        }
        h.query_all_by_label(task).max_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("checklist link").click();
        h.run();
        assert!(h.get_by_role_and_label(Role::Heading, task).is_focused());
        if task == "System & backups" {
            for action in ["Check service availability", "Retry"] {
                h.get_by_label(action).click();
                h.run();
            }
            assert!(h.query_by_label(Availability::FixtureReachable.label()).is_some());
        }
        h.get_by_label("Set up your firm").click();
        h.run();
    }
    for reason in [
        "Unverified: firm membership has not been checked.",
        "Unverified: signing readiness has not been confirmed.",
        "Unverified: firm sharing readiness has not been confirmed.",
        "Unverified: email delivery is unavailable.",
        "Unverified: firm audit history is unavailable.",
        "Unverified: no backup evidence is connected.",
    ] {
        assert!(h.query_by_label(reason).is_some());
    }
}

#[test]
fn headless_staff_management_saves_only_an_https_origin_and_reuses_it() {
    let state = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_linchpin-admin"))
            .arg("staff-management")
            .args(args)
            .env("XDG_STATE_HOME", state.path())
            .output()
            .unwrap()
    };
    assert!(!run(&[]).status.success());
    assert!(!run(&["--server", "http://auth.firm.example.invalid/"]).status.success());
    assert!(!run(&[]).status.success(), "a rejected address must not be saved");

    let origin = "https://auth.firm.example.invalid/";
    let saved = run(&["--server", origin]);
    assert!(saved.status.success());
    let url = String::from_utf8(saved.stdout).unwrap();
    assert!(url.starts_with(origin) && url.trim_end().ends_with("/admin"));
    let reused = run(&[]);
    assert!(reused.status.success());
    assert_eq!(String::from_utf8(reused.stdout).unwrap(), url);
}

#[test]
fn plan_usage_keeps_live_unavailability_distinct_from_synthetic_results() {
    use egui::accesskit::Role;

    for fixture in [None, Some(Fixture::Denied), Some(Fixture::Recover)] {
        let mut h = Harness::builder().with_size(egui::vec2(1250.0, 900.0)).build_eframe(|cc| install(&cc.egui_ctx, fixture));
        h.run();
        h.get_by_label("Plan & usage").click();
        h.run();
        assert!(h.get_by_role_and_label(Role::Heading, "Plan & usage").is_focused());
        assert_eq!(h.query_all_by_label("Usage unavailable").count(), 2);

        if fixture.is_none() {
            assert!(h.query_by_label("Check synthetic usage").is_none());
            continue;
        }

        h.get_by_label("Check synthetic usage").click();
        h.run();
        match fixture {
            Some(Fixture::Denied) => {
                assert!(h.query_by_label("The synthetic services denied access to plan and usage.").is_some());
                assert_eq!(h.query_all_by_label("Usage unavailable").count(), 2);
            }
            Some(Fixture::Recover) => {
                let retry = h.get_by_label("Retry synthetic usage check");
                assert!(retry.is_focused());
                h.key_press(egui::Key::Enter);
                h.run();
                assert!(h.query_by_label("Synthetic fixture. No firm services contacted.").is_some());
                assert!(h.query_by_label("Free · 2 sends used · 3 remaining of 5").is_some());
                assert!(h.query_by_label("Free · 4 creations used · 1 remaining of 5").is_some());
            }
            _ => unreachable!("only the listed fixtures are used"),
        }
    }
}

#[test]
fn headless_plan_usage_requires_an_explicit_fixture_and_retry() {
    let path = env!("CARGO_BIN_EXE_linchpin-admin");
    let run = |args: &[&str]| std::process::Command::new(path).args(args).output().unwrap();
    let unavailable = run(&["plan-usage"]);
    assert!(!unavailable.status.success());
    let unavailable = String::from_utf8(unavailable.stdout).unwrap();
    assert!(unavailable.contains("Sign: Usage unavailable"));
    assert!(unavailable.contains("Share: Usage unavailable"));

    let failure = run(&["--fixture", "recover", "plan-usage"]);
    assert!(!failure.status.success());
    let recovered = run(&["--fixture", "recover", "plan-usage", "--retry"]);
    assert!(recovered.status.success());
    let recovered = String::from_utf8(recovered.stdout).unwrap();
    assert!(recovered.contains("Synthetic fixture. No firm services contacted."));
    assert!(recovered.contains("Sign: Free · 2 sends used · 3 remaining of 5"));
    assert!(recovered.contains("Share: Free · 4 creations used · 1 remaining of 5"));
}

// ---- Helper to build a minimal active PlanSnapshot for tests ----
fn active_snapshot(expires_at: i64) -> PlanSnapshot {
    PlanSnapshot {
        plan: PlanKind::Active,
        used: 0,
        limit: None,
        remaining: None,
        resets_at: expires_at + 1,
        observed_at: 1_700_000_000,
        entitlement_expires_at: Some(expires_at),
        modules: None,
    }
}

fn expired_snapshot() -> PlanSnapshot {
    PlanSnapshot {
        plan: PlanKind::Expired,
        used: 1,
        limit: Some(5),
        remaining: Some(4),
        resets_at: 1_800_000_000,
        observed_at: 1_700_000_000,
        entitlement_expires_at: Some(1_600_000_000), // in the past
        modules: None,
    }
}

#[test]
fn bundle_summary_both_active_same_expiry_says_active_until_date() {
    use linchpin_admin::plan_connection::bundle_summary;
    // expires_at is 00:00Z the day after the last paid day.
    // 2027-12-15T00:00:00Z = 1828828800; last paid day is 2027-12-14.
    let expiry = 1_828_828_800_i64;
    let result = bundle_summary([Ok(active_snapshot(expiry)), Ok(active_snapshot(expiry))]);
    assert!(result.contains("Sign and Share"), "must mention both products: {result}");
    assert!(result.contains("2027-12-14"), "must show the last paid day: {result}");
    assert!(!result.contains("2027-12-15"), "must not leak the internal timestamp: {result}");
}

#[test]
fn bundle_summary_both_active_differing_expiries_mentions_earlier() {
    use linchpin_admin::plan_connection::bundle_summary;
    let earlier = 1_800_000_000_i64;
    let later = 1_900_000_000_i64;
    let result = bundle_summary([Ok(active_snapshot(earlier)), Ok(active_snapshot(later))]);
    assert!(result.contains("differ") || result.contains("earlier"), "must flag differing expiries: {result}");
    // The earlier date in UTC must appear, the later date must not be claimed as the boundary.
    let earlier_date = chrono::DateTime::from_timestamp(earlier - 1, 0).unwrap().format("%Y-%m-%d").to_string();
    assert!(result.contains(&earlier_date), "must show earlier date: {result}");
}

#[test]
fn bundle_summary_partial_sign_ok_share_error_says_sign_only() {
    use linchpin_admin::plan_connection::bundle_summary;
    let expiry = 1_828_828_800_i64;
    let result = bundle_summary([Ok(active_snapshot(expiry)), Err(PlanError::Unavailable)]);
    assert!(result.contains("Sign only"), "must claim only Sign: {result}");
    assert!(!result.contains("Share") && result.contains("Share:") || result.contains("Share: "), "must mention Share status: {result}");
    assert!(result.contains("Retry") || result.contains("retry"), "must mention retry: {result}");
}

#[test]
fn bundle_summary_partial_share_ok_sign_error_says_share_only() {
    use linchpin_admin::plan_connection::bundle_summary;
    let expiry = 1_828_828_800_i64;
    let result = bundle_summary([Err(PlanError::Denied), Ok(active_snapshot(expiry))]);
    assert!(result.contains("Share only"), "must claim only Share: {result}");
    assert!(result.contains("Sign:"), "must mention Sign status: {result}");
}

#[test]
fn bundle_summary_both_error_says_activation_failed() {
    use linchpin_admin::plan_connection::bundle_summary;
    let result = bundle_summary([Err(PlanError::ReceiptRefused), Err(PlanError::Unavailable)]);
    assert!(result.to_lowercase().contains("fail"), "must report failure: {result}");
    assert!(result.contains("Sign:"), "must mention Sign: {result}");
    assert!(result.contains("Share:"), "must mention Share: {result}");
}

#[test]
fn bundle_summary_expired_receipt_says_expired() {
    use linchpin_admin::plan_connection::bundle_summary;
    let result = bundle_summary([Ok(expired_snapshot()), Ok(expired_snapshot())]);
    assert!(result.to_lowercase().contains("expir"), "must mention expiry: {result}");
}

#[test]
fn describe_paid_through_date_uses_last_paid_day() {
    use linchpin_admin::plan_connection::describe;
    // 2027-12-15T00:00:00Z → last paid day is 2027-12-14.
    let expiry = 1_828_828_800_i64;
    let snap = active_snapshot(expiry);
    let description = describe(snap);
    assert!(description.contains("2027-12-14"), "must show last paid day: {description}");
    assert!(!description.contains("Paid through 2027-12-15"), "must not show the expiry instant as paid through: {description}");
    assert!(description.contains("(UTC)"), "must tag timezone: {description}");
}

#[test]
fn describe_paid_through_at_midnight_boundary() {
    use linchpin_admin::plan_connection::describe;
    // expires_at exactly at midnight 2026-01-01T00:00:00Z (1767225600).
    // Last paid day: 2025-12-31.
    let expiry = 1_767_225_600_i64;
    let snap = active_snapshot(expiry);
    let description = describe(snap);
    assert!(description.contains("2025-12-31"), "midnight boundary: last paid day must be day before: {description}");
}

#[test]
fn partial_bundle_fixture_shows_partial_then_success_on_retry() {
    let path = env!("CARGO_BIN_EXE_linchpin-admin");
    let run = |args: &[&str]| std::process::Command::new(path).args(args).output().unwrap();

    let partial = run(&["--fixture", "partial-bundle", "plan-usage"]);
    assert!(!partial.status.success(), "partial activation must not succeed");
    let partial_out = String::from_utf8(partial.stdout).unwrap();
    assert!(partial_out.contains("Synthetic fixture."), "must flag synthetic: {partial_out}");
    assert!(partial_out.contains("Sign only"), "must name the successful product: {partial_out}");
    assert!(partial_out.to_lowercase().contains("retry"), "must mention retry: {partial_out}");

    let success = run(&["--fixture", "partial-bundle", "plan-usage", "--retry"]);
    assert!(success.status.success(), "retry must succeed");
    let success_out = String::from_utf8(success.stdout).unwrap();
    assert!(success_out.contains("Sign and Share"), "retry must confirm both: {success_out}");
}

#[test]
fn partial_bundle_fixture_panel_shows_retry_then_success() {
    use egui::accesskit::Role;

    let mut h = Harness::builder().with_size(egui::vec2(1250.0, 900.0)).build_eframe(|cc| install(&cc.egui_ctx, Some(Fixture::PartialBundle)));
    h.run();
    h.get_by_label("Plan & usage").click();
    h.run();
    assert!(h.get_by_role_and_label(Role::Heading, "Plan & usage").is_focused());
    assert!(h.query_by_label("Retry annual activation").is_none(), "no retry before an activation");
    h.get_by_label("Enter annual receipt").click();
    h.run();
    assert!(h.get_by_label("Annual licence receipt").is_focused(), "receipt field must take focus");
    h.get_by_label("Annual licence receipt").type_text("LP2.synthetic.fixture");
    h.run();
    h.get_by_label("Activate annual plan").click();
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Activated for Sign only").is_some(), "partial summary must name Sign only");
    assert!(h.get_by_label("Retry annual activation").is_focused(), "retry button must take focus after a partial activation");
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert!(h.query_by_label_contains("active for Sign and Share").is_some(), "retry must confirm both");
    assert!(h.query_by_label("Retry annual activation").is_none(), "retry button must clear after success");
}
