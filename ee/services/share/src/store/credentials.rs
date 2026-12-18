//! Device credentials (spec §7): enrolment, refresh with a grace window, and the single query
//! every sender request starts with.

use super::admin::{Event, EventKind, record, revoke_in_tx};
use super::{Result, Store, new_id, sha256, token_hash};
use crate::ApiError;
use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use hkdf::Hkdf;
use linchpin_share_workflow::wire::{ErrorCode, Token};
use rusqlite::{OptionalExtension, Transaction, params};
use sha2::Sha256;
use zeroize::Zeroizing;

pub const ACCESS_TTL: i64 = 900;
pub const REFRESH_TTL: i64 = 30 * 86_400;
pub const FAMILY_TTL: i64 = 90 * 86_400;
/// How long after a refresh the old refresh token still returns the same successor pair.
pub const GRACE: i64 = 30;

/// HKDF label and AEAD associated data for the sealed successor pair.
const GRACE_INFO: &[u8] = b"lp-share/v1 refresh-grace";

fn unavailable() -> ApiError {
    ApiError(ErrorCode::ServiceUnavailable)
}

/// A new access token and refresh token.
#[derive(Debug)]
pub struct TokenPair {
    pub access: Token,
    pub refresh: Token,
    pub access_expires_at: i64,
}

/// Who a valid access token belongs to.
#[derive(Debug, Clone)]
pub(crate) struct Caller {
    pub device_id: String,
    pub sender_id: String,
}

/// Looks up an access token and checks, in this one query, that the token has not expired, the
/// device is not revoked and the sender is not disabled.
pub(crate) fn authenticate(tx: &Transaction<'_>, token: &Token, now: i64) -> Result<Caller> {
    let row: Option<(String, String, bool, bool)> = tx
        .query_row(
            "SELECT d.id, d.sender_id, d.revoked_at IS NOT NULL, s.disabled_at IS NOT NULL \
             FROM tokens t JOIN devices d ON d.id = t.device_id JOIN senders s ON s.id = d.sender_id \
             WHERE t.hash = ?1 AND t.kind = 'access' AND t.expires_at > ?2 AND t.family_expires_at > ?2",
            params![token_hash(token), now],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    match row {
        None => Err(ErrorCode::Unauthorized.into()),
        Some((_, _, true, _)) | Some((_, _, _, true)) => Err(ErrorCode::DeviceRevoked.into()),
        Some((device_id, sender_id, false, false)) => Ok(Caller { device_id, sender_id }),
    }
}

/// The linked sender of an admitted Auth user. Fails closed: an unlinked user is `not_available`
/// and a disabled sender is `forbidden`.
pub(super) fn staff_sender(tx: &Transaction<'_>, auth_installation: &str, auth_user: &str) -> Result<String> {
    let sender: Option<(String, bool)> = tx
        .query_row(
            "SELECT id, disabled_at IS NOT NULL FROM senders WHERE auth_installation_id = ?1 AND auth_user_id = ?2",
            params![auth_installation, auth_user],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (sender_id, disabled) = sender.ok_or(ApiError(ErrorCode::NotAvailable))?;
    if disabled {
        return Err(ErrorCode::Forbidden.into());
    }
    Ok(sender_id)
}

/// The Share device bound to an Auth device, if any. Fails closed: an Auth device bound to
/// another sender is `forbidden` and a revoked one is `device_revoked`.
fn staff_device(tx: &Transaction<'_>, sender_id: &str, auth_device: &str) -> Result<Option<String>> {
    let device: Option<(String, String, bool)> = tx
        .query_row("SELECT id, sender_id, revoked_at IS NOT NULL FROM devices WHERE auth_device_id = ?1", [auth_device], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    match device {
        Some((_, owner, _)) if owner != sender_id => Err(ErrorCode::Forbidden.into()),
        Some((_, _, true)) => Err(ErrorCode::DeviceRevoked.into()),
        Some((device_id, _, false)) => Ok(Some(device_id)),
        None => Ok(None),
    }
}

/// Who a staff read acts as: the linked sender. A read never creates a device, so a fresh Auth
/// device can list its sender's shares; a bound device must still be live and the sender's own.
pub(crate) fn staff_read_caller(tx: &Transaction<'_>, auth_installation: &str, auth_user: &str, auth_device: &str) -> Result<Caller> {
    let sender_id = staff_sender(tx, auth_installation, auth_user)?;
    let device_id = staff_device(tx, &sender_id, auth_device)?.unwrap_or_default();
    Ok(Caller { device_id, sender_id })
}

/// Who a staff write acts as: the linked sender of an admitted Auth user, and the Share device
/// bound to the Auth device. Read in the same transaction as the write it authorises. The device
/// is made on first use, only inside a gated write.
pub(crate) fn staff_write_caller(tx: &Transaction<'_>, auth_installation: &str, auth_user: &str, auth_device: &str, now: i64) -> Result<Caller> {
    let sender_id = staff_sender(tx, auth_installation, auth_user)?;
    if let Some(device_id) = staff_device(tx, &sender_id, auth_device)? {
        return Ok(Caller { device_id, sender_id });
    }
    let device_id = new_id("dev")?;
    tx.execute(
        "INSERT INTO devices (id, sender_id, name, created_at, auth_device_id) VALUES (?1, ?2, 'Linchpin web', ?3, ?4)",
        params![device_id, sender_id, now, auth_device],
    )?;
    Ok(Caller { device_id, sender_id })
}

fn random_token() -> Result<Token> {
    Token::random(&mut linchpin_share_workflow::os_random).map_err(|_| unavailable())
}

/// Creates and stores an access token and a refresh token in one family.
fn issue_pair(tx: &Transaction<'_>, now: i64, device_id: &str, family_id: &str, family_expires_at: i64) -> Result<TokenPair> {
    let (access, refresh) = (random_token()?, random_token()?);
    let access_expires_at = (now + ACCESS_TTL).min(family_expires_at);
    let refresh_expires_at = (now + REFRESH_TTL).min(family_expires_at);
    for (token, kind, expires_at) in [(&access, "access", access_expires_at), (&refresh, "refresh", refresh_expires_at)] {
        tx.execute(
            "INSERT INTO tokens (hash, device_id, kind, family_id, family_expires_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![token_hash(token), device_id, kind, family_id, family_expires_at, expires_at],
        )?;
    }
    Ok(TokenPair { access, refresh, access_expires_at })
}

/// The key that seals the successor pair: derived from the old refresh token, so only a caller
/// holding that token can open it.
fn grace_cipher(old: &Token) -> Result<Aes256Gcm> {
    let mut key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, old.as_bytes()).expand(GRACE_INFO, key.as_mut()).map_err(|_| unavailable())?;
    Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| unavailable())
}

/// `nonce ‖ AES-256-GCM(access text ‖ refresh text ‖ expiry)`.
fn seal(old: &Token, pair: &TokenPair) -> Result<Vec<u8>> {
    let mut plain = Zeroizing::new(Vec::with_capacity(94));
    plain.extend_from_slice(pair.access.encode().as_bytes());
    plain.extend_from_slice(pair.refresh.encode().as_bytes());
    plain.extend_from_slice(&pair.access_expires_at.to_be_bytes());
    let mut nonce = [0u8; 12];
    linchpin_share_workflow::os_random(&mut nonce).map_err(|_| unavailable())?;
    let sealed = grace_cipher(old)?.encrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: &plain, aad: GRACE_INFO }).map_err(|_| unavailable())?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&sealed);
    Ok(out)
}

fn open(old: &Token, blob: &[u8]) -> Result<TokenPair> {
    let (nonce, sealed) = blob.split_at_checked(12).ok_or_else(unavailable)?;
    let nonce: [u8; 12] = nonce.try_into().map_err(|_| unavailable())?;
    let plain = Zeroizing::new(
        grace_cipher(old)?.decrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: sealed, aad: GRACE_INFO }).map_err(|_| unavailable())?,
    );
    let text = |range: std::ops::Range<usize>| plain.get(range).and_then(|b| std::str::from_utf8(b).ok()).ok_or_else(unavailable);
    let expiry: [u8; 8] = plain.get(86..94).and_then(|b| b.try_into().ok()).ok_or_else(unavailable)?;
    Ok(TokenPair {
        access: Token::parse(text(0..43)?).map_err(|_| unavailable())?,
        refresh: Token::parse(text(43..86)?).map_err(|_| unavailable())?,
        access_expires_at: i64::from_be_bytes(expiry),
    })
}

/// Deletes sealed successor pairs whose grace window is over.
pub(crate) fn purge_grace_keys(tx: &Transaction<'_>, now: i64) -> Result<()> {
    tx.execute("UPDATE tokens SET successor_sealed = NULL WHERE successor_sealed IS NOT NULL AND used_at < ?1", [now - GRACE])?;
    Ok(())
}

struct RefreshRow {
    device_id: String,
    sender_id: String,
    family_id: String,
    family_expires_at: i64,
    expires_at: i64,
    used_at: Option<i64>,
    successor: Option<Vec<u8>>,
    sealed: Option<Vec<u8>>,
    revoked: bool,
    disabled: bool,
}

enum Refreshed {
    Pair(TokenPair),
    Reuse,
}

impl Store {
    /// Exchanges an enrolment code for a device and its first token pair. The code is marked used
    /// in the same transaction, so it works once.
    pub fn enrol(&self, code: &str, device_name: &str) -> Result<(String, TokenPair)> {
        let raw = crate::base32::decode(code).ok_or(ApiError(ErrorCode::Unauthorized))?;
        let device_id = new_id("dev")?;
        let family_id = new_id("fam")?;
        self.tx(|tx, now| {
            let sender: Option<String> = tx
                .query_row(
                    "UPDATE enrol_codes SET used_at = ?1 WHERE code_hash = ?2 AND used_at IS NULL AND invalidated_at IS NULL AND expires_at > ?1 RETURNING sender_id",
                    params![now, sha256(&raw)],
                    |r| r.get(0),
                )
                .optional()?;
            let sender = sender.ok_or(ApiError(ErrorCode::Unauthorized))?;
            let disabled: bool = tx.query_row("SELECT disabled_at IS NOT NULL FROM senders WHERE id = ?1", [&sender], |r| r.get(0))?;
            if disabled {
                return Err(ErrorCode::Unauthorized.into());
            }
            tx.execute(
                "INSERT INTO devices (id, sender_id, name, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![device_id, sender, device_name, now],
            )?;
            let pair = issue_pair(tx, now, &device_id, &family_id, now + FAMILY_TTL)?;
            record(tx, now, Event { sender_id: Some(&sender), device_id: Some(&device_id), ..Event::new(EventKind::Enrolled) })?;
            Ok((device_id.clone(), pair))
        })
    }

    /// Rotates a refresh token (spec §7, steps 4 to 6).
    pub fn refresh(&self, presented: &Token) -> Result<TokenPair> {
        let hash = token_hash(presented);
        let outcome = self.tx(|tx, now| {
            let row = tx
                .query_row(
                    "SELECT t.device_id, d.sender_id, t.family_id, t.family_expires_at, t.expires_at, t.used_at, t.successor_sha256, t.successor_sealed, \
                            d.revoked_at IS NOT NULL, s.disabled_at IS NOT NULL \
                     FROM tokens t JOIN devices d ON d.id = t.device_id JOIN senders s ON s.id = d.sender_id \
                     WHERE t.hash = ?1 AND t.kind = 'refresh'",
                    [&hash],
                    |r| {
                        Ok(RefreshRow {
                            device_id: r.get(0)?,
                            sender_id: r.get(1)?,
                            family_id: r.get(2)?,
                            family_expires_at: r.get(3)?,
                            expires_at: r.get(4)?,
                            used_at: r.get(5)?,
                            successor: r.get(6)?,
                            sealed: r.get(7)?,
                            revoked: r.get(8)?,
                            disabled: r.get(9)?,
                        })
                    },
                )
                .optional()?
                .ok_or(ApiError(ErrorCode::Unauthorized))?;
            if row.revoked || row.disabled {
                return Err(ErrorCode::DeviceRevoked.into());
            }
            if row.expires_at <= now || row.family_expires_at <= now {
                return Err(ErrorCode::Unauthorized.into());
            }
            let outcome = match row.used_at {
                None => {
                    let pair = issue_pair(tx, now, &row.device_id, &row.family_id, row.family_expires_at)?;
                    let sealed = seal(presented, &pair)?;
                    tx.execute(
                        "UPDATE tokens SET used_at = ?1, successor_sha256 = ?2, successor_sealed = ?3 WHERE hash = ?4",
                        params![now, token_hash(&pair.refresh), sealed, hash],
                    )?;
                    record(tx, now, Event { sender_id: Some(&row.sender_id), device_id: Some(&row.device_id), ..Event::new(EventKind::Refreshed) })?;
                    Refreshed::Pair(pair)
                }
                Some(used_at) => replay_or_revoke(tx, now, presented, &row, used_at)?,
            };
            purge_grace_keys(tx, now)?;
            Ok(outcome)
        })?;
        match outcome {
            Refreshed::Pair(pair) => Ok(pair),
            Refreshed::Reuse => Err(ErrorCode::DeviceRevoked.into()),
        }
    }

    /// Removes sealed successor pairs whose window is over (the sweeper calls this).
    pub fn purge_grace_keys(&self) -> Result<()> {
        self.tx(purge_grace_keys)
    }
}

/// A used refresh token came back. Inside the grace window, while the successor is unused, the
/// caller gets the same successor pair. Otherwise the device is revoked.
fn replay_or_revoke(tx: &Transaction<'_>, now: i64, presented: &Token, row: &RefreshRow, used_at: i64) -> Result<Refreshed> {
    if now - used_at <= GRACE
        && let (Some(successor), Some(sealed)) = (&row.successor, &row.sealed)
    {
        let successor_used: Option<Option<i64>> = tx.query_row("SELECT used_at FROM tokens WHERE hash = ?1", [successor], |r| r.get(0)).optional()?;
        if successor_used == Some(None) {
            return Ok(Refreshed::Pair(open(presented, sealed)?));
        }
    }
    revoke_in_tx(tx, now, &row.device_id, &row.sender_id, "token_reuse")?;
    record(tx, now, Event { sender_id: Some(&row.sender_id), device_id: Some(&row.device_id), ..Event::new(EventKind::TokenReuse) })?;
    Ok(Refreshed::Reuse)
}
