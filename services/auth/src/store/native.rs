//! The desktop loopback flow (#186; draft "Desktop authorization flow", plan
//! D2): a one-use authorization code approved in the system browser, exchanged
//! with S256 proof for a device and its credential family, rolling refresh
//! rotation with a narrow retry grace, and device revocation.
//!
//! Every operation is one SQLite IMMEDIATE transaction. Bearer values are 256
//! random bits, hex-encoded; only their SHA-256 is stored. A rotated refresh
//! row keeps its successor pair sealed (AES-256-GCM, key from HKDF over the old
//! refresh token, the Share pattern) only for the 30-second grace. Disabled
//! and revoked outcomes are distinct only after the caller proved it holds a
//! valid code or token; unknown values get one generic rejection.

use super::Store;
use super::challenge::{authorize_session_tx, sha256_hex};
use super::membership::{ActorProof, authorize_admin_proof};
use crate::error::AuthError;
use crate::{ids, validate};
use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use base64::Engine as _;
use hkdf::Hkdf;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroizing;

/// Recorded decisions (plan D2 table), not configuration.
pub const CODE_TTL: i64 = 120;
pub const ACCESS_TTL: i64 = 600;
pub const REFRESH_TTL: i64 = 30 * 86_400;
pub const FAMILY_TTL: i64 = 90 * 86_400;
pub const GRACE: i64 = 30;
/// Spent codes are purgeable a day after expiry, like email challenges.
const RETENTION: i64 = 86_400;
const GRACE_INFO: &[u8] = b"linchpin-auth/v1 refresh-grace";
const TOKEN_LEN: usize = 64;

/// A freshly issued or rotated credential pair. Debug never shows tokens.
#[derive(Clone)]
pub struct DeviceTokens {
    pub device_id: String,
    pub access_token: String,
    pub refresh_token: String,
    pub access_expires_at: i64,
}

impl fmt::Debug for DeviceTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceTokens").field("device_id", &self.device_id).field("access_expires_at", &self.access_expires_at).finish_non_exhaustive()
    }
}

/// The principal behind a live access token. No product permission implied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePrincipal {
    pub user_id: String,
    pub display_name: String,
    pub device_id: String,
}

/// A device row for the browser account and administrator pages.
#[derive(Debug, Clone)]
pub struct DeviceRecord {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub created_at: i64,
}

fn devices(conn: &rusqlite::Connection, filter: &str, user_id: &str) -> Result<Vec<DeviceRecord>, AuthError> {
    let mut stmt = conn.prepare(&format!("SELECT id, user_id, name, created_at FROM devices {filter} ORDER BY created_at DESC, id"))?;
    let rows =
        stmt.query_map(params![user_id], |r| Ok(DeviceRecord { id: r.get(0)?, user_id: r.get(1)?, name: r.get(2)?, created_at: r.get(3)? }))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)
}

/// Exactly 64 lowercase hex characters: the code, state, verifier and token shape.
pub fn is_token(value: &str) -> bool {
    value.len() == TOKEN_LEN && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An S256 challenge: unpadded base64url of a SHA-256, exactly 43 characters.
pub fn is_challenge(value: &str) -> bool {
    value.len() == 43 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Only `http://127.0.0.1:<port>/callback` or `http://[::1]:<port>/callback`
/// with an explicit nonzero decimal port and nothing else. Exact string
/// matching, so `localhost`, percent-encoded or alternative host spellings,
/// userinfo, query and fragment all fail.
pub fn is_loopback_redirect(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("http://127.0.0.1:").or_else(|| value.strip_prefix("http://[::1]:")) else { return false };
    let Some(port) = rest.strip_suffix("/callback") else { return false };
    !port.is_empty()
        && port.len() <= 5
        && !port.starts_with('0')
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u32>().is_ok_and(|p| (1..=65_535).contains(&p))
}

/// Validates the three request parameters the browser approval binds.
pub fn valid_authorize_request(redirect_uri: &str, state: &str, code_challenge: &str) -> bool {
    is_loopback_redirect(redirect_uri) && is_token(state) && is_challenge(code_challenge)
}

fn s256(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl Store {
    /// Approves one desktop sign-in from a live browser session (with its CSRF
    /// token) and returns the one-use code. The caller has already required
    /// the exact Origin; GET never reaches here.
    pub fn native_authorize(
        &mut self,
        session_token: &str,
        csrf: &str,
        redirect_uri: &str,
        state: &str,
        code_challenge: &str,
    ) -> Result<String, AuthError> {
        if !valid_authorize_request(redirect_uri, state, code_challenge) {
            return Err(AuthError::InvalidRequest);
        }
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let code = Zeroizing::new(ids::random_token()?);
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (user_id, _) = authorize_session_tx(&tx, &key, session_token, csrf, now)?;
        tx.execute("DELETE FROM native_codes WHERE expires_at + ?2 <= ?1", params![now, RETENTION])?;
        tx.execute(
            "INSERT INTO native_codes (code_hash, firm_id, user_id, session_id, state_hash, redirect_uri, code_challenge, expires_at, created_at) \
             VALUES (?1, 'firm', ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                sha256_hex(code.as_bytes()),
                user_id,
                sha256_hex(session_token.as_bytes()),
                sha256_hex(state.as_bytes()),
                redirect_uri,
                code_challenge,
                now + CODE_TTL,
                now
            ],
        )?;
        audit(&tx, now, "native_authorized", "succeeded", Some(&user_id), None)?;
        tx.commit()?;
        Ok(code.to_string())
    }

    /// Exchanges a code for a new device and its first pair. Bad bindings do
    /// not consume the code. Device, tokens, notice and audit commit together.
    pub fn native_exchange(
        &mut self,
        code: &str,
        state: &str,
        redirect_uri: &str,
        verifier: &str,
        device_name: &str,
    ) -> Result<DeviceTokens, AuthError> {
        if !is_token(code) || !is_token(state) || !is_token(verifier) || !is_loopback_redirect(redirect_uri) {
            return Err(AuthError::InvalidRequest);
        }
        let device_name = validate::display_name(device_name).map_err(|_| AuthError::InvalidRequest)?;
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(String, String, String, String, String, i64, bool)> = tx
            .query_row(
                "SELECT user_id, session_id, state_hash, redirect_uri, code_challenge, expires_at, consumed FROM native_codes WHERE code_hash = ?1",
                params![sha256_hex(code.as_bytes())],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get::<_, i64>(6)? != 0)),
            )
            .optional()?;
        let Some((user_id, session_id, state_hash, bound_uri, challenge, expires_at, consumed)) = row else {
            return reject(tx, now, None);
        };
        // Binding mismatches leave the code usable by its legitimate holder.
        if state_hash != sha256_hex(state.as_bytes()) || bound_uri != redirect_uri || challenge != s256(verifier) {
            return reject(tx, now, None);
        }
        if now >= expires_at {
            audit(&tx, now, "native_exchange", "expired", Some(&user_id), None)?;
            tx.commit()?;
            return Err(AuthError::Expired);
        }
        let active: bool = tx.query_row("SELECT active FROM users WHERE id = ?1", params![user_id], |r| Ok(r.get::<_, i64>(0)? != 0))?;
        if !active {
            audit(&tx, now, "native_exchange", "account_disabled", Some(&user_id), None)?;
            tx.commit()?;
            return Err(AuthError::AccountDisabled);
        }
        if consumed {
            return reject(tx, now, None);
        }
        // Sign-out revokes approval; the code has its own short expiry.
        let session_live: i64 = tx.query_row("SELECT COUNT(*) FROM sessions WHERE id = ?1 AND revoked = 0", params![session_id], |r| r.get(0))?;
        let won = tx.execute("UPDATE native_codes SET consumed = 1 WHERE code_hash = ?1 AND consumed = 0", params![sha256_hex(code.as_bytes())])?;
        if session_live != 1 || won != 1 {
            tx.commit()?;
            return Err(AuthError::ChallengeRejected);
        }
        let device_id = ids::random_id()?;
        tx.execute(
            "INSERT INTO devices (id, firm_id, user_id, name, created_at, family_expires_at, revoked) VALUES (?1, 'firm', ?2, ?3, ?4, ?5, 0)",
            params![device_id, user_id, device_name, now, now + FAMILY_TTL],
        )?;
        let pair = issue_pair(&tx, &device_id, now, now + FAMILY_TTL)?;
        audit(&tx, now, "device_created", "succeeded", Some(&user_id), Some(&device_id))?;
        let audit_id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO notices (id, firm_id, user_id, event_id, event, created_at, delivered, attempts, deliver_after, device_label) \
             VALUES (?1, 'firm', ?2, ?3, 'new_device', ?4, 0, 0, ?4, ?5)",
            params![ids::random_id()?, user_id, audit_id, now, device_name],
        )?;
        tx.commit()?;
        Ok(pair)
    }

    /// Rotates a refresh token. A used token inside the grace window, while
    /// its successor is unused, returns that same successor; any other reuse
    /// durably revokes the whole device before answering.
    pub fn native_refresh(&mut self, refresh_token: &str) -> Result<DeviceTokens, AuthError> {
        if !is_token(refresh_token) {
            return Err(AuthError::InvalidRequest);
        }
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("UPDATE device_tokens SET successor_sealed = NULL WHERE successor_sealed IS NOT NULL AND used_at < ?1", params![now - GRACE])?;
        let Some(row) = refresh_row(&tx, refresh_token)? else { return reject(tx, now, None) };
        if !row.active {
            tx.commit()?;
            return Err(AuthError::AccountDisabled);
        }
        if row.revoked {
            tx.commit()?;
            return Err(AuthError::DeviceRevoked);
        }
        if let Some(used_at) = row.used_at {
            if now - used_at <= GRACE
                && let (Some(successor), Some(sealed)) = (&row.successor, &row.sealed)
            {
                let unused: Option<Option<i64>> =
                    tx.query_row("SELECT used_at FROM device_tokens WHERE hash = ?1", params![successor], |r| r.get(0)).optional()?;
                if unused == Some(None) {
                    if now >= row.expires_at || now >= row.family_expires_at {
                        tx.commit()?;
                        return Err(AuthError::Expired);
                    }
                    let pair = open(refresh_token, &row.device_id, sealed)?;
                    tx.commit()?;
                    return Ok(pair);
                }
            }
            revoke_device_tx(&tx, &row.device_id, now)?;
            audit(&tx, now, "token_reuse", "device_revoked", Some(&row.user_id), Some(&row.device_id))?;
            tx.commit()?;
            return Err(AuthError::DeviceRevoked);
        }
        if now >= row.expires_at || now >= row.family_expires_at {
            tx.commit()?;
            return Err(AuthError::Expired);
        }
        let pair = issue_pair(&tx, &row.device_id, now, row.family_expires_at)?;
        let sealed = seal(refresh_token, &pair)?;
        let spent = tx.execute(
            "UPDATE device_tokens SET used_at = ?2, successor = ?3, successor_sealed = ?4 WHERE hash = ?1 AND used_at IS NULL",
            params![sha256_hex(refresh_token.as_bytes()), now, sha256_hex(pair.refresh_token.as_bytes()), sealed],
        )?;
        if spent != 1 {
            return Err(AuthError::ChallengeRejected);
        }
        audit(&tx, now, "device_refreshed", "succeeded", Some(&row.user_id), Some(&row.device_id))?;
        tx.commit()?;
        Ok(pair)
    }

    /// One statement checks token expiry, device revocation and membership.
    pub fn native_session(&mut self, access_token: &str) -> Result<DevicePrincipal, AuthError> {
        let now = self.clock.now();
        lookup_access(&self.conn, access_token, now).map(|(principal, _)| principal)
    }

    /// Active staff directory for a live native administrator, bounded per page.
    pub fn native_staff_directory(&mut self, access_token: &str, after: &str) -> Result<(Vec<(String, String, String)>, Option<String>), AuthError> {
        if after.len() > 128 || after.chars().any(char::is_control) {
            return Err(AuthError::InvalidRequest);
        }
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (principal, _) = lookup_access(&tx, access_token, now)?;
        let admin: bool = tx.query_row("SELECT is_admin FROM users WHERE id = ?1 AND active = 1", [&principal.user_id], |row| row.get(0))?;
        if !admin {
            return Err(AuthError::NotAuthorized);
        }
        let mut statement =
            tx.prepare("SELECT id, display_name, email FROM users WHERE active = 1 AND firm_id = 'firm' AND id > ?1 ORDER BY id LIMIT 17")?;
        let mut rows = statement
            .query_map([after], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let more = rows.len() > 16;
        rows.truncate(16);
        let next = if more { rows.last().map(|(id, _, _)| id.clone()) } else { None };
        drop(statement);
        tx.commit()?;
        Ok((rows, next))
    }

    /// Revokes the device that owns a refresh token, even an expired or used
    /// one. Idempotent once the token is proven.
    pub fn native_revoke(&mut self, refresh_token: &str) -> Result<(), AuthError> {
        if !is_token(refresh_token) {
            return Err(AuthError::InvalidRequest);
        }
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = refresh_row(&tx, refresh_token)? else { return reject(tx, now, None) };
        if !row.revoked {
            revoke_device_tx(&tx, &row.device_id, now)?;
            audit(&tx, now, "device_revoked", "succeeded", Some(&row.user_id), Some(&row.device_id))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Live devices of one member, newest first.
    pub fn list_devices_for(&self, user_id: &str) -> Result<Vec<DeviceRecord>, AuthError> {
        devices(&self.conn, "WHERE revoked = 0 AND user_id = ?1", user_id)
    }

    /// Admin-authorized `list_devices_for` for internal/service callers.
    pub fn list_member_devices(&mut self, proof: ActorProof<'_>, user_id: &str) -> Result<Vec<DeviceRecord>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize_admin_proof(&tx, &key, proof, now)?;
        let list = devices(&tx, "WHERE revoked = 0 AND user_id = ?1", user_id)?;
        tx.commit()?;
        Ok(list)
    }

    /// Every live device, for the administrator page.
    pub fn list_all_devices(&self) -> Result<Vec<DeviceRecord>, AuthError> {
        devices(&self.conn, "WHERE revoked = 0 AND ?1 = ?1", "")
    }

    /// Browser revocation by the device owner or an active administrator,
    /// with the session's CSRF token, inside one transaction.
    pub fn revoke_device(&mut self, session_token: &str, csrf: &str, device_id: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (actor, is_admin) = authorize_session_tx(&tx, &key, session_token, csrf, now)?;
        let owner: Option<String> =
            tx.query_row("SELECT user_id FROM devices WHERE id = ?1 AND revoked = 0", params![device_id], |r| r.get(0)).optional()?;
        let Some(owner) = owner else { return Err(AuthError::DeviceNotFound) };
        if owner != actor && !is_admin {
            return Err(AuthError::DeviceNotFound);
        }
        revoke_device_tx(&tx, device_id, now)?;
        tx.execute(
            "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id) VALUES (?1, 'device_revoked', 'succeeded', ?2, ?3)",
            params![now, actor, device_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Administrator-only device revocation callable from internal/service paths.
    /// Unlike `revoke_device` (self-or-admin, browser session), this requires
    /// the actor to be an active administrator; a non-admin session → `NotAuthorized`.
    pub fn revoke_member_device(&mut self, proof: ActorProof<'_>, device_id: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        let live: Option<i64> = tx.query_row("SELECT 1 FROM devices WHERE id = ?1 AND revoked = 0", params![device_id], |r| r.get(0)).optional()?;
        if live.is_none() {
            return Err(AuthError::DeviceNotFound);
        }
        revoke_device_tx(&tx, device_id, now)?;
        tx.execute(
            "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id) VALUES (?1, 'device_revoked', 'succeeded', ?2, ?3)",
            params![now, actor, device_id],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// Resolves a native access token to its principal and the device family's
/// expiry. Disabled membership wins over revocation, which wins over expiry.
pub(crate) fn lookup_access(conn: &rusqlite::Connection, access_token: &str, now: i64) -> Result<(DevicePrincipal, i64), AuthError> {
    if !is_token(access_token) {
        return Err(AuthError::ChallengeRejected);
    }
    let row: Option<(String, String, String, i64, bool, bool, i64)> = conn
        .query_row(
            "SELECT u.id, u.display_name, d.id, t.expires_at, d.revoked, u.active, d.family_expires_at \
             FROM device_tokens t JOIN devices d ON d.id = t.device_id JOIN users u ON u.id = d.user_id \
             WHERE t.hash = ?1 AND t.kind = 'access'",
            params![sha256_hex(access_token.as_bytes())],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0, r.get::<_, i64>(5)? != 0, r.get(6)?)),
        )
        .optional()?;
    let Some((user_id, display_name, device_id, expires_at, revoked, active, family)) = row else { return Err(AuthError::ChallengeRejected) };
    if !active {
        return Err(AuthError::AccountDisabled);
    }
    if revoked {
        return Err(AuthError::DeviceRevoked);
    }
    if now >= expires_at || now >= family {
        return Err(AuthError::Expired);
    }
    Ok((DevicePrincipal { user_id, display_name, device_id }, family))
}

struct RefreshRow {
    device_id: String,
    user_id: String,
    expires_at: i64,
    used_at: Option<i64>,
    successor: Option<String>,
    sealed: Option<Vec<u8>>,
    family_expires_at: i64,
    revoked: bool,
    active: bool,
}

fn refresh_row(tx: &Transaction<'_>, token: &str) -> Result<Option<RefreshRow>, AuthError> {
    Ok(tx
        .query_row(
            "SELECT d.id, d.user_id, t.expires_at, t.used_at, t.successor, t.successor_sealed, d.family_expires_at, d.revoked, u.active \
             FROM device_tokens t JOIN devices d ON d.id = t.device_id JOIN users u ON u.id = d.user_id \
             WHERE t.hash = ?1 AND t.kind = 'refresh'",
            params![sha256_hex(token.as_bytes())],
            |r| {
                Ok(RefreshRow {
                    device_id: r.get(0)?,
                    user_id: r.get(1)?,
                    expires_at: r.get(2)?,
                    used_at: r.get(3)?,
                    successor: r.get(4)?,
                    sealed: r.get(5)?,
                    family_expires_at: r.get(6)?,
                    revoked: r.get::<_, i64>(7)? != 0,
                    active: r.get::<_, i64>(8)? != 0,
                })
            },
        )
        .optional()?)
}

/// Revokes the device and drops every sealed successor it held. Token rows
/// are retained; every check joins the device's revoked flag.
pub(crate) fn revoke_device_tx(tx: &Transaction<'_>, device_id: &str, now: i64) -> Result<(), AuthError> {
    tx.execute("UPDATE devices SET revoked = 1, revoked_at = ?2 WHERE id = ?1 AND revoked = 0", params![device_id, now])?;
    tx.execute("UPDATE device_tokens SET successor_sealed = NULL WHERE device_id = ?1", params![device_id])?;
    Ok(())
}

fn issue_pair(tx: &Transaction<'_>, device_id: &str, now: i64, family_expires_at: i64) -> Result<DeviceTokens, AuthError> {
    let access = ids::random_token()?;
    let refresh = ids::random_token()?;
    let access_expires_at = (now + ACCESS_TTL).min(family_expires_at);
    let refresh_expires_at = (now + REFRESH_TTL).min(family_expires_at);
    for (token, kind, expires) in [(&access, "access", access_expires_at), (&refresh, "refresh", refresh_expires_at)] {
        tx.execute(
            "INSERT INTO device_tokens (hash, device_id, kind, expires_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![sha256_hex(token.as_bytes()), device_id, kind, expires, now],
        )?;
    }
    Ok(DeviceTokens { device_id: device_id.to_owned(), access_token: access, refresh_token: refresh, access_expires_at })
}

fn grace_cipher(old: &str) -> Result<Aes256Gcm, AuthError> {
    let mut key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, old.as_bytes()).expand(GRACE_INFO, key.as_mut()).map_err(|_| AuthError::Crypto("grace key derivation failed"))?;
    Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| AuthError::Crypto("grace key rejected"))
}

/// `nonce ‖ AES-256-GCM(access ‖ refresh ‖ expiry)`, AAD binds the device.
fn seal(old: &str, pair: &DeviceTokens) -> Result<Vec<u8>, AuthError> {
    let mut plain = Zeroizing::new(Vec::with_capacity(2 * TOKEN_LEN + 8));
    plain.extend_from_slice(pair.access_token.as_bytes());
    plain.extend_from_slice(pair.refresh_token.as_bytes());
    plain.extend_from_slice(&pair.access_expires_at.to_be_bytes());
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|_| AuthError::Random)?;
    let aad = [GRACE_INFO, pair.device_id.as_bytes()].concat();
    let sealed = grace_cipher(old)?
        .encrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: &plain, aad: &aad })
        .map_err(|_| AuthError::Crypto("grace seal failed"))?;
    Ok([nonce.as_slice(), &sealed].concat())
}

fn open(old: &str, device_id: &str, blob: &[u8]) -> Result<DeviceTokens, AuthError> {
    let bad = || AuthError::Crypto("grace seal unreadable");
    let (nonce, sealed) = blob.split_at_checked(12).ok_or_else(bad)?;
    let nonce: [u8; 12] = nonce.try_into().map_err(|_| bad())?;
    let aad = [GRACE_INFO, device_id.as_bytes()].concat();
    let plain = Zeroizing::new(grace_cipher(old)?.decrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: sealed, aad: &aad }).map_err(|_| bad())?);
    let text = |range: std::ops::Range<usize>| plain.get(range).and_then(|b| std::str::from_utf8(b).ok()).map(str::to_owned).ok_or_else(bad);
    let expiry: [u8; 8] = plain.get(2 * TOKEN_LEN..2 * TOKEN_LEN + 8).and_then(|b| b.try_into().ok()).ok_or_else(bad)?;
    Ok(DeviceTokens {
        device_id: device_id.to_owned(),
        access_token: text(0..TOKEN_LEN)?,
        refresh_token: text(TOKEN_LEN..2 * TOKEN_LEN)?,
        access_expires_at: i64::from_be_bytes(expiry),
    })
}

fn audit(tx: &Transaction<'_>, now: i64, event: &str, outcome: &str, subject: Option<&str>, device: Option<&str>) -> Result<(), AuthError> {
    // Subject is the member; the device id is recorded as the acting principal.
    tx.execute(
        "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now, event, outcome, device, subject],
    )?;
    Ok(())
}

fn reject<T>(tx: Transaction<'_>, now: i64, subject: Option<&str>) -> Result<T, AuthError> {
    audit(&tx, now, "native_request", "rejected", subject, None)?;
    tx.commit()?;
    Err(AuthError::ChallengeRejected)
}
