//! One-time sign-in link for the first administrator (ADR 0012 amendment).
//!
//! The operator makes the link with a local command; no network route can. The
//! bootstrap link works only until any sign-in has completed. Host recovery
//! links instead target the sole active administrator. The passkey, the spent
//! link, the session and the audit events commit in one transaction, so there
//! is never a session without a passkey. Starting a ceremony spends nothing: a
//! cancelled passkey prompt can be retried with the same link until it expires.

use super::Store;
use super::challenge::{Session, consume_peer_issuance, create_session, hmac_tag, hmac_verify};
use super::passkey::{CeremonyOwner, StartedCeremony, audit, configured_origin, insert_registration, register_credential};
use crate::error::AuthError;
use crate::ids;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use std::net::IpAddr;
use webauthn_rs::prelude::Webauthn;
use zeroize::Zeroizing;

/// Link lifetime: 15 minutes, like the administrator recovery authorization.
const LINK_TTL: i64 = super::passkey::RECOVERY_TTL;

impl Store {
    /// Makes a link token and revokes the earlier one. Refuses once any sign-in
    /// has completed. Returns the raw token once; only its keyed tag is stored.
    pub fn create_bootstrap_link(&mut self) -> Result<Zeroizing<String>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(user_id) = open_administrator(&tx)? else { return Err(AuthError::BootstrapClosed) };
        let id = ids::random_id()?;
        let token = Zeroizing::new(ids::random_token()?);
        let tag = hmac_tag(&key, b"bootstrap-link", &id, &token)?;
        tx.execute("UPDATE bootstrap_links SET revoked = 1 WHERE consumed = 0 AND revoked = 0", [])?;
        tx.execute(
            "INSERT INTO bootstrap_links (id, firm_id, user_id, token_tag, expires_at, consumed, revoked, created_at) \
             VALUES (?1, 'firm', ?2, ?3, ?4, 0, 0, ?5)",
            params![id, user_id, tag, now + LINK_TTL, now],
        )?;
        audit(&tx, now, "bootstrap_link_created", "succeeded", None, Some(&user_id), Some("high"))?;
        tx.commit()?;
        Ok(token)
    }

    /// Local host authority replaces the sole active administrator's credentials.
    /// Revocation, link issuance and the high severity audit event are atomic.
    pub fn create_host_recovery_link(&mut self) -> Result<Zeroizing<String>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let user_id: Option<String> = tx
            .query_row(
                "SELECT id FROM users WHERE active = 1 AND is_admin = 1 AND (SELECT COUNT(*) FROM users WHERE active = 1 AND is_admin = 1) = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let Some(user_id) = user_id else { return Err(AuthError::RecoveryNotReady) };
        let id = ids::random_id()?;
        let token = Zeroizing::new(ids::random_token()?);
        let tag = hmac_tag(&key, b"bootstrap-link", &id, &token)?;
        tx.execute("UPDATE sessions SET revoked = 1 WHERE user_id = ?1 AND revoked = 0", params![user_id])?;
        tx.execute("UPDATE passkeys SET revoked = 1 WHERE user_id = ?1 AND revoked = 0", params![user_id])?;
        tx.execute("UPDATE login_transactions SET consumed = 1 WHERE user_id = ?1 AND consumed = 0", params![user_id])?;
        tx.execute("UPDATE passkey_ceremonies SET consumed = 1 WHERE consumed = 0 AND (user_id = ?1 OR user_id IS NULL)", params![user_id])?;
        tx.execute(
            "UPDATE recovery_grants SET revoked = 1 WHERE (user_id = ?1 OR granted_by = ?1) AND consumed = 0 AND revoked = 0",
            params![user_id],
        )?;
        tx.execute("UPDATE bootstrap_links SET revoked = 1 WHERE consumed = 0 AND revoked = 0", [])?;
        tx.execute("INSERT INTO bootstrap_links (id, firm_id, user_id, token_tag, expires_at, consumed, revoked, created_at, host_recovery) VALUES (?1, 'firm', ?2, ?3, ?4, 0, 0, ?5, 1)", params![id, user_id, tag, now + LINK_TTL, now])?;
        audit(&tx, now, "host_recovery_link_created", "succeeded", None, Some(&user_id), Some("high"))?;
        tx.commit()?;
        Ok(token)
    }

    /// Starts passkey registration for the holder of a live link. Only a wrong
    /// token draws down the peer and subnet budgets it shares with sign-in.
    /// Behind a proxy every client is one peer, so spending them first would let
    /// ordinary sign-in attempts lock out the only way in. The token is 256 bits.
    pub fn start_bootstrap(&mut self, webauthn: &Webauthn, token: &str, peer: IpAddr) -> Result<StartedCeremony, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let link = live_link(&tx, now)?;
        let Some(link) = link.filter(|link| hmac_verify(&key, b"bootstrap-link", &link.id, token, &link.tag).unwrap_or(false)) else {
            if !consume_peer_issuance(&tx, &key, peer, now)? {
                tx.commit()?;
                return Err(AuthError::RateLimited);
            }
            return reject(tx, now);
        };
        let csrf_token = ids::random_token()?;
        let owner = CeremonyOwner { user_id: &link.user_id, purpose: b"ceremony-bootstrap", binding: &csrf_token, bootstrap_link: Some(&link.id) };
        let (ceremony_id, options) = insert_registration(&tx, &key, webauthn, &owner, now)?;
        tx.commit()?;
        Ok(StartedCeremony { ceremony_id, csrf_token: Some(csrf_token), options })
    }

    /// Registers the passkey, spends the link and creates the session. The link
    /// must still be the live one and no other sign-in may have completed since
    /// the start. A rejected credential spends the ceremony but not the link. A
    /// request that names no live ceremony writes nothing, so it cannot grow the
    /// audit table.
    pub fn finish_bootstrap(
        &mut self,
        webauthn: &Webauthn,
        current_rp_id: &str,
        ceremony_id: &str,
        csrf: &str,
        response: &str,
    ) -> Result<Session, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let origin = configured_origin(webauthn)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(link) = live_link(&tx, now)? else { return Err(AuthError::ChallengeRejected) };
        let binding: Option<Vec<u8>> = tx
            .query_row(
                "SELECT binding_hash FROM passkey_ceremonies WHERE id = ?1 AND kind = 'registration' AND bootstrap_link_id = ?2 \
                 AND user_id = ?3 AND rp_id = ?4 AND origin = ?5 AND consumed = 0 AND expires_at > ?6",
                params![ceremony_id, link.id, link.user_id, current_rp_id, origin, now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(binding) = binding else { return Err(AuthError::ChallengeRejected) };
        if !hmac_verify(&key, b"ceremony-bootstrap", ceremony_id, csrf, &binding)? {
            return Err(AuthError::ChallengeRejected);
        }
        tx.execute("UPDATE passkey_ceremonies SET consumed = 1 WHERE id = ?1", params![ceremony_id])?;
        if !register_credential(&tx, webauthn, current_rp_id, &link.user_id, ceremony_id, response, now)? {
            return reject(tx, now);
        }
        tx.execute("UPDATE bootstrap_links SET consumed = 1 WHERE id = ?1", params![link.id])?;
        audit(
            &tx,
            now,
            if link.host_recovery { "host_recovery_link_used" } else { "bootstrap_link_used" },
            "succeeded",
            Some(&link.user_id),
            Some(&link.user_id),
            Some("high"),
        )?;
        let session = create_session(&tx, &key, &link.user_id, now)?;
        tx.commit()?;
        Ok(session)
    }

    /// Whether this member has ever proved control of their address with an
    /// emailed code. A passkey or a bootstrap link never proves it.
    pub fn email_confirmed(&self, user_id: &str) -> Result<bool, AuthError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM audit_events WHERE event = 'code_verified' AND outcome = 'succeeded' AND subject_id = ?1)",
            params![user_id],
            |row| row.get(0),
        )?)
    }
}

struct Link {
    id: String,
    user_id: String,
    tag: Vec<u8>,
    host_recovery: bool,
}

/// The administrator that setup created, only while they are an active
/// administrator and nobody has signed in. Every sign-in method inserts a
/// session row and rows are never deleted, so one row closes this for good.
fn open_administrator(tx: &Transaction<'_>) -> Result<Option<String>, AuthError> {
    Ok(tx
        .query_row(
            "SELECT u.id FROM users u JOIN audit_events a ON a.subject_id = u.id AND a.event = 'bootstrap' \
             WHERE u.active = 1 AND u.is_admin = 1 AND NOT EXISTS (SELECT 1 FROM sessions)",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

/// The unspent link, while its bootstrap or sole-administrator gate remains open.
fn live_link(tx: &Transaction<'_>, now: i64) -> Result<Option<Link>, AuthError> {
    Ok(tx
        .query_row(
            "SELECT b.id, b.user_id, b.token_tag, b.host_recovery FROM bootstrap_links b JOIN users u ON u.id = b.user_id \
         WHERE b.consumed = 0 AND b.revoked = 0 AND b.expires_at > ?1 AND u.active = 1 AND u.is_admin = 1 \
         AND ((b.host_recovery = 1 AND (SELECT COUNT(*) FROM users WHERE active = 1 AND is_admin = 1) = 1) \
         OR (b.host_recovery = 0 AND NOT EXISTS (SELECT 1 FROM sessions) AND EXISTS \
         (SELECT 1 FROM audit_events a WHERE a.subject_id = u.id AND a.event = 'bootstrap'))) ",
            params![now],
            |row| Ok(Link { id: row.get(0)?, user_id: row.get(1)?, tag: row.get(2)?, host_recovery: row.get(3)? }),
        )
        .optional()?)
}

/// Commits the spent budget or ceremony with one fixed audit row, and gives the
/// one generic outcome.
fn reject<T>(tx: Transaction<'_>, now: i64) -> Result<T, AuthError> {
    audit(&tx, now, "bootstrap_link_used", "rejected", None, None, None)?;
    tx.commit()?;
    Err(AuthError::ChallengeRejected)
}
