//! Server-side member administration for the staff browser PWA (#381).
//! `linchpin-app` holds the `linchpin:app:session` service credential and passes the
//! administrator's live browser session token on every call; Auth re-checks that session
//! as an active administrator inside each operation, so the credential alone grants nothing.

use crate::{
    Error, Result, Secret,
    secret::is_hex64,
    session_bridge::is_user_id,
    transport::{Server, Transport, Trust},
};
use serde::de::IgnoredAny;
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub is_admin: bool,
    pub active: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberDevice {
    pub id: String,
    pub name: String,
    pub created_at: i64,
}

/// A live link letting `caller_id` act on the owner's resources.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberLink {
    pub caller_id: String,
    pub display_name: String,
    pub email: String,
    pub created_at: i64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Members {
    members: Vec<Member>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Devices {
    devices: Vec<MemberDevice>,
}

/// A live passkey of one member. Only the id, relying party and creation time are shown.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberPasskey {
    pub id: String,
    pub rp_id: String,
    pub created_at: i64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Passkeys {
    passkeys: Vec<MemberPasskey>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    strict_new_device: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Links {
    links: Vec<MemberLink>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Added {
    id: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Recovery {
    code: Secret,
}

/// A stateless, thread-safe client for `POST /internal/v1/members/*`. Create once at startup.
/// Callers own the session token and drop it after the call; it is zeroed on drop.
/// Errors: `Denied` (not an active administrator), `Rejected` (bad service credential or
/// request), `NotFound`, `LastActiveAdmin`, `Conflict(reason)`, `Unreachable`/`Unavailable`,
/// and `Protocol` for any reply that fails validation.
pub struct MembersClient {
    transport: Transport,
    credential: Secret,
}

impl MembersClient {
    /// Construct from a validated Auth server URL, TLS trust and the service credential
    /// bound to `linchpin:app:session`. Replies carry no installation id, so none is compared.
    pub fn new(server: Server, trust: &Trust, credential: Secret) -> Result<Self> {
        Ok(Self { transport: Transport::new(server, trust)?, credential })
    }

    pub fn list(&self, session_token: &Secret) -> Result<Vec<Member>> {
        let reply: Members = self.call("list", session_token, &json!({}))?;
        reply.members.iter().all(valid_member).then_some(reply.members).ok_or(Error::Protocol)
    }

    /// Creates an active member and returns the new user id.
    pub fn add(&self, session_token: &Secret, email: &str, display_name: &str, is_admin: bool) -> Result<String> {
        let reply: Added = self.call("add", session_token, &json!({ "email": email, "display_name": display_name, "is_admin": is_admin }))?;
        is_user_id(&reply.id).then_some(reply.id).ok_or(Error::Protocol)
    }

    pub fn set_active(&self, session_token: &Secret, user_id: &str, active: bool) -> Result<()> {
        self.done("set-active", session_token, &json!({ "user_id": user_id, "active": active }))
    }

    pub fn set_admin(&self, session_token: &Secret, user_id: &str, is_admin: bool) -> Result<()> {
        self.done("set-admin", session_token, &json!({ "user_id": user_id, "is_admin": is_admin }))
    }

    pub fn devices(&self, session_token: &Secret, user_id: &str) -> Result<Vec<MemberDevice>> {
        let reply: Devices = self.call("devices", session_token, &json!({ "user_id": user_id }))?;
        reply.devices.iter().all(valid_device).then_some(reply.devices).ok_or(Error::Protocol)
    }

    pub fn revoke_device(&self, session_token: &Secret, device_id: &str) -> Result<()> {
        self.done("revoke-device", session_token, &json!({ "device_id": device_id }))
    }

    /// Grants a one-time recovery code for the member. Show it once; never log it.
    pub fn recovery(&self, session_token: &Secret, user_id: &str) -> Result<Secret> {
        let reply: Recovery = self.call("recovery", session_token, &json!({ "user_id": user_id }))?;
        is_hex64(reply.code.expose()).then_some(reply.code).ok_or(Error::Protocol)
    }

    pub fn passkeys(&self, session_token: &Secret, user_id: &str) -> Result<Vec<MemberPasskey>> {
        let reply: Passkeys = self.call("passkeys", session_token, &json!({ "user_id": user_id }))?;
        reply.passkeys.iter().all(valid_passkey).then_some(reply.passkeys).ok_or(Error::Protocol)
    }

    pub fn remove_passkey(&self, session_token: &Secret, passkey_id: &str) -> Result<()> {
        self.done("passkeys/remove", session_token, &json!({ "passkey_id": passkey_id }))
    }

    /// Whether the strict new-device policy is on for the firm.
    pub fn strict_new_device(&self, session_token: &Secret) -> Result<bool> {
        let reply: Policy = self.call("policy", session_token, &json!({}))?;
        Ok(reply.strict_new_device)
    }

    pub fn set_strict_new_device(&self, session_token: &Secret, enabled: bool) -> Result<()> {
        self.done("policy/set", session_token, &json!({ "enabled": enabled }))
    }

    pub fn links(&self, session_token: &Secret, owner_id: &str) -> Result<Vec<MemberLink>> {
        let reply: Links = self.call("links", session_token, &json!({ "owner_id": owner_id }))?;
        reply.links.iter().all(valid_link).then_some(reply.links).ok_or(Error::Protocol)
    }

    pub fn grant_link(&self, session_token: &Secret, caller_id: &str, owner_id: &str) -> Result<()> {
        self.done("links/grant", session_token, &json!({ "caller_id": caller_id, "owner_id": owner_id }))
    }

    pub fn revoke_link(&self, session_token: &Secret, caller_id: &str, owner_id: &str) -> Result<()> {
        self.done("links/revoke", session_token, &json!({ "caller_id": caller_id, "owner_id": owner_id }))
    }

    /// Draft links (product "draft"); the Sign methods above omit `product`
    /// and the server defaults to Sign.
    pub fn draft_links(&self, session_token: &Secret, owner_id: &str) -> Result<Vec<MemberLink>> {
        let reply: Links = self.call("links", session_token, &json!({ "owner_id": owner_id, "product": "draft" }))?;
        reply.links.iter().all(valid_link).then_some(reply.links).ok_or(Error::Protocol)
    }
    /// Grants a Draft link. The caller must have shown the administrator the
    /// all-client-files warning (a Draft link opens ALL of the owner's client
    /// files, not by matter) before confirming; this sends that acknowledgement.
    pub fn grant_draft_link(&self, session_token: &Secret, caller_id: &str, owner_id: &str) -> Result<()> {
        self.done(
            "links/grant",
            session_token,
            &json!({ "caller_id": caller_id, "owner_id": owner_id, "product": "draft", "acknowledged": "all_client_files" }),
        )
    }
    pub fn revoke_draft_link(&self, session_token: &Secret, caller_id: &str, owner_id: &str) -> Result<()> {
        self.done("links/revoke", session_token, &json!({ "caller_id": caller_id, "owner_id": owner_id, "product": "draft" }))
    }

    fn call<T: serde::de::DeserializeOwned>(&self, operation: &str, session_token: &Secret, fields: &serde_json::Value) -> Result<T> {
        self.transport.members(&self.credential, operation, session_token, fields)?.ok_or(Error::Protocol)
    }

    /// For operations whose success is an empty 204; a body is a protocol error.
    fn done(&self, operation: &str, session_token: &Secret, fields: &serde_json::Value) -> Result<()> {
        match self.transport.members::<IgnoredAny>(&self.credential, operation, session_token, fields)? {
            None => Ok(()),
            Some(_) => Err(Error::Protocol),
        }
    }
}

fn text_ok(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn email_ok(value: &str) -> bool {
    value.len() <= 254
        && value.is_ascii()
        && !value.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        && value.split_once('@').is_some_and(|(local, domain)| !local.is_empty() && !domain.is_empty())
}

fn valid_member(m: &Member) -> bool {
    is_user_id(&m.id) && email_ok(&m.email) && text_ok(&m.display_name, 128) && m.created_at >= 0
}

fn valid_device(d: &MemberDevice) -> bool {
    is_user_id(&d.id) && text_ok(&d.name, 128) && d.created_at >= 0
}

fn valid_passkey(p: &MemberPasskey) -> bool {
    !p.id.is_empty() && p.id.len() <= 512 && text_ok(&p.rp_id, 253) && p.created_at >= 0
}

fn valid_link(l: &MemberLink) -> bool {
    is_user_id(&l.caller_id) && email_ok(&l.email) && text_ok(&l.display_name, 128) && l.created_at >= 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::map_status;

    fn member(id: &str, email: &str) -> serde_json::Value {
        json!({"id": id, "email": email, "display_name": "Synthetic", "is_admin": true, "active": true, "created_at": 1})
    }

    fn parse(value: serde_json::Value) -> Result<Vec<Member>> {
        let reply: Members = serde_json::from_value(value).map_err(|_| Error::Protocol)?;
        reply.members.iter().all(valid_member).then_some(reply.members).ok_or(Error::Protocol)
    }

    #[test]
    fn a_well_formed_member_list_parses() {
        let list = parse(json!({"members": [member(&"a".repeat(32), "ada@example.invalid")]})).unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].is_admin && list[0].active);
    }

    #[test]
    fn malformed_replies_are_protocol_errors() {
        let id = "a".repeat(32);
        for bad in [
            json!({"members": [member("short", "ada@example.invalid")]}),
            json!({"members": [member(&id, "ada@example.invalid\r\nBcc:x")]}),
            json!({"members": [member(&id, "no-at-sign")]}),
            json!({"members": [], "extra": 1}),
            json!({"members": [{"id": id}]}),
        ] {
            assert_eq!(parse(bad).unwrap_err(), Error::Protocol);
        }
        assert!(is_hex64(&"0".repeat(64)) && !is_hex64("short") && !is_hex64(&"G".repeat(64)));
    }

    #[test]
    fn a_passkey_list_with_an_out_of_range_field_is_a_protocol_error() {
        let ok = MemberPasskey { id: "cred".into(), rp_id: "example.invalid".into(), created_at: 1 };
        assert!(valid_passkey(&ok));
        assert!(!valid_passkey(&MemberPasskey { created_at: -1, ..ok.clone() }));
        assert!(!valid_passkey(&MemberPasskey { id: String::new(), ..ok.clone() }));
        assert!(!valid_passkey(&MemberPasskey { rp_id: "bad\nid".into(), ..ok }));
    }

    #[test]
    fn draft_link_public_methods_send_product_and_acknowledgement() {
        for operation in ["links/grant", "links/revoke", "links"] {
            let (transport, listener) = crate::transport::tests::loopback();
            let client = MembersClient { transport, credential: Secret::new("a".repeat(64)) };
            let status = if operation == "links" { 200 } else { 204 };
            let server = crate::transport::tests::respond(listener, status, move |_| {
                if operation == "links" { json!({"links": []}).to_string() } else { String::new() }
            });
            let session = Secret::new("b".repeat(64));
            let caller = "c".repeat(32);
            let owner = "d".repeat(32);
            match operation {
                "links/grant" => client.grant_draft_link(&session, &caller, &owner).unwrap(),
                "links/revoke" => client.revoke_draft_link(&session, &caller, &owner).unwrap(),
                _ => assert!(client.draft_links(&session, &owner).unwrap().is_empty()),
            }
            let (head, body) = server.join().unwrap();
            assert!(head.starts_with(&format!("POST /internal/v1/members/{operation} ")));
            assert!(head.to_ascii_lowercase().contains(&format!("authorization: bearer {}", "a".repeat(64))));
            let mut expected = json!({"session_token": session.expose(), "owner_id": owner, "product": "draft"});
            if operation != "links" {
                expected["caller_id"] = json!(caller);
            }
            if operation == "links/grant" {
                expected["acknowledged"] = json!("all_client_files");
            }
            assert_eq!(body, expected);
        }
    }

    #[test]
    fn draft_link_limit_is_preserved_by_the_public_client() {
        let (transport, listener) = crate::transport::tests::loopback();
        let client = MembersClient { transport, credential: Secret::new("a".repeat(64)) };
        let server = crate::transport::tests::respond(listener, 409, |_| json!({"error": "draft_link_limit_reached"}).to_string());
        assert_eq!(
            client.grant_draft_link(&Secret::new("b".repeat(64)), &"c".repeat(32), &"d".repeat(32)),
            Err(Error::Conflict("draft_link_limit_reached"))
        );
        server.join().unwrap();
    }

    #[test]
    fn conflicts_and_lookups_map_to_specific_errors() {
        assert_eq!(map_status(409, br#"{"error":"last_active_admin"}"#), Error::LastActiveAdmin);
        assert_eq!(map_status(409, br#"{"error":"email_in_use"}"#), Error::Conflict("email_in_use"));
        assert_eq!(map_status(409, br#"{"error":"staff_limit_reached"}"#), Error::Conflict("staff_limit_reached"));
        assert_eq!(map_status(409, br#"{"error":"draft_link_limit_reached"}"#), Error::Conflict("draft_link_limit_reached"));
        assert_eq!(map_status(400, br#"{"error":"draft_link_limit_reached"}"#), Error::Protocol);
        assert_eq!(map_status(409, br#"{"error":"recovery_not_ready"}"#), Error::Conflict("recovery_not_ready"));
        assert_eq!(map_status(404, br#"{"error":"not_found"}"#), Error::NotFound);
        assert_eq!(map_status(403, br#"{"error":"not_permitted"}"#), Error::Denied);
        assert_eq!(map_status(401, br#"{"error":"rejected"}"#), Error::Rejected);
        assert_eq!(map_status(200, br#"{"error":"last_active_admin"}"#), Error::Protocol, "the status must match the code");
    }
}
