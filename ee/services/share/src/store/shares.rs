//! Shares on the sender side: create, upload parts, commit, list and delete (spec §6.3).

use super::admin::{Event, EventKind, record};
use super::credentials::{Caller, authenticate};
use super::{Result, Store, purge_ciphertext, sha256, ts};
use crate::ApiError;
use linchpin_share_workflow::Error as WorkflowError;
use linchpin_share_workflow::header::Header;
use linchpin_share_workflow::keys::{Proof, ShareId};
use linchpin_share_workflow::wire::{
    CreateShareRequest, ErrorCode, Open, PartSpan, ShareList, ShareState, ShareSummary, Token, check_part, part_span,
};
use rusqlite::{OptionalExtension, Transaction, params};
use std::collections::HashMap;
use std::path::Path;

/// What `create_share` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateOutcome {
    /// A new uncommitted share.
    Created,
    /// An identical earlier request: the existing share, in whatever state it is now.
    Existing(ShareState),
}

/// Where an upload part goes, checked before the body is read.
#[derive(Debug, Clone, Copy)]
pub struct PartPlan {
    pub span: PartSpan,
}

struct ShareRow {
    device_id: String,
    idempotency_key: String,
    header_json: String,
    state: ShareState,
    expires_in_secs: i64,
    expires_at: i64,
}

fn parse_state(text: &str) -> Result<ShareState> {
    Ok(match text {
        "uploading" => ShareState::Uploading,
        "ready" => ShareState::Ready,
        "claimed" => ShareState::Claimed,
        "consumed" => ShareState::Consumed,
        "locked" => ShareState::Locked,
        "expired" => ShareState::Expired,
        _ => return Err(ErrorCode::ServiceUnavailable.into()),
    })
}

/// Loads a share the caller owns. A missing share is `not_available`, another sender's is `forbidden`.
fn load_owned(tx: &Transaction<'_>, caller: &Caller, id: &str) -> Result<ShareRow> {
    let row = tx
        .query_row(
            "SELECT sender_id, device_id, idempotency_key, header_json, state, expires_in_secs, expires_at FROM shares WHERE id = ?1",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, String>(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()?;
    let (sender_id, device_id, idempotency_key, header_json, state, expires_in_secs, expires_at) = row.ok_or(ApiError(ErrorCode::NotAvailable))?;
    if sender_id != caller.sender_id {
        return Err(ErrorCode::Forbidden.into());
    }
    Ok(ShareRow { device_id, idempotency_key, header_json, state: parse_state(&state)?, expires_in_secs, expires_at })
}

fn header_of(row: &ShareRow) -> Result<Header> {
    serde_json::from_str(&row.header_json).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))
}

/// Everything a receiver must check before it stores a share. A size over the limit is
/// `too_large`; any other fault is `invalid_request`.
fn validate_create(req: &CreateShareRequest, store: &Store) -> Result<u64> {
    if let Err(e) = req.validate() {
        return Err(match e {
            WorkflowError::InvalidHeader("total size") => ErrorCode::TooLarge,
            _ => ErrorCode::InvalidRequest,
        }
        .into());
    }
    let limits = store.limits();
    if req.expires_in_secs > limits.max_expiry_secs {
        return Err(ErrorCode::InvalidRequest.into());
    }
    let total: u64 = req.header.objects.iter().map(|o| o.size).sum();
    if total > limits.max_share_bytes {
        return Err(ErrorCode::TooLarge.into());
    }
    Ok(total)
}

/// The checked, serialised parts of a create request, made before the transaction.
pub(crate) struct PreparedCreate {
    header_json: String,
    request_hash: Vec<u8>,
    link: Proof,
    open: Proof,
    total: u64,
}

pub(crate) fn prepare_create(store: &Store, req: &CreateShareRequest) -> Result<PreparedCreate> {
    let total = validate_create(req, store)?;
    let header_json = serde_json::to_string(&req.header).map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
    let request_hash = sha256(&serde_json::to_vec(req).map_err(|_| ApiError(ErrorCode::InvalidRequest))?);
    let (link, open) = (Proof::parse(&req.link_proof)?, Proof::parse(&req.open_proof)?);
    Ok(PreparedCreate { header_json, request_hash, link, open, total })
}

impl Store {
    /// `POST /api/v1/shares`. Idempotent: the same ID, key and body return the existing share; any
    /// difference is `conflict`. A purged ID is `conflict` for good.
    pub fn create_share(&self, token: &Token, req: &CreateShareRequest) -> Result<CreateOutcome> {
        let prepared = prepare_create(self, req)?;
        self.tx(|tx, now| {
            let caller = authenticate(tx, token, now)?;
            self.create_in(tx, now, &caller, req, &prepared)
        })
    }

    /// The create writes for a resolved caller.
    pub(crate) fn create_in(
        &self,
        tx: &Transaction<'_>,
        now: i64,
        caller: &Caller,
        req: &CreateShareRequest,
        p: &PreparedCreate,
    ) -> Result<CreateOutcome> {
        {
            let reserved: Option<(String, String)> = tx
                .query_row("SELECT sender_id, device_id FROM verification_runs WHERE share_id = ?1", [&req.share_id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .optional()?;
            if reserved.is_some_and(|(sender, device)| sender != caller.sender_id || device != caller.device_id) {
                return Err(ErrorCode::Conflict.into());
            }
            let tombstoned: Option<i64> = tx.query_row("SELECT 1 FROM tombstones WHERE share_id = ?1", [&req.share_id], |r| r.get(0)).optional()?;
            if tombstoned.is_some() {
                return Err(ErrorCode::Conflict.into());
            }
            let existing: Option<(String, String, Vec<u8>, String)> = tx
                .query_row("SELECT sender_id, idempotency_key, request_hash, state FROM shares WHERE id = ?1", [&req.share_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .optional()?;
            if let Some((sender, key, hash, state)) = existing {
                let same = sender == caller.sender_id && key == req.idempotency_key && hash == p.request_hash;
                return if same { Ok(CreateOutcome::Existing(parse_state(&state)?)) } else { Err(ErrorCode::Conflict.into()) };
            }
            let open_shares: u32 =
                tx.query_row("SELECT COUNT(*) FROM shares WHERE device_id = ?1 AND state = 'uploading'", [&caller.device_id], |r| r.get(0))?;
            if open_shares >= self.limits().max_uncommitted_shares {
                return Err(ErrorCode::TooManyUploads.into());
            }
            tx.execute(
                "INSERT INTO shares (id, sender_id, device_id, idempotency_key, request_hash, header_json, link_hash, open_hash, read_once, has_password, \
                                     state, created_at, expires_in_secs, expires_at, total_size) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'uploading', ?11, ?12, ?13, ?14)",
                params![
                    req.share_id,
                    caller.sender_id,
                    caller.device_id,
                    req.idempotency_key,
                    p.request_hash,
                    p.header_json,
                    sha256(p.link.as_bytes()),
                    sha256(p.open.as_bytes()),
                    req.read_once,
                    req.header.kdf.is_some(),
                    now,
                    req.expires_in_secs as i64,
                    now + req.expires_in_secs as i64,
                    p.total as i64,
                ],
            )?;
            for object in &req.header.objects {
                tx.execute(
                    "INSERT INTO share_objects (share_id, idx, declared_size) VALUES (?1, ?2, ?3)",
                    params![req.share_id, object.i, object.size as i64],
                )?;
            }
            record(
                tx,
                now,
                Event {
                    sender_id: Some(&caller.sender_id),
                    device_id: Some(&caller.device_id),
                    share_id: Some(&req.share_id),
                    ..Event::new(EventKind::ShareCreated)
                },
            )?;
            Ok(CreateOutcome::Created)
        }
    }

    /// Checks a part upload before its body is read, so a bad request costs no disk. `declared_len`
    /// is the `Content-Length`, when the client sent one.
    pub fn plan_part(&self, token: &Token, id: &ShareId, object: u32, part: u32, declared_len: Option<u64>) -> Result<PartPlan> {
        self.tx(|tx, now| {
            let caller = authenticate(tx, token, now)?;
            plan_part_in(tx, &caller, id, object, part, declared_len)
        })
    }

    /// Stores a part: the file at `temp` (already written and synced) becomes the part. Every check
    /// is made again here, under the lock, so a part is written once and quotas hold.
    pub fn finish_part(&self, token: &Token, id: &ShareId, object: u32, part: u32, len: u64, temp: &Path) -> Result<()> {
        self.tx(|tx, now| {
            let caller = authenticate(tx, token, now)?;
            self.finish_part_in(tx, &caller, id, (object, part, len), temp)
        })
    }

    /// The part writes for a resolved caller. `(object, part, len)` is the part's place and size.
    pub(crate) fn finish_part_in(&self, tx: &Transaction<'_>, caller: &Caller, id: &ShareId, at: (u32, u32, u64), temp: &Path) -> Result<()> {
        let (object, part, len) = at;
        let id_text = id.encode();
        let share = load_owned(tx, caller, &id_text)?;
        check_upload(tx, &share, &id_text, object, part, Some(len))?;
        let held: i64 = tx.query_row(
            "SELECT COALESCE(SUM(o.received_size), 0) FROM share_objects o JOIN shares s ON s.id = o.share_id WHERE s.device_id = ?1 AND s.state = 'uploading'",
            [&share.device_id],
            |r| r.get(0),
        )?;
        if (held as u64).saturating_add(len) > self.limits().max_uncommitted_bytes {
            return Err(ErrorCode::TooManyUploads.into());
        }
        tx.execute("INSERT INTO share_parts (share_id, idx, part, size) VALUES (?1, ?2, ?3, ?4)", params![id_text, object, part, len as i64])?;
        tx.execute(
            "UPDATE share_objects SET received_size = received_size + ?1 WHERE share_id = ?2 AND idx = ?3",
            params![len as i64, id_text, object],
        )?;
        // The rename is the last step: if it fails, the transaction rolls back.
        std::fs::rename(temp, self.blobs()?.part_path(id, object, part))?;
        Ok(())
    }

    /// `POST …/commit`. Idempotent. Every object must be complete.
    pub fn commit_share(&self, token: &Token, id: &ShareId, idempotency_key: &str) -> Result<(ShareState, i64)> {
        let ready = self.tx(|tx, now| {
            let caller = authenticate(tx, token, now)?;
            self.commit_in(tx, now, &caller, id, idempotency_key)
        })?;
        ready.ok_or_else(|| ErrorCode::AllowanceExceeded.into())
    }

    /// The commit writes for a resolved caller. `None` when the plan allowance refuses.
    pub(crate) fn commit_in(
        &self,
        tx: &Transaction<'_>,
        now: i64,
        caller: &Caller,
        id: &ShareId,
        idempotency_key: &str,
    ) -> Result<Option<(ShareState, i64)>> {
        self.commit_in_inner(tx, now, caller, id, idempotency_key, false)
    }

    /// Only the in-process verification runner may use this path.
    pub(crate) fn commit_verification_share(&self, token: &Token, id: &ShareId, idempotency_key: &str) -> Result<(ShareState, i64)> {
        let ready = self.tx(|tx, now| {
            let caller = authenticate(tx, token, now)?;
            self.commit_in_inner(tx, now, &caller, id, idempotency_key, true)
        })?;
        ready.ok_or_else(|| ErrorCode::AllowanceExceeded.into())
    }

    fn commit_in_inner(
        &self,
        tx: &Transaction<'_>,
        now: i64,
        caller: &Caller,
        id: &ShareId,
        idempotency_key: &str,
        verification: bool,
    ) -> Result<Option<(ShareState, i64)>> {
        let id_text = id.encode();
        {
            let share = load_owned(tx, caller, &id_text)?;
            if verification {
                let bound: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM verification_runs WHERE share_id = ?1 AND sender_id = ?2 AND device_id = ?3)",
                    params![id_text, caller.sender_id, caller.device_id],
                    |row| row.get(0),
                )?;
                if !bound {
                    return Err(ErrorCode::Forbidden.into());
                }
            }
            if share.idempotency_key != idempotency_key {
                return Err(ErrorCode::Conflict.into());
            }
            match share.state {
                ShareState::Ready => return Ok(Some((ShareState::Ready, share.expires_at))),
                ShareState::Uploading => {}
                _ => return Err(ErrorCode::Conflict.into()),
            }
            let incomplete: i64 =
                tx.query_row("SELECT COUNT(*) FROM share_objects WHERE share_id = ?1 AND received_size != declared_size", [&id_text], |r| r.get(0))?;
            if incomplete > 0 {
                return Err(ErrorCode::Conflict.into());
            }
            let plan = self.plan.as_deref().ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
            if verification {
                plan.snapshot(tx, now)?;
            } else if !plan.record_publication(tx, now, &id_text)? {
                return Ok(None);
            }
            let expires_at = now + share.expires_in_secs;
            tx.execute("UPDATE shares SET state = 'ready', expires_at = ?1 WHERE id = ?2 AND state = 'uploading'", params![expires_at, id_text])?;
            record(
                tx,
                now,
                Event {
                    sender_id: Some(&caller.sender_id),
                    device_id: Some(&caller.device_id),
                    share_id: Some(&id_text),
                    ..Event::new(EventKind::ShareCommitted)
                },
            )?;
            Ok(Some((ShareState::Ready, expires_at)))
        }
    }

    /// `GET /api/v1/shares`: the caller's sender's own shares, with each open.
    pub fn list_shares(&self, token: &Token) -> Result<ShareList> {
        self.tx(|tx, now| {
            let caller = authenticate(tx, token, now)?;
            list_in(tx, &caller)
        })
    }
}

/// The newest opens kept for each share in a list. A link holder can claim a reusable share
/// many times, and its history must not push the sender's other shares out of the list.
/// The audit export has the full history.
const MAX_LISTED_OPENS: i64 = 50;

/// The list read for a resolved caller.
pub(crate) fn list_in(tx: &Transaction<'_>, caller: &Caller) -> Result<ShareList> {
    {
        let total: i64 = tx.query_row("SELECT COUNT(*) FROM shares WHERE sender_id = ?1", [&caller.sender_id], |r| r.get(0))?;
        // shortcut: capped at 500 rows; pagination deferred until a sender hits the limit
        let mut stmt = tx.prepare(
            "SELECT id, created_at, expires_at, read_once, has_password, total_size, state \
                 FROM shares WHERE sender_id = ?1 ORDER BY created_at DESC, id LIMIT 500",
        )?;
        let rows = stmt
            .query_map([&caller.sender_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // Batch all opens in one query instead of N+1 per share.
        let mut opens_by_id: HashMap<String, Vec<Open>> = HashMap::new();
        if !rows.is_empty() {
            // Pass share IDs as a JSON array; json_each is available in SQLite 3.38+.
            let ids_json =
                serde_json::to_string(&rows.iter().map(|(id, ..)| id).collect::<Vec<_>>()).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
            let mut ostmt = tx.prepare(
                "SELECT e.share_id, e.at, COALESCE(e.client_ip, ''), \
                            EXISTS (SELECT 1 FROM events c WHERE c.share_id = e.share_id AND c.kind = 'share_completed' \
                                    AND json_extract(c.detail_json, '$.claim') = json_extract(e.detail_json, '$.claim')) \
                     FROM (SELECT o.*, ROW_NUMBER() OVER (PARTITION BY o.share_id ORDER BY o.id DESC) AS newest \
                           FROM events o JOIN json_each(?1) j ON j.value = o.share_id WHERE o.kind = 'share_claimed') e \
                     WHERE e.newest <= ?2 ORDER BY e.id",
            )?;
            let orows = ostmt
                .query_map(params![ids_json, MAX_LISTED_OPENS], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (sid, at, ip, completed) in orows {
                opens_by_id.entry(sid).or_default().push(Open { at: ts(at)?, ip, completed });
            }
        }
        let mut shares = Vec::with_capacity(rows.len());
        for (share_id, created, expires, read_once, has_password, total, state) in rows {
            let opens = opens_by_id.remove(&share_id).unwrap_or_default();
            shares.push(ShareSummary {
                opens,
                share_id,
                created_at: ts(created)?,
                expires_at: ts(expires)?,
                read_once,
                has_password,
                total_size: total as u64,
                state: parse_state(&state)?,
            });
        }
        ShareList::bounded(shares, total as usize).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))
    }
}

impl Store {
    /// `DELETE /api/v1/shares/{id}`: removes the share and its ciphertext, and keeps a tombstone.
    pub fn delete_share(&self, token: &Token, id: &ShareId) -> Result<()> {
        let id_text = id.encode();
        self.tx(|tx, now| {
            let caller = authenticate(tx, token, now)?;
            delete_in(tx, now, &caller, &id_text)
        })?;
        self.remove_ciphertext(&[id_text]);
        Ok(())
    }
}

/// The delete writes for a resolved caller. The caller removes the ciphertext after commit.
pub(crate) fn delete_in(tx: &Transaction<'_>, now: i64, caller: &Caller, id_text: &str) -> Result<()> {
    load_owned(tx, caller, id_text)?;
    purge_ciphertext(tx, now, id_text)?;
    tx.execute("DELETE FROM shares WHERE id = ?1", [id_text])?;
    record(
        tx,
        now,
        Event {
            sender_id: Some(&caller.sender_id),
            device_id: Some(&caller.device_id),
            share_id: Some(id_text),
            ..Event::new(EventKind::ShareDeleted)
        },
    )?;
    Ok(())
}

/// The plan step for a resolved caller.
pub(crate) fn plan_part_in(
    tx: &Transaction<'_>,
    caller: &Caller,
    id: &ShareId,
    object: u32,
    part: u32,
    declared_len: Option<u64>,
) -> Result<PartPlan> {
    let id_text = id.encode();
    let share = load_owned(tx, caller, &id_text)?;
    let span = check_upload(tx, &share, &id_text, object, part, declared_len)?;
    Ok(PartPlan { span })
}

/// The checks shared by `plan_part` and `finish_part`.
fn check_upload(tx: &Transaction<'_>, share: &ShareRow, id_text: &str, object: u32, part: u32, len: Option<u64>) -> Result<PartSpan> {
    if share.state != ShareState::Uploading {
        return Err(ErrorCode::Conflict.into());
    }
    let header = header_of(share)?;
    let span = match len {
        Some(len) => check_part(&header, object, part, len)?,
        None => {
            let entry = header.objects.get(object as usize).ok_or(ApiError(ErrorCode::InvalidRequest))?;
            part_span(entry.size, part).ok_or(ApiError(ErrorCode::InvalidRequest))?
        }
    };
    let written: Option<i64> = tx
        .query_row("SELECT 1 FROM share_parts WHERE share_id = ?1 AND idx = ?2 AND part = ?3", params![id_text, object, part], |r| r.get(0))
        .optional()?;
    if written.is_some() {
        return Err(ErrorCode::Conflict.into());
    }
    Ok(span)
}
