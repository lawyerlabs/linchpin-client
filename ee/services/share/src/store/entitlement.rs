//! The deployment's plan: one singleton row, explicit Free provisioning,
//! activation of a signed Share entitlement receipt, and the status a trusted
//! internal caller reads back (plan-usage-proposed.md and `crate::entitlement`).
//!
//! Re-verify the stored receipt before exposing plan status. Observing a
//! verified plan advances the durable clock high-water in the same store
//! transaction so moving time backward cannot restore expired coverage.
//!
//! Per-module LM1 grants (ADR 0019) live beside the legacy row in
//! `module_grants`. They combine additively: a current LP2 grant wins while
//! current, a current LM1 grant adds its module's coverage, and an expired
//! LM1 falls back to Free. Each module's revision, digest and clock
//! high-water are enforced independently.

use super::{Result, Store, sha256};
use crate::ApiError;
use crate::entitlement::{self, ModuleGrant, ModuleId, Validity};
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

/// Where the effective Share coverage came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GrantSource {
    /// No grant: Free allowance.
    None,
    /// A current or expired LP2 (legacy) grant.
    Legacy,
    /// A current or expired LM1 module grant for `share`.
    Module,
}

/// What observation of the stored grants establishes for Share.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Observation {
    pub status: PlanStatus,
    pub expires_at: Option<i64>,
    pub monthly_limit: Option<u64>,
    pub source: GrantSource,
    /// Verified LM1 grants for modules other than `share`, in stored order.
    /// A stored row that fails verification is omitted: fail closed.
    pub modules: Vec<ModuleGrant>,
}

impl Observation {
    fn unavailable() -> Self {
        Self { status: PlanStatus::Unavailable, expires_at: None, monthly_limit: None, source: GrantSource::None, modules: Vec::new() }
    }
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

/// A per-module LM1 grant row as stored.
struct ModuleGrantRow {
    deployment_id: String,
    module: String,
    receipt: String,
    revision: i64,
    expires_at: i64,
    monthly_limit: Option<i64>,
    digest: Vec<u8>,
    clock_high_water: i64,
}

fn module_name(module: ModuleId) -> &'static str {
    match module {
        ModuleId::Sign => "sign",
        ModuleId::Share => "share",
        ModuleId::Redaction => "redaction",
        ModuleId::BatchConversion => "batch_conversion",
        ModuleId::McpGateway => "mcp_gateway",
        ModuleId::Chat => "chat",
        ModuleId::Extraction => "extraction",
        ModuleId::ExternalPlugins => "external_plugins",
        ModuleId::Draft => "draft",
        ModuleId::Finance => "finance",
        ModuleId::Time => "time",
    }
}

fn module_from_name(name: &str) -> Option<ModuleId> {
    Some(match name {
        "sign" => ModuleId::Sign,
        "share" => ModuleId::Share,
        "redaction" => ModuleId::Redaction,
        "batch_conversion" => ModuleId::BatchConversion,
        "mcp_gateway" => ModuleId::McpGateway,
        "chat" => ModuleId::Chat,
        "extraction" => ModuleId::Extraction,
        "external_plugins" => ModuleId::ExternalPlugins,
        "draft" => ModuleId::Draft,
        "finance" => ModuleId::Finance,
        "time" => ModuleId::Time,
        _ => return None,
    })
}

fn load_module_grants(tx: &Transaction<'_>, deployment_id: &str) -> Result<Vec<ModuleGrantRow>> {
    let mut statement = tx.prepare("SELECT deployment_id, module, receipt, revision, expires_at, monthly_limit, digest, clock_high_water FROM module_grants WHERE deployment_id = ?1")?;
    let rows = statement.query_map(params![deployment_id], |r| -> std::result::Result<ModuleGrantRow, rusqlite::Error> {
        Ok(ModuleGrantRow {
            deployment_id: r.get(0)?,
            module: r.get(1)?,
            receipt: r.get(2)?,
            revision: r.get(3)?,
            expires_at: r.get(4)?,
            monthly_limit: r.get(5)?,
            digest: r.get(6)?,
            clock_high_water: r.get(7)?,
        })
    })?;
    rows.collect::<std::result::Result<Vec<_>, _>>().map_err(ApiError::from)
}

/// Whether a stored module-grant row is internally consistent before its
/// receipt is re-verified.
fn consistent_module(row: &ModuleGrantRow) -> bool {
    entitlement::valid_installation_id(&row.deployment_id)
        && module_from_name(&row.module).is_some()
        && row.revision > 0
        && row.expires_at > 0
        && row.monthly_limit.is_none_or(|limit| limit > 0)
        && row.digest == sha256(row.receipt.as_bytes())
        && row.clock_high_water > 0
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
                           OR EXISTS(SELECT 1 FROM publication_usage)
                           OR EXISTS(SELECT 1 FROM module_grants)",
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

    /// Activates a signed LP1, LP2 or LM1 receipt bound to this deployment.
    /// LP1/LP2 receipts are scoped to Share: only a receipt granting
    /// `share.unlimited_creations` is accepted. The stored revision only
    /// moves up, per grant and per module. An exact retry of the stored
    /// receipt is a no-op that returns its truthful status, current or
    /// expired; different bytes at the same revision, or any lower revision,
    /// conflict. An invalid receipt and any broken state change nothing.
    pub fn activate_plan(&self, deployment_id: &str, receipt: &str, trusted_key: impl Fn(&str) -> Option<[u8; 32]>) -> Result<PlanStatus> {
        self.activate_plan_effect(deployment_id, receipt, trusted_key, None)
    }

    pub(super) fn activate_plan_effect(
        &self,
        deployment_id: &str,
        receipt: &str,
        trusted_key: impl Fn(&str) -> Option<[u8; 32]>,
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
            // LM1 receipts are stored per module; LP1/LP2 receipts keep the
            // legacy singleton path. The verifiers reject each other's
            // versions, so the dispatch is unambiguous.
            if let Ok(grant) = entitlement::verify_module(receipt, deployment_id, now, &trusted_key) {
                return activate_module_grant(tx, now, deployment_id, receipt, grant, &trusted_key);
            }
            let verified = entitlement::verify(receipt, deployment_id, now, &trusted_key).map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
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
    pub fn plan_status(&self, deployment_id: &str, trusted_key: impl Fn(&str) -> Option<[u8; 32]>) -> Result<PlanStatus> {
        self.tx(|tx, now| observe_entitlement(tx, now, deployment_id, &trusted_key).map(|observation| observation.status))
    }
}

/// Stores a verified LM1 grant for its module, then reports the effective
/// Share status. Revision and clock rules mirror the legacy path, per module.
fn activate_module_grant(
    tx: &Transaction<'_>,
    now: i64,
    deployment_id: &str,
    receipt: &str,
    grant: ModuleGrant,
    trusted_key: impl Fn(&str) -> Option<[u8; 32]>,
) -> Result<PlanStatus> {
    let name = module_name(grant.module);
    let existing = load_module_grants(tx, deployment_id)?.into_iter().find(|row| row.module == name);
    if let Some(row) = &existing
        && row.receipt == receipt
    {
        if row.revision != grant.revision {
            return Err(ErrorCode::ServiceUnavailable.into());
        }
        // Exact retry: keep the stored grant, advance its observed time, and
        // report the effective status, which may now be expired.
        if now > row.clock_high_water {
            tx.execute("UPDATE module_grants SET clock_high_water = ?1 WHERE deployment_id = ?2 AND module = ?3", params![now, deployment_id, name])?;
        }
        return Ok(observe_entitlement(tx, now, deployment_id, &trusted_key)?.status);
    }
    match grant.validity {
        Validity::Expired => Err(ErrorCode::InvalidRequest.into()),
        Validity::Current if existing.as_ref().is_none_or(|row| grant.revision > row.revision) => {
            let monthly_limit = grant.monthly_limit.map(i64::try_from).transpose().map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
            tx.execute(
                "INSERT OR REPLACE INTO module_grants
                    (deployment_id, module, receipt, revision, expires_at, monthly_limit, digest, clock_high_water)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![deployment_id, name, receipt, grant.revision, grant.expires_at, monthly_limit, sha256(receipt.as_bytes()), now],
            )?;
            Ok(observe_entitlement(tx, now, deployment_id, &trusted_key)?.status)
        }
        Validity::Current => Err(ErrorCode::Conflict.into()),
    }
}

/// Observe entitlement from within the publication transaction: the legacy
/// row and any per-module LM1 grants, combined additively. A current LP2
/// grant wins; otherwise a current `share` LM1 grant supplies coverage; an
/// expired grant falls back to Free. A corrupt or unverifiable `share`
/// module row is `Unavailable`; a corrupt row for another module does not
/// affect Share. Advancing the high-waters happens in this transaction.
pub(super) fn observe_entitlement(
    tx: &Transaction<'_>,
    now: i64,
    deployment_id: &str,
    trusted_key: impl Fn(&str) -> Option<[u8; 32]>,
) -> Result<Observation> {
    let Some(row) = load(tx)? else { return Ok(Observation::unavailable()) };
    if !consistent(&row) || row.deployment_id != deployment_id || now < row.clock_high_water {
        return Ok(Observation::unavailable());
    }

    let legacy = match row.receipt.as_deref() {
        None => None,
        Some(receipt) => match entitlement::verify(receipt, deployment_id, now, &trusted_key) {
            Ok(verified) if verified.revision == row.revision && verified.share_unlimited => Some((verified.validity, verified.expires_at)),
            _ => return Ok(Observation::unavailable()),
        },
    };

    // Re-verify every stored module grant. Only the `share` module feeds the
    // Share status; a bad row for another module is ignored here.
    let mut share_grant: Option<ModuleGrant> = None;
    let mut other_grants: Vec<ModuleGrant> = Vec::new();
    let mut share_bad = false;
    for stored in load_module_grants(tx, deployment_id)? {
        if !consistent_module(&stored) || now < stored.clock_high_water {
            if stored.module == "share" {
                share_bad = true;
            }
            continue;
        }
        let Ok(verified) = entitlement::verify_module(&stored.receipt, deployment_id, now, &trusted_key) else {
            if stored.module == "share" {
                share_bad = true;
            }
            continue;
        };
        if verified.module != module_from_name(&stored.module).unwrap_or(ModuleId::Chat)
            || verified.revision != stored.revision
            || verified.expires_at != stored.expires_at
            || verified.monthly_limit.map(i64::try_from).transpose().map_err(|_| ApiError(ErrorCode::ServiceUnavailable))? != stored.monthly_limit
        {
            if stored.module == "share" {
                share_bad = true;
            }
            continue;
        }
        if now > stored.clock_high_water {
            tx.execute(
                "UPDATE module_grants SET clock_high_water = ?1 WHERE deployment_id = ?2 AND module = ?3",
                params![now, deployment_id, stored.module],
            )?;
        }
        if stored.module == "share" {
            share_grant = Some(verified);
        } else {
            other_grants.push(verified);
        }
    }
    if share_bad {
        return Ok(Observation::unavailable());
    }

    let observation = match legacy {
        Some((Validity::Current, expires_at)) => Observation {
            status: PlanStatus::Active,
            expires_at: Some(expires_at),
            monthly_limit: None,
            source: GrantSource::Legacy,
            modules: other_grants,
        },
        _ => match share_grant {
            Some(grant) if grant.validity == Validity::Current => Observation {
                status: PlanStatus::Active,
                expires_at: Some(grant.expires_at),
                monthly_limit: grant.monthly_limit,
                source: GrantSource::Module,
                modules: other_grants,
            },
            Some(grant) => Observation {
                status: PlanStatus::Expired,
                expires_at: Some(grant.expires_at),
                monthly_limit: None,
                source: GrantSource::Module,
                modules: other_grants,
            },
            None => match legacy {
                Some((Validity::Expired, expires_at)) => Observation {
                    status: PlanStatus::Expired,
                    expires_at: Some(expires_at),
                    monthly_limit: None,
                    source: GrantSource::Legacy,
                    modules: other_grants,
                },
                _ => {
                    Observation { status: PlanStatus::Free, expires_at: None, monthly_limit: None, source: GrantSource::None, modules: other_grants }
                }
            },
        },
    };
    if now > row.clock_high_water {
        tx.execute("UPDATE plan SET clock_high_water = ?1 WHERE id = 1", params![now])?;
    }
    Ok(observation)
}
