//! Start-up rules.

use linchpin_share_server::config::{check_public_url, parse_args};

#[test]
fn the_public_url_must_be_https_except_for_a_literal_loopback_address() {
    for ok in ["https://share.example.test", "https://share.example.test:8443/", "http://127.0.0.1:8080", "http://[::1]:8080", "http://127.1.2.3"] {
        assert!(check_public_url(ok).is_ok(), "{ok}");
    }
    for bad in [
        "http://share.example.test",
        "http://localhost:8080",
        "http://10.0.0.5",
        "http://0.0.0.0",
        "ftp://share.example.test",
        "share.example.test",
        "https://",
        "https://user:pw@share.example.test",
        "https://share.example.test/path",
        "https://share.example.test/?x=1",
        "http://127.0.0.1.example.test",
        "",
    ] {
        assert!(check_public_url(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_server_refuses_to_start_without_an_https_public_url() {
    let args = |url: &str| {
        ["serve", "--db", "d.sqlite", "--blobs", "blobs", "--listen", "127.0.0.1:0", "--viewer-dir", "viewer", "--public-url", url].map(String::from)
    };
    assert!(parse_args(args("https://share.example.test")).is_ok());
    assert!(parse_args(args("http://share.example.test")).is_err());
    let missing = ["serve", "--db", "d.sqlite", "--blobs", "blobs", "--listen", "127.0.0.1:0", "--viewer-dir", "viewer"].map(String::from);
    assert!(parse_args(missing).is_err(), "--public-url is required");
    assert!(parse_args(["--db".to_string()]).is_err(), "the subcommand is required");
}

#[test]
fn serve_requires_a_viewer_directory() {
    let args = |extra: &[&str]| {
        let base = ["serve", "--db", "d.sqlite", "--blobs", "blobs", "--listen", "127.0.0.1:0", "--public-url", "https://share.example.test"];
        base.iter().chain(extra.iter()).map(|s| s.to_string()).collect::<Vec<_>>()
    };
    assert!(parse_args(args(&["--viewer-dir", "viewer"])).is_ok());
    assert!(parse_args(args(&[])).is_err(), "--viewer-dir is required");
    assert!(parse_args(args(&["--viewer-dir"])).is_err(), "--viewer-dir needs a value");
}

#[test]
fn trusted_proxies_must_be_addresses_or_blocks() {
    let args = |proxy: &str| {
        [
            "serve",
            "--db",
            "d.sqlite",
            "--blobs",
            "blobs",
            "--listen",
            "127.0.0.1:0",
            "--viewer-dir",
            "viewer",
            "--public-url",
            "https://share.example.test",
            "--trusted-proxy",
            proxy,
        ]
        .map(String::from)
    };
    for ok in ["10.0.0.1", "10.0.0.0/8", "2001:db8::/48"] {
        assert_eq!(parse_args(args(ok)).map(|c| c.trusted_proxies.len()), Ok(1), "{ok}");
    }
    for bad in ["10.0.0.0/33", "proxy.example.test", "10.0.0.0/"] {
        assert!(parse_args(args(bad)).is_err(), "{bad}");
    }
}
