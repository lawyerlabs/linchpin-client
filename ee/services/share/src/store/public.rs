//! The public surface on the store side (spec §6.4, §6.5): info, claim, object reads and
//! completion. A missing, expired, consumed or locked share and a wrong link proof all give
//! `not_available`, after the same work: one lookup, one hash and one constant-time compare.

use super::admin::{Event, EventKind, record};
use super::{Result, Store, new_id, purge_ciphertext, sha256, token_hash};
use crate::ApiError;
use linchpin_share_workflow::header::Header;
use linchpin_share_workflow::keys::{Proof, ShareId};
use linchpin_share_workflow::wire::{ErrorCode, Token, part_count, part_span};
use rusqlite::{OptionalExtension, Transaction, params};
use std::path::PathBuf;
use subtle::ConstantTimeEq;

/// A claim token lasts 15 minutes (spec §6.5).
pub const CLAIM_TTL: i64 = 900;

/// Compared against when no share matches, so an unknown ID costs the same work as a wrong proof.
const NO_HASH: [u8; 32] = [0; 32];

/// What a recipient learns from `info`.
#[derive(Debug, Clone)]
pub struct ShareInfo {
    pub header: Header,
    pub expires_at: i64,
    pub read_once: bool,
    pub has_password: bool,
}

/// What `claim` did.
#[derive(Debug)]
pub enum ClaimOutcome {
    Claimed {
        token: Token,
        expires_at: i64,
    },
    /// The link proof was right and the open proof wrong. The attempt is counted.
    WrongProof {
        attempts_remaining: u32,
    },
}

/// The files that hold one object's ciphertext, in order, with how many bytes each holds.
#[derive(Debug, Clone)]
pub struct ObjectRead {
    pub size: u64,
    pub parts: Vec<(PathBuf, u64)>,
}

struct OpenRow {
    sender_id: String,
    device_id: String,
    open_hash: Vec<u8>,
    header_json: String,
    read_once: bool,
    has_password: bool,
    expires_at: i64,
}

fn proof_matches(proof: &Proof, stored: &[u8]) -> bool {
    sha256(proof.as_bytes()).as_slice().ct_eq(stored).into()
}

/// Loads a share a recipient may open now, if `link` matches its link proof.
fn load_open(tx: &Transaction<'_>, id: &str, link: &Proof, now: i64) -> Result<OpenRow> {
    let row = tx
        .query_row(
            "SELECT link_hash, sender_id, device_id, open_hash, header_json, read_once, has_password, expires_at FROM shares \
             WHERE id = ?1 AND state = 'ready' AND expires_at > ?2",
            params![id, now],
            |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    OpenRow {
                        sender_id: r.get(1)?,
                        device_id: r.get(2)?,
                        open_hash: r.get(3)?,
                        header_json: r.get(4)?,
                        read_once: r.get(5)?,
                        has_password: r.get(6)?,
                        expires_at: r.get(7)?,
                    },
                ))
            },
        )
        .optional()?;
    let stored = row.as_ref().map_or(&NO_HASH[..], |(hash, _)| hash.as_slice());
    let matches = proof_matches(link, stored);
    match row {
        Some((_, row)) if matches => Ok(row),
        _ => Err(ErrorCode::NotAvailable.into()),
    }
}

/// A claim that is live and belongs to share `id`. Anything else is `unauthorized`.
struct LiveClaim {
    id: String,
    completed: bool,
}

fn live_claim(tx: &Transaction<'_>, token: &Token, id: &str, now: i64) -> Result<LiveClaim> {
    let row: Option<(String, String, i64, Option<i64>)> = tx
        .query_row("SELECT id, share_id, expires_at, completed_at FROM claims WHERE token_hash = ?1", [token_hash(token)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    match row {
        Some((claim, share, expires_at, completed)) if share == id && expires_at > now => Ok(LiveClaim { id: claim, completed: completed.is_some() }),
        _ => Err(ErrorCode::Unauthorized.into()),
    }
}

/// The share of a live claim still holds ciphertext: it is `ready`, or `claimed` (read-once).
/// The sender and device that own it.
fn readable(tx: &Transaction<'_>, id: &str) -> Result<(String, String, bool)> {
    let row: Option<(String, String, bool)> = tx
        .query_row("SELECT sender_id, device_id, read_once FROM shares WHERE id = ?1 AND state IN ('ready', 'claimed')", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    row.ok_or_else(|| ErrorCode::NotAvailable.into())
}

impl Store {
    /// `POST /v1/shares/{id}/info`. Reads only: it never consumes the share.
    pub fn share_info(&self, id: &ShareId, link: &Proof) -> Result<ShareInfo> {
        let id_text = id.encode();
        self.tx(|tx, now| {
            let row = load_open(tx, &id_text, link, now)?;
            let header = serde_json::from_str(&row.header_json).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
            Ok(ShareInfo { header, expires_at: row.expires_at, read_once: row.read_once, has_password: row.has_password })
        })
    }

    /// `POST /v1/shares/{id}/claim`. Checks `link` first, then `open`. A wrong `open` counts an
    /// attempt; the last allowed attempt locks the share and purges its ciphertext. A read-once
    /// share can be claimed once: the state change is a single conditional update.
    pub fn claim(&self, id: &ShareId, link: &Proof, open: &Proof, client_ip: &str) -> Result<ClaimOutcome> {
        let id_text = id.encode();
        let max = self.limits().max_wrong_attempts;
        let (outcome, purged) = self.tx(|tx, now| {
            let row = load_open(tx, &id_text, link, now)?;
            if !proof_matches(open, &row.open_hash) {
                let attempts: u32 = tx.query_row(
                    "UPDATE shares SET wrong_attempts = wrong_attempts + 1 WHERE id = ?1 AND state = 'ready' RETURNING wrong_attempts",
                    [&id_text],
                    |r| r.get(0),
                )?;
                let locked = attempts >= max;
                if locked {
                    tx.execute("UPDATE shares SET state = 'locked' WHERE id = ?1 AND state = 'ready'", [&id_text])?;
                    purge_ciphertext(tx, now, &id_text)?;
                    record(
                        tx,
                        now,
                        Event {
                            sender_id: Some(&row.sender_id),
                            device_id: Some(&row.device_id),
                            share_id: Some(&id_text),
                            ..Event::new(EventKind::ShareLocked)
                        },
                    )?;
                }
                return Ok((ClaimOutcome::WrongProof { attempts_remaining: max.saturating_sub(attempts) }, locked));
            }
            let token = Token::random(&mut linchpin_share_workflow::os_random).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
            let claim_id = new_id("clm")?;
            let expires_at = now + CLAIM_TTL;
            if row.read_once {
                let won = tx.execute(
                    "UPDATE shares SET state = 'claimed', claim_expires_at = ?1 WHERE id = ?2 AND state = 'ready' AND expires_at > ?3",
                    params![expires_at, id_text, now],
                )?;
                if won != 1 {
                    return Err(ErrorCode::NotAvailable.into());
                }
            }
            tx.execute(
                "INSERT INTO claims (token_hash, id, share_id, expires_at) VALUES (?1, ?2, ?3, ?4)",
                params![token_hash(&token), claim_id, id_text, expires_at],
            )?;
            let detail = format!("{{\"claim\":\"{claim_id}\"}}");
            record(
                tx,
                now,
                Event {
                    sender_id: Some(&row.sender_id),
                    device_id: Some(&row.device_id),
                    share_id: Some(&id_text),
                    client_ip: Some(client_ip),
                    detail: &detail,
                    ..Event::new(EventKind::ShareClaimed)
                },
            )?;
            Ok((ClaimOutcome::Claimed { token, expires_at }, false))
        })?;
        if purged {
            self.remove_ciphertext(&[id_text]);
        }
        Ok(outcome)
    }

    /// `GET /v1/shares/{id}/objects/{i}`: where object `object` lives, for a live claim.
    pub fn read_object(&self, token: &Token, id: &ShareId, object: u32) -> Result<ObjectRead> {
        let id_text = id.encode();
        let blobs = self.blobs()?.clone();
        self.tx(|tx, now| {
            live_claim(tx, token, &id_text, now)?;
            readable(tx, &id_text)?;
            let size: Option<i64> = tx
                .query_row("SELECT declared_size FROM share_objects WHERE share_id = ?1 AND idx = ?2", params![id_text, object], |r| r.get(0))
                .optional()?;
            let size = size.ok_or(ApiError(ErrorCode::InvalidRequest))? as u64;
            let count = u32::try_from(part_count(size)).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
            let parts = (0..count)
                .map(|p| part_span(size, p).map(|span| (blobs.part_path(id, object, p), span.len)))
                .collect::<Option<Vec<_>>>()
                .ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
            Ok(ObjectRead { size, parts })
        })
    }

    /// `POST /v1/shares/{id}/complete`. Records the completion once per claim. For a read-once
    /// share it purges the ciphertext. A repeat with the same claim changes nothing.
    pub fn complete(&self, token: &Token, id: &ShareId, client_ip: &str) -> Result<()> {
        let id_text = id.encode();
        let purged = self.tx(|tx, now| {
            let claim = live_claim(tx, token, &id_text, now)?;
            if claim.completed {
                return Ok(false);
            }
            let (sender_id, device_id, read_once) = readable(tx, &id_text)?;
            tx.execute("UPDATE claims SET completed_at = ?1 WHERE token_hash = ?2", params![now, token_hash(token)])?;
            let detail = format!("{{\"claim\":\"{}\"}}", claim.id);
            record(
                tx,
                now,
                Event {
                    sender_id: Some(&sender_id),
                    device_id: Some(&device_id),
                    share_id: Some(&id_text),
                    client_ip: Some(client_ip),
                    detail: &detail,
                    ..Event::new(EventKind::ShareCompleted)
                },
            )?;
            if read_once {
                tx.execute("UPDATE shares SET state = 'consumed' WHERE id = ?1 AND state = 'claimed'", [&id_text])?;
                purge_ciphertext(tx, now, &id_text)?;
            }
            Ok(read_once)
        })?;
        if purged {
            self.remove_ciphertext(&[id_text]);
        }
        Ok(())
    }
}
