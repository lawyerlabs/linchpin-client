//! Deployment-wide quota, recorded in the same transaction as publication.

use super::entitlement::{GrantSource, Observation, PlanStatus, observe_entitlement};
use super::{Result, Store};
use crate::{ApiError, entitlement::valid_installation_id};
use chrono::{DateTime, Datelike, Months};
use linchpin_share_workflow::wire::ErrorCode;
use rusqlite::{Transaction, params};
use std::collections::BTreeMap;
use std::sync::Arc;

const FREE_LIMIT: u64 = 5;

pub(super) struct PlanAuthority {
    deployment_id: String,
    trusted_keys: BTreeMap<String, [u8; 32]>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct ShareUsageModules {
    #[serde(flatten)]
    pub usage: ShareUsage,
    pub modules: Vec<linchpin_auth_client::entitlement::ModuleRow>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct ShareUsage {
    pub plan: PlanStatus,
    pub used: u64,
    /// Absent for a current paid Share grant.
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
    pub resets_at: i64,
    pub observed_at: i64,
    pub entitlement_expires_at: Option<i64>,
}

impl Store {
    /// Bind the entire Share router to one provisioned deployment. The
    /// composition root owns the configuration and key set.
    pub fn with_plan_authority(mut self, deployment_id: String, trusted_keys: BTreeMap<String, [u8; 32]>) -> Result<Self> {
        if !valid_installation_id(&deployment_id) {
            return Err(ErrorCode::InvalidRequest.into());
        }
        self.plan = Some(Arc::new(PlanAuthority { deployment_id, trusted_keys }));
        Ok(self)
    }

    /// Apply an activation already admitted by the private management handler.
    /// The deadline is measured from its Auth effect request, and checked
    /// after obtaining the SQLite transaction. Disclosure requires a fresh,
    /// separate Auth check at the management boundary.
    pub fn activate_bound_plan_before(&self, receipt: &str, effect_expires: std::time::Instant) -> Result<PlanStatus> {
        let plan = self.plan.as_deref().ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
        self.activate_plan_effect(&plan.deployment_id, receipt, |id| plan.trusted_keys.get(id).copied(), Some(effect_expires))
    }

    /// Service-owned snapshot for a caller already admitted by private staff
    /// authorization. Missing or unverifiable plans return unavailable.
    pub fn plan_usage(&self) -> Result<ShareUsage> {
        let plan = self.plan.as_deref().ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
        self.tx(|tx, now| plan.snapshot(tx, now).map(|(status, _, _)| status))
    }

    /// Module-aware snapshot for `?capabilities=modules.v1`: the legacy
    /// fields unchanged, plus one `share` row describing the effective
    /// grant. An uncapped grant reports `included`; a capped LM1 grant
    /// reports its monthly usage; Free and Expired keep their states.
    pub fn plan_usage_modules(&self) -> Result<ShareUsageModules> {
        let plan = self.plan.as_deref().ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
        self.tx(|tx, now| {
            let (usage, _, observation) = plan.snapshot(tx, now)?;
            let mut modules = vec![module_row(&usage, &observation)];
            modules.extend(observation.modules.iter().map(other_module_row));
            Ok(ShareUsageModules { modules, usage })
        })
    }
}

impl PlanAuthority {
    pub(super) fn snapshot(&self, tx: &Transaction<'_>, now: i64) -> Result<(ShareUsage, i64, Observation)> {
        let observation = observe_entitlement(tx, now, &self.deployment_id, |id| self.trusted_keys.get(id).copied())?;
        let plan = observation.status;
        // Legacy responses keep legacy semantics: `limit` is only the Free
        // allowance. A capped LM1 grant enforces through `observation`, not
        // through this legacy field.
        let limit = match plan {
            PlanStatus::Free | PlanStatus::Expired => Some(FREE_LIMIT),
            PlanStatus::Active => None,
            PlanStatus::Unavailable => return Err(ErrorCode::ServiceUnavailable.into()),
        };
        let date = DateTime::from_timestamp(now, 0).and_then(|now| now.date_naive().with_day(1)).ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
        let boundary = |date: chrono::NaiveDate| date.and_hms_opt(0, 0, 0).map(|midnight| midnight.and_utc().timestamp());
        let month_start = boundary(date).ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
        let resets_at = date.checked_add_months(Months::new(1)).and_then(boundary).ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
        let used = tx.query_row("SELECT COUNT(*) FROM publication_usage WHERE month_start = ?1", [month_start], |row| row.get(0))?;
        Ok((
            ShareUsage {
                plan,
                used,
                limit,
                remaining: limit.map(|limit| limit.saturating_sub(used)),
                resets_at,
                observed_at: now,
                entitlement_expires_at: observation.expires_at,
            },
            month_start,
            observation,
        ))
    }

    /// The monthly publication cap in force for the effective grant: the Free
    /// allowance, an LM1 `monthly_limit`, or `None` when unlimited (LP2 or
    /// an uncapped LM1 grant).
    fn enforcement_limit(observation: &Observation) -> Option<u64> {
        match observation.status {
            PlanStatus::Free | PlanStatus::Expired => Some(FREE_LIMIT),
            PlanStatus::Active => match observation.source {
                GrantSource::Module => observation.monthly_limit,
                _ => None,
            },
            PlanStatus::Unavailable => None,
        }
    }

    /// The caller commits this transaction even on quota refusal so a verified
    /// time observation cannot be rolled back along with a denied publication.
    pub(super) fn record_publication(&self, tx: &Transaction<'_>, now: i64, share_id: &str) -> Result<bool> {
        let (status, month_start, observation) = self.snapshot(tx, now)?;
        if Self::enforcement_limit(&observation).is_some_and(|limit| status.used >= limit) {
            return Ok(false);
        }
        tx.execute("INSERT INTO publication_usage (share_id, month_start) VALUES (?1, ?2)", params![share_id, month_start])?;
        Ok(true)
    }
}

/// Build the single `share` row for a module-aware response. The row
/// validates against `observed_at` by construction: usage fields are
/// present exactly for Free, AllowanceUsed and capped LM1 grants.
fn module_row(usage: &ShareUsage, observation: &Observation) -> linchpin_auth_client::entitlement::ModuleRow {
    use linchpin_auth_client::entitlement::{ModuleId, ModuleRow, ModuleState};
    let usage_fields = |limit: u64| {
        let remaining = limit.saturating_sub(usage.used);
        (
            Some(usage.used),
            Some(limit),
            Some(remaining),
            Some(usage.resets_at),
            if remaining == 0 { ModuleState::AllowanceUsed } else { ModuleState::Free },
        )
    };
    let (state, expires_at, used, limit, remaining, resets_at) = match observation.status {
        PlanStatus::Active => match observation.source {
            GrantSource::Module => match observation.monthly_limit {
                Some(limit) if limit > 0 => {
                    let (used, limit, remaining, resets_at, state) = usage_fields(limit);
                    (state, None, used, limit, remaining, resets_at)
                }
                _ => (ModuleState::Included, observation.expires_at, None, None, None, None),
            },
            _ => (ModuleState::Included, observation.expires_at, None, None, None, None),
        },
        PlanStatus::Expired => (ModuleState::Expired, observation.expires_at, None, None, None, None),
        PlanStatus::Free => {
            let (used, limit, remaining, resets_at, state) = usage_fields(FREE_LIMIT);
            (state, None, used, limit, remaining, resets_at)
        }
        PlanStatus::Unavailable => (ModuleState::Unavailable, None, None, None, None, None),
    };
    ModuleRow { module: ModuleId::Share, state, expires_at, used, limit, remaining, resets_at }
}

/// Row for a verified non-`share` module grant. Chat and the gateway have no
/// metered cap in v1 (ADR 0019 decision 7); other modules report state only
/// here — their owning services enforce their own ledgers.
fn other_module_row(grant: &linchpin_auth_client::entitlement::ModuleGrant) -> linchpin_auth_client::entitlement::ModuleRow {
    use linchpin_auth_client::entitlement::{ModuleRow, ModuleState, Validity};
    ModuleRow {
        module: grant.module,
        state: match grant.validity {
            Validity::Current => ModuleState::Included,
            Validity::Expired => ModuleState::Expired,
        },
        expires_at: Some(grant.expires_at),
        used: None,
        limit: None,
        remaining: None,
        resets_at: None,
    }
}
