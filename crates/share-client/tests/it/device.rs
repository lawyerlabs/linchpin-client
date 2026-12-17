//! Enrolment, status, refresh and forgetting the device.

use super::*;

#[test]
fn a_device_enrols_once_lists_and_forgets() {
    let server = Server::start();
    let client = server.client("device.json");
    assert_eq!(client.status().unwrap(), DeviceStatus::NotEnrolled);
    assert!(matches!(client.list(), Err(ClientError::NotEnrolled)));

    let status = client.enrol(&server.url, &server.code(), "Test laptop").unwrap();
    assert!(enrolled(&status));
    assert_eq!(client.status().unwrap(), status, "status reads the stored device");
    assert!(client.list().unwrap().shares.is_empty());
    let unknown = "A".repeat(26);
    assert!(client.delete(&unknown).is_err(), "deleting a share that is not the sender's fails");
    assert!(matches!(client.delete("not an id"), Err(ClientError::InvalidInput)));

    assert!(matches!(client.enrol(&server.url, &server.code(), "Test laptop"), Err(ClientError::AlreadyEnrolled)));
    client.forget_device().unwrap();
    assert_eq!(client.status().unwrap(), DeviceStatus::NotEnrolled);
    assert!(matches!(client.list(), Err(ClientError::NotEnrolled)));
}

#[test]
fn a_used_or_wrong_code_is_refused_and_stores_nothing() {
    let server = Server::start();
    let code = server.code();
    server.client("a.json").enrol(&server.url, &code, "First").unwrap();
    let second = server.client("b.json");
    assert!(second.enrol(&server.url, &code, "Second").is_err(), "a code works once");
    assert!(second.enrol(&server.url, "not-a-real-code", "Second").is_err());
    assert_eq!(second.status().unwrap(), DeviceStatus::NotEnrolled);
}

#[test]
fn an_expiring_access_token_is_refreshed_and_the_device_keeps_working() {
    let server = Server::start();
    let client = server.client("device.json");
    client.enrol(&server.url, &server.code(), "Test laptop").unwrap();
    let before = std::fs::read(server.dir.path().join("device.json")).unwrap();

    // Past the access token's life, but well inside the refresh token's.
    server.advance(20 * 60);
    assert!(client.list().is_ok());
    let after = std::fs::read(server.dir.path().join("device.json")).unwrap();
    assert_ne!(before, after, "the refresh stored a new token pair");

    // A second client on the same file uses the stored pair; nothing is spent twice.
    let other = server.client("device.json");
    server.advance(20 * 60);
    for _ in 0..3 {
        assert!(other.list().is_ok());
        assert!(client.list().is_ok());
    }
    assert!(server.store.devices(None).unwrap().iter().all(|d| d.revoked_at.is_none()), "no refresh token was reused");
}

#[test]
fn a_revoked_device_is_told_so() {
    let server = Server::start();
    let client = server.client("device.json");
    client.enrol(&server.url, &server.code(), "Test laptop").unwrap();
    let device = server.store.devices(None).unwrap().remove(0);
    server.store.revoke_device(&device.id).unwrap();
    assert_eq!(service_code(client.list()), Some(ErrorCode::DeviceRevoked));
}

#[test]
fn a_plain_http_server_that_is_not_loopback_is_refused() {
    let server = Server::start();
    let client = server.client("device.json");
    assert!(matches!(client.enrol("http://share.example.test", &server.code(), "Test laptop"), Err(ClientError::InvalidServer)));
    assert_eq!(client.status().unwrap(), DeviceStatus::NotEnrolled);
}
