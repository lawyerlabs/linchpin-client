//! Senders, enrolment codes, device revocation and the audit events (spec §6.10, §6.11). These
//! are the operations the admin commands (step 3c) wrap; the credential tests call them directly.

use super::{Gated, Result, Store, new_id, sha256};
use crate::ApiError;
use crate::base32;
use linchpin_share_workflow::wire::ErrorCode;
use rusqlite::{OptionalExtension, Transaction, params};
use std::time::Instant;

/// The audit event kinds of spec §6.7.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Enrolled,
    Refreshed,
    DeviceRevoked,
    TokenReuse,
    ShareCreated,
    ShareCommitted,
    ShareClaimed,
    ShareCompleted,
    ShareDeleted,
    ShareExpired,
    ShareLocked,
    EnrolmentCodeIssued,
    SenderDisabled,
    SenderEnabled,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Enrolled => "enrolled",
            EventKind::Refreshed => "refreshed",
            EventKind::DeviceRevoked => "device_revoked",
            EventKind::TokenReuse => "token_reuse",
            EventKind::ShareCreated => "share_created",
            EventKind::ShareCommitted => "share_committed",
            EventKind::ShareClaimed => "share_claimed",
            EventKind::ShareCompleted => "share_completed",
            EventKind::ShareDeleted => "share_deleted",
            EventKind::ShareExpired => "share_expired",
            EventKind::ShareLocked => "share_locked",
            EventKind::EnrolmentCodeIssued => "enrolment_code_issued",
            EventKind::SenderDisabled => "sender_disabled",
            EventKind::SenderEnabled => "sender_enabled",
        }
    }
}

/// One event to record. `detail` is JSON and never holds content or file names.
pub(crate) struct Event<'a> {
    pub kind: EventKind,
    pub sender_id: Option<&'a str>,
    pub device_id: Option<&'a str>,
    pub share_id: Option<&'a str>,
    /// Only claim and completion events carry the recipient's IP address.
    pub client_ip: Option<&'a str>,
    pub detail: &'a str,
}

impl<'a> Event<'a> {
    pub fn new(kind: EventKind) -> Self {
        Self { kind, sender_id: None, device_id: None, share_id: None, client_ip: None, detail: "{}" }
    }
}

pub(crate) fn record(tx: &Transaction<'_>, now: i64, e: Event<'_>) -> Result<()> {
    let synthetic = if let Some(sender) = e.sender_id {
        tx.query_row("SELECT EXISTS(SELECT 1 FROM verification_runs WHERE sender_id = ?1)", [sender], |row| row.get::<_, bool>(0))?
    } else {
        false
    };
    let detail = if synthetic {
        let mut detail: serde_json::Value = serde_json::from_str(e.detail).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
        detail.as_object_mut().ok_or(ApiError(ErrorCode::ServiceUnavailable))?.insert("synthetic_verification".into(), true.into());
        Some(serde_json::to_string(&detail).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?)
    } else {
        None
    };
    tx.execute(
        "INSERT INTO events (at, kind, sender_id, device_id, share_id, client_ip, detail_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![now, e.kind.as_str(), e.sender_id, e.device_id, e.share_id, e.client_ip, detail.as_deref().unwrap_or(e.detail)],
    )?;
    Ok(())
}

/// Revokes a device and records why. A device that is already revoked stays as it was.
pub(crate) fn revoke_in_tx(tx: &Transaction<'_>, now: i64, device_id: &str, sender_id: &str, reason: &str) -> Result<()> {
    let changed =
        tx.execute("UPDATE devices SET revoked_at = ?1, revoke_reason = ?2 WHERE id = ?3 AND revoked_at IS NULL", params![now, reason, device_id])?;
    if changed == 1 {
        tx.execute("UPDATE tokens SET successor_sealed = NULL WHERE device_id = ?1", [device_id])?;
        let detail = format!("{{\"reason\":\"{reason}\"}}");
        record(tx, now, Event { sender_id: Some(sender_id), device_id: Some(device_id), detail: &detail, ..Event::new(EventKind::DeviceRevoked) })?;
    }
    Ok(())
}

/// Returned by [`Store::add_linked_sender_gated`] to distinguish created from existing-disabled.
pub enum AddLinkedOutcome {
    Created(String),
    /// An existing disabled sender: the caller should enable it.
    ExistingDisabled(String),
}

pub(super) fn add_linked_sender_in(
    tx: &Transaction<'_>,
    now: i64,
    auth_installation_id: &str,
    auth_user_id: &str,
    display_name: &str,
) -> Result<AddLinkedOutcome> {
    if display_name.trim().is_empty() || display_name.len() > 200 {
        return Err(ErrorCode::InvalidRequest.into());
    }
    let linked: Option<(String, Option<i64>)> = tx
        .query_row(
            "SELECT id, disabled_at FROM senders WHERE auth_installation_id = ?1 AND auth_user_id = ?2",
            params![auth_installation_id, auth_user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match linked {
        // Enabled sender already exists: conflict (preserve today's behaviour).
        Some((_id, None)) => return Err(ErrorCode::Conflict.into()),
        // Disabled sender: surface it so the caller can enable.
        Some((id, Some(_))) => return Ok(AddLinkedOutcome::ExistingDisabled(id)),
        None => {}
    }
    let id = new_id("snd")?;
    tx.execute(
        "INSERT INTO senders (id, display_name, email, created_at, auth_installation_id, auth_user_id) VALUES (?1, ?2, '', ?3, ?4, ?5)",
        params![id, display_name, now, auth_installation_id, auth_user_id],
    )?;
    Ok(AddLinkedOutcome::Created(id))
}

fn disable_checked_in(tx: &Transaction<'_>, now: i64, sender_id: &str, prepared: &SenderLink) -> Result<()> {
    let current: Option<(Option<String>, Option<String>, Option<i64>)> = tx
        .query_row("SELECT auth_installation_id, auth_user_id, disabled_at FROM senders WHERE id = ?1", [sender_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let (installation, user, was_disabled) = current.ok_or(ApiError(ErrorCode::NotAvailable))?;
    if installation != prepared.auth_installation_id || user != prepared.auth_user_id {
        return Err(ErrorCode::NotAvailable.into());
    }
    tx.execute("UPDATE senders SET disabled_at = COALESCE(disabled_at, ?1) WHERE id = ?2", params![now, sender_id])?;
    if was_disabled.is_none() {
        record(tx, now, Event { sender_id: Some(sender_id), ..Event::new(EventKind::SenderDisabled) })?;
    }
    Ok(())
}

fn enable_sender_in(tx: &Transaction<'_>, now: i64, sender_id: &str) -> Result<()> {
    let exists: Option<i64> = tx.query_row("SELECT 1 FROM senders WHERE id = ?1", [sender_id], |r| r.get(0)).optional()?;
    if exists.is_none() {
        return Err(ErrorCode::NotAvailable.into());
    }
    // Idempotent: enabling an already-enabled sender is a no-op (no event).
    let changed = tx.execute("UPDATE senders SET disabled_at = NULL WHERE id = ?1 AND disabled_at IS NOT NULL", [sender_id])?;
    if changed == 1 {
        // Disable only blocks at use time, so clearing it would revive old devices and codes.
        // Retire them here: the member enrols a device again (#382).
        let devices: Vec<String> = tx
            .prepare("SELECT id FROM devices WHERE sender_id = ?1 AND revoked_at IS NULL")?
            .query_map([sender_id], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        for device in &devices {
            revoke_in_tx(tx, now, device, sender_id, "sender_disabled")?;
        }
        tx.execute(
            "UPDATE enrol_codes SET invalidated_at = ?1 WHERE sender_id = ?2 AND used_at IS NULL AND invalidated_at IS NULL",
            params![now, sender_id],
        )?;
        record(tx, now, Event { sender_id: Some(sender_id), ..Event::new(EventKind::SenderEnabled) })?;
    }
    Ok(())
}

fn random_code() -> Result<[u8; 16]> {
    let mut raw = [0u8; 16];
    linchpin_share_workflow::os_random(&mut raw).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
    Ok(raw)
}

fn issue_code_in(tx: &Transaction<'_>, now: i64, sender_id: &str, link_check: Option<(&str, &str)>, raw: &[u8; 16]) -> Result<EnrolCode> {
    let link: Option<(Option<String>, Option<String>, Option<i64>)> = tx
        .query_row("SELECT auth_installation_id, auth_user_id, disabled_at FROM senders WHERE id = ?1", [sender_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let (linked_installation, linked_user, disabled) = link.ok_or(ApiError(ErrorCode::NotAvailable))?;
    if disabled.is_some() {
        return Err(ErrorCode::NotAvailable.into());
    }
    if let Some((installation, user)) = link_check
        && (linked_installation.as_deref() != Some(installation) || linked_user.as_deref() != Some(user))
    {
        return Err(ErrorCode::Conflict.into());
    }
    let expires_at = now + ENROL_CODE_TTL;
    // At most one pending code per sender: issuing a code retires every other pending
    // one, expired or not (share-admin-proposed §Enrolment codes).
    tx.execute(
        "UPDATE enrol_codes SET invalidated_at = ?1 WHERE sender_id = ?2 AND used_at IS NULL AND invalidated_at IS NULL",
        params![now, sender_id],
    )?;
    let hash = sha256(raw);
    tx.execute("INSERT INTO enrol_codes (code_hash, sender_id, expires_at) VALUES (?1, ?2, ?3)", params![hash, sender_id, expires_at])?;
    Ok(EnrolCode { code: base32::encode_grouped(raw), expires_at, hash })
}

fn revoke_device_in(tx: &Transaction<'_>, now: i64, device_id: &str) -> Result<()> {
    let sender: Option<String> = tx.query_row("SELECT sender_id FROM devices WHERE id = ?1", [device_id], |r| r.get(0)).optional()?;
    let sender = sender.ok_or(ApiError(ErrorCode::NotAvailable))?;
    revoke_in_tx(tx, now, device_id, &sender, "admin")
}

/// A single-use enrolment code, as shown to the admin.
#[derive(Debug, Clone)]
pub struct EnrolCode {
    /// Grouped base32, for example `ABCD-EFGH-IJKL-MNOP-QRST-UV`.
    pub code: String,
    pub expires_at: i64,
    /// The stored hash. It identifies this row for the pre-release recheck; never sent.
    pub hash: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SenderInfo {
    pub sender_id: String,
    pub display_name: String,
    pub linked: bool,
    #[serde(skip_serializing)]
    pub auth_user_id: Option<String>,
    pub disabled_at: Option<i64>,
}

/// A sender's Auth link and whether it is disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderLink {
    pub auth_installation_id: Option<String>,
    pub auth_user_id: Option<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SenderPage {
    pub senders: Vec<SenderInfo>,
    pub next_after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub sender_id: String,
    pub name: String,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
    pub revoke_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub sender_id: Option<String>,
    pub device_id: Option<String>,
    pub share_id: Option<String>,
    pub client_ip: Option<String>,
    pub detail_json: String,
}

fn device_rows(tx: &Transaction<'_>, sender_id: Option<&str>) -> Result<Vec<DeviceInfo>> {
    let mut stmt = tx.prepare(
        "SELECT id, sender_id, name, created_at, revoked_at, revoke_reason FROM devices WHERE (?1 IS NULL OR sender_id = ?1) ORDER BY created_at, id",
    )?;
    let rows = stmt.query_map([sender_id], |r| {
        Ok(DeviceInfo {
            id: r.get(0)?,
            sender_id: r.get(1)?,
            name: r.get(2)?,
            created_at: r.get(3)?,
            revoked_at: r.get(4)?,
            revoke_reason: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

/// Enrolment codes live for 15 minutes.
pub const ENROL_CODE_TTL: i64 = 900;

impl Store {
    /// Adds a sender and returns its ID.
    pub fn add_sender(&self, display_name: &str, email: &str) -> Result<String> {
        if display_name.trim().is_empty() || display_name.len() > 200 || !email.contains('@') || email.len() > 320 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let id = new_id("snd")?;
        self.tx(|tx, now| {
            tx.execute("INSERT INTO senders (id, display_name, email, created_at) VALUES (?1, ?2, ?3, ?4)", params![id, display_name, email, now])?;
            Ok(())
        })?;
        Ok(id)
    }

    /// Adds a sender linked to an Auth user that Auth has just confirmed. The link check and the
    /// insert share one write transaction, so two adds for one user cannot both commit.
    /// `Err(Conflict)` names an existing enabled link; the caller reads it with [`Store::sender_for_user`].
    /// A disabled existing sender returns its ID so the caller can offer to enable it.
    pub fn add_linked_sender(&self, auth_installation_id: &str, auth_user_id: &str, display_name: &str) -> Result<String> {
        self.tx(|tx, now| match add_linked_sender_in(tx, now, auth_installation_id, auth_user_id, display_name)? {
            AddLinkedOutcome::Created(id) | AddLinkedOutcome::ExistingDisabled(id) => Ok(id),
        })
    }

    /// [`Store::add_linked_sender`] for a management write: the write starts only within the gate
    /// from `sent`, the `effect` check's send. Returns `Err(Conflict)` for an existing enabled
    /// sender; returns `Ok` with the existing ID for a disabled sender.
    pub fn add_linked_sender_gated(
        &self,
        sent: Instant,
        auth_installation_id: &str,
        auth_user_id: &str,
        display_name: &str,
    ) -> std::result::Result<AddLinkedOutcome, Gated> {
        self.tx_gated(sent, |tx, now| add_linked_sender_in(tx, now, auth_installation_id, auth_user_id, display_name))
    }

    /// The sender already linked to an Auth user, if any.
    pub fn sender_for_user(&self, auth_installation_id: &str, auth_user_id: &str) -> Result<Option<String>> {
        self.read(|tx| {
            Ok(tx
                .query_row(
                    "SELECT id FROM senders WHERE auth_installation_id = ?1 AND auth_user_id = ?2",
                    params![auth_installation_id, auth_user_id],
                    |r| r.get(0),
                )
                .optional()?)
        })
    }

    /// Lists a bounded page of senders in stable ID order, including disabled senders.
    /// The cursor is the last returned ID and carries no authority.
    pub fn senders(&self, after: Option<&str>) -> Result<SenderPage> {
        const PAGE_SIZE: usize = 100;
        self.read(|tx| {
            let mut stmt =
                tx.prepare("SELECT id, display_name, auth_user_id IS NOT NULL, disabled_at, auth_user_id FROM senders s WHERE id > ?1 AND NOT EXISTS (SELECT 1 FROM verification_runs v WHERE v.sender_id = s.id) ORDER BY id LIMIT ?2")?;
            let rows = stmt.query_map(params![after.unwrap_or_default(), PAGE_SIZE + 1], |row| {
                Ok(SenderInfo { sender_id: row.get(0)?, display_name: row.get(1)?, linked: row.get(2)?, disabled_at: row.get(3)?, auth_user_id: row.get(4)? })
            })?;
            let mut senders = rows.collect::<std::result::Result<Vec<_>, _>>()?;
            let has_more = senders.len() > PAGE_SIZE;
            senders.truncate(PAGE_SIZE);
            let next_after = senders.last().filter(|_| has_more).map(|sender| sender.sender_id.clone());
            Ok(SenderPage { senders, next_after })
        })
    }

    /// Disables a sender: every device of the sender stops working at once.
    pub fn disable_sender(&self, sender_id: &str) -> Result<()> {
        self.tx(|tx, now| {
            let changed = tx.execute("UPDATE senders SET disabled_at = COALESCE(disabled_at, ?1) WHERE id = ?2", params![now, sender_id])?;
            if changed == 0 {
                return Err(ErrorCode::NotAvailable.into());
            }
            Ok(())
        })
    }

    /// Disables a sender only while its Auth link is still the prepared one. The check and the
    /// update share one write transaction. A sender already disabled stays disabled (idempotent).
    /// `Err(NotAvailable)` means the sender is missing or its link changed since the prepare read.
    pub fn disable_sender_checked(&self, sender_id: &str, prepared: &SenderLink) -> Result<()> {
        self.tx(|tx, now| disable_checked_in(tx, now, sender_id, prepared))
    }

    /// [`Store::disable_sender_checked`] for a management write, gated from `sent`.
    pub fn disable_sender_checked_gated(&self, sent: Instant, sender_id: &str, prepared: &SenderLink) -> std::result::Result<(), Gated> {
        self.tx_gated(sent, |tx, now| disable_checked_in(tx, now, sender_id, prepared))
    }

    /// Re-enables a disabled sender. Already-enabled is idempotent (no event). Unknown: `Err(NotAvailable)`.
    /// Revoked devices and used/invalidated enrolment codes are NOT restored.
    pub fn enable_sender(&self, sender_id: &str) -> Result<()> {
        self.tx(|tx, now| enable_sender_in(tx, now, sender_id))
    }

    /// [`Store::enable_sender`] for a management write, gated from `sent`.
    pub fn enable_sender_gated(&self, sent: Instant, sender_id: &str) -> std::result::Result<(), Gated> {
        self.tx_gated(sent, |tx, now| enable_sender_in(tx, now, sender_id))
    }

    /// Makes a single-use code (128 bits, 15 minutes). Only its hash is stored.
    pub fn create_enrol_code(&self, sender_id: &str) -> Result<EnrolCode> {
        self.issue_code(sender_id, None)
    }

    /// Issues a code only while the sender is enabled and still linked to the checked Auth
    /// installation and user. The check runs inside the write transaction, so a concurrent disable
    /// or relink cannot slip in. `Err(NotAvailable)` means the sender is gone or disabled;
    /// `Err(Conflict)` means the link moved or was never made.
    pub fn issue_linked_code(&self, sender_id: &str, auth_installation_id: &str, auth_user_id: &str) -> Result<EnrolCode> {
        self.issue_code(sender_id, Some((auth_installation_id, auth_user_id)))
    }

    /// [`Store::issue_linked_code`] for a management write, gated from `sent`. It records the
    /// `enrolment_code_issued` event in the same transaction. The event never holds the code.
    pub fn issue_linked_code_gated(
        &self,
        sent: Instant,
        sender_id: &str,
        auth_installation_id: &str,
        auth_user_id: &str,
    ) -> std::result::Result<EnrolCode, Gated> {
        let raw = random_code()?;
        self.tx_gated(sent, |tx, now| {
            let code = issue_code_in(tx, now, sender_id, Some((auth_installation_id, auth_user_id)), &raw)?;
            record(tx, now, Event { sender_id: Some(sender_id), ..Event::new(EventKind::EnrolmentCodeIssued) })?;
            Ok(code)
        })
    }

    fn issue_code(&self, sender_id: &str, link_check: Option<(&str, &str)>) -> Result<EnrolCode> {
        let raw = random_code()?;
        self.tx(|tx, now| issue_code_in(tx, now, sender_id, link_check, &raw))
    }

    /// True while the code row is still pending (unused, not invalidated) and the sender is
    /// enabled. Read before a code is released, after the disclosure allow.
    pub fn code_still_pending(&self, sender_id: &str, hash: &[u8]) -> Result<bool> {
        self.read(|tx| {
            let pending: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM enrol_codes e JOIN senders s ON s.id = e.sender_id \
                     WHERE e.code_hash = ?1 AND e.sender_id = ?2 AND e.used_at IS NULL AND e.invalidated_at IS NULL \
                     AND s.disabled_at IS NULL",
                    params![hash, sender_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(pending.is_some())
        })
    }

    /// The sender's Auth link and disabled state, for the prepare read. `None` for an unknown ID.
    pub fn sender_link(&self, sender_id: &str) -> Result<Option<SenderLink>> {
        self.read(|tx| {
            Ok(tx
                .query_row("SELECT auth_installation_id, auth_user_id, disabled_at FROM senders WHERE id = ?1", [sender_id], |r| {
                    Ok(SenderLink { auth_installation_id: r.get(0)?, auth_user_id: r.get(1)?, disabled: r.get::<_, Option<i64>>(2)?.is_some() })
                })
                .optional()?)
        })
    }

    pub fn devices(&self, sender_id: Option<&str>) -> Result<Vec<DeviceInfo>> {
        self.tx(|tx, _| device_rows(tx, sender_id))
    }

    /// One sender's devices, read after confirming the sender exists in the same snapshot.
    /// `Ok(None)` for an unknown sender.
    pub fn sender_devices(&self, sender_id: &str) -> Result<Option<Vec<DeviceInfo>>> {
        self.read(|tx| {
            let exists: Option<i64> = tx.query_row("SELECT 1 FROM senders WHERE id = ?1", [sender_id], |r| r.get(0)).optional()?;
            if exists.is_none() {
                return Ok(None);
            }
            Ok(Some(device_rows(tx, Some(sender_id))?))
        })
    }

    /// True only when the database holds exactly one installation row and it matches the configured
    /// product ID, Auth installation and firm. Any other state fails closed.
    pub fn installation_matches(&self, product_installation_id: &str, auth_installation_id: &str, firm_id: &str) -> Result<bool> {
        self.read(|tx| {
            let mut stmt = tx.prepare("SELECT id, auth_installation_id, firm_key FROM installation")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            let rows = rows.collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(matches!(rows.as_slice(), [(id, auth, firm)] if id == product_installation_id && auth == auth_installation_id && firm == firm_id))
        })
    }

    /// Bind once; existing links without a binding need operator reconciliation.
    pub fn provision_management_binding(&self, product: &str, auth: &str, firm: &str) -> Result<()> {
        let valid = |id: &str, prefix: &str| {
            id.strip_prefix(prefix).is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        };
        if !valid(product, "lps_") || !valid(auth, "lpa_") || firm != "firm" {
            return Err(ErrorCode::InvalidRequest.into());
        }
        self.tx(|tx, _| {
            let mut statement = tx.prepare("SELECT id, auth_installation_id, firm_key FROM installation")?;
            let rows = statement
                .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if let [(id, issuer, key)] = rows.as_slice() {
                return if id == product && issuer == auth && key == firm { Ok(()) } else { Err(ErrorCode::Conflict.into()) };
            }
            if !rows.is_empty() {
                return Err(ErrorCode::Conflict.into());
            }
            let linked: i64 =
                tx.query_row("SELECT COUNT(*) FROM senders WHERE auth_user_id IS NOT NULL OR auth_installation_id IS NOT NULL", [], |row| {
                    row.get(0)
                })?;
            if linked != 0 {
                return Err(ErrorCode::Conflict.into());
            }
            tx.execute("INSERT INTO installation (id, auth_installation_id, firm_key) VALUES (?1, ?2, ?3)", params![product, auth, firm])?;
            Ok(())
        })
    }

    /// The sender that owns a device, for the prepare read. `None` for an unknown device.
    pub fn device_sender(&self, device_id: &str) -> Result<Option<String>> {
        self.read(|tx| Ok(tx.query_row("SELECT sender_id FROM devices WHERE id = ?1", [device_id], |r| r.get(0)).optional()?))
    }

    /// Revokes a device for good. The device must enrol again.
    pub fn revoke_device(&self, device_id: &str) -> Result<()> {
        self.tx(|tx, now| revoke_device_in(tx, now, device_id))
    }

    /// [`Store::revoke_device`] for a management write, gated from `sent`.
    pub fn revoke_device_gated(&self, sent: Instant, device_id: &str) -> std::result::Result<(), Gated> {
        self.tx_gated(sent, |tx, now| revoke_device_in(tx, now, device_id))
    }

    /// Events from `since` (Unix seconds, inclusive) on, oldest first, for one sender or all.
    pub fn events(&self, since: Option<i64>, sender_id: Option<&str>) -> Result<Vec<EventRow>> {
        let mut rows = Vec::new();
        self.for_each_event(since, sender_id, |row| {
            rows.push(row.clone());
            Ok::<(), ApiError>(())
        })?;
        Ok(rows)
    }

    /// Calls `f` with each event from `since` on, oldest first, as it is read: the export never
    /// holds every row in memory. It reads one snapshot and takes no write lock. An `Err` from
    /// `f` stops the export and is returned.
    pub fn for_each_event<E: From<ApiError>>(
        &self,
        since: Option<i64>,
        sender_id: Option<&str>,
        mut f: impl FnMut(&EventRow) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.read(|tx| {
            let mut stmt = tx
                .prepare(
                    "SELECT id, at, kind, sender_id, device_id, share_id, client_ip, detail_json FROM events \
                     WHERE at >= COALESCE(?1, 0) AND (?2 IS NULL OR sender_id = ?2) ORDER BY id",
                )
                .map_err(ApiError::from)?;
            let rows = stmt
                .query_map(params![since, sender_id], |r| {
                    Ok(EventRow {
                        id: r.get(0)?,
                        at: r.get(1)?,
                        kind: r.get(2)?,
                        sender_id: r.get(3)?,
                        device_id: r.get(4)?,
                        share_id: r.get(5)?,
                        client_ip: r.get(6)?,
                        detail_json: r.get(7)?,
                    })
                })
                .map_err(ApiError::from)?;
            for row in rows {
                f(&row.map_err(ApiError::from)?)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;
    use crate::config::Limits;
    use crate::store::GATE;
    use std::time::Duration;

    type Test = std::result::Result<(), ApiError>;

    fn store() -> std::result::Result<(Store, tempfile::TempDir), ApiError> {
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let store = Store::open_in_memory(dir.path(), std::sync::Arc::new(ManualClock::new(1_000)), Limits::default())?;
        Ok((store, dir))
    }

    fn bind(store: &Store, id: &str, auth: &str, firm: &str) -> Test {
        store
            .conn
            .lock()
            .map_err(|_| ApiError::from(ErrorCode::NotAvailable))?
            .execute("INSERT INTO installation (id, auth_installation_id, firm_key) VALUES (?1, ?2, ?3)", params![id, auth, firm])?;
        Ok(())
    }

    #[test]
    fn binding_matches_only_the_exact_single_row() -> Test {
        let (store, _dir) = store()?;
        assert!(!store.installation_matches("pi", "lpa", "firm")?, "no row must fail closed");
        bind(&store, "pi", "lpa", "firm")?;
        assert!(store.installation_matches("pi", "lpa", "firm")?);
        assert!(!store.installation_matches("pi", "lpa", "other")?, "firm mismatch must fail closed");
        assert!(!store.installation_matches("pi", "lpx", "firm")?, "auth mismatch must fail closed");
        assert!(!store.installation_matches("px", "lpa", "firm")?, "product mismatch must fail closed");
        bind(&store, "pj", "lpa", "firm")?;
        assert!(!store.installation_matches("pi", "lpa", "firm")?, "two rows must fail closed");
        Ok(())
    }

    #[test]
    fn binding_provision_is_idempotent_and_refuses_rebinding_or_lost_history() -> Test {
        let (bound, _dir) = store()?;
        let share = "lps_00000000000000000000000000000001";
        let auth = "lpa_00000000000000000000000000000002";
        let other = "lpa_00000000000000000000000000000003";
        bound.provision_management_binding(share, auth, "firm")?;
        bound.provision_management_binding(share, auth, "firm")?;
        assert!(bound.provision_management_binding(share, other, "firm").is_err());
        assert!(bound.installation_matches(share, auth, "firm")?);

        let (unbound, _dir) = store()?;
        unbound.add_linked_sender(auth, "usr_synthetic", "Synthetic")?;
        assert!(unbound.provision_management_binding(share, auth, "firm").is_err());
        assert!(!unbound.installation_matches(share, auth, "firm")?);
        Ok(())
    }

    #[test]
    fn expired_gate_writes_nothing() -> Test {
        let (store, _dir) = store()?;
        let sender = store.add_linked_sender("lpa", "usr_one", "Synthetic")?;
        let stale = Instant::now() - (GATE + Duration::from_secs(1));
        assert!(matches!(store.issue_linked_code_gated(stale, &sender, "lpa", "usr_one"), Err(Gated::Expired)));
        assert!(matches!(store.revoke_device_gated(stale, "dev_missing"), Err(Gated::Expired)));
        let codes: i64 =
            store
                .conn
                .lock()
                .map_err(|_| ApiError::from(ErrorCode::NotAvailable))?
                .query_row("SELECT COUNT(*) FROM enrol_codes", [], |r| r.get(0))?;
        assert_eq!(codes, 0, "an expired gate must not issue a code");
        Ok(())
    }

    #[test]
    fn issued_code_is_audited_without_plaintext() -> Test {
        let (store, _dir) = store()?;
        let sender = store.add_linked_sender("lpa", "usr_one", "Synthetic")?;
        let code = match store.issue_linked_code_gated(Instant::now(), &sender, "lpa", "usr_one") {
            Ok(code) => code,
            Err(_) => return Err(ApiError::from(ErrorCode::NotAvailable)),
        };
        let events = store.events(None, Some(&sender))?;
        let issued: Vec<_> = events.iter().filter(|e| e.kind == "enrolment_code_issued").collect();
        assert_eq!(issued.len(), 1, "one audit event per issued code");
        assert!(!issued[0].detail_json.contains(&code.code), "audit detail must not hold the plaintext code");
        Ok(())
    }
}
