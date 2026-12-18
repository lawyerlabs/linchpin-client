//! The deployment's plan: one singleton row, explicit Free provisioning,
//! activation of a signed Share entitlement receipt, and the status a trusted
//! internal caller reads back (plan-usage-proposed.md and `crate::entitlement`).
//!
//! Re-verify the stored receipt before exposing plan status. Observing a
//! verified plan advances the durable clock high-water in the same store
//! transaction so moving time backward cannot restore expired coverage.

use super::{Result, Store};
use crate::ApiError;
use crate::entitlement::{self, Validity};
use linchpin_share_workflow::wire::ErrorCode;
use rusqlite::{OptionalExtension, Transaction, params};

/// What a trusted caller learns about a deployment's plan. Carries no receipt
/// bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// Provisioned Free: no activated grant, so the Free allowance applies.
    Free,
    /// A current Share grant: the Share creation cap is removed.
    Active,
    /// A Share grant past its expiry: the Free allowance applies.
    Expired,
    /// No usable state: unprovisioned, corrupt, wrongly bound or unverifiable.
    Unavailable,
}

/// The singleton plan row as stored.
struct PlanRow {
    deployment_id: String,
    receipt: Option<String>,
    revision: i64,
    clock_high_water: i64,
}

fn load(tx: &Transaction<'_>) -> Result<Option<PlanRow>> {
    Ok(tx
        .query_row("SELECT deployment_id, receipt, revision, clock_high_water FROM plan WHERE id = 1", [], |r| {
            Ok(PlanRow { deployment_id: r.get(0)?, receipt: r.get(1)?, revision: r.get(2)?, clock_high_water: r.get(3)? })
        })
        .optional()?)
}

/// Whether a stored row is internally consistent: a bound deployment, a
/// non-negative revision and high-water, and a receipt exactly when a positive
/// revision is recorded.
fn consistent(row: &PlanRow) -> bool {
    entitlement::valid_installation_id(&row.deployment_id)
        && row.revision >= 0
        && row.clock_high_water > 0
        && match (&row.receipt, row.revision) {
            (None, 0) => true,
            (Some(_), revision) => revision > 0,
            (None, _) => false,
        }
}

fn status_of(validity: Validity) -> PlanStatus {
    match validity {
        Validity::Current => PlanStatus::Active,
        Validity::Expired => PlanStatus::Expired,
    }
}

impl Store {
    /// Explicitly provisions this deployment as Free: one idempotent step an
    /// operator runs outside Admin. The UUID must be canonical. A store already
    /// bound to another deployment is a conflict, never an overwrite.
    pub fn provision_free_plan(&self, deployment_id: &str) -> Result<()> {
        if !entitlement::valid_installation_id(deployment_id) {
            return Err(ErrorCode::InvalidRequest.into());
        }
        self.tx(|tx, now| {
            if now <= 0 {
                return Err(ErrorCode::ServiceUnavailable.into());
            }
            match load(tx)? {
                None => {
                    let history: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM shares WHERE state != 'uploading')
                           OR EXISTS(SELECT 1 FROM tombstones)
                           OR EXISTS(SELECT 1 FROM publication_usage)",
                        [],
                        |row| row.get(0),
                    )?;
                    if history {
                        return Err(ErrorCode::Conflict.into());
                    }
                    tx.execute(
                        "INSERT INTO plan (id, deployment_id, receipt, revision, clock_high_water) VALUES (1, ?1, NULL, 0, ?2)",
                        params![deployment_id, now],
                    )?;
                }
                Some(row) => {
                    if !consistent(&row) {
                        return Err(ErrorCode::ServiceUnavailable.into());
                    }
                    if row.deployment_id != deployment_id {
                        return Err(ErrorCode::Conflict.into());
                    }
                    if now < row.clock_high_water {
                        return Err(ErrorCode::ServiceUnavailable.into());
                    }
                    tx.execute("UPDATE plan SET clock_high_water = ?1 WHERE id = 1", params![now])?;
                }
            }
            Ok(())
        })
    }

    /// Activates a signed LP1 or LP2 receipt bound to this deployment, scoped to Share:
    /// only a receipt granting `share.unlimited_creations` is accepted. The stored
    /// revision only moves up. An exact retry of the stored receipt is a no-op
    /// that returns its truthful status, current or expired; different bytes at
    /// the same revision, or any lower revision, conflict. An invalid receipt and
    /// any broken state change nothing.
    pub fn activate_plan(&self, deployment_id: &str, receipt: &str, trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>) -> Result<PlanStatus> {
        self.activate_plan_effect(deployment_id, receipt, trusted_key, None)
    }

    pub(super) fn activate_plan_effect(
        &self,
        deployment_id: &str,
        receipt: &str,
        trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>,
        effect_expires: Option<std::time::Instant>,
    ) -> Result<PlanStatus> {
        self.tx(|tx, now| {
            if effect_expires.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
                return Err(ErrorCode::ServiceUnavailable.into());
            }
            let row = load(tx)?.ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
            if !consistent(&row) || row.deployment_id != deployment_id {
                return Err(ErrorCode::ServiceUnavailable.into());
            }
            if now < row.clock_high_water {
                return Err(ErrorCode::ServiceUnavailable.into());
            }
            let verified = entitlement::verify(receipt, deployment_id, now, trusted_key).map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
            if !verified.share_unlimited {
                return Err(ErrorCode::InvalidRequest.into());
            }
            if row.receipt.as_deref() == Some(receipt) {
                if verified.revision != row.revision {
                    return Err(ErrorCode::ServiceUnavailable.into());
                }
                // Exact retry: keep the stored grant, advance the observed time and
                // report the receipt's real status, which may now be expired.
                tx.execute("UPDATE plan SET clock_high_water = ?1 WHERE id = 1", params![now])?;
                return Ok(status_of(verified.validity));
            }
            match verified.validity {
                Validity::Expired => Err(ErrorCode::InvalidRequest.into()),
                Validity::Current if verified.revision > row.revision => {
                    tx.execute(
                        "UPDATE plan SET receipt = ?1, revision = ?2, clock_high_water = ?3 WHERE id = 1",
                        params![receipt, verified.revision, now],
                    )?;
                    Ok(PlanStatus::Active)
                }
                Validity::Current => Err(ErrorCode::Conflict.into()),
            }
        })
    }

    /// The plan for `deployment_id`. The stored receipt is re-verified against the
    /// trusted keys and its revision must equal the stored revision, so a removed
    /// key, a wrong binding or a tampered row is `Unavailable`, never a stale
    /// grant. An unprovisioned or corrupt store is `Unavailable` too.
    pub fn plan_status(&self, deployment_id: &str, trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>) -> Result<PlanStatus> {
        self.tx(|tx, now| observe_plan(tx, now, deployment_id, trusted_key).map(|(status, _)| status))
    }
}

/// Observe entitlement from within the publication transaction.
pub(super) fn observe_plan(
    tx: &Transaction<'_>,
    now: i64,
    deployment_id: &str,
    trusted_key: impl FnOnce(&str) -> Option<[u8; 32]>,
) -> Result<(PlanStatus, Option<i64>)> {
    let Some(row) = load(tx)? else { return Ok((PlanStatus::Unavailable, None)) };
    if !consistent(&row) || row.deployment_id != deployment_id || now < row.clock_high_water {
        return Ok((PlanStatus::Unavailable, None));
    }
    let observation = if let Some(receipt) = row.receipt.as_deref() {
        let Ok(verified) = entitlement::verify(receipt, deployment_id, now, trusted_key) else {
            return Ok((PlanStatus::Unavailable, None));
        };
        if verified.revision != row.revision || !verified.share_unlimited {
            return Ok((PlanStatus::Unavailable, None));
        }
        (status_of(verified.validity), Some(verified.expires_at))
    } else {
        (PlanStatus::Free, None)
    };
    if now > row.clock_high_water {
        tx.execute("UPDATE plan SET clock_high_water = ?1 WHERE id = 1", params![now])?;
    }
    Ok(observation)
}
