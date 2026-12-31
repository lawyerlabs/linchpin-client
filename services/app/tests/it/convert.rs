//! Convert, with the real child process of the built binary.

use super::*;
use linchpin_app::convert::{CHILD_ARG, Convert, Limits, MAX_FILE_BYTES, MAX_PAGES};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PNG: &[u8] = include_bytes!("../../../../apps/convert-cli/tests/fixtures/ledger.png");

fn binary() -> PathBuf {
    env!("CARGO_BIN_EXE_linchpin-app").into()
}

fn convert_with(program: PathBuf, limits: Limits) -> Convert {
    Convert::new(program, limits, module_files("export const convert = true;"))
}

fn with(convert: Convert) -> AppState {
    AppState { convert: Some(Arc::new(convert)), ..make_staff_state() }
}

fn real() -> AppState {
    with(convert_with(binary(), Limits::default()))
}

/// A synthetic PDF. `None` is a page without typed text, as a scan is.
fn pdf(pages: &[Option<&str>]) -> Vec<u8> {
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 4 + 2 * i)).collect();
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        format!("<</Type/Pages/Count {}/Kids[{kids}]>>", pages.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
    ];
    for (i, text) in pages.iter().enumerate() {
        let content = text.map_or(String::new(), |text| format!("BT /F1 12 Tf 72 700 Td ({text}) Tj ET"));
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents {} 0 R/Resources<</Font<</F1 3 0 R>>>>>>", 5 + 2 * i));
        objects.push(format!("<</Length {}>>stream\n{content}\nendstream", content.len()));
    }
    let (mut out, mut table) = ("%PDF-1.4\n".to_owned(), String::new());
    for (i, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", out.len()));
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let (at, size) = (out.len(), objects.len() + 1);
    out.push_str(&format!("xref\n0 {size}\n0000000000 65535 f \n{table}trailer<</Size {size}/Root 1 0 R>>\nstartxref\n{at}\n%%EOF"));
    out.into_bytes()
}

/// A synthetic DOCX with one paragraph: a ZIP file whose parts are not compressed.
fn docx(runs: &str) -> Vec<u8> {
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
    const MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                "<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
                 <Override PartName=\"/word/document.xml\" ContentType=\"{MAIN}\"/></Types>"
            ),
        ),
        (
            "_rels/.rels",
            format!(
                "<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{OFFICE}\" Target=\"word/document.xml\"/></Relationships>"
            ),
        ),
        ("word/document.xml", format!("<w:document xmlns:w=\"{WORD}\"><w:body><w:p>{runs}</w:p></w:body></w:document>")),
    ];
    let (mut out, mut list) = (vec![], vec![]);
    for (name, text) in &parts {
        let mut crc = flate2::Crc::new();
        crc.update(text.as_bytes());
        let (at, size) = (out.len() as u32, text.len() as u32);
        // Version, flags, method and time are the same in both headers.
        let mut shared = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0];
        for value in [crc.sum(), size, size] {
            shared.extend(value.to_le_bytes());
        }
        shared.extend([name.len() as u8, 0, 0, 0]);
        out.extend([b"PK\x03\x04", &shared[..], name.as_bytes(), text.as_bytes()].concat());
        list.extend([b"PK\x01\x02\x14\0", &shared[..], &[0; 10], &at.to_le_bytes(), name.as_bytes()].concat());
    }
    let count = parts.len() as u8;
    let end = [&(list.len() as u32).to_le_bytes()[..], &(out.len() as u32).to_le_bytes(), &[0, 0]].concat();
    [out, list, [b"PK\x05\x06", &[0, 0, 0, 0, count, 0, count, 0][..], &end].concat()].concat()
}

const TYPED: &str = "<w:r><w:t>The rent is 1200 dollars</w:t></w:r>";

fn upload(file: impl Into<Body>) -> Request<Body> {
    Request::post("/app/convert/api/files")
        .header(header::HOST, HOST)
        .header(header::ORIGIN, format!("https://{HOST}"))
        .header(header::COOKIE, format!("__Host-auth-session={SESSION}"))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(file.into())
        .unwrap()
}

async fn ask(state: AppState, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let response = routes(state).oneshot(request).await.unwrap();
    let status = response.status();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = axum::body::to_bytes(response.into_body(), 32 << 20).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

async fn error(state: AppState, request: Request<Body>) -> (u16, String) {
    let (status, body) = ask(state, request).await;
    (status.as_u16(), body["error"].as_str().unwrap_or_default().to_owned())
}

#[tokio::test]
async fn a_typed_pdf_gives_its_text() {
    let (status, body) = ask(real(), upload(pdf(&[Some("The rent is 1200 dollars"), Some("Signed by the tenant")]))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((&body["kind"], &body["complete"]), (&"pdf".into(), &true.into()));
    assert!(body["heading"].as_str().unwrap().contains("not redacted"));
    let pages = body["pages"].as_array().unwrap();
    assert!(pages[0]["text"].as_str().unwrap().contains("The rent is 1200 dollars"));
    assert!(pages[1]["text"].as_str().unwrap().contains("Signed by the tenant"));
    assert!(pages.iter().all(|page| page["state"] == "text"));
}

#[tokio::test]
async fn a_page_that_was_not_read_is_never_silent() {
    let (status, body) = ask(real(), upload(pdf(&[Some("Typed"), None, Some("Also typed")]))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["complete"], false);
    let first_line = body["heading"].as_str().unwrap().lines().next().unwrap();
    assert!(first_line.contains("Incomplete") && first_line.contains("1 of 3") && first_line.contains(": 2."), "{first_line}");
    let page = &body["pages"][1];
    assert_eq!((&page["number"], &page["state"]), (&2.into(), &"not_read".into()));
    // The mark stands in the text at the place of the page.
    assert!(page["text"].as_str().unwrap().contains(page["notes"][0].as_str().unwrap()));
}

#[tokio::test]
async fn a_word_file_gives_its_text_and_names_what_was_left_out() {
    let deleted = format!("{TYPED}<w:del w:id=\"1\" w:author=\"a\"><w:r><w:delText> old words</w:delText></w:r></w:del>");
    for (runs, complete) in [(TYPED, true), (&deleted, false)] {
        let (status, body) = ask(real(), upload(docx(runs))).await;
        assert_eq!((status, &body["kind"], &body["complete"]), (StatusCode::OK, &"docx".into(), &complete.into()));
        let page = &body["pages"][0];
        let text = page["text"].as_str().unwrap();
        assert!(text.contains("The rent is 1200 dollars") && !text.contains("old words"));
        assert_eq!(page["state"], if complete { "text" } else { "check" });
        assert_eq!(text.contains("deleted"), !complete, "{text}");
    }
}

#[tokio::test]
async fn repeated_typed_file_conversions_need_no_paid_entitlement() {
    let state = real();
    let files = [(pdf(&[Some("Typed PDF")]), "pdf", "Typed PDF"), (docx(TYPED), "docx", "The rent is 1200 dollars")];
    for (file, kind, text) in files.iter().chain(files.iter()) {
        let (status, body) = ask(state.clone(), upload(file.clone())).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["kind"], *kind);
        assert_eq!(body["complete"], true);
        assert!(body["pages"][0]["text"].as_str().unwrap().contains(text));
    }
}

#[tokio::test]
async fn each_refusal_has_its_reason() {
    let pages = |n| pdf(&vec![Some("x"); n]);
    let mut half = docx(TYPED);
    half.truncate(half.len() / 2);
    for (file, code) in [
        (b"plain text".to_vec(), "format"),
        (vec![], "format"),
        (PNG.to_vec(), "picture"),
        (pdf(&[None, None]), "no_typed_text"),
        (pages(MAX_PAGES + 1), "too_many_pages"),
        (half, "unreadable"),
    ] {
        assert_eq!(error(real(), upload(file)).await, (422, code.to_owned()));
    }
    assert_eq!(ask(real(), upload(pages(MAX_PAGES))).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_request_that_is_not_permitted_starts_no_child() {
    // This program cannot start, so a conversion would answer `failed`.
    let state = || with(convert_with("/does/not/exist".into(), Limits::default()));
    assert_eq!(error(state(), upload("x")).await, (500, "failed".to_owned()));
    let changed = |name, value: Option<&str>| {
        let mut request = upload("x");
        request.headers_mut().remove(&name);
        if let Some(value) = value {
            request.headers_mut().insert(name, value.parse().unwrap());
        }
        request
    };
    assert_eq!(error(state(), changed(header::COOKIE, None)).await, (401, "signed_out".to_owned()));
    for origin in [None, Some("https://other.example")] {
        assert_eq!(error(state(), changed(header::ORIGIN, origin)).await, (403, "forbidden_origin".to_owned()));
    }
    assert_eq!(error(state(), changed(header::CONTENT_TYPE, Some("text/plain"))).await.0, 415);
    assert_eq!(routes(state()).oneshot(changed(header::HOST, Some("other.ts.net"))).await.unwrap().status(), StatusCode::MISDIRECTED_REQUEST);
    assert_eq!(error(make_staff_state(), upload("x")).await, (404, "not_set_up".to_owned()));
}

#[tokio::test]
async fn a_file_above_the_limit_is_refused_without_a_length() {
    // A stream has no Content-Length header.
    let body = |bytes: usize| {
        let whole = axum::body::Bytes::from(vec![b'x'; bytes]);
        Body::new(axum::body::Body::from(whole))
    };
    assert_eq!(error(real(), upload(body(MAX_FILE_BYTES + 1))).await, (413, "too_large".to_owned()));
    assert_eq!(error(real(), upload(body(MAX_FILE_BYTES))).await, (422, "format".to_owned()));
}

/// Accepts the first session check and refuses the next one.
struct SignsOut(AtomicUsize);
impl Exchange for SignsOut {
    fn exchange(&self, _: Secret) -> AuthResult<()> {
        Err(AuthError::Rejected)
    }
    fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 { Ok((ADMIN_ID.to_owned(), false)) } else { Err(AuthError::Rejected) }
    }
}

#[tokio::test]
async fn a_person_who_signed_out_during_the_work_gets_no_text() {
    let state = AppState { bridge: Arc::new(SignsOut(AtomicUsize::new(0))), ..real() };
    assert_eq!(error(state, upload(pdf(&[Some("Private")]))).await, (401, "signed_out".to_owned()));
}

/// A program that takes the place of the child.
fn script(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let path = dir.join("child.sh");
    let mut file = std::fs::File::create(&path).unwrap();
    writeln!(file, "#!/bin/sh\n{body}").unwrap();
    file.set_permissions(std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

/// A child that writes its process ID and then hangs.
fn hangs(dir: &Path) -> (PathBuf, PathBuf) {
    let pid = dir.join("pid");
    (script(dir, &format!("echo $$ > {0}.new; /bin/mv {0}.new {0}; exec /bin/sleep 600", pid.display())), pid)
}

async fn wait_for(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}");
}

fn process(pid: &Path) -> PathBuf {
    Path::new("/proc").join(std::fs::read_to_string(pid).unwrap().trim())
}

#[tokio::test]
async fn a_child_that_hangs_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let (program, pid) = hangs(dir.path());
    let state = with(convert_with(program, Limits { wall: Duration::from_secs(2), ..Limits::default() }));
    assert_eq!(error(state, upload("x")).await, (504, "timed_out".to_owned()));
    let process = process(&pid);
    wait_for("the child still runs", || !process.exists()).await;
}

#[tokio::test]
async fn a_child_that_a_limit_stops_says_that_the_file_is_too_complex() {
    let dir = tempfile::tempdir().unwrap();
    let state = with(convert_with(script(dir.path(), "kill -ABRT $$"), Limits::default()));
    assert_eq!(error(state, upload("x")).await, (422, "too_complex".to_owned()));
}

#[tokio::test]
async fn a_closed_connection_stops_the_work_and_frees_its_place() {
    use tokio::io::AsyncWriteExt as _;
    let dir = tempfile::tempdir().unwrap();
    let (program, pid) = hangs(dir.path());
    let convert = Arc::new(convert_with(program, Limits { files: 1, ..Limits::default() }));
    let state = AppState { convert: Some(convert.clone()), ..make_staff_state() };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, routes(state)).await });
    let mut browser = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!(
        "POST /app/convert/api/files HTTP/1.1\r\nHost: {HOST}\r\nOrigin: https://{HOST}\r\nCookie: __Host-auth-session={SESSION}\r\n\
         Content-Type: application/octet-stream\r\nContent-Length: 1\r\n\r\nx"
    );
    browser.write_all(request.as_bytes()).await.unwrap();
    wait_for("the child did not start", || pid.exists()).await;
    let process = process(&pid);
    // While that file is in work, the next one is refused at once.
    let second = AppState { convert: Some(convert.clone()), ..make_staff_state() };
    assert_eq!(error(second, upload("x")).await, (503, "busy".to_owned()));
    assert!(process.exists());
    drop(browser);
    wait_for("the child still runs", || !process.exists()).await;
    wait_for("the place is not free", || convert.place().is_some()).await;
    server.abort();
}

#[tokio::test]
async fn a_file_waits_only_a_short_time_for_a_child() {
    let state = with(convert_with(binary(), Limits { children: 0, queue: Duration::from_millis(50), ..Limits::default() }));
    assert_eq!(error(state, upload("x")).await, (503, "busy".to_owned()));
}

#[tokio::test]
async fn the_child_cannot_open_files_or_use_much_memory() {
    let mut child = std::process::Command::new(binary())
        .arg(CHILD_ARG)
        .env_clear()
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let path = format!("/proc/{}/limits", child.id());
    // The limit for files is the last one that the child sets.
    let limits = || std::fs::read_to_string(&path).unwrap_or_default();
    let value = |name: &str| limits().lines().find_map(|line| line.strip_prefix(name)?.split_whitespace().nth(1).map(str::to_owned));
    wait_for("the child did not set its limits", || value("Max open files").as_deref() == Some("3")).await;
    for name in ["Max address space", "Max cpu time"] {
        assert_ne!(value(name).as_deref(), Some("unlimited"), "{name}");
    }
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}

/// The page, its menu entry and the module files.
#[tokio::test]
async fn a_signed_in_person_gets_the_workspace() {
    let get = |state: AppState, path: &str, cookie: bool| {
        let mut request = Request::builder().uri(path).header(header::HOST, HOST);
        if cookie {
            request = request.header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
        }
        let request = request.body(Body::empty()).unwrap();
        async move {
            let reply = routes(state).oneshot(request).await.unwrap();
            let (status, kind) = (reply.status(), reply.headers().get(header::CONTENT_TYPE).map(|kind| kind.to_str().unwrap().to_owned()));
            let body = axum::body::to_bytes(reply.into_body(), usize::MAX).await.unwrap();
            (status, kind.unwrap_or_default(), String::from_utf8_lossy(&body).into_owned())
        }
    };
    let (status, _, page) = get(real(), "/app/convert", true).await;
    assert_eq!(status, StatusCode::OK);
    let at = |s: &str| page.find(s).unwrap_or_else(|| panic!("missing {s}"));
    assert!(at("href=\"/app/search\"") < at("href=\"/app/convert\" aria-current=\"page\""));
    assert!(page.contains("src=\"/app/convert/boot.js\"") && page.contains("The text is not redacted."));
    assert!(page.contains("up to 32 MB and 200 pages"), "the page must say the limits of the host");
    assert_eq!((MAX_FILE_BYTES, MAX_PAGES), (32 * 1024 * 1024, 200));
    assert_eq!(get(real(), "/app/convert", false).await.0, StatusCode::UNAUTHORIZED);
    let (_, _, home) = get(real(), "/app/", true).await;
    assert!(home.contains("Convert a file to text"));

    for (path, kind) in [
        ("/app/convert/boot.js", "text/javascript"),
        ("/app/convert/worker-client.js", "text/javascript"),
        ("/app/convert/page-worker.js", "text/javascript"),
        ("/app/convert/convert.js", "text/javascript"),
        ("/app/convert/convert_bg.wasm", "application/wasm"),
    ] {
        let (status, found, _) = get(real(), path, false).await;
        assert!(status == StatusCode::OK && found.starts_with(kind), "{path}: {status} {found}");
        assert_eq!(get(make_staff_state(), path, false).await.0, StatusCode::NOT_FOUND, "{path} without Convert");
    }
    let (status, _, page) = get(make_staff_state(), "/app/convert", true).await;
    assert!(status == StatusCode::OK && page.contains("Convert is not set up on this server.") && !page.contains("href=\"/app/convert\""));
}
