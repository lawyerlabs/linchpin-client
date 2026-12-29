//! Configuration validation tests: table-driven accepted and rejected cases
//! over synthetic `example.invalid` names. Nothing is read from disk and no
//! listener opens; the audited public-bind override is exercised as the
//! `validate` argument the parent's CLI flag supplies.

use linchpin_auth_server::config::{Config, ConfigError, Tls, ValidatedConfig};

// The fixed reason phrases, pinned here so an accidental change to a message
// or to which rule fires fails loudly.
const SERVER_ADDRESS: &str = "server_address is not a canonical HTTPS origin with a DNS hostname";
const RP_ID: &str = "rp_id must be a lowercase registrable DNS name at or under the server hostname";
const ORIGIN_SHAPE: &str = "allowed_origins entries must be canonical HTTPS origins";
const ORIGIN_SET: &str = "allowed_origins must contain exactly the server origin";
const BIND_SHAPE: &str = "bind_address is not a literal IP and port";
const BIND_UNSAFE: &str = "bind_address is a public, wildcard, multicast or link-local address; the audited public-bind override flag is required";
const DATA_DIR: &str = "data_directory must be an absolute path";
const EMAIL_EXECUTABLE: &str = "email_delivery.executable must be an absolute path";

/// The documented example configuration with synthetic names.
fn base_value() -> serde_json::Value {
    serde_json::json!({
        "server_address": "https://auth.example.invalid",
        "rp_id": "example.invalid",
        "allowed_origins": ["https://auth.example.invalid"],
        "tls": "reverse_proxy",
        "bind_address": "127.0.0.1:8080",
        "data_directory": "/var/lib/linchpin-auth-test",
        "email_delivery": { "executable": "/usr/sbin/sendmail" }
    })
}

/// Parses and validates the base document with a field patch applied, using
/// the override flag the parent's CLI flag would carry.
fn run_with(patch: serde_json::Value, public_bind_override: bool) -> Result<ValidatedConfig, ConfigError> {
    let mut value = base_value();
    if let serde_json::Value::Object(fields) = patch {
        for (field, replacement) in fields {
            value[field] = replacement;
        }
    }
    match Config::from_json(&value.to_string()) {
        Err(error) => Err(error),
        Ok(config) => config.validate(public_bind_override),
    }
}

fn run_raw(text: &str, public_bind_override: bool) -> Result<ValidatedConfig, ConfigError> {
    match Config::from_json(text) {
        Err(error) => Err(error),
        Ok(config) => config.validate(public_bind_override),
    }
}

fn expect_invalid(outcome: Result<ValidatedConfig, ConfigError>, phrase: &str) {
    match outcome {
        Err(ConfigError::Invalid(reason)) => assert_eq!(reason, phrase, "wrong rule fired"),
        other => panic!("expected Invalid(\"{phrase}\"), got {other:?}"),
    }
}

fn expect_malformed(outcome: Result<ValidatedConfig, ConfigError>) {
    assert!(matches!(outcome, Err(ConfigError::Malformed(_))), "expected Malformed, got {outcome:?}");
}

#[test]
fn accepts_the_documented_configuration() {
    let ok = run_with(serde_json::json!({}), false).unwrap();
    assert_eq!(ok.config.rp_id, "example.invalid");
    assert_eq!(ok.config.tls, Tls::ReverseProxy);
    assert_eq!(ok.bind.to_string(), "127.0.0.1:8080");
    assert!(!ok.public_bind_override, "loopback needs no override");
    // The override flag on a safe bind changes nothing observable.
    let ok = run_with(serde_json::json!({}), true).unwrap();
    assert!(!ok.public_bind_override);
}

#[test]
fn staff_proxy_needs_the_staff_listener_and_a_known_name() {
    let on = serde_json::json!({"staff_bind_address": "127.0.0.1:8081", "staff_proxy": "tailscale_serve"});
    assert!(run_with(on, false).unwrap().config.staff_proxy.is_some());
    assert!(run_with(serde_json::json!({}), false).unwrap().config.staff_proxy.is_none());
    for patch in
        [serde_json::json!({"staff_proxy": "tailscale_serve"}), serde_json::json!({"staff_bind_address": "127.0.0.1:8081", "staff_proxy": "nginx"})]
    {
        assert!(run_with(patch.clone(), true).is_err(), "accepted {patch}");
    }
}

#[test]
fn staff_listener_is_opt_in_and_requires_distinct_loopback_binds() {
    assert!(run_with(serde_json::json!({}), false).unwrap().staff_bind.is_none());
    let valid = run_with(serde_json::json!({"staff_bind_address": "127.0.0.1:8081"}), false).unwrap();
    assert_eq!(valid.staff_bind.unwrap().to_string(), "127.0.0.1:8081");
    for patch in [
        serde_json::json!({"staff_bind_address": null}),
        serde_json::json!({"staff_bind_address": "localhost:8081"}),
        serde_json::json!({"staff_bind_address": "0.0.0.0:8081"}),
        serde_json::json!({"staff_bind_address": "10.0.0.1:8081"}),
        serde_json::json!({"staff_bind_address": "127.0.0.1:8080"}),
        serde_json::json!({"staff_bind_address": "127.0.0.1:8081", "bind_address": "10.0.0.1:8080"}),
        serde_json::json!({"staff_bind_address": "127.0.0.1:8081", "bind_address": "0.0.0.0:8080"}),
    ] {
        assert!(run_with(patch.clone(), true).is_err(), "accepted {patch}");
    }
}

#[test]
fn private_tls_requires_split_loopback_and_complete_absolute_paths() {
    let paths = serde_json::json!({"certificate": "/synthetic/cert.pem", "ca": "/synthetic/ca.pem", "key": "/synthetic/key.pem"});
    let valid = serde_json::json!({"tls": "private_firm", "staff_bind_address": "127.0.0.1:8081", "private_tls": paths});
    assert!(run_with(valid.clone(), false).is_ok());
    for patch in [
        serde_json::json!({"tls": "private_firm"}),
        serde_json::json!({"tls": "private_firm", "private_tls": paths}),
        serde_json::json!({"tls": "private_firm", "staff_bind_address": "127.0.0.1:8081", "private_tls": {"certificate": "/a", "key": "/b"}}),
        serde_json::json!({"tls": "private_firm", "staff_bind_address": "127.0.0.1:8081", "private_tls": {"certificate": "relative", "ca": "/c", "key": "/b"}}),
        serde_json::json!({"private_tls": paths}),
        serde_json::json!({"tls": "private_firm", "staff_bind_address": "127.0.0.1:8081", "bind_address": "10.0.0.1:8080", "private_tls": paths}),
    ] {
        assert!(run_with(patch.clone(), true).is_err(), "accepted {patch}");
    }
}

#[test]
fn allows_loopback_rfc1918_ula_and_cgnat_binds() {
    let binds = [
        "127.0.0.1:8443",
        "[::1]:8443",
        "10.0.0.15:8080",
        "172.16.5.5:8080",
        "172.31.255.255:8080",
        "192.168.1.10:8080",
        "100.64.0.1:8080",
        "100.127.255.254:8080",
        "[fd00::1]:8080",
        "[fc00::abcd]:8080",
        // An IPv4-mapped IPv6 address takes the inner IPv4 classification.
        "[::ffff:10.0.0.5]:8080",
    ];
    for bind in binds {
        let ok = run_with(serde_json::json!({ "bind_address": bind }), false).unwrap_or_else(|error| panic!("{bind}: {error}"));
        assert!(!ok.public_bind_override, "{bind} needs no override");
        assert_eq!(ok.bind.to_string(), bind);
    }
}

#[test]
fn rejects_unsafe_binds_without_override_and_marks_it_when_applied() {
    let binds = [
        "0.0.0.0:8080",
        "[::]:8080",
        "8.8.8.8:443",
        "169.254.10.10:8080",
        "224.0.0.5:8080",
        "[ff02::1]:8080",
        "[fe80::1]:8080",
        // Just outside the CGNAT range on both sides.
        "100.63.255.255:8080",
        "100.128.0.1:8080",
        "[::ffff:8.8.8.8]:8080",
    ];
    for bind in binds {
        expect_invalid(run_with(serde_json::json!({ "bind_address": bind }), false), BIND_UNSAFE);
        // The audited override admits the bind and is observable for the
        // parent's high-severity audit before the listener opens.
        let ok = run_with(serde_json::json!({ "bind_address": bind }), true).unwrap_or_else(|error| panic!("{bind} with override: {error}"));
        assert!(ok.public_bind_override, "{bind} must report the override");
    }
}

#[test]
fn malformed_binds_fail_even_with_the_override() {
    let binds = ["localhost:8080", "127.0.0.1", "example.invalid:443", "127.0.0.1:not-a-port", ""];
    for bind in binds {
        expect_invalid(run_with(serde_json::json!({ "bind_address": bind }), true), BIND_SHAPE);
    }
}

#[test]
fn server_address_must_be_a_strict_canonical_https_dns_origin() {
    let rejected = [
        "http://auth.example.invalid",
        "https://user@auth.example.invalid",
        "https://user:pw@auth.example.invalid",
        "https://auth.example.invalid/path",
        "https://-auth.example.invalid",
        "https://auth..example.invalid",
        "https://auth_name.example.invalid",
        "https://auth.example.invalid/?q=1",
        "https://auth.example.invalid#frag",
        "https://127.0.0.1",
        "https://[fd00::1]",
        "not a url",
        "https://",
        "",
    ];
    for value in rejected {
        expect_invalid(run_with(serde_json::json!({ "server_address": value }), false), SERVER_ADDRESS);
    }
    // An explicit non-default port is canonical and must be mirrored in the
    // allowed origin; the default port elides.
    let ok = run_with(
        serde_json::json!({
            "server_address": "https://auth.example.invalid:8443",
            "allowed_origins": ["https://auth.example.invalid:8443"]
        }),
        false,
    )
    .unwrap();
    assert_eq!(ok.bind.to_string(), "127.0.0.1:8080");
    for value in [
        "https://auth.example.invalid:443",
        "https://AUTH.EXAMPLE.INVALID",
        "https://auth.example.invalid/",
        "https://auth.example.invalid/a/..",
        " https://auth.example.invalid",
        "https://auth.example.invalid\n",
        "https://auth.ex\tample.invalid",
    ] {
        expect_invalid(run_with(serde_json::json!({ "server_address": value }), false), SERVER_ADDRESS);
        expect_invalid(run_with(serde_json::json!({ "allowed_origins": [value] }), false), ORIGIN_SHAPE);
    }
    assert_eq!(ok.config.allowed_origins[0], url::Url::parse(&ok.config.server_address).unwrap().origin().ascii_serialization());
}

#[test]
fn rp_id_must_be_a_registrable_dns_name_within_the_server_host() {
    let rejected = [
        "auth",
        "1.2.3.4",
        "not.example.invalid",
        "sub.auth.example.invalid",
        "Example.INVALID",
        "example.invalid.",
        "bad_.example.invalid",
        "-hp.example.invalid",
        "example..invalid",
        "1234567890123456789012345678901234567890123456789012345678901234.example.invalid",
    ];
    for value in rejected {
        expect_invalid(run_with(serde_json::json!({ "rp_id": value }), false), RP_ID);
    }
    // Equal to the host, or a label-boundary parent of it.
    run_with(serde_json::json!({ "rp_id": "auth.example.invalid" }), false).unwrap();
    run_with(serde_json::json!({ "rp_id": "example.invalid" }), false).unwrap();
    // ICANN, private, wildcard and exception rules all follow the suffix list.
    for (host, rp_id) in [("sub.co.uk", "co.uk"), ("auth.co.za", "co.za"), ("auth.github.io", "github.io"), ("host.foo.ck", "foo.ck")] {
        expect_invalid(
            run_with(
                serde_json::json!({
                    "server_address": format!("https://{host}"),
                    "allowed_origins": [format!("https://{host}")],
                    "rp_id": rp_id
                }),
                false,
            ),
            RP_ID,
        );
    }
    run_with(
        serde_json::json!({
            "server_address": "https://auth.www.ck",
            "allowed_origins": ["https://auth.www.ck"],
            "rp_id": "www.ck"
        }),
        false,
    )
    .unwrap();
}

#[test]
fn allowed_origins_must_be_exactly_the_server_origin() {
    let wrong_shape = [
        serde_json::json!(["http://auth.example.invalid"]),
        serde_json::json!(["https://user@auth.example.invalid"]),
        serde_json::json!(["https://auth.example.invalid/path"]),
        serde_json::json!(["https://auth.example.invalid/?q=1"]),
        serde_json::json!(["https://auth.example.invalid#f"]),
    ];
    for value in wrong_shape {
        expect_invalid(run_with(serde_json::json!({ "allowed_origins": value }), false), ORIGIN_SHAPE);
    }
    let wrong_set = [
        serde_json::json!([]),
        serde_json::json!(["https://other.example.invalid"]),
        serde_json::json!(["https://auth.example.invalid:8443"]),
        serde_json::json!(["https://auth.example.invalid", "https://auth.example.invalid"]),
    ];
    for value in wrong_set {
        expect_invalid(run_with(serde_json::json!({ "allowed_origins": value }), false), ORIGIN_SET);
    }
    // Exact browser Origin comparison requires canonical input, not a normalized comparison.
    expect_invalid(run_with(serde_json::json!({ "allowed_origins": ["https://AUTH.EXAMPLE.INVALID"] }), false), ORIGIN_SHAPE);
    expect_invalid(run_with(serde_json::json!({ "allowed_origins": ["https://auth.example.invalid:443"] }), false), ORIGIN_SHAPE);
}

#[test]
fn tls_must_be_reverse_proxy() {
    for value in [
        serde_json::json!("none"),
        serde_json::json!("self_signed"),
        serde_json::json!("REVERSE_PROXY"),
        serde_json::json!(""),
        serde_json::json!(123),
    ] {
        expect_malformed(run_with(serde_json::json!({ "tls": value }), false));
    }
}

#[test]
fn the_document_must_match_the_documented_schema_exactly() {
    for text in ["not json", "", "null", "{}", "{\"server_address\":\"https://a.invalid\",\"extra\":true}"] {
        expect_malformed(run_raw(text, false));
    }
    // Unknown fields fail startup, including one that tries to smuggle the
    // CLI-only override and one that looks like provider credentials.
    expect_malformed(run_with(serde_json::json!({ "public_bind_override": true }), false));
    expect_malformed(run_with(serde_json::json!({ "email_delivery": { "executable": "/usr/sbin/sendmail", "smtp_password": "no" } }), false));
    // Every documented field is required.
    for field in ["server_address", "rp_id", "allowed_origins", "tls", "bind_address", "data_directory", "email_delivery"] {
        let mut value = base_value();
        value.as_object_mut().unwrap().remove(field).expect("field present");
        expect_malformed(run_raw(&value.to_string(), false));
    }
}

#[test]
fn state_and_transport_paths_must_be_absolute() {
    expect_invalid(run_with(serde_json::json!({ "data_directory": "relative-auth-data" }), false), DATA_DIR);
    expect_invalid(run_with(serde_json::json!({ "email_delivery": { "executable": "sendmail" } }), false), EMAIL_EXECUTABLE);
    let relative = serde_json::json!({ "smtp": { "host": "smtp.example.invalid", "port": 587, "tls": "starttls",
        "username": "auth", "password_file": "secrets/smtp", "from": "auth@example.invalid" } });
    expect_invalid(run_with(serde_json::json!({ "email_delivery": relative }), false), "mail smtp.password_file must be an absolute path");
}

#[test]
fn email_delivery_accepts_smtp_without_an_inline_password() {
    let smtp = serde_json::json!({ "host": "smtp.example.invalid", "port": 587, "tls": "starttls",
        "username": "auth", "password_file": "/run/secrets/smtp", "from": "auth@example.invalid" });
    // Validation reads no file: the password is read when the service starts.
    assert!(run_with(serde_json::json!({ "email_delivery": { "smtp": smtp.clone() } }), false).is_ok());
    let mut inline = smtp;
    inline["password"] = "no".into();
    expect_malformed(run_with(serde_json::json!({ "email_delivery": { "smtp": inline } }), false));
}

#[test]
fn validation_follows_the_draft_field_order() {
    expect_invalid(
        run_with(serde_json::json!({ "server_address": "http://auth.example.invalid", "bind_address": "8.8.8.8:1" }), false),
        SERVER_ADDRESS,
    );
    expect_invalid(run_with(serde_json::json!({ "rp_id": "auth", "bind_address": "8.8.8.8:1" }), false), RP_ID);
}

#[test]
fn error_messages_never_echo_operator_input() {
    let secret = "secret-token-7f3a";
    let error = run_with(serde_json::json!({ "server_address": format!("https://{secret}.example.invalid/path") }), false).unwrap_err();
    assert!(!error.to_string().contains(secret), "Display echoed operator input");
    let malformed = Config::from_json(&format!("{{\"x\": \"{secret}\"}}")).unwrap_err();
    assert!(!malformed.to_string().contains(secret), "Display echoed operator input");
}

#[test]
fn email_can_be_turned_off_only_with_the_exact_word() {
    assert!(run_with(serde_json::json!({ "email_delivery": "disabled" }), false).is_ok());
    // An omitted field is covered with the other required fields; a value that
    // could come from a mistake must not turn mail off.
    for value in [serde_json::json!(null), serde_json::json!(false), serde_json::json!(""), serde_json::json!("off"), serde_json::json!({})] {
        expect_malformed(run_with(serde_json::json!({ "email_delivery": value }), false));
    }
}

#[test]
fn mail_file_replaces_email_delivery_and_never_joins_it() {
    let mut value = base_value();
    value.as_object_mut().unwrap().remove("email_delivery");
    value["mail_file"] = "/var/lib/linchpin/mail/mail.json".into();
    // Validation reads no file: the setting is read when the service starts.
    assert!(run_raw(&value.to_string(), false).is_ok());
    value["email_delivery"] = "disabled".into();
    expect_invalid(run_raw(&value.to_string(), false), "set email_delivery or mail_file, not both");
    expect_malformed(run_with(serde_json::json!({ "mail_file": null }), false));
}
