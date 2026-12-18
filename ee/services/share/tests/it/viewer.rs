//! The viewer page and its module files (spec §6.4, §10.1, §10.2): the page contract with the
//! wasm module, the static routes behind the public guard, and what a build without the module
//! serves instead. All data is synthetic.

use super::*;
use linchpin_share_server::http::{VIEWER_BOOT_JS, VIEWER_MODULE_JS, VIEWER_MODULE_WASM, VIEWER_STYLE_CSS};
use linchpin_share_server::viewer::ViewerFiles;

/// Synthetic viewer module files, as the viewer build would leave them.
fn viewer_files() -> ViewerFiles {
    ViewerFiles { js: "export default function init() {}\n".into(), wasm: b"\0asm\x01\x00\x00\x00module".as_slice().into() }
}

fn harness_viewer() -> Harness {
    let files = viewer_files();
    harness_net(Limits::default(), Network { trusted_proxies: Vec::new(), viewer: Some(Arc::new(files)) })
}

/// The loader text of spec §10.2 (G1), exactly as the page's script expects it.
const BOOT: &str = "// Loader for the wasm-bindgen module, equivalent to the one Trunk generates (spec §10.2, G1).\n\
                    import init from \"/assets/viewer.js\";\n\
                    init({ module_or_path: \"/assets/viewer_bg.wasm\" });\n";

/// Every element id the wasm module of step 5b depends on.
const IDS: [&str; 14] = [
    "viewer",
    "needs-js",
    "start",
    "record-notice",
    "open",
    "password-area",
    "password",
    "password-submit",
    "status",
    "message",
    "message-heading",
    "note",
    "files-heading",
    "files",
];

#[tokio::test]
async fn the_page_carries_the_module_contract_and_no_inline_code() {
    let h = harness_viewer();
    let s = Sample::small();
    let page = call(&h.app, "GET", &route::viewer(&s.id), &[], Vec::new()).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(page.headers["content-type"], "text/html; charset=utf-8");
    let body = String::from_utf8_lossy(&page.body).into_owned();
    for id in IDS {
        assert!(body.contains(&format!("id=\"{id}\"")), "missing id {id}");
    }
    assert!(body.contains(r#"<script type="module" src="/assets/boot.js"></script>"#), "the module script");
    assert_eq!(body.matches("<script").count(), 1, "one script tag only");
    assert!(!body.contains("<script>"), "no inline script");
    assert!(!body.contains("style="), "no inline style");
    assert!(!body.contains("onclick"), "no event handler attribute");
    assert!(!page.headers["content-security-policy"].to_str().unwrap_or_default().contains("unsafe-inline"));
}

#[tokio::test]
async fn the_module_routes_serve_the_loaded_files() {
    let h = harness_viewer();
    let files = viewer_files();
    let cases: Vec<(&str, &str, Vec<u8>)> = vec![
        (VIEWER_BOOT_JS, "text/javascript; charset=utf-8", BOOT.as_bytes().to_vec()),
        (VIEWER_MODULE_JS, "text/javascript; charset=utf-8", files.js.to_vec()),
        (VIEWER_MODULE_WASM, "application/wasm", files.wasm.to_vec()),
    ];
    for (path, kind, bytes) in cases {
        let res = call(&h.app, "GET", path, &[], Vec::new()).await;
        assert_eq!(res.status, StatusCode::OK, "{path}");
        assert_eq!(res.headers["content-type"], kind, "{path}");
        assert_eq!(res.body, bytes, "{path}");
    }
    let css = String::from_utf8_lossy(&call(&h.app, "GET", VIEWER_STYLE_CSS, &[], Vec::new()).await.body).into_owned();
    assert!(css.contains("#note { white-space: pre-wrap; overflow-wrap: anywhere; }"), "{css}");
    assert!(css.contains("[hidden] { display: none !important; }"), "{css}");
    assert!(css.contains("prefers-color-scheme: dark"), "{css}");
}

#[tokio::test]
async fn viewer_stylesheet_compiles_shared_browser_tokens() {
    let h = harness_viewer();
    let res = call(&h.app, "GET", VIEWER_STYLE_CSS, &[], Vec::new()).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.headers["content-type"], "text/css; charset=utf-8");
    let css = String::from_utf8(res.body).unwrap();
    let expected_prefix = concat!(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../assets/browser-tokens.css")), "\n");
    assert!(css.starts_with(expected_prefix), "got {:?} expected {:?}", &css[..80.min(css.len())], &expected_prefix[..80.min(expected_prefix.len())]);
    for role in ["--text-normal:", "--surface-background:", "--line-focus:", "--size-control-md:", "--type-family:"] {
        assert!(css.contains(role), "missing shared role {role}");
    }
    assert!(css.contains("prefers-color-scheme: dark"));
    assert!(css.contains("var(--surface-background)") && css.contains("var(--line-focus)"));
    assert!(css.contains("var(--type-family)") && css.contains("var(--radius-control)"));
    for copy in ["--bg:", "--text:", "--muted:", "--border:", "font-family: system-ui"] {
        assert!(!css.contains(copy), "independent viewer role {copy} must not be copied");
    }
    assert!(css.contains("#note { white-space: pre-wrap; overflow-wrap: anywhere; }"));
    assert!(css.contains("[hidden] { display: none !important; }"));
}

#[tokio::test]
async fn without_the_module_the_module_files_are_404_and_the_page_says_so() {
    let h = harness();
    let s = Sample::small();
    for path in [VIEWER_MODULE_JS, VIEWER_MODULE_WASM] {
        assert_eq!(call(&h.app, "GET", path, &[], Vec::new()).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    // The loader and the stylesheet are constants of the page and still serve.
    assert_eq!(call(&h.app, "GET", VIEWER_BOOT_JS, &[], Vec::new()).await.status, StatusCode::OK);
    assert_eq!(call(&h.app, "GET", VIEWER_STYLE_CSS, &[], Vec::new()).await.status, StatusCode::OK);
    let page = call(&h.app, "GET", &route::viewer(&s.id), &[], Vec::new()).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&page.body).contains("not installed"), "the placeholder page says the viewer is missing");
}
