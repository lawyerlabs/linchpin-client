//! The sweeper (spec §6.6) and audit retention (spec §6.11). It runs every minute. It reloads the
//! firm's limits first. It purges
//! uncommitted shares after an hour, expired shares that hold no live claim, and read-once shares
//! whose claim window ended without `complete`. It deletes audit rows once the firm's retention
//! ends, but keeps tombstones for good. It never touches a share with a live claim.

use super::admin::{Event, EventKind, record};
use super::credentials::purge_grace_keys;
use super::verification::{RUN_TTL, remove_run};
use super::{Result, Store, purge_ciphertext};
use crate::ApiError;
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::wire::ErrorCode;
use rusqlite::{OptionalExtension, Transaction, params};

/// An uncommitted share is purged one hour after it was created.
pub const UNCOMMITTED_TTL: i64 = 3600;
/// Audit retention when the firm has not set one: one year.
pub const DEFAULT_RETENTION_DAYS: u32 = 365;
/// The longest retention the admin can set: 100 years.
pub const MAX_RETENTION_DAYS: u32 = 36_500;

const RETENTION_KEY: &str = "retention_days";

/// `(id, sender_id, device_id)` of each share a query selects.
fn select_shares(tx: &Transaction<'_>, sql: &str, now: i64) -> Result<Vec<(String, String, String)>> {
    let mut stmt = tx.prepare(sql)?;
    let rows = stmt.query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

fn expired_event(tx: &Transaction<'_>, now: i64, (id, sender, device): &(String, String, String), reason: &str) -> Result<()> {
    let detail = format!("{{\"reason\":\"{reason}\"}}");
    record(
        tx,
        now,
        Event { sender_id: Some(sender), device_id: Some(device), share_id: Some(id), detail: &detail, ..Event::new(EventKind::ShareExpired) },
    )
}

fn retention_in_tx(tx: &Transaction<'_>) -> Result<u32> {
    let days: Option<i64> = tx.query_row("SELECT value FROM settings WHERE key = ?1", [RETENTION_KEY], |r| r.get(0)).optional()?;
    Ok(days.and_then(|d| u32::try_from(d).ok()).unwrap_or(DEFAULT_RETENTION_DAYS))
}

impl Store {
    /// One sweeper pass.
    pub fn sweep(&self) -> Result<()> {
        self.reload_limits()?;
        let purged = self.tx(|tx, now| {
            let mut purged = Vec::new();

            let mut stmt = tx.prepare("SELECT share_id FROM verification_runs WHERE created_at <= ?1")?;
            let stale_runs = stmt.query_map([now.saturating_sub(RUN_TTL)], |row| row.get::<_, String>(0))?.collect::<std::result::Result<Vec<_>, _>>()?;
            drop(stmt);
            for id in stale_runs {
                remove_run(tx, now, &id)?;
                purged.push(id);
            }

            let stale = select_shares(tx, "SELECT id, sender_id, device_id FROM shares WHERE state = 'uploading' AND created_at <= ?1 - 3600", now)?;
            for share in stale {
                purge_ciphertext(tx, now, &share.0)?;
                tx.execute("DELETE FROM shares WHERE id = ?1", [&share.0])?;
                expired_event(tx, now, &share, "uncommitted")?;
                purged.push(share.0);
            }

            let expired = select_shares(
                tx,
                "SELECT id, sender_id, device_id FROM shares s WHERE state = 'ready' AND expires_at <= ?1 \
                 AND NOT EXISTS (SELECT 1 FROM claims c WHERE c.share_id = s.id AND c.expires_at > ?1)",
                now,
            )?;
            for share in expired {
                tx.execute("UPDATE shares SET state = 'expired' WHERE id = ?1", [&share.0])?;
                purge_ciphertext(tx, now, &share.0)?;
                expired_event(tx, now, &share, "expired")?;
                purged.push(share.0);
            }

            let unfinished = select_shares(tx, "SELECT id, sender_id, device_id FROM shares WHERE state = 'claimed' AND claim_expires_at <= ?1", now)?;
            for share in unfinished {
                tx.execute("UPDATE shares SET state = 'consumed' WHERE id = ?1", [&share.0])?;
                purge_ciphertext(tx, now, &share.0)?;
                expired_event(tx, now, &share, "claim_window")?;
                purged.push(share.0);
            }

            tx.execute("DELETE FROM claims WHERE expires_at <= ?1", [now])?;
            purge_grace_keys(tx, now)?;

            let cutoff = now - i64::from(retention_in_tx(tx)?) * 86_400;
            tx.execute(
                "DELETE FROM events WHERE at < ?1 AND (share_id IS NULL OR NOT EXISTS (SELECT 1 FROM shares s WHERE s.id = events.share_id AND s.expires_at >= ?1))",
                [cutoff],
            )?;
            Ok(purged)
        })?;
        self.remove_ciphertext(&purged);
        self.remove_orphans()
    }

    /// Removes share folders whose share no longer holds ciphertext: what a failed cleanup left.
    fn remove_orphans(&self) -> Result<()> {
        let Ok(blobs) = self.blobs() else { return Ok(()) };
        let Ok(entries) = std::fs::read_dir(blobs.root()) else { return Ok(()) };
        for entry in entries.flatten() {
            let Some(id) = entry.file_name().to_str().and_then(|n| ShareId::parse(n).ok()) else { continue };
            let id_text = id.encode();
            let live = self.tx(|tx, _| {
                let found: Option<i64> = tx
                    .query_row("SELECT 1 FROM shares WHERE id = ?1 AND state IN ('uploading', 'ready', 'claimed')", [&id_text], |r| r.get(0))
                    .optional()?;
                Ok(found.is_some())
            })?;
            if !live {
                self.remove_ciphertext(&[id_text]);
            }
        }
        Ok(())
    }

    /// The firm's audit retention, in days.
    pub fn retention_days(&self) -> Result<u32> {
        self.tx(|tx, _| retention_in_tx(tx))
    }

    /// Sets the firm's audit retention. The sweeper deletes audit rows older than this.
    pub fn set_retention_days(&self, days: u32) -> Result<()> {
        if days == 0 || days > MAX_RETENTION_DAYS {
            return Err(ApiError(ErrorCode::InvalidRequest));
        }
        self.tx(|tx, _| {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![RETENTION_KEY, i64::from(days)],
            )?;
            Ok(())
        })
    }
}
