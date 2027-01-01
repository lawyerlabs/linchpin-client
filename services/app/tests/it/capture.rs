use super::*;
use axum::{Router, body::to_bytes, http::Method};
use linchpin_app::{
    capture::{Capture, Health, Problem},
    config::CaptureConfig,
    firm_settings::FirmSettingsStore,
};
use std::{
    io::Read as _,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

struct StaffIdentities;

impl Exchange for StaffIdentities {
    fn exchange(&self, _token: Secret) -> AuthResult<()> {
        Ok(())
    }

    fn exchange_identity(&self, token: Secret) -> AuthResult<(String, bool)> {
        Ok((if token.expose() == SESSION { "first" } else { "second" }.into(), false))
    }
}

/// Three people: the owner, another staff member, and a firm administrator who is not the owner.
struct RoleIdentities;

impl Exchange for RoleIdentities {
    fn exchange(&self, _token: Secret) -> AuthResult<()> {
        Ok(())
    }

    fn exchange_identity(&self, token: Secret) -> AuthResult<(String, bool)> {
        let token = token.expose();
        if token == SESSION {
            Ok(("first".into(), false))
        } else if token == "b".repeat(64) {
            Ok(("admin-second".into(), true))
        } else {
            Ok(("second".into(), false))
        }
    }
}

async fn request(app: &Router, method: Method, path: &str, token: Option<&str>, origin: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path).header(header::HOST, HOST);
    if let Some(token) = token {
        request = request.header(header::COOKIE, format!("__Host-auth-session={token}"));
    }
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
}

const SESSIONS: &str = "/app/capture/api/sessions";

async fn send(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    origin: Option<&str>,
    range: Option<&str>,
    body: Vec<u8>,
) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path).header(header::HOST, HOST);
    if let Some(token) = token {
        request = request.header(header::COOKIE, format!("__Host-auth-session={token}"));
    }
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    if !body.is_empty() {
        request = request.header(header::CONTENT_TYPE, "audio/wav");
    }
    app.clone().oneshot(request.body(Body::from(body)).unwrap()).await.unwrap()
}

fn synthetic_wav(data_len: usize) -> Vec<u8> {
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\x00\x7d\0\0\x02\0\x10\0data");
    wav.extend_from_slice(&(data_len as u32).to_le_bytes());
    wav.extend(vec![0_u8; data_len]);
    wav
}

/// A stand-in for the model. It refuses the short part that these tests upload, as
/// damaged audio would be refused.
struct Synthetic;

impl linchpin_stt::Transcriber for Synthetic {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, linchpin_stt::TranscribeError> {
        if chunks[0].len() == synthetic_wav(64).len() {
            return Err(linchpin_stt::TranscribeError("synthetic".into()));
        }
        linchpin_stt::TestTranscriber.transcribe(chunks)
    }
}

/// Stands in for a model that checks healthy at startup and then cannot be used.
struct FailsAfterCheck(AtomicUsize);

impl linchpin_stt::Transcriber for FailsAfterCheck {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, linchpin_stt::TranscribeError> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            linchpin_stt::TestTranscriber.transcribe(chunks)
        } else {
            Err(linchpin_stt::TranscribeError("synthetic unavailable".into()))
        }
    }
}

/// Capture whose simulated model is ready.
fn ready_capture(dir: &std::path::Path) -> Capture {
    let capture = Capture::with_transcriber(&dir.join("data"), Arc::new(Synthetic), Duration::from_millis(20)).unwrap();
    wait_until(&capture, |health| *health == Health::Ready);
    capture
}

fn wait_until(capture: &Capture, wanted: impl Fn(&Health) -> bool) {
    let limit = std::time::Instant::now() + Duration::from_secs(60);
    while !wanted(&capture.health()) {
        assert!(std::time::Instant::now() < limit, "Capture did not reach the state");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn capture_state(dir: &std::path::Path) -> AppState {
    let mut state = make_staff_state();
    state.capture = Some(ready_capture(dir));
    state.bridge = Arc::new(StaffIdentities);
    state
}

fn role_capture_state(dir: &std::path::Path) -> AppState {
    let mut state = make_staff_state();
    state.capture = Some(ready_capture(dir));
    state.bridge = Arc::new(RoleIdentities);
    state
}

#[tokio::test]
async fn record_is_a_tool_on_the_right_of_every_page() {
    let disabled = app_page(&routes(make_staff_state()), "/app/").await;
    assert!(!disabled.contains("/app/capture"));

    let dir = tempfile::tempdir().unwrap();
    let app = routes(capture_state(dir.path()));
    let home = app_page(&app, "/app/").await;
    assert!(home.contains("What do you want to do?") && home.contains("<span class=\"rail-label\">Recordings</span>"));
    assert!(!home.contains("product-tools"), "Home has no open item, so no tools for one");
    assert!(home.contains("Record a meeting"));

    assert!(app_page(&app, "/app/search").await.contains("the words in your transcripts"));

    let capture = app_page(&app, "/app/capture").await;
    assert!(capture.contains("href=\"/app/capture\" aria-current=\"page\"") && !capture.contains("product-tools"));
    assert!(!capture.contains("capture-retention"), "retention is in Settings");
    // Record is outside `<main>`, so that a page change does not end a recording.
    for page in [&home, &capture, &app_page(&app, "/app/settings").await] {
        let (_, tools) = page.split_once("</main>").unwrap();
        assert!(tools.contains("data-consent") && tools.contains("data-record"));
        assert!(tools.contains("class=\"tool-strip\""));
        assert_eq!(tools.split_once("class=\"tool-strip\"").unwrap().1.matches("<button").count(), 1, "one tool has one control");
    }
    assert!(!disabled.contains("data-record"), "Record shows only where it works");
    let (main, _) = capture.split_once("</main>").unwrap();
    assert!(main.contains("data-search") && main.contains("data-transcript") && !main.contains("data-consent"));
}

#[tokio::test]
async fn an_administrators_own_setting_is_above_the_firms() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = capture_state(dir.path());
    state.bridge = Arc::new(Stub(true));
    let app = routes(state);
    let settings = app_page(&app, "/app/settings").await;
    assert_eq!(settings, app_page(&app, "/app/admin").await);
    assert!(!settings.contains("capture-retention"));
    assert!(app_page(&app, "/app/settings/recordings").await.contains("Keep audio for"));
    assert!(settings.find("My recordings").unwrap() < settings.find("id=\"h-settings-firm\"").unwrap());
}

#[tokio::test]
async fn retention_is_a_personal_setting() {
    assert!(!app_page(&routes(make_staff_state()), "/app/settings").await.contains("My recordings"));
    let dir = tempfile::tempdir().unwrap();
    let app = routes(capture_state(dir.path()));
    let origin = format!("https://{HOST}");
    let other = "a".repeat(64);
    let directory = app_page(&app, "/app/settings").await;
    assert!(directory.contains(r#"href="/app/settings/recordings" id="recordings""#));
    assert!(!directory.contains("capture-retention"));
    let editor = "/app/settings/recordings";
    assert_eq!(request(&app, Method::GET, editor, None, None).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(request(&routes(make_staff_state()), Method::GET, editor, Some(SESSION), None).await.status(), StatusCode::NOT_FOUND);
    let save = |token: Option<&str>, origin: Option<&str>, form: &'static str| {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/app/settings/recordings")
            .header(header::HOST, HOST)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(token) = token {
            request = request.header(header::COOKIE, format!("__Host-auth-session={token}"));
        }
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        app.clone().oneshot(request.body(Body::from(form)).unwrap())
    };
    assert_eq!(save(None, Some(&origin), "days=30").await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(save(Some(SESSION), None, "days=30").await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(save(Some(SESSION), Some("https://other.example"), "days=30").await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(save(Some(SESSION), Some(&origin), "days=-1").await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert!(app_page(&app, editor).await.contains("<option value=\"90\" selected>"), "a refused change keeps the setting");

    let saved = save(Some(SESSION), Some(&origin), "days=30").await.unwrap();
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    assert_eq!(saved.headers()[header::LOCATION], editor);
    let mine = app_page(&app, editor).await;
    assert!(mine.contains("<option value=\"30\" selected>") && !mine.contains("Settings sections") && !mine.contains("Admin sections"));
    let theirs = request(&app, Method::GET, editor, Some(&other), None).await;
    let theirs = String::from_utf8(to_bytes(theirs.into_body(), 128 * 1024).await.unwrap().to_vec()).unwrap();
    assert!(theirs.contains("<option value=\"90\" selected>"), "one person's choice must not change another's");

    assert_eq!(save(Some(SESSION), Some(&origin), "days=45").await.unwrap().status(), StatusCode::SEE_OTHER);
    assert!(app_page(&app, editor).await.contains("<option value=\"45\" selected>45 days</option>"));
}

/// An admin, who is also staff with recordings of their own.
fn admin_app(capture: Capture) -> Router {
    let mut state = make_staff_state();
    state.bridge = Arc::new(Stub(true));
    state.capture = Some(capture);
    routes(state)
}

#[tokio::test]
async fn a_bad_model_leaves_the_app_up_and_says_why_without_404() {
    let dir = tempfile::tempdir().unwrap();
    // Missing files, checked by the real startup path.
    let capture = Capture::open(CaptureConfig { data_dir: dir.path().join("data"), model_dir: dir.path().join("no-model") }).unwrap();
    wait_until(&capture, |health| matches!(health, Health::Unavailable(_)));
    let app = admin_app(capture);
    let origin = format!("https://{HOST}");

    let started = request(&app, Method::POST, SESSIONS, Some(SESSION), Some(&origin)).await;
    assert_eq!(started.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(request(&app, Method::GET, "/app/capture/api/recordings", Some(SESSION), None).await.status(), StatusCode::OK);
    let delete = format!("{SESSIONS}/none");
    assert_eq!(request(&app, Method::DELETE, &delete, Some(SESSION), Some(&origin)).await.status(), StatusCode::OK);

    assert!(!app_page(&app, "/app/").await.contains("data-record"), "no new recordings");
    assert!(app_page(&app, "/app/capture").await.contains("Recordings are not available yet."));
    let admin = app_page(&app, "/app/admin/recording").await;
    assert!(admin.contains("Record is not available."));
    assert!(admin.contains("Linchpin cannot use the speech model."));
    assert!(admin.contains("docker compose run --rm init"));
    assert!(admin.contains("action=\"/app/admin/recording/retry\""));
}

#[tokio::test]
async fn saved_recordings_stay_reachable_while_the_model_is_bad() {
    let dir = tempfile::tempdir().unwrap();
    let origin = format!("https://{HOST}");
    // A recording that is in progress when the app restarts.
    let app = admin_app(ready_capture(dir.path()));
    let created = request(&app, Method::POST, SESSIONS, Some(SESSION), Some(&origin)).await;
    let created: serde_json::Value = serde_json::from_slice(&to_bytes(created.into_body(), 4096).await.unwrap()).unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    let consent = format!("{SESSIONS}/{id}/consent");
    assert_eq!(request(&app, Method::POST, &consent, Some(SESSION), Some(&origin)).await.status(), StatusCode::OK);
    drop(app);
    // The worker lets go of the folder a moment after the app closes.
    while linchpin_sealed_store::acquire_state_lock(&dir.path().join("data")).is_err() {
        std::thread::sleep(Duration::from_millis(10));
    }

    let capture = Capture::open(CaptureConfig { data_dir: dir.path().join("data"), model_dir: dir.path().join("no-model") }).unwrap();
    wait_until(&capture, |health| *health == Health::Unavailable(Problem::Model));
    let app = admin_app(capture);
    let part = format!("{SESSIONS}/{id}/chunks?seq=0&duration_ms=2");
    let upload = send(&app, Method::POST, &part, Some(SESSION), Some(&origin), None, synthetic_wav(64)).await;
    assert_eq!(upload.status(), StatusCode::CREATED, "the browser's audio is saved");
    let page = app_page(&app, "/app/capture").await;
    let (main, _) = page.split_once("</main>").unwrap();
    assert!(main.contains("data-recordings") && !main.contains("data-open-tool=\"record\""));
}

/// Transcribes until a part holds the byte `!`, and then fails as a damaged backend does.
#[derive(Default)]
struct Breaks(std::sync::atomic::AtomicBool);

const BACKEND_DETAIL: &str = "weights: /srv/private/model.safetensors: os error 5";
const WORDS: &str = "words-of-the-meeting";

impl linchpin_stt::Transcriber for Breaks {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, linchpin_stt::TranscribeError> {
        if chunks[0].last() == Some(&b'!') {
            self.0.store(true, Ordering::SeqCst);
        }
        if self.0.load(Ordering::SeqCst) { Err(linchpin_stt::TranscribeError(BACKEND_DETAIL.into())) } else { Ok(WORDS.into()) }
    }
}

/// The message of the administrator's page, without the rest of the page.
async fn admin_message(capture: Capture) -> String {
    let page = app_page(&admin_app(capture), "/app/admin/recording").await;
    let (main, _) = page.split_once("</main>").unwrap();
    main.split_once("<h1>Recording</h1>").unwrap().1.to_owned()
}

#[tokio::test]
async fn the_admin_page_shows_plain_reasons_and_never_the_internal_error() {
    let dir = tempfile::tempdir().unwrap();
    let unavailable = |root: &std::path::Path| {
        let capture = Capture::open(CaptureConfig { data_dir: root.to_path_buf(), model_dir: root.join("no-model") }).unwrap();
        wait_until(&capture, |health| matches!(health, Health::Unavailable(_)));
        capture
    };
    let mut pages = Vec::new();

    let crashed = dir.path().join("crashed");
    linchpin_sealed_store::ensure_private_dir(&crashed).unwrap();
    std::fs::write(crashed.join("model-check"), "99 -,-,-").unwrap();
    pages.push((admin_message(unavailable(&crashed)).await, "stopped each time it checked the speech model"));

    let trial = dir.path().join("trial");
    linchpin_sealed_store::ensure_private_dir(&trial).unwrap();
    linchpin_sealed_store::ensure_private_dir(&trial.join("staff")).unwrap();
    std::fs::create_dir_all(trial.join("staff/another-person")).unwrap();
    std::fs::write(trial.join("staff/another-person/capture.sqlite"), "").unwrap();
    pages.push((admin_message(unavailable(&trial)).await, "trial recordings that are not encrypted"));

    let file = dir.path().join("not-a-folder");
    std::fs::write(&file, "").unwrap();
    pages.push((admin_message(unavailable(&file)).await, "cannot use the recording folder"));

    let keyless = dir.path().join("keyless");
    linchpin_sealed_store::ensure_private_dir(&keyless).unwrap();
    linchpin_sealed_store::ensure_private_dir(&keyless.join("staff")).unwrap();
    std::fs::create_dir_all(keyless.join("staff/another-person/audio")).unwrap();
    std::fs::write(keyless.join("staff/another-person/audio/sealed.bin"), "x").unwrap();
    pages.push((admin_message(unavailable(&keyless)).await, "cannot use the recording key"));

    // The model breaks after Record was ready.
    let capture = Capture::with_transcriber(&dir.path().join("broken"), Arc::new(Breaks::default()), Duration::from_millis(20)).unwrap();
    wait_until(&capture, |health| *health == Health::Ready);
    let mut state = make_staff_state();
    state.capture = Some(capture.clone());
    state.bridge = Arc::new(StaffIdentities);
    let mut wav = synthetic_wav(64);
    *wav.last_mut().unwrap() = b'!';
    store_part(&routes(state), SESSION, wav).await;
    let mut message = String::new();
    for _ in 0..3000 {
        message = admin_message(capture.clone()).await;
        if message.contains("Try again") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    pages.push((message, "cannot use the speech model"));

    let root = dir.path().display().to_string();
    for (page, reason) in pages {
        assert!(page.contains(reason) && page.contains("Try again"), "{reason}: {page}");
        for internal in [root.as_str(), "os error", "/srv/", "safetensors", "another-person", "capture.data_dir"] {
            assert!(!page.contains(internal), "{reason} shows {internal}: {page}");
        }
    }
}

/// The server log is the only place for the internal error. It gets no recording content.
#[tokio::test]
async fn the_server_log_names_the_fault_without_recording_content() {
    if let Some(root) = std::env::var_os("CAPTURE_LOG_FIXTURE") {
        let capture = Capture::with_transcriber(std::path::Path::new(&root), Arc::new(Breaks::default()), Duration::from_millis(20)).unwrap();
        wait_until(&capture, |health| *health == Health::Ready);
        let mut state = make_staff_state();
        state.capture = Some(capture.clone());
        state.bridge = Arc::new(StaffIdentities);
        let app = routes(state);
        let good = store_part(&app, SESSION, synthetic_wav(64)).await;
        assert_eq!(finished(&app, &good).await["transcript"], true);
        let mut wav = synthetic_wav(64);
        *wav.last_mut().unwrap() = b'!';
        store_part(&app, SESSION, wav).await;
        for _ in 0..3000 {
            if admin_message(capture.clone()).await.contains("Try again") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "capture::the_server_log_names_the_fault_without_recording_content", "--nocapture"])
        .env("CAPTURE_LOG_FIXTURE", dir.path().join("capture"))
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{log}");
    assert!(log.contains(BACKEND_DETAIL), "{log}");
    assert!(!log.contains(WORDS) && !log.contains("WAVEfmt"), "{log}");
}

async fn app_page(app: &Router, path: &str) -> String {
    let response = request(app, Method::GET, path, Some(SESSION), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    String::from_utf8(to_bytes(response.into_body(), 128 * 1024).await.unwrap().to_vec()).unwrap()
}

/// The recording in its owner's list, once transcription ends.
async fn finished(app: &Router, id: &str) -> serde_json::Value {
    for _ in 0..3000 {
        let list = request(app, Method::GET, "/app/capture/api/recordings", Some(SESSION), None).await;
        let list: Vec<serde_json::Value> = serde_json::from_slice(&to_bytes(list.into_body(), 64 * 1024).await.unwrap()).unwrap();
        let recording = list.into_iter().find(|recording| recording["id"] == id).unwrap();
        if recording["status"] != "transcribing" {
            return recording;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    panic!("transcription did not end");
}

/// Stores one complete WAV part and stops it, leaving the worker to transcribe it.
async fn store_wav(app: &Router, token: &str, data_len: usize) -> String {
    store_part(app, token, synthetic_wav(data_len)).await
}

async fn store_part(app: &Router, token: &str, wav: Vec<u8>) -> String {
    let origin = format!("https://{HOST}");
    let created = send(app, Method::POST, &format!("{SESSIONS}?require_complete_upload=true"), Some(token), Some(&origin), None, vec![]).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(&to_bytes(created.into_body(), 4096).await.unwrap()).unwrap();
    let id = body["id"].as_str().unwrap().to_owned();
    let consent = format!("{SESSIONS}/{id}/consent");
    assert_eq!(send(app, Method::POST, &consent, Some(token), Some(&origin), None, vec![]).await.status(), StatusCode::OK);
    // Mono 16 kHz PCM16: one millisecond is 32 data bytes.
    let part = format!("{SESSIONS}/{id}/chunks?seq=0&duration_ms={}", (wav.len() - 44) / 32);
    assert_eq!(send(app, Method::POST, &part, Some(token), Some(&origin), None, wav).await.status(), StatusCode::CREATED);
    let complete = format!("{SESSIONS}/{id}/uploads/complete?chunk_count=1");
    assert_eq!(request(app, Method::POST, &complete, Some(token), Some(&origin)).await.status(), StatusCode::OK);
    let stop = format!("{SESSIONS}/{id}/stop");
    assert_eq!(request(app, Method::POST, &stop, Some(token), Some(&origin)).await.status(), StatusCode::ACCEPTED);
    id
}

#[tokio::test]
async fn an_admin_sets_the_notice_that_staff_see_in_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut admin = make_state(true);
    let mut staff = make_staff_state();
    let store = Arc::new(FirmSettingsStore::open(&dir.path().join("firm")).unwrap());
    admin.firm_settings = Some(store.clone());
    staff.firm_settings = Some(store);
    let (admin, staff) = (routes(admin), routes(staff));
    let origin = format!("https://{HOST}");
    let save = |app: &Router, origin: &str, notice: &str| {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/app/admin/recording")
            .header(header::HOST, HOST)
            .header(header::ORIGIN, origin)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("notice={notice}")))
            .unwrap();
        app.clone().oneshot(request)
    };
    let shown = || async {
        let response = request(&staff, Method::GET, "/app/capture/notice", Some(SESSION), None).await;
        String::from_utf8(to_bytes(response.into_body(), 4096).await.unwrap().to_vec()).unwrap()
    };
    assert_eq!(shown().await, r#"{"notice":null}"#);
    assert_eq!(save(&staff, &origin, "No").await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(save(&admin, "https://other.example", "No").await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(save(&admin, &origin, &"a".repeat(1001)).await.unwrap().status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(shown().await, r#"{"notice":null}"#, "a refused text is not shown");
    assert_eq!(save(&admin, &origin, "Ask+everyone.%0D%0A%3Cb%3EFirst%3C/b%3E").await.unwrap().status(), StatusCode::OK);
    assert_eq!(shown().await, r#"{"notice":"Ask everyone.\n<b>First</b>"}"#);
    assert!(app_page(&admin, "/app/admin/recording").await.contains("&lt;b&gt;First"));
    assert_eq!(request(&staff, Method::GET, "/app/capture/notice", None, None).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(save(&admin, &origin, "").await.unwrap().status(), StatusCode::OK);
    assert_eq!(shown().await, r#"{"notice":null}"#);
}

#[tokio::test]
async fn capture_mount_enforces_session_origin_and_staff_ownership() {
    let mut state = make_staff_state();
    let disabled = routes(state.clone());
    assert_eq!(request(&disabled, Method::GET, SESSIONS, Some(SESSION), None).await.status(), StatusCode::NOT_FOUND);
    let page = request(&disabled, Method::GET, "/app/capture", Some(SESSION), None).await;
    let page = to_bytes(page.into_body(), 128 * 1024).await.unwrap();
    assert!(std::str::from_utf8(&page).unwrap().contains("Recordings are not available yet."));

    let dir = tempfile::tempdir().unwrap();
    // The model is simulated. These requests exercise the actual app wiring.
    state.capture = Some(ready_capture(dir.path()));
    state.bridge = Arc::new(StaffIdentities);
    let app = routes(state);
    assert_eq!(request(&app, Method::GET, SESSIONS, None, None).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(request(&app, Method::POST, SESSIONS, Some(SESSION), None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(request(&app, Method::POST, SESSIONS, Some(SESSION), Some("https://other.example")).await.status(), StatusCode::FORBIDDEN);

    let origin = format!("https://{HOST}");
    let created = request(&app, Method::POST, SESSIONS, Some(SESSION), Some(&origin)).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    assert_eq!(created.headers()[header::CACHE_CONTROL], "no-store");
    let body: serde_json::Value = serde_json::from_slice(&to_bytes(created.into_body(), 4096).await.unwrap()).unwrap();
    let consent = format!("{SESSIONS}/{}/consent", body["id"].as_str().unwrap());
    let other = "a".repeat(64);
    assert_eq!(request(&app, Method::POST, &consent, Some(&other), Some(&origin)).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(request(&app, Method::POST, &consent, Some(SESSION), Some(&origin)).await.status(), StatusCode::OK);
    let list = request(&app, Method::GET, SESSIONS, Some(&other), None).await;
    assert_eq!(list.status(), StatusCode::OK);
    assert_eq!(to_bytes(list.into_body(), 4096).await.unwrap(), "[]");
    let retention = "/app/capture/api/settings/retention";
    let update = Request::builder()
        .method(Method::PUT)
        .uri(retention)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, &origin)
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"retention_days":30}"#))
        .unwrap();
    assert_eq!(app.clone().oneshot(update).await.unwrap().status(), StatusCode::OK);
    for (token, expected) in [(SESSION, 30), (other.as_str(), 90)] {
        let response = request(&app, Method::GET, retention, Some(token), None).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["retention_days"], expected);
    }
}

#[tokio::test]
async fn stored_wav_plays_and_seeks_only_for_its_staff() {
    let mut state = make_staff_state();
    let dir = tempfile::tempdir().unwrap();
    state.capture = Some(ready_capture(dir.path()));
    state.bridge = Arc::new(StaffIdentities);
    let app = routes(state);
    let origin = format!("https://{HOST}");
    let created = send(&app, Method::POST, &format!("{SESSIONS}?require_complete_upload=true"), Some(SESSION), Some(&origin), None, vec![]).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(&to_bytes(created.into_body(), 4096).await.unwrap()).unwrap();
    let id = body["id"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&app, Method::POST, &format!("{SESSIONS}/{id}/consent"), Some(SESSION), Some(&origin), None, vec![]).await.status(),
        StatusCode::OK
    );
    let wav = synthetic_wav(64);
    let upload =
        send(&app, Method::POST, &format!("{SESSIONS}/{id}/chunks?seq=0&duration_ms=2"), Some(SESSION), Some(&origin), None, wav.clone()).await;
    assert_eq!(upload.status(), StatusCode::CREATED);
    let chunk = format!("{SESSIONS}/{id}/chunks/0");

    // While still recording, the committed-looking upload is in-flight only.
    assert_eq!(send(&app, Method::GET, &chunk, Some(SESSION), None, None, vec![]).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(send(&app, Method::HEAD, &chunk, Some(SESSION), None, None, vec![]).await.status(), StatusCode::NOT_FOUND);
    let stop = format!("{SESSIONS}/{id}/stop");
    let complete = format!("{SESSIONS}/{id}/uploads/complete?chunk_count=1");
    assert_eq!(request(&app, Method::POST, &stop, Some(SESSION), Some(&origin)).await.status(), StatusCode::CONFLICT);
    assert_eq!(request(&app, Method::POST, &complete, Some(&"b".repeat(64)), Some(&origin)).await.status(), StatusCode::CONFLICT);
    assert_eq!(request(&app, Method::POST, &complete, Some(SESSION), None).await.status(), StatusCode::FORBIDDEN);
    let receipt = request(&app, Method::POST, &complete, Some(SESSION), Some(&origin)).await;
    assert_eq!(receipt.status(), StatusCode::OK);
    assert_eq!(to_bytes(receipt.into_body(), 4096).await.unwrap(), r#"{"chunk_count":1}"#);
    // The simulated model refuses this part, so the recording fails and keeps
    // its audio; committed audio is then playable.
    assert_eq!(request(&app, Method::POST, &stop, Some(SESSION), Some(&origin)).await.status(), StatusCode::ACCEPTED);
    assert_eq!(finished(&app, &id).await["status"], "failed");
    let retry = format!("{SESSIONS}/{id}/retry");
    assert_eq!(request(&app, Method::POST, &retry, Some(&"b".repeat(64)), Some(&origin)).await.status(), StatusCode::CONFLICT);
    assert_eq!(request(&app, Method::POST, &retry, Some(SESSION), Some(&origin)).await.status(), StatusCode::ACCEPTED);
    assert_eq!(finished(&app, &id).await["status"], "failed");

    let full = send(&app, Method::GET, &chunk, Some(SESSION), None, None, vec![]).await;
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.headers()[header::CONTENT_TYPE], "audio/wav");
    assert_eq!(full.headers()["Accept-Ranges"], "bytes");
    assert_eq!(full.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(full.headers()[header::CONTENT_LENGTH], wav.len().to_string());
    assert_eq!(to_bytes(full.into_body(), 4096).await.unwrap(), wav.as_slice());

    let seek = send(&app, Method::GET, &chunk, Some(SESSION), None, Some("bytes=44-47"), vec![]).await;
    assert_eq!(seek.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(seek.headers()["Content-Range"], format!("bytes 44-47/{}", wav.len()));
    assert_eq!(seek.headers()[header::CONTENT_LENGTH], "4");
    assert_eq!(to_bytes(seek.into_body(), 4096).await.unwrap(), &wav[44..48]);
    let open = send(&app, Method::GET, &chunk, Some(SESSION), None, Some("bytes=100-"), vec![]).await;
    assert_eq!(open.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(open.headers()["Content-Range"], format!("bytes 100-{}/{}", wav.len() - 1, wav.len()));
    let suffix = send(&app, Method::GET, &chunk, Some(SESSION), None, Some("bytes=-8"), vec![]).await;
    assert_eq!(suffix.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(suffix.headers()["Content-Range"], format!("bytes {}-{}/{}", wav.len() - 8, wav.len() - 1, wav.len()));
    let beyond = send(&app, Method::GET, &chunk, Some(SESSION), None, Some(&format!("bytes={}-", wav.len())), vec![]).await;
    assert_eq!(beyond.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(beyond.headers()["Content-Range"], format!("bytes */{}", wav.len()));
    assert_eq!(beyond.headers()[header::CONTENT_LENGTH], "0");

    let head = send(&app, Method::HEAD, &chunk, Some(SESSION), None, Some("bytes=0-7"), vec![]).await;
    assert_eq!(head.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "8");
    assert!(to_bytes(head.into_body(), 4096).await.unwrap().is_empty());

    let other = "b".repeat(64);
    assert_eq!(send(&app, Method::GET, &chunk, Some(&other), None, None, vec![]).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(send(&app, Method::GET, &chunk, None, None, None, vec![]).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        send(&app, Method::GET, &format!("{SESSIONS}/missing/chunks/0"), Some(SESSION), None, None, vec![]).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, Method::GET, &format!("{SESSIONS}/{id}/chunks/1"), Some(SESSION), None, None, vec![]).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, Method::GET, &format!("{SESSIONS}/{id}/chunks/-1"), Some(SESSION), None, None, vec![]).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn failed_audio_plays_and_downloads_only_for_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let app = routes(role_capture_state(dir.path()));
    let id = store_wav(&app, SESSION, 64).await;
    let recording = finished(&app, &id).await;
    assert_eq!(recording["status"], "failed");
    assert_eq!(recording["transcript"], false);
    assert_eq!(recording["waiting_for_model"], false);

    let session = format!("{SESSIONS}/{id}");
    let other = "a".repeat(64);
    let admin = "b".repeat(64);

    let audio = request(&app, Method::GET, &format!("{session}/audio"), Some(SESSION), None).await;
    assert_eq!(audio.status(), StatusCode::OK);
    let segments: Vec<(i64, Option<i64>)> = serde_json::from_slice(&to_bytes(audio.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(segments, vec![(0, Some(0))]);
    for token in [other.as_str(), admin.as_str()] {
        let audio = request(&app, Method::GET, &format!("{session}/audio"), Some(token), None).await;
        assert_eq!(audio.status(), StatusCode::OK);
        assert_eq!(to_bytes(audio.into_body(), 4096).await.unwrap(), "[]");
    }

    let download = request(&app, Method::GET, &format!("{session}/audio/download"), Some(SESSION), None).await;
    assert_eq!(download.status(), StatusCode::OK);
    assert_eq!(download.headers()[header::CONTENT_TYPE], "application/zip");
    assert_eq!(download.headers()[header::CONTENT_DISPOSITION], "attachment; filename=recording-audio.zip");
    assert_eq!(download.headers()["X-Content-Type-Options"], "nosniff");
    assert_eq!(download.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(download.into_body(), 64 * 1024).await.unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap();
    assert_eq!(archive.len(), 1);
    let mut stored = Vec::new();
    {
        let mut entry = archive.by_index(0).unwrap();
        assert_eq!(entry.name().unwrap().as_ref(), "part-0001.wav");
        entry.read_to_end(&mut stored).unwrap();
    }
    assert_eq!(stored, synthetic_wav(64));

    for token in [other.as_str(), admin.as_str()] {
        assert_eq!(request(&app, Method::GET, &format!("{session}/audio/download"), Some(token), None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(request(&app, Method::GET, &format!("{session}/chunks/0"), Some(token), None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(request(&app, Method::GET, &format!("{session}/transcript/download"), Some(token), None).await.status(), StatusCode::NOT_FOUND);
    }
    assert_eq!(request(&app, Method::GET, &format!("{session}/transcript"), Some(SESSION), None).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(request(&app, Method::GET, &format!("{session}/transcript/download"), Some(SESSION), None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(request(&app, Method::GET, &format!("{session}/audio/download"), None, None).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn transcript_downloads_only_for_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let app = routes(role_capture_state(dir.path()));
    let id = store_wav(&app, SESSION, 320).await;
    let recording = finished(&app, &id).await;
    assert_eq!(recording["status"], "done");
    assert_eq!(recording["transcript"], true);

    let session = format!("{SESSIONS}/{id}");
    let other = "a".repeat(64);
    let admin = "b".repeat(64);

    let transcript = request(&app, Method::GET, &format!("{session}/transcript"), Some(SESSION), None).await;
    assert_eq!(transcript.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&to_bytes(transcript.into_body(), 64 * 1024).await.unwrap()).unwrap();
    let text = body["transcript"].as_str().unwrap().to_owned();
    assert!(!text.is_empty());

    let download = request(&app, Method::GET, &format!("{session}/transcript/download"), Some(SESSION), None).await;
    assert_eq!(download.status(), StatusCode::OK);
    assert_eq!(download.headers()[header::CONTENT_TYPE], "text/plain; charset=utf-8");
    assert_eq!(download.headers()[header::CONTENT_DISPOSITION], "attachment; filename=recording-transcript.txt");
    assert_eq!(download.headers()["X-Content-Type-Options"], "nosniff");
    assert_eq!(download.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(&to_bytes(download.into_body(), 64 * 1024).await.unwrap()[..], text.as_bytes());

    let audio = request(&app, Method::GET, &format!("{session}/audio/download"), Some(SESSION), None).await;
    assert_eq!(audio.status(), StatusCode::OK);
    let bytes = to_bytes(audio.into_body(), 64 * 1024).await.unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap();
    let mut stored = Vec::new();
    archive.by_index(0).unwrap().read_to_end(&mut stored).unwrap();
    assert_eq!(stored, synthetic_wav(320));

    for token in [other.as_str(), admin.as_str()] {
        assert_eq!(request(&app, Method::GET, &format!("{session}/transcript/download"), Some(token), None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(request(&app, Method::GET, &format!("{session}/transcript"), Some(token), None).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(request(&app, Method::GET, &format!("{session}/audio/download"), Some(token), None).await.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn waiting_for_the_model_is_staff_visible_and_has_download_controls() {
    let dir = tempfile::tempdir().unwrap();
    let capture =
        Capture::with_transcriber(&dir.path().join("data"), Arc::new(FailsAfterCheck(AtomicUsize::new(0))), Duration::from_millis(20)).unwrap();
    wait_until(&capture, |health| *health == Health::Ready);
    let mut state = make_staff_state();
    state.capture = Some(capture);
    state.bridge = Arc::new(RoleIdentities);
    let app = routes(state);
    let id = store_wav(&app, SESSION, 320).await;

    let mut waiting = false;
    for _ in 0..3000 {
        let list = request(&app, Method::GET, "/app/capture/api/recordings", Some(SESSION), None).await;
        assert_eq!(list.status(), StatusCode::OK);
        let list: Vec<serde_json::Value> = serde_json::from_slice(&to_bytes(list.into_body(), 64 * 1024).await.unwrap()).unwrap();
        if let Some(recording) = list.into_iter().find(|recording| recording["id"] == id)
            && recording["waiting_for_model"] == true
        {
            assert_eq!(recording["status"], "transcribing");
            assert_eq!(recording["transcript"], false);
            waiting = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(waiting, "the part should wait for the speech model instead of failing");

    let script = request(&app, Method::GET, "/app/capture/tool.js", Some(SESSION), None).await;
    assert_eq!(script.status(), StatusCode::OK);
    let script = String::from_utf8(to_bytes(script.into_body(), 256 * 1024).await.unwrap().to_vec()).unwrap();
    for text in ["Waiting for the speech model", "Download audio", "Download transcript", "/audio/download", "/transcript/download"] {
        assert!(script.contains(text), "the staff tool script should show {text}");
    }
}

#[tokio::test]
#[ignore = "requires local Chrome synthetic chunks and checked Candle model files"]
async fn chrome_webm_stop_saves_searchable_candle_transcript() {
    let fixture_dir = std::path::PathBuf::from(std::env::var_os("CAPTURE_CHROME_FIXTURES").unwrap());
    let model_dir = std::path::PathBuf::from(std::env::var_os("CAPTURE_CANDLE_MODEL").unwrap());
    let mut chunk_paths: Vec<_> = std::fs::read_dir(fixture_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("chunk-"))
        .collect();
    chunk_paths.sort();
    assert!(chunk_paths.len() > 1);
    // The fixture is one recording in slices. The recorder now sends complete files, one a minute.
    let part = chunk_paths.into_iter().flat_map(|path| std::fs::read(path).unwrap()).collect::<Vec<_>>();
    let chunks = [part.clone(), part];

    let data = tempfile::tempdir().unwrap();
    let mut state = make_staff_state();
    state.capture = Some(Capture::open(CaptureConfig { data_dir: data.path().join("capture"), model_dir }).unwrap());
    state.bridge = Arc::new(StaffIdentities);
    let app = routes(state);
    let origin = format!("https://{HOST}");
    let created = request(&app, Method::POST, &format!("{SESSIONS}?webm=true"), Some(SESSION), Some(&origin)).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let created: serde_json::Value = serde_json::from_slice(&to_bytes(created.into_body(), 4096).await.unwrap()).unwrap();
    let id = created["id"].as_str().unwrap();
    let session = format!("{SESSIONS}/{id}");
    assert_eq!(request(&app, Method::POST, &format!("{session}/consent"), Some(SESSION), Some(&origin)).await.status(), StatusCode::OK);

    let post = |path: String| {
        let (app, origin) = (&app, origin.as_str());
        async move { request(app, Method::POST, &path, Some(SESSION), Some(origin)).await }
    };
    let complete = format!("{session}/uploads/complete?chunk_count={}", chunks.len());
    let stop = format!("{session}/stop");
    let search = "/app/capture/api/search?q=%22lazy%20dog%22";
    for (seq, bytes) in chunks.iter().enumerate() {
        if seq == chunks.len() - 1 {
            assert_eq!(post(complete.clone()).await.status(), StatusCode::CONFLICT);
            assert_eq!(post(stop.clone()).await.status(), StatusCode::CONFLICT);
            let response = request(&app, Method::GET, search, Some(SESSION), None).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(to_bytes(response.into_body(), 4096).await.unwrap(), "[]");
            let response = request(&app, Method::GET, &format!("{session}/transcript"), Some(SESSION), None).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        }

        let upload = Request::builder()
            .method(Method::POST)
            .uri(format!("{session}/chunks?seq={seq}&duration_ms=0"))
            .header(header::HOST, HOST)
            .header(header::ORIGIN, &origin)
            .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
            .header(header::CONTENT_TYPE, "audio/webm;codecs=opus")
            .body(Body::from(bytes.clone()))
            .unwrap();
        let response = app.clone().oneshot(upload).await.unwrap();
        assert_eq!(response.status(), StatusCode::CREATED, "receipt for sequence {seq}");
        let receipt: serde_json::Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(receipt["seq"], seq);
    }
    let response = post(complete).await;
    assert_eq!(response.status(), StatusCode::OK);
    let receipt: serde_json::Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(receipt["chunk_count"], chunks.len());

    assert_eq!(post(stop).await.status(), StatusCode::ACCEPTED);
    let recording = finished(&app, id).await;
    assert_eq!(recording["status"], "done");
    let stored = request(&app, Method::GET, &format!("{session}/transcript"), Some(SESSION), None).await;
    assert_eq!(stored.status(), StatusCode::OK);
    let stored: serde_json::Value = serde_json::from_slice(&to_bytes(stored.into_body(), 4096).await.unwrap()).unwrap();
    let transcript = stored["transcript"].as_str().unwrap();
    assert_eq!(transcript.to_lowercase().matches("lazy dog").count(), chunks.len(), "{transcript}");
    println!("Acknowledged {} Chrome parts. Candle transcript: {transcript}", chunks.len());

    let playback = request(&app, Method::GET, &format!("{session}/audio"), Some(SESSION), None).await;
    assert_eq!(playback.status(), StatusCode::OK);
    let playback: Vec<(i64, Option<i64>)> = serde_json::from_slice(&to_bytes(playback.into_body(), 4096).await.unwrap()).unwrap();
    assert!(playback.len() == chunks.len() && playback[1].1.is_some_and(|offset| offset > 0), "{playback:?}");
    let audio_path = format!("{session}/chunks/0");
    let range = send(&app, Method::GET, &audio_path, Some(SESSION), None, Some("bytes=0-43"), vec![]).await;
    assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
    assert!(to_bytes(range.into_body(), 4096).await.unwrap().starts_with(b"RIFF"));
    assert_eq!(request(&app, Method::GET, &audio_path, Some(&"a".repeat(64)), None).await.status(), StatusCode::NOT_FOUND);
    let hits = request(&app, Method::GET, search, Some(SESSION), None).await;
    assert_eq!(hits.status(), StatusCode::OK);
    let hits: Vec<(String, String)> = serde_json::from_slice(&to_bytes(hits.into_body(), 4096).await.unwrap()).unwrap();
    assert!(hits.len() == 1 && hits[0].0 == id && hits[0].1.to_lowercase().contains("lazy dog"), "{hits:?}");
}

#[tokio::test]
#[ignore = "loopback-only synthetic staff harness for actual browser verification"]
async fn capture_browser_harness() {
    let model_dir = std::path::PathBuf::from(std::env::var_os("CAPTURE_CANDLE_MODEL").unwrap());
    let data = tempfile::tempdir().unwrap();
    let mut state = make_staff_state();
    state.expected_hostname = Arc::from(std::env::var("CAPTURE_BROWSER_HOST").unwrap());
    state.capture = Some(Capture::open(CaptureConfig { data_dir: data.path().join("capture"), model_dir }).unwrap());
    state.bridge = Arc::new(StaffIdentities);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:18824").await.unwrap();
    println!("Capture browser test server ready");
    axum::serve(listener, routes(state)).await.unwrap();
}
