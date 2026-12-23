//! Shared native and command-line operations for private product plan management.

use linchpin_auth_client::{
    Client, Config, Error, Server, Trust,
    admission::PlanProduct,
    entitlement::{ModuleId, ModuleRow, ModuleState},
    plan::{PlanClient, PlanError, PlanKind, PlanSnapshot},
};
use std::{io::Read, path::Path, sync::atomic::AtomicBool, time::Duration};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Connection {
    auth: Server,
    issuer: String,
    sign: Server,
    share: Server,
    actor: Option<(String, String)>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    auth_origin: String,
    auth_installation_id: String,
    sign_origin: String,
    share_origin: String,
}

pub const PRODUCTS: [PlanProduct; 2] = [PlanProduct::Sign, PlanProduct::Share];
pub type Observation = Result<PlanSnapshot, PlanError>;

pub enum Action {
    SignIn,
    Read,
    Activate(PlanProduct, Zeroizing<String>),
    ActivateBundle(Zeroizing<String>),
}

impl Connection {
    pub fn load(path: &Path) -> Result<Self, &'static str> {
        const INVALID: &str = "Plan connection configuration is unavailable or invalid.";
        let mut bytes = Vec::new();
        std::fs::File::open(path).and_then(|f| f.take(8193).read_to_end(&mut bytes)).map_err(|_| INVALID)?;
        if bytes.len() > 8192 {
            return Err(INVALID);
        }
        let settings: Settings = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if !settings
            .auth_installation_id
            .strip_prefix("lpa_")
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
        {
            return Err(INVALID);
        }
        Ok(Self {
            auth: Server::parse(&settings.auth_origin).map_err(|_| INVALID)?,
            issuer: settings.auth_installation_id,
            sign: Server::parse(&settings.sign_origin).map_err(|_| INVALID)?,
            share: Server::parse(&settings.share_origin).map_err(|_| INVALID)?,
            actor: None,
        })
    }

    pub(crate) fn auth_server(&self) -> &Server {
        &self.auth
    }

    pub(crate) fn bind_actor(&mut self, actor: &linchpin_auth_client::SessionInfo) {
        self.actor = Some((actor.user_id.clone(), actor.device_id.clone()));
    }

    fn client(&self) -> Result<Client, Error> {
        Client::new(Config {
            server: self.auth.clone(),
            trust: Trust::Platform,
            state_dir: crate::default_state_dir().ok_or(Error::Platform)?,
            device_name: "Linchpin Admin".to_owned(),
            bus_address: None,
        })
    }

    pub fn sign_in(&self, cancel: &AtomicBool) -> Result<(), Error> {
        self.client()?.sign_in(Duration::from_secs(120), cancel).map(|_| ())
    }

    /// One actor per operation. A revoked or changed session discards both
    /// observations, including a successful response received before revocation.
    pub fn run(&self, action: &Action) -> [Observation; 2] {
        self.run_checked(action).unwrap_or_else(|error| std::array::from_fn(|_| Err(auth_error(error))))
    }

    fn run_checked(&self, action: &Action) -> Result<[Observation; 2], Error> {
        let mut auth = self.client()?;
        let before = auth.session()?;
        if self.actor.as_ref().is_some_and(|(user, device)| user != &before.user_id || device != &before.device_id) {
            return Err(Error::NotSignedIn);
        }
        let result = PRODUCTS.map(|product| {
            let staff = auth.delegate(product.audience()).map_err(auth_error)?;
            let origin = match product {
                PlanProduct::Sign => self.sign.clone(),
                PlanProduct::Share => self.share.clone(),
            };
            let client = PlanClient::new(origin, &Trust::Platform, product, self.issuer.clone()).map_err(auth_error)?;
            match action {
                Action::Activate(selected, receipt) if selected.audience() == product.audience() => client.activate(&staff, receipt.trim()),
                Action::ActivateBundle(receipt) => client.activate(&staff, receipt.trim()),
                _ => client.read(&staff),
            }
        });
        let after = auth.session()?;
        if before.user_id != after.user_id || before.device_id != after.device_id {
            return Err(Error::NotSignedIn);
        }
        Ok(result)
    }
}

fn auth_error(error: Error) -> PlanError {
    match error {
        Error::NotSignedIn | Error::Expired | Error::Rejected => PlanError::SignInRequired,
        Error::DeviceRevoked | Error::AccountDisabled => PlanError::Denied,
        Error::Protocol => PlanError::InvalidResponse,
        _ => PlanError::Unavailable,
    }
}

pub fn name(product: PlanProduct) -> &'static str {
    match product {
        PlanProduct::Sign => "Sign",
        PlanProduct::Share => "Share",
    }
}

pub fn status(error: PlanError) -> &'static str {
    match error {
        PlanError::SignInRequired => "Sign in to check plan and usage.",
        PlanError::Denied => "Access denied.",
        PlanError::Unavailable => "Service unavailable. Check the connection and refresh.",
        PlanError::ReceiptRefused => "The service refused the receipt. Refresh to check the current plan.",
        PlanError::Conflict => "The receipt conflicts with the installed revision. Refresh to check the current plan.",
        PlanError::InvalidResponse => "The service returned an invalid response.",
    }
}

pub fn describe(snapshot: PlanSnapshot) -> String {
    let label = match snapshot.plan {
        PlanKind::Free => "Free",
        PlanKind::Active => "Paid",
        PlanKind::Expired => "Free (paid receipt expired)",
    };
    let allowance = match (snapshot.remaining, snapshot.limit) {
        (Some(remaining), Some(limit)) => format!("{remaining} remaining of {limit}"),
        _ => "No plan limit".to_owned(),
    };
    let time = |seconds| {
        chrono::DateTime::from_timestamp(seconds, 0).map_or_else(|| "Unavailable".to_owned(), |t| t.format("%Y-%m-%d %H:%M UTC").to_string())
    };
    let mut lines =
        format!("{label} · {} used · {allowance}\nResets {}\nObserved {}", snapshot.used, time(snapshot.resets_at), time(snapshot.observed_at));
    if let Some(expiry) = snapshot.entitlement_expires_at {
        // expires_at is 00:00Z the day after the last paid day; subtract one second to get the
        // last paid second, then format its date as "Paid through YYYY-MM-DD (UTC)".
        let last_second = expiry.saturating_sub(1);
        let paid_through =
            chrono::DateTime::from_timestamp(last_second, 0).map_or_else(|| "Unavailable".to_owned(), |t| t.format("%Y-%m-%d").to_string());
        lines.push_str(&format!("\nPaid through {paid_through} (UTC)"));
    }
    lines
}

/// Summary string for a bundle activation ([sign_result, share_result]).
/// Pure function; unit-tested separately.
pub fn bundle_summary([sign, share]: [Observation; 2]) -> String {
    match (sign, share) {
        (Ok(s), Ok(sh)) if s.plan == PlanKind::Active && sh.plan == PlanKind::Active => {
            let (Some(s_exp), Some(sh_exp)) = (s.entitlement_expires_at, sh.entitlement_expires_at) else {
                return "Annual plan active for Sign and Share. The paid-through date is unavailable. Refresh to check it.".to_owned();
            };
            let (earlier, differ) = if s_exp <= sh_exp { (s_exp, s_exp != sh_exp) } else { (sh_exp, true) };
            // earlier is 00:00Z the day after the last valid day
            let last = earlier.saturating_sub(1);
            let date = chrono::DateTime::from_timestamp(last, 0).map_or_else(|| "Unavailable".to_owned(), |t| t.format("%Y-%m-%d").to_string());
            if differ {
                format!("Annual plan active for Sign and Share. Expiries differ; showing the earlier: paid through {date} (UTC). Check each product.")
            } else {
                format!("Annual plan active for Sign and Share until {date} (UTC).")
            }
        }
        (Ok(s), Ok(sh)) if s.plan == PlanKind::Expired || sh.plan == PlanKind::Expired => {
            "The receipt has expired. Renew the annual plan receipt and activate again.".to_owned()
        }
        (Ok(s), Ok(sh)) => {
            // Both ok but neither Active nor Expired — Free or unexpected
            format!("Activation did not produce a paid plan. Sign: {}. Share: {}.", describe_plan(s.plan), describe_plan(sh.plan))
        }
        (Ok(_s), Err(sh_err)) => {
            format!("Activated for Sign only. Share: {}. Retry activation to finish; a retry does not count twice.", status(sh_err))
        }
        (Err(s_err), Ok(_sh)) => {
            format!("Activated for Share only. Sign: {}. Retry activation to finish; a retry does not count twice.", status(s_err))
        }
        (Err(s_err), Err(sh_err)) => {
            format!("Activation failed. Sign: {}. Share: {}.", status(s_err), status(sh_err))
        }
    }
}

pub fn module_name(module: ModuleId) -> &'static str {
    match module {
        ModuleId::Sign => "Sign",
        ModuleId::Share => "Share",
        ModuleId::Redaction => "Redaction",
        ModuleId::BatchConversion => "Batch conversion",
        ModuleId::McpGateway => "MCP gateway",
        ModuleId::Chat => "Chat",
        ModuleId::Extraction => "Extraction",
        ModuleId::ExternalPlugins => "External plugins",
        ModuleId::Draft => "Draft",
    }
}

/// One module row in the ADR 0019 wording. Pure formatting: no
/// authorization decision is made from a row here.
pub fn module_row_text(row: &ModuleRow) -> String {
    let name = module_name(row.module);
    let detail = match row.state {
        ModuleState::Included => match row.expires_at.and_then(|expiry| chrono::DateTime::from_timestamp(expiry, 0)) {
            Some(expiry) => format!("Included \u{2014} expires {}", expiry.format("%Y-%m-%d")),
            None => "Included".to_owned(),
        },
        ModuleState::Free => match (row.used, row.limit) {
            (Some(used), Some(limit)) => format!("Free \u{2014} {used} of {limit} used this month"),
            _ => "Free".to_owned(),
        },
        ModuleState::AllowanceUsed => "Allowance used".to_owned(),
        ModuleState::Expired => "Expired".to_owned(),
        ModuleState::NotIncluded => "Not included in your plan".to_owned(),
        ModuleState::Unavailable => "Unavailable".to_owned(),
    };
    format!("{name}: {detail}")
}

/// Module rows for a module-aware snapshot, or `None` for a legacy response
/// without `modules`, which keeps today's `describe()` text unchanged.
pub fn describe_modules(snapshot: &PlanSnapshot) -> Option<String> {
    snapshot.modules.as_ref().map(|rows| rows.iter().map(module_row_text).collect::<Vec<_>>().join("\n"))
}

fn describe_plan(kind: PlanKind) -> &'static str {
    match kind {
        PlanKind::Free => "Free",
        PlanKind::Active => "Active",
        PlanKind::Expired => "Expired",
    }
}

/// True when the bundle activation was only partially successful (exactly one product active).
pub fn bundle_is_partial([sign, share]: &[Observation; 2]) -> bool {
    let sign_active = sign.as_ref().is_ok_and(|s| s.plan == PlanKind::Active);
    let share_active = share.as_ref().is_ok_and(|s| s.plan == PlanKind::Active);
    sign_active != share_active
}

/// True when both products are active after a bundle activation.
pub fn bundle_both_active([sign, share]: &[Observation; 2]) -> bool {
    sign.as_ref().is_ok_and(|s| s.plan == PlanKind::Active) && share.as_ref().is_ok_and(|s| s.plan == PlanKind::Active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_auth_client::plan::PlanKind;

    fn snapshot(modules: Option<Vec<ModuleRow>>) -> PlanSnapshot {
        PlanSnapshot {
            plan: PlanKind::Free,
            used: 0,
            limit: Some(5),
            remaining: Some(5),
            resets_at: 2_000_000_000,
            observed_at: 1_000_000_000,
            entitlement_expires_at: None,
            modules,
        }
    }

    fn row(module: ModuleId, state: ModuleState) -> ModuleRow {
        ModuleRow { module, state, expires_at: None, used: None, limit: None, remaining: None, resets_at: None }
    }

    #[test]
    fn legacy_snapshot_has_no_module_lines() {
        assert_eq!(describe_modules(&snapshot(None)), None);
    }

    #[test]
    fn module_rows_use_adr_0019_wording() {
        let mut included = row(ModuleId::Sign, ModuleState::Included);
        included.expires_at = Some(1_800_000_000);
        let mut free = row(ModuleId::Share, ModuleState::Free);
        free.used = Some(2);
        free.limit = Some(5);
        free.remaining = Some(3);
        free.resets_at = Some(2_000_000_000);
        let mut plugins = row(ModuleId::ExternalPlugins, ModuleState::Included);
        plugins.expires_at = Some(1_800_000_000);
        let text = describe_modules(&snapshot(Some(vec![
            included,
            free,
            row(ModuleId::Chat, ModuleState::AllowanceUsed),
            row(ModuleId::Redaction, ModuleState::Expired),
            row(ModuleId::BatchConversion, ModuleState::NotIncluded),
            row(ModuleId::McpGateway, ModuleState::Unavailable),
            plugins,
        ])))
        .unwrap();
        assert!(text.contains("Sign: Included \u{2014} expires 2027-01-15"), "{text}");
        assert!(text.contains("Share: Free \u{2014} 2 of 5 used this month"), "{text}");
        assert!(text.contains("Chat: Allowance used"), "{text}");
        assert!(text.contains("Redaction: Expired"), "{text}");
        assert!(text.contains("Batch conversion: Not included in your plan"), "{text}");
        assert!(text.contains("MCP gateway: Unavailable"), "{text}");
        assert!(text.contains("External plugins: Included \u{2014} expires 2027-01-15"), "{text}");
    }
}
