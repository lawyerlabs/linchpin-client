//! Address rules and error mapping. Synthetic values only.

use linchpin_auth_client::{Error, Server, map_status};

#[test]
fn server_address_must_be_plain_https() {
    assert!(Server::parse("https://auth.example.test").is_ok());
    assert_eq!(Server::parse("https://auth.example.test/base").err(), Some(Error::InvalidServer));
    for bad in [
        "http://auth.example.test",
        "https://u:p@auth.example.test",
        "https://auth.example.test/?q=1",
        "https://auth.example.test/#f",
        "auth.example.test",
    ] {
        assert_eq!(Server::parse(bad).err(), Some(Error::InvalidServer), "{bad}");
    }
}

#[test]
fn error_bodies_map_to_distinct_states() {
    let cases = [
        ("rejected", Error::Rejected),
        ("invalid_request", Error::Rejected),
        ("account_disabled", Error::AccountDisabled),
        ("device_revoked", Error::DeviceRevoked),
        ("expired", Error::Expired),
        ("unavailable", Error::Unavailable),
        ("rate_limited", Error::Unavailable),
    ];
    for (code, want) in cases {
        assert_eq!(map_status(400, format!("{{\"error\":\"{code}\"}}").as_bytes()), want);
    }
    assert_eq!(map_status(403, br#"{"error":"not_permitted"}"#), Error::Denied);
    assert_eq!(map_status(429, br#"{"error":"rate_limited"}"#), Error::Unavailable, "429 rate_limited must map to Unavailable");
    assert_eq!(map_status(302, b""), Error::Protocol, "redirects are never followed");
    assert_eq!(map_status(503, b"<html>"), Error::Unavailable);
}
