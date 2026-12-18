//! The notice queue and its delivery worker (plan D6): a new-device notice is
//! queued in the same transaction that creates the session (the challenge
//! core) and delivered later. The queue carries no credentials — recipient,
//! event label and timestamps only; the login code never enters it. Delivery
//! happens strictly outside any transaction: the worker selects a bounded due
//! batch, sends each message, then marks the outcome in its own transaction.
//! A crash between send and mark can therefore deliver a notice twice; the
//! queue is at-least-once, never exactly-once. Invariant: one active worker
//! per database. There is no lease, so two workers on the same database would
//! both select and send the same due notice.

use crate::error::AuthError;
use crate::mail::{self, MailTransport};
use crate::store::Store;
use rusqlite::{TransactionBehavior, params};
use std::sync::Arc;

/// How many due notices one worker pass may pick up: a bound, not tuning.
const NOTICE_BATCH: u32 = 16;

/// Upper bound any caller may request from [`Store::due_notices`].
const DUE_LIMIT_CAP: u32 = 64;

/// Bounded retry timing (plan D6): the delay doubles per failed attempt from
/// 60 seconds and is capped at 900 seconds, so an undeliverable notice retries
/// forever but never busier than once a quarter hour.
const RETRY_BASE: i64 = 60;
const RETRY_CAP: i64 = 900;

/// One queued notice, as delivery needs it.
#[derive(Debug, Clone)]
pub struct NoticeRecord {
    pub id: String,
    /// The member's stored address, validated when it was written and
    /// re-validated at the delivery boundary.
    pub recipient: String,
    /// Fixed event label (`new_session`).
    pub event: String,
    /// When the notice was queued: the time the message names.
    pub created_at: i64,
    /// The member-chosen device name for `new_device` notices.
    pub device_label: Option<String>,
}

/// What one worker pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeliveryReport {
    pub delivered: u32,
    pub failed: u32,
}

impl Store {
    /// Due notices, oldest first, at most `limit` rows (capped at
    /// [`DUE_LIMIT_CAP`]). A plain read, no transaction: one statement.
    pub fn due_notices(&self, limit: u32) -> Result<Vec<NoticeRecord>, AuthError> {
        let limit = limit.min(DUE_LIMIT_CAP);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let now = self.clock.now();
        let mut stmt = self.conn.prepare(
            "SELECT n.id, u.email, n.event, n.created_at, n.device_label \
             FROM notices n JOIN users u ON u.id = n.user_id \
             WHERE n.delivered = 0 AND n.deliver_after <= ?1 \
             ORDER BY n.deliver_after, n.id LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![now, limit], |row| {
            Ok(NoticeRecord { id: row.get(0)?, recipient: row.get(1)?, event: row.get(2)?, created_at: row.get(3)?, device_label: row.get(4)? })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)
    }

    /// Marks one notice delivered and records the audit outcome in the same
    /// write transaction. Repeating the call on an already-delivered or unknown
    /// notice changes nothing.
    pub fn mark_notice_delivered(&mut self, notice_id: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute("UPDATE notices SET delivered = 1 WHERE id = ?1 AND delivered = 0", params![notice_id])?;
        if updated == 1 {
            tx.execute("INSERT INTO audit_events (at, event, outcome) VALUES (?1, 'notice_delivery', 'succeeded')", params![now])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records one failed attempt — attempts + 1 and a bounded retry delay —
    /// and the failed audit outcome in the same write transaction. The delay
    /// is computed from the row's own attempt count inside the update. Not
    /// idempotent: each call on an undelivered notice counts one more attempt.
    /// A call on a delivered or unknown notice changes nothing.
    pub fn mark_notice_failed(&mut self, notice_id: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            &format!(
                "UPDATE notices SET attempts = attempts + 1, \
                 deliver_after = ?2 + MIN({RETRY_BASE} * (1 << MIN(attempts, 4)), {RETRY_CAP}) \
                 WHERE id = ?1 AND delivered = 0"
            ),
            params![notice_id, now],
        )?;
        if updated == 1 {
            tx.execute("INSERT INTO audit_events (at, event, outcome) VALUES (?1, 'notice_delivery', 'failed')", params![now])?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// The delivery worker. It owns its own [`Store`] — its own SQLite connection —
/// so a slow send holds no other connection and no global lock: the serving
/// path keeps working while a delivery runs. The router starts this worker on
/// its own thread and calls [`NoticeWorker::run_due`] in a loop with a pause;
/// this slice provides the pass, not the thread.
pub struct NoticeWorker {
    store: Store,
    transport: Arc<dyn MailTransport>,
}

impl NoticeWorker {
    /// Builds a worker from its own store instance and the transport.
    pub fn new(store: Store, transport: Arc<dyn MailTransport>) -> Self {
        Self { store, transport }
    }

    /// Runs one bounded pass: up to [`NOTICE_BATCH`] due notices, each sent
    /// outside any transaction and then marked in its own transaction. A send
    /// failure is a marked outcome, never a failed pass; only a store error
    /// aborts the pass with `Err`.
    pub fn run_due(&mut self) -> Result<DeliveryReport, AuthError> {
        let due = self.store.due_notices(NOTICE_BATCH)?;
        let mut report = DeliveryReport::default();
        for notice in due {
            let outcome = match notice.event.as_str() {
                "new_session" => {
                    let message = mail::new_session_message(&notice.recipient, notice.created_at);
                    message.and_then(|message| self.transport.deliver(&notice.recipient, &message))
                }
                "new_device" => {
                    let label = notice.device_label.as_deref().unwrap_or_default();
                    let message = mail::new_device_message(&notice.recipient, label, notice.created_at);
                    message.and_then(|message| self.transport.deliver(&notice.recipient, &message))
                }
                // Only fixed labels are ever written; an unknown one means a
                // bug, so fail the pass rather than retry a message that
                // cannot be composed.
                _ => return Err(AuthError::DataDirectory("unknown notice event label")),
            };
            match outcome {
                Ok(()) => {
                    self.store.mark_notice_delivered(&notice.id)?;
                    report.delivered += 1;
                }
                // Both mail outcomes mark a failed attempt; the queue decides
                // the retry, not the pass.
                Err(_) => {
                    self.store.mark_notice_failed(&notice.id)?;
                    report.failed += 1;
                }
            }
        }
        Ok(report)
    }
}
