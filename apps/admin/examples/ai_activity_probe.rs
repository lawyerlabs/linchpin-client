//! Manual integration probe launched by the Go activity TLS test.

use egui_kittest::{Harness, kittest::Queryable};
use linchpin_admin::{
    ai_activity::{
        ActivityReadError, ActivityReader, AiReadClient, ConnectionAction, ModelReader, Provider, ProviderReader, SyntheticModelTestOutcome,
    },
    ui::AdminApp,
};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args().skip(1);
    let origin = args.next().ok_or("missing synthetic origin")?;
    let scenario = args.next().ok_or("missing TLS scenario")?;
    if args.next().is_some() {
        return Err("unexpected probe argument");
    }

    let uri = origin.parse::<ureq::http::Uri>().map_err(|_| "invalid probe origin")?;
    if !matches!(uri.host(), Some("127.0.0.1" | "[::1]")) {
        return Err("the probe requires a literal loopback origin");
    }
    let client = AiReadClient::new(&origin).map_err(|_| "invalid synthetic origin")?;
    if scenario == "untrusted" {
        return match client.read("authorized") {
            Err(ActivityReadError::Transport) => Ok(()),
            _ => Err("the request did not reject the untrusted certificate"),
        };
    }
    if matches!(scenario.as_str(), "models-connected" | "models-disconnected") {
        return verify_models(Arc::new(client), scenario == "models-connected");
    }
    if matches!(scenario.as_str(), "model-test" | "model-test-stale") {
        return verify_model_test(Arc::new(client), scenario == "model-test-stale");
    }
    if scenario == "model-test-authority-unavailable" {
        return match client.test_synthetic_model("model-tester", "fresh") {
            Err(ActivityReadError::Unavailable) => Ok(()),
            _ => Err("the model test did not report an authority outage"),
        };
    }
    if scenario == "providers-empty" {
        return verify_providers(Arc::new(client), false);
    }
    if scenario != "trusted" {
        return Err("unknown TLS scenario");
    }
    let activity = client.read("authorized").map_err(|_| "authorized activity request failed")?;
    match activity.events.as_slice() {
        [event] if event.action == ConnectionAction::Connect && event.provider == Provider::OpenAi && activity.synthetic_runs.is_empty() => {}
        _ => return Err("unexpected synthetic activity"),
    }
    for (credential, expected) in [
        ("unknown", ActivityReadError::SignInRequired),
        ("no-read", ActivityReadError::Denied),
        ("other-firm", ActivityReadError::Denied),
        ("expired", ActivityReadError::Denied),
        ("revoked", ActivityReadError::Denied),
        ("test-unavailable", ActivityReadError::Unavailable),
        ("test-redirect", ActivityReadError::InvalidResponse),
        ("test-invalid-response", ActivityReadError::InvalidResponse),
        ("test-too-large", ActivityReadError::InvalidResponse),
    ] {
        if !matches!(client.read(credential), Err(error) if error == expected) {
            return Err("unexpected activity error classification");
        }
    }
    let client = Arc::new(client);
    verify_providers(client.clone(), true)?;
    verify_workspace(client)
}

fn verify_providers(client: Arc<AiReadClient>, connected: bool) -> Result<(), &'static str> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let next_read_fails = Arc::new(AtomicBool::new(connected));
    let mut harness = Harness::builder().with_size(egui::vec2(1050.0, 760.0)).build_eframe(|cc| {
        let mut app = AdminApp::install_with_system(&cc.egui_ctx, None, craft_ui_shell::runtime::env::SystemReader::unwatched())
            .expect("install native workspace for the probe");
        let client = client.clone();
        let next_read_fails = next_read_fails.clone();
        app.set_ai_readers(
            None,
            None,
            Some(ProviderReader::synthetic(move || {
                let credential = if next_read_fails.swap(false, Ordering::Relaxed) { "test-unavailable" } else { "provider-reader" };
                client.read_providers(credential)
            })),
        );
        app
    });
    harness.run();
    open_task(&mut harness, "System & backups", "AI provider connections")?;
    let load = |harness: &mut Harness<'_, AdminApp>| -> Result<(), &'static str> {
        harness.query_by_label("Load provider connections").ok_or("missing provider load action")?.click();
        Ok(())
    };
    load(&mut harness)?;
    if !connected {
        return wait_for_status(&mut harness, "No AI provider connections meet the current configuration requirements.");
    }
    wait_for_status(&mut harness, "Provider connections are temporarily unavailable.")?;
    if !harness.query_by_label("Load provider connections").is_some_and(|node| node.is_focused()) {
        return Err("keyboard focus did not return to the provider load action");
    }
    harness.key_press(egui::Key::Enter);
    wait_for_status(&mut harness, "Saved provider connections loaded.")?;
    if harness.query_by_label("OpenAI").is_none() || harness.query_by_label("Synthetic service. No firm services contacted.").is_none() {
        return Err("the saved provider or synthetic label was missing");
    }
    open_task(&mut harness, "System & backups", "AI provider connections")?;
    wait_for_status(&mut harness, "Saved provider connections loaded.")?;
    harness.ctx.set_zoom_factor(1.5);
    harness.set_size(egui::vec2(570.0, 760.0));
    harness.run();
    if harness.query_by_label("OpenAI").is_none() {
        return Err("provider data was lost in the narrow enlarged layout");
    }
    harness.ctx.set_zoom_factor(1.0);
    harness.set_size(egui::vec2(1050.0, 760.0));
    harness.run();

    harness.state_mut().set_ai_readers(None, None, Some(ProviderReader::synthetic(move || client.read_providers("authorized"))));
    harness.run();
    load(&mut harness)?;
    wait_for_status(&mut harness, "Access to provider connections was denied.")?;
    if harness.query_by_label("OpenAI").is_some() {
        return Err("provider data remained visible after replacing the session");
    }
    Ok(())
}

fn verify_workspace(client: Arc<AiReadClient>) -> Result<(), &'static str> {
    let initial = client.clone();
    let mut harness = Harness::builder().with_size(egui::vec2(1050.0, 760.0)).build_eframe(|cc| {
        let mut app = AdminApp::install_with_system(&cc.egui_ctx, None, craft_ui_shell::runtime::env::SystemReader::unwatched())
            .expect("install native workspace for the probe");
        app.set_ai_readers(Some(ActivityReader::synthetic(move || initial.read("authorized"))), None, None);
        app
    });
    harness.run();
    open_task(&mut harness, "Activity & audit", "AI activity")?;
    load_activity(&mut harness)?;
    wait_for_status(&mut harness, "AI activity loaded.")?;
    if harness.query_all_by_label("OpenAI connected").next().is_none()
        || harness.query_by_label("Synthetic service. No firm services contacted.").is_none()
    {
        return Err("authorized TLS activity or its synthetic label was missing");
    }

    let (arrived, old_result_ready) = mpsc::channel();
    let (release, hold) = mpsc::channel();
    let hold = Mutex::new(hold);
    let old_client = client.clone();
    harness.state_mut().set_ai_readers(
        Some(ActivityReader::synthetic(move || {
            let result = old_client.read("authorized");
            let _ = arrived.send(());
            if let Ok(hold) = hold.lock() {
                let _ = hold.recv();
            }
            result
        })),
        None,
        None,
    );
    harness.run();
    load_activity(&mut harness)?;
    old_result_ready.recv_timeout(Duration::from_secs(5)).map_err(|_| "the old TLS read did not complete")?;
    if harness.query_by_label("Loading AI activity…").is_none() || harness.query_all_by_label("OpenAI connected").next().is_some() {
        return Err("the new session retained earlier activity while loading");
    }
    harness.state_mut().set_ai_readers(Some(ActivityReader::synthetic(move || client.read("no-read"))), None, None);
    release.send(()).map_err(|_| "the old worker ended early")?;
    harness.run();
    load_activity(&mut harness)?;
    wait_for_status(&mut harness, "Access to AI activity was denied.")?;
    if harness.query_all_by_label("OpenAI connected").next().is_some() {
        return Err("activity from the replaced session reached the denied session");
    }
    harness.state_mut().set_ai_readers(None, None, None);
    wait_for_status(&mut harness, "AI activity is unavailable until firm sign-in and the AI service are connected.")
}

fn verify_models(client: Arc<AiReadClient>, connected: bool) -> Result<(), &'static str> {
    let activity = client.clone();
    let models = client.clone();
    let mut harness = Harness::builder().with_size(egui::vec2(1050.0, 760.0)).build_eframe(|cc| {
        let mut app = AdminApp::install_with_system(&cc.egui_ctx, None, craft_ui_shell::runtime::env::SystemReader::unwatched())
            .expect("install native workspace for the probe");
        app.set_ai_readers(
            Some(ActivityReader::synthetic(move || activity.read("activity-reader"))),
            Some(ModelReader::synthetic(move || models.read_models("model-reader"))),
            None,
        );
        app
    });
    harness.run();
    open_task(&mut harness, "Activity & audit", "AI activity")?;
    load_activity(&mut harness)?;
    wait_for_status(&mut harness, "AI activity loaded.")?;
    if harness.query_all_by_label("OpenAI connected").next().is_none() {
        return Err("the real activity record did not render");
    }

    open_task(&mut harness, "System & backups", "AI model configuration")?;
    harness.query_by_label("Load model configuration").ok_or("missing model load action")?.click();
    wait_for_status(&mut harness, "Synthetic model configuration loaded.")?;
    let assignment = if connected { "Rewrite uses fresh (connection available)" } else { "Rewrite uses model (connection unavailable)" };
    for label in ["Approved models", "Synthetic provider (test-model)", "Application access and assignments", assignment] {
        if harness.query_all_by_label(label).next().is_none() {
            return Err("the service model configuration did not render");
        }
    }

    let denied = client.clone();
    harness.state_mut().set_ai_readers(None, Some(ModelReader::synthetic(move || denied.read_models("activity-reader"))), None);
    harness.run();
    if harness.query_by_label(assignment).is_some() {
        return Err("the previous session's model assignment remained visible");
    }
    harness.query_by_label("Load model configuration").ok_or("missing model load action after session change")?.click();
    wait_for_status(&mut harness, "Access to model configuration was denied.")?;
    if harness.query_by_label(assignment).is_some() {
        return Err("a denied session rendered model data");
    }
    open_task(&mut harness, "Activity & audit", "AI activity")?;
    wait_for_status(&mut harness, "AI activity is unavailable until firm sign-in and the AI service are connected.")?;
    if harness.query_all_by_label("OpenAI connected").next().is_some() {
        return Err("the previous session's activity was not cleared with its models");
    }
    Ok(())
}

fn verify_model_test(client: Arc<AiReadClient>, stale: bool) -> Result<(), &'static str> {
    const BUTTON: &str = "Simulate model test for fresh";
    const COMPLETION: &str = "The simulation produced a completion.";
    if client.test_synthetic_model("model-tester", "not-approved") != Ok(SyntheticModelTestOutcome::TargetUnavailable) {
        return Err("an unavailable target was not distinguished from a stale result");
    }
    let before = client.read_models("model-reader").map_err(|_| "initial model read failed")?;
    let models = client.clone();
    let mut harness = Harness::builder().with_size(egui::vec2(1050.0, 760.0)).build_eframe(|cc| {
        let mut app = AdminApp::install_with_system(&cc.egui_ctx, None, craft_ui_shell::runtime::env::SystemReader::unwatched())
            .expect("install native workspace for the probe");
        app.set_ai_readers(None, Some(ModelReader::synthetic(move || models.read_models("model-reader"))), None);
        app
    });
    harness.run();
    open_task(&mut harness, "System & backups", "AI model configuration")?;
    harness.query_by_label("Load model configuration").ok_or("missing model load action")?.click();
    wait_for_status(&mut harness, "Synthetic model configuration loaded.")?;
    if harness.query_by_label(BUTTON).is_some() {
        return Err("a synthetic reader exposed a model test without explicit configuration");
    }
    let denied = client.clone();
    harness.state_mut().set_synthetic_model_test(move |id| denied.test_synthetic_model("model-reader", id));
    harness.run();
    harness.query_by_label(BUTTON).ok_or("missing synthetic test action")?.click();
    wait_for_status(&mut harness, "Permission to simulate the model test was denied.")?;

    let tester = client.clone();
    let (release_keyboard_result, keyboard_result_held) = mpsc::channel();
    let keyboard_result_held = Mutex::new(keyboard_result_held);
    harness.state_mut().set_synthetic_model_test(move |id| {
        let result = tester.test_synthetic_model("model-tester", id);
        if let Ok(held) = keyboard_result_held.lock() {
            let _ = held.recv();
        }
        result
    });
    harness.run();
    harness.query_by_label("Load model configuration").ok_or("missing model reload action for keyboard test")?.click();
    wait_for_status(&mut harness, "Synthetic model configuration loaded.")?;
    for label in ["Back to System & backups", BUTTON] {
        harness.key_press(egui::Key::Tab);
        harness.run();
        if !harness.query_by_role_and_label(egui::accesskit::Role::Button, label).is_some_and(|node| node.is_focused()) {
            return Err("keyboard focus did not advance through the model test controls");
        }
    }
    harness.key_press(egui::Key::Enter);
    wait_for_status(&mut harness, "Simulating the model test…")?;
    if !harness.query_by_label(BUTTON).is_some_and(|node| node.is_focused()) {
        return Err("keyboard focus was dropped during the model test");
    }
    harness.key_press(egui::Key::Enter);
    harness.run();
    if stale {
        harness.query_by_label("Back to System & backups").ok_or("missing Back action while testing")?.focus();
        harness.run();
    }
    release_keyboard_result.send(()).map_err(|_| "the model test worker ended early")?;
    if stale {
        wait_for_status(&mut harness, "Model configuration changed during the test. Reload it and try again.")?;
        if harness.query_by_label(COMPLETION).is_some() {
            return Err("a stale model test was presented as a completion");
        }
        if !harness.query_by_label("Back to System & backups").is_some_and(|node| node.is_focused()) {
            return Err("the stale result stole focus from Back");
        }
        return Ok(());
    }
    wait_for_status(&mut harness, COMPLETION)?;
    if !harness.query_by_label(BUTTON).is_some_and(|node| node.is_focused()) {
        return Err("keyboard focus was dropped after the model test completed");
    }
    if client.read_models("model-reader").map_err(|_| "final model read failed")? != before {
        return Err("running a test changed model policy");
    }
    let (arrived, request_finished) = mpsc::channel();
    let (release, hold) = mpsc::channel();
    let hold = Mutex::new(hold);
    let delayed = client.clone();
    harness.state_mut().set_synthetic_model_test(move |id| {
        let result = delayed.test_synthetic_model("model-tester", id);
        let _ = arrived.send(());
        if let Ok(hold) = hold.lock() {
            let _ = hold.recv();
        }
        result
    });
    harness.run();
    harness.query_by_label(BUTTON).ok_or("missing delayed test action")?.click();
    harness.run();
    request_finished.recv_timeout(Duration::from_secs(5)).map_err(|_| "the delayed TLS test did not complete")?;
    wait_for_status(&mut harness, "Simulating the model test…")?;
    harness.query_by_label("Load model configuration").ok_or("missing model reload action")?.click();
    wait_for_status(&mut harness, "Synthetic model configuration loaded.")?;
    release.send(()).map_err(|_| "the delayed worker ended early")?;
    harness.run();
    if harness.query_by_label(COMPLETION).is_some() || harness.query_by_label("Simulating the model test…").is_some() {
        return Err("reloading model policy did not discard the pending result");
    }
    harness.state_mut().set_ai_readers(None, Some(ModelReader::synthetic(move || client.read_models("model-reader"))), None);
    harness.run();
    harness.query_by_label("Load model configuration").ok_or("missing model load action after session change")?.click();
    wait_for_status(&mut harness, "Synthetic model configuration loaded.")?;
    if harness.query_by_label(BUTTON).is_some() || harness.query_by_label(COMPLETION).is_some() {
        return Err("the previous session's test action or result remained visible");
    }
    Ok(())
}

fn open_task(harness: &mut Harness<'_, AdminApp>, section: &str, task: &str) -> Result<(), &'static str> {
    harness.query_all_by_label(section).min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).ok_or("missing navigation row")?.click();
    harness.run();
    harness.query_by_label(task).ok_or("missing AI task")?.click();
    harness.run();
    Ok(())
}

fn load_activity(harness: &mut Harness<'_, AdminApp>) -> Result<(), &'static str> {
    harness.query_by_label("Load AI activity").ok_or("missing load action")?.click();
    harness.run();
    Ok(())
}

fn wait_for_status(harness: &mut Harness<'_, AdminApp>, label: &str) -> Result<(), &'static str> {
    let limit = Instant::now() + Duration::from_secs(5);
    loop {
        harness.run();
        if harness.query_by_label(label).is_some() {
            return Ok(());
        }
        if Instant::now() >= limit {
            return Err("AI read did not reach the expected state");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
