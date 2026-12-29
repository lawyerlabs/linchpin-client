//! Passkeys (#185, plan D5/D6): registration from an authenticated session,
//! discoverable (username-less) sign-in, removal and the single-use
//! administrator recovery authorization.
//!
//! Every mutation is one SQLite `IMMEDIATE` transaction. Library ceremony state
//! is persisted server-side only (`danger-allow-state-serialisation`) for at
//! most five minutes, is one-use and is never sent to a browser. Registration
//! requires a live, active session; sign-in begins without any user identifier
//! and always returns the same shape, so starting a ceremony discloses nothing
//! about membership. The member is established only from the credential the
//! authenticator returns. Exact RP ID and HTTPS origin are enforced by the
//! stored ceremony and the configured library instance; the HTTP layer also
//! requires its own exact-Origin and CSRF checks.

use super::Store;
use super::challenge::{
    Session, authorize_session_tx, consume_peer_issuance, create_session, hmac_tag, hmac_verify, lookup_and_slide_session, sha256_hex,
};
use super::membership::{ActorProof, authorize_admin_proof};
use crate::error::AuthError;
use crate::ids;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::net::IpAddr;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey, PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential, Uuid, Webauthn,
};
use webauthn_rs_proto::ResidentKeyRequirement;
use zeroize::Zeroizing;

/// A started ceremony. `csrf_token` is present only for sign-in, where it is
/// the browser-bound value set in the pre-auth cookie; registration is bound
/// to the authenticated session instead.
#[derive(Debug, Clone)]
pub struct StartedCeremony {
    pub ceremony_id: String,
    pub csrf_token: Option<String>,
    /// The library challenge options as JSON, for the browser only.
    pub options: String,
}

/// A stored passkey, safe for the account and administrator pages: no raw
/// credential bytes or library state.
#[derive(Debug, Clone)]
pub struct PasskeyRecord {
    pub id: String,
    pub user_id: String,
    pub rp_id: String,
    pub created_at: i64,
}

/// Ceremony state lifetime (plan: five minutes).
pub(crate) const CEREMONY_TTL: i64 = 300;

/// Administrator recovery authorization lifetime (plan D2/D6).
pub(crate) const RECOVERY_TTL: i64 = 900;

/// Expired ceremony state is purgeable after 24 hours (plan D3).
const RETENTION: i64 = 86_400;

/// The one fixed outcome for every rejected ceremony: unknown, expired,
/// replayed, wrong binding, wrong RP/origin, removed or disabled.
const PASSKEY_AUDIT_REJECTED: &str = "passkey_rejected";

impl Store {
    /// Starts passkey registration for the authenticated member behind `token`.
    /// The credential is requested as a discoverable resident key so later
    /// sign-in can find it without an account identifier.
    pub fn start_passkey_registration(&mut self, webauthn: &Webauthn, token: &str, csrf: &str) -> Result<StartedCeremony, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (user_id, _admin) = authorize_session_tx(&tx, &key, token, csrf, now)?;
        let session_hash = sha256_hex(token.as_bytes());
        let owner = CeremonyOwner { user_id: &user_id, purpose: b"ceremony-session", binding: &session_hash, bootstrap_link: None };
        let (ceremony_id, options) = insert_registration(&tx, &key, webauthn, &owner, now)?;
        tx.commit()?;
        Ok(StartedCeremony { ceremony_id, csrf_token: None, options })
    }

    /// Completes registration: the ceremony must belong to this live session,
    /// be unexpired and unconsumed. The credential is bound to the member and
    /// the RP ID, the `ever_registered_passkey` marker is set on first success
    /// (regardless of the firm policy), and a replay or a credential already
    /// held by anyone fails as the one generic outcome.
    pub fn finish_passkey_registration(
        &mut self,
        webauthn: &Webauthn,
        current_rp_id: &str,
        token: &str,
        csrf: &str,
        ceremony_id: &str,
        response: &str,
    ) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (user_id, _admin) = authorize_session_tx(&tx, &key, token, csrf, now)?;
        let row: Option<(Option<String>, String, Vec<u8>, String, String, i64, bool)> = tx
            .query_row(
                "SELECT user_id, kind, binding_hash, rp_id, origin, expires_at, consumed FROM passkey_ceremonies WHERE id = ?1",
                params![ceremony_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get::<_, i64>(6)? != 0)),
            )
            .optional()?;
        let Some((owner, kind, binding, rp_id, origin, expires_at, consumed)) = row else { return Err(AuthError::PasskeyRejected) };
        if kind != "registration"
            || owner.as_deref() != Some(user_id.as_str())
            || consumed
            || now >= expires_at
            || rp_id != current_rp_id
            || origin != configured_origin(webauthn)?
        {
            return Err(AuthError::PasskeyRejected);
        }
        // A wrong session binding is not a guess: reject without spending the
        // ceremony, so the legitimate browser can retry.
        if !hmac_verify(&key, b"ceremony-session", ceremony_id, &sha256_hex(token.as_bytes()), &binding)? {
            return Err(AuthError::PasskeyRejected);
        }
        let consumed =
            tx.execute("UPDATE passkey_ceremonies SET consumed = 1 WHERE id = ?1 AND consumed = 0 AND expires_at > ?2", params![ceremony_id, now])?;
        if consumed != 1 {
            return Err(AuthError::PasskeyRejected);
        }
        // From here the ceremony is spent whatever the outcome.
        if !register_credential(&tx, webauthn, &rp_id, &user_id, ceremony_id, response, now)? {
            return reject_ceremony(tx, now, Some(&user_id));
        }
        tx.commit()?;
        Ok(())
    }

    /// Starts a discoverable passkey sign-in. No user identifier is accepted or
    /// returned, so unknown, disabled and member initiation are identical and
    /// the browser chooses any credential bound to this RP ID.
    pub fn start_passkey_login(&mut self, webauthn: &Webauthn, peer: IpAddr) -> Result<StartedCeremony, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let (mut options, state) = webauthn.start_discoverable_authentication().map_err(|_| AuthError::PasskeyRejected)?;
        // This is a button-driven sign-in, not conditional autofill; the
        // browser script ignores the field either way.
        options.mediation = None;
        let rp_id = options.public_key.rp_id.clone();
        let origin = configured_origin(webauthn)?;
        let ceremony_id = ids::random_id()?;
        let csrf_token = ids::random_token()?;
        let binding = hmac_tag(&key, b"ceremony", &ceremony_id, &csrf_token)?;
        let state = serde_json::to_string(&state).map_err(|_| AuthError::Crypto("cannot persist the ceremony state"))?;
        let options = serde_json::to_string(&options).map_err(|_| AuthError::Crypto("cannot encode the sign-in options"))?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_peer_issuance(&tx, &key, peer, now)? {
            tx.commit()?;
            return Err(AuthError::RateLimited);
        }
        Self::purge_ceremonies(&tx, now)?;
        tx.execute(
            "INSERT INTO passkey_ceremonies \
             (id, firm_id, user_id, kind, binding_hash, state, rp_id, origin, expires_at, consumed, created_at) \
             VALUES (?1, 'firm', NULL, 'authentication', ?2, ?3, ?4, ?5, ?6, 0, ?7)",
            params![ceremony_id, binding, state, rp_id, origin, now + CEREMONY_TTL, now],
        )?;
        tx.commit()?;
        Ok(StartedCeremony { ceremony_id, csrf_token: Some(csrf_token), options })
    }

    /// Completes a discoverable sign-in. The credential identifies the member;
    /// the member must be active, the credential live and bound to the current
    /// RP ID. Success creates the browser session, the new-device notice and the
    /// audit event in this one transaction, consuming the ceremony exactly once.
    pub fn finish_passkey_login(
        &mut self,
        webauthn: &Webauthn,
        current_rp_id: &str,
        ceremony_id: &str,
        csrf: &str,
        response: &str,
    ) -> Result<Session, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(Option<String>, String, Vec<u8>, String, String, i64, bool)> = tx
            .query_row(
                "SELECT user_id, kind, binding_hash, rp_id, origin, expires_at, consumed FROM passkey_ceremonies WHERE id = ?1",
                params![ceremony_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get::<_, i64>(6)? != 0)),
            )
            .optional()?;
        let Some((owner, kind, binding, ceremony_rp_id, origin, expires_at, consumed)) = row else {
            return Err(AuthError::PasskeyRejected);
        };
        if kind != "authentication"
            || owner.is_some()
            || consumed
            || now >= expires_at
            || ceremony_rp_id != current_rp_id
            || origin != configured_origin(webauthn)?
        {
            return Err(AuthError::PasskeyRejected);
        }
        if !hmac_verify(&key, b"ceremony", ceremony_id, csrf, &binding)? {
            return Err(AuthError::PasskeyRejected);
        }
        let consumed =
            tx.execute("UPDATE passkey_ceremonies SET consumed = 1 WHERE id = ?1 AND consumed = 0 AND expires_at > ?2", params![ceremony_id, now])?;
        if consumed != 1 {
            return Err(AuthError::PasskeyRejected);
        }
        let state: DiscoverableAuthentication =
            match tx.query_row("SELECT state FROM passkey_ceremonies WHERE id = ?1", params![ceremony_id], |row| row.get::<_, String>(0)) {
                Ok(text) => match serde_json::from_str(&text) {
                    Ok(state) => state,
                    Err(_) => return reject_passkey(tx, now),
                },
                Err(_) => return reject_passkey(tx, now),
            };
        let assertion: PublicKeyCredential = match serde_json::from_str(response) {
            Ok(assertion) => assertion,
            Err(_) => return reject_passkey(tx, now),
        };
        let (user_handle, credential_id) = match webauthn.identify_discoverable_authentication(&assertion) {
            Ok(identity) => identity,
            Err(_) => return reject_passkey(tx, now),
        };
        let credential_owner = user_handle.simple().to_string();
        let stored: Option<(String, String, String, bool, bool)> = tx
            .query_row(
                "SELECT p.id, p.user_id, p.passkey, p.revoked, u.active \
                 FROM passkeys p JOIN users u ON u.id = p.user_id WHERE p.credential_id = ?1 AND p.user_id = ?2 AND p.revoked = 0",
                params![credential_id, credential_owner],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, i64>(3)? != 0, row.get::<_, i64>(4)? != 0)),
            )
            .optional()?;
        let Some((passkey_id, user_id, passkey_json, revoked, active)) = stored else { return reject_passkey(tx, now) };
        if revoked || !active {
            return reject_passkey(tx, now);
        }
        // A credential registered under another RP ID cannot satisfy this
        // deployment's ceremony (RP-ID rename invalidates old passkeys).
        let rp_matches: i64 =
            tx.query_row("SELECT COUNT(*) FROM passkeys WHERE id = ?1 AND rp_id = ?2", params![passkey_id, ceremony_rp_id], |row| row.get(0))?;
        if rp_matches != 1 {
            return reject_passkey(tx, now);
        }
        let mut passkey: Passkey = match serde_json::from_str(&passkey_json) {
            Ok(passkey) => passkey,
            Err(_) => return reject_passkey(tx, now),
        };
        let result = match webauthn.finish_discoverable_authentication_v2(&assertion, state, &passkey) {
            Ok(result) => result,
            Err(_) => return reject_passkey(tx, now),
        };
        if result.needs_update() {
            passkey.update_credential(&result);
            let stored = serde_json::to_string(&passkey).map_err(|_| AuthError::Crypto("cannot persist the credential state"))?;
            tx.execute("UPDATE passkeys SET passkey = ?2 WHERE id = ?1", params![passkey_id, stored])?;
        }
        let session = create_session(&tx, &key, &user_id, now)?;
        audit(&tx, now, "passkey_sign_in", "succeeded", Some(&user_id), Some(&user_id), None)?;
        tx.commit()?;
        Ok(session)
    }

    /// Removes one passkey. A live member may remove their own; an active
    /// administrator may remove anyone's. Removal marks the credential revoked
    /// and never clears the `ever_registered_passkey` marker or the firm policy.
    pub fn remove_passkey(&mut self, proof: ActorProof<'_>, passkey_id: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (actor, is_admin) = match proof {
            ActorProof::Browser { token, csrf } => authorize_session_tx(&tx, &key, token, csrf, now)?,
            ActorProof::Service { session_token } => lookup_and_slide_session(&tx, session_token, now)?,
        };
        let owner: Option<(String, bool)> = tx
            .query_row("SELECT user_id, revoked FROM passkeys WHERE id = ?1", params![passkey_id], |row| {
                Ok((row.get(0)?, row.get::<_, i64>(1)? != 0))
            })
            .optional()?;
        let Some((owner, revoked)) = owner else { return Err(AuthError::PasskeyNotFound) };
        if revoked {
            return Err(AuthError::PasskeyNotFound);
        }
        if actor != owner && !is_admin {
            return Err(AuthError::NotAuthorized);
        }
        tx.execute("UPDATE passkeys SET revoked = 1 WHERE id = ?1 AND revoked = 0", params![passkey_id])?;
        audit(&tx, now, "passkey_removed", "succeeded", Some(&actor), Some(&owner), None)?;
        tx.commit()?;
        Ok(())
    }

    /// Live passkeys of one member, for the signed-in and administrator pages.
    pub fn list_passkeys_for(&self, user_id: &str) -> Result<Vec<PasskeyRecord>, AuthError> {
        let mut stmt =
            self.conn.prepare("SELECT id, user_id, rp_id, created_at FROM passkeys WHERE user_id = ?1 AND revoked = 0 ORDER BY created_at, id")?;
        let rows = stmt.query_map(params![user_id], |row| {
            Ok(PasskeyRecord { id: row.get(0)?, user_id: row.get(1)?, rp_id: row.get(2)?, created_at: row.get(3)? })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)
    }

    /// Admin-authorized `list_passkeys_for` for internal/service callers.
    pub fn list_member_passkeys(&mut self, proof: ActorProof<'_>, user_id: &str) -> Result<Vec<PasskeyRecord>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize_admin_proof(&tx, &key, proof, now)?;
        let list = {
            let mut stmt =
                tx.prepare("SELECT id, user_id, rp_id, created_at FROM passkeys WHERE user_id = ?1 AND revoked = 0 ORDER BY created_at, id")?;
            let rows = stmt.query_map(params![user_id], |row| {
                Ok(PasskeyRecord { id: row.get(0)?, user_id: row.get(1)?, rp_id: row.get(2)?, created_at: row.get(3)? })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        tx.commit()?;
        Ok(list)
    }

    /// Every live passkey, for the administrator page.
    pub fn list_all_passkeys(&self) -> Result<Vec<PasskeyRecord>, AuthError> {
        let mut stmt = self.conn.prepare("SELECT id, user_id, rp_id, created_at FROM passkeys WHERE revoked = 0 ORDER BY user_id, created_at, id")?;
        let rows =
            stmt.query_map([], |row| Ok(PasskeyRecord { id: row.get(0)?, user_id: row.get(1)?, rp_id: row.get(2)?, created_at: row.get(3)? }))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)
    }

    /// Grants one member a single-use, 15-minute recovery authorization and
    /// returns the raw token once. Only its keyed tag is stored. A previous live
    /// grant for the same member is revoked in the same transaction, so at most
    /// one is ever usable. The granting administrator is re-authorized inside
    /// the transaction and the target must be an active member.
    pub fn grant_recovery(&mut self, proof: ActorProof<'_>, target_id: &str) -> Result<String, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (actor, is_admin) = match proof {
            ActorProof::Browser { token, csrf } => authorize_session_tx(&tx, &key, token, csrf, now)?,
            ActorProof::Service { session_token } => lookup_and_slide_session(&tx, session_token, now)?,
        };
        if !is_admin {
            return Err(AuthError::NotAuthorized);
        }
        let target: Option<bool> =
            tx.query_row("SELECT active FROM users WHERE id = ?1", params![target_id], |row| Ok(row.get::<_, i64>(0)? != 0)).optional()?;
        if target != Some(true) {
            return Err(AuthError::UserNotFound);
        }
        let token = ids::random_token()?;
        let id = ids::random_id()?;
        let tag = hmac_tag(&key, b"recovery", &id, &token)?;
        tx.execute("UPDATE recovery_grants SET revoked = 1 WHERE user_id = ?1 AND consumed = 0 AND revoked = 0", params![target_id])?;
        // Spending older inbox transactions enforces grant-before-login order
        // even when both operations share the same injected clock second.
        tx.execute("UPDATE login_transactions SET consumed = 1 WHERE user_id = ?1 AND consumed = 0", params![target_id])?;
        tx.execute(
            "INSERT INTO recovery_grants (id, firm_id, user_id, granted_by, token_tag, expires_at, consumed, revoked, created_at) \
             VALUES (?1, 'firm', ?2, ?3, ?4, ?5, 0, 0, ?6)",
            params![id, target_id, actor, tag, now + RECOVERY_TTL, now],
        )?;
        audit(&tx, now, "recovery_granted", "succeeded", Some(&actor), Some(target_id), Some("high"))?;
        tx.commit()?;
        Ok(token)
    }
}

impl Store {
    /// Expired ceremony rows are purgeable after the 24-hour retention window.
    fn purge_ceremonies(tx: &rusqlite::Transaction<'_>, now: i64) -> Result<(), AuthError> {
        tx.execute("DELETE FROM passkey_ceremonies WHERE expires_at + ?2 <= ?1", params![now, RETENTION])?;
        Ok(())
    }
}

/// Who a registration ceremony is for and what the finishing browser must hold.
pub(super) struct CeremonyOwner<'a> {
    pub user_id: &'a str,
    /// Domain separator, so a session ceremony and a link ceremony never verify
    /// as each other.
    pub purpose: &'static [u8],
    pub binding: &'a str,
    pub bootstrap_link: Option<&'a str>,
}

/// Creates one registration ceremony and returns its id and browser options.
/// The caller has already authorized the member.
pub(super) fn insert_registration(
    tx: &rusqlite::Transaction<'_>,
    key: &[u8],
    webauthn: &Webauthn,
    owner: &CeremonyOwner<'_>,
    now: i64,
) -> Result<(String, String), AuthError> {
    let (email, display_name): (String, String) =
        tx.query_row("SELECT email, display_name FROM users WHERE id = ?1 AND active = 1", params![owner.user_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let mut exclude = Vec::new();
    let mut stmt = tx.prepare("SELECT credential_id FROM passkeys WHERE user_id = ?1 AND revoked = 0")?;
    let rows = stmt.query_map(params![owner.user_id], |row| row.get::<_, Vec<u8>>(0))?;
    for credential in rows {
        exclude.push(credential?);
    }
    drop(stmt);
    let user_uuid = Uuid::parse_str(owner.user_id).map_err(|_| AuthError::Crypto("member identifier is not a UUID"))?;
    let (mut options, state) =
        webauthn.start_passkey_registration(user_uuid, &email, &display_name, Some(exclude)).map_err(|_| AuthError::PasskeyRejected)?;
    // Discoverable sign-in needs a resident key; this is an option hint, not
    // a server-side verification difference.
    if let Some(selection) = options.public_key.authenticator_selection.as_mut() {
        selection.require_resident_key = true;
        selection.resident_key = Some(ResidentKeyRequirement::Required);
    }
    let rp_id = options.public_key.rp.id.clone();
    let origin = configured_origin(webauthn)?;
    let ceremony_id = ids::random_id()?;
    let binding = hmac_tag(key, owner.purpose, &ceremony_id, owner.binding)?;
    let state = serde_json::to_string(&state).map_err(|_| AuthError::Crypto("cannot persist the ceremony state"))?;
    let options = serde_json::to_string(&options).map_err(|_| AuthError::Crypto("cannot encode the registration options"))?;
    Store::purge_ceremonies(tx, now)?;
    tx.execute(
        "INSERT INTO passkey_ceremonies \
         (id, firm_id, user_id, kind, binding_hash, state, rp_id, origin, expires_at, consumed, created_at, bootstrap_link_id) \
         VALUES (?1, 'firm', ?2, 'registration', ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9)",
        params![ceremony_id, owner.user_id, binding, state, rp_id, origin, now + CEREMONY_TTL, now, owner.bootstrap_link],
    )?;
    Ok((ceremony_id, options))
}

/// Verifies the authenticator's response to an already-spent ceremony and stores
/// the passkey. `false` is the one generic rejection; the caller records it.
pub(super) fn register_credential(
    tx: &rusqlite::Transaction<'_>,
    webauthn: &Webauthn,
    rp_id: &str,
    user_id: &str,
    ceremony_id: &str,
    response: &str,
    now: i64,
) -> Result<bool, AuthError> {
    let state: PasskeyRegistration =
        match tx.query_row("SELECT state FROM passkey_ceremonies WHERE id = ?1", params![ceremony_id], |row| row.get::<_, String>(0)) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(state) => state,
                Err(_) => return Ok(false),
            },
            Err(_) => return Ok(false),
        };
    let registration: RegisterPublicKeyCredential = match serde_json::from_str(response) {
        Ok(registration) => registration,
        Err(_) => return Ok(false),
    };
    let passkey = match webauthn.finish_passkey_registration(&registration, &state) {
        Ok(passkey) => passkey,
        Err(_) => return Ok(false),
    };
    let credential_id = passkey.cred_id().as_slice().to_vec();
    let taken: i64 =
        tx.query_row("SELECT COUNT(*) FROM passkeys WHERE credential_id = ?1 AND revoked = 0", params![credential_id], |row| row.get(0))?;
    if taken != 0 {
        return Ok(false);
    }
    let stored = match serde_json::to_string(&passkey) {
        Ok(stored) => stored,
        Err(_) => return Ok(false),
    };
    let inserted = tx.execute(
        "INSERT INTO passkeys (id, firm_id, user_id, credential_id, rp_id, passkey, created_at, revoked) \
         VALUES (?1, 'firm', ?2, ?3, ?4, ?5, ?6, 0)",
        params![ids::random_id()?, user_id, credential_id, rp_id, stored, now],
    );
    if inserted.is_err() {
        return Ok(false);
    }
    tx.execute("UPDATE users SET ever_registered_passkey = 1 WHERE id = ?1", params![user_id])?;
    audit(tx, now, "passkey_registered", "succeeded", Some(user_id), Some(user_id), None)?;
    Ok(true)
}

/// Records the one generic rejected outcome (no secret, no position detail) and
/// commits the ceremony's spent state.
fn reject_passkey(tx: rusqlite::Transaction<'_>, now: i64) -> Result<Session, AuthError> {
    audit(&tx, now, PASSKEY_AUDIT_REJECTED, "rejected", None, None, None)?;
    tx.commit()?;
    Err(AuthError::PasskeyRejected)
}

fn reject_ceremony(tx: rusqlite::Transaction<'_>, now: i64, subject: Option<&str>) -> Result<(), AuthError> {
    audit(&tx, now, PASSKEY_AUDIT_REJECTED, "rejected", None, subject, None)?;
    tx.commit()?;
    Err(AuthError::PasskeyRejected)
}

/// One fixed, secret-free audit row.
pub(super) fn audit(
    tx: &rusqlite::Transaction<'_>,
    now: i64,
    event: &str,
    outcome: &str,
    actor: Option<&str>,
    subject: Option<&str>,
    severity: Option<&str>,
) -> Result<(), AuthError> {
    tx.execute(
        "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id, severity) VALUES (?1, ?2, ?3, ?4, ?5, COALESCE(?6, 'info'))",
        params![now, event, outcome, actor, subject, severity],
    )?;
    Ok(())
}

pub(super) fn configured_origin(webauthn: &Webauthn) -> Result<String, AuthError> {
    let [origin] = webauthn.get_allowed_origins() else {
        return Err(AuthError::Crypto("exactly one ceremony origin is required"));
    };
    Ok(origin.origin().ascii_serialization())
}
