//! Plan management bridge for Sign and Share (#277, ADR 0014).
//!
//! `PlanExchange` abstracts the two product plan operations so tests can stub
//! them without touching the network.  The concrete `ProductPlanBridge` holds
//! one `SessionBridge` per product audience and one `PlanClient` per product
//! management endpoint.  Session tokens are exchanged server-side; no
//! credential reaches the browser.
//!
//! When either product's plan is not configured, routes render an
//! "unavailable" message (ADR 0014 §unavailable-action requirement).

use crate::router::ui::Message;
use linchpin_auth_client::{
    Result as AuthResult, Secret, Server, Trust,
    admission::{AdmissionError, Phase, PlanAdmission, PlanProduct},
    plan::{PlanClient, PlanError, PlanKind, PlanSnapshot},
    session_bridge::SessionBridge,
};

/// Testable abstraction over session-scoped plan reads and activations.
pub trait PlanExchange: Send + Sync + 'static {
    fn read(&self, product: PlanProduct, session: Secret) -> Result<PlanSnapshot, PlanBridgeError>;
    fn activate(&self, product: PlanProduct, session: Secret, receipt: &str) -> Result<PlanSnapshot, PlanBridgeError>;
    /// Asks Auth whether this session may activate a plan for `product`, without
    /// changing anything. Guards licence calls that run before any activation.
    fn admit_activation(&self, product: PlanProduct, session: Secret) -> Result<(), PlanBridgeError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanBridgeError {
    /// Session expired or revoked; re-auth required.
    SessionExpired,
    /// Management service unreachable.
    Unavailable,
    /// Receipt rejected by the service.
    ReceiptRefused,
    /// Receipt conflicts with existing activation.
    Conflict,
    /// Access denied (non-admin user, wrong issuer, etc.).
    Denied,
    /// Protocol or parse error.
    Invalid,
}

/// Concrete bridge: one `SessionBridge` + one `PlanClient` per product.
pub struct ProductPlanBridge {
    sign_bridge: SessionBridge,
    share_bridge: SessionBridge,
    sign_client: PlanClient,
    share_client: PlanClient,
    /// Sign then Share; `None` refuses every activation admission (fail closed).
    admission: Option<[PlanAdmission; 2]>,
}

impl ProductPlanBridge {
    pub fn new(
        auth_server: Server,
        sign_credential: Secret,
        share_credential: Secret,
        sign_server: Server,
        share_server: Server,
        auth_installation_id: &str,
    ) -> AuthResult<Self> {
        Self::new_with_auth_trust(auth_server, sign_credential, share_credential, sign_server, share_server, auth_installation_id, &Trust::Platform)
    }

    pub fn new_with_auth_trust(
        auth_server: Server,
        sign_credential: Secret,
        share_credential: Secret,
        sign_server: Server,
        share_server: Server,
        auth_installation_id: &str,
        auth_trust: &Trust,
    ) -> AuthResult<Self> {
        let sign_bridge = SessionBridge::new(auth_server.clone(), auth_trust, sign_credential, PlanProduct::Sign.audience(), auth_installation_id)?;
        let share_bridge = SessionBridge::new(auth_server, auth_trust, share_credential, PlanProduct::Share.audience(), auth_installation_id)?;
        let sign_client = PlanClient::new(sign_server, &Trust::Platform, PlanProduct::Sign, auth_installation_id.to_owned())?;
        let share_client = PlanClient::new(share_server, &Trust::Platform, PlanProduct::Share, auth_installation_id.to_owned())?;
        Ok(Self { sign_bridge, share_bridge, sign_client, share_client, admission: None })
    }

    /// Enables `admit_activation`. Each credential must be bound in Auth to its
    /// product's management audience and installation.
    pub fn with_admission(mut self, sign: PlanAdmission, share: PlanAdmission) -> Self {
        self.admission = Some([sign, share]);
        self
    }
}

impl PlanExchange for ProductPlanBridge {
    fn read(&self, product: PlanProduct, session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
        let d = bridge(product, &self.sign_bridge, &self.share_bridge).exchange(session).map_err(bridge_err)?;
        client(product, &self.sign_client, &self.share_client).read(&d).map_err(plan_err)
    }

    fn activate(&self, product: PlanProduct, session: Secret, receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
        let d = bridge(product, &self.sign_bridge, &self.share_bridge).exchange(session).map_err(bridge_err)?;
        client(product, &self.sign_client, &self.share_client).activate(&d, receipt).map_err(plan_err)
    }

    fn admit_activation(&self, product: PlanProduct, session: Secret) -> Result<(), PlanBridgeError> {
        let Some([sign, share]) = &self.admission else { return Err(PlanBridgeError::Denied) };
        let d = bridge(product, &self.sign_bridge, &self.share_bridge).exchange(session).map_err(bridge_err)?;
        let auth = match product {
            PlanProduct::Sign => sign,
            PlanProduct::Share => share,
        };
        match auth.check(d.token.expose(), true, Phase::Admission, false) {
            Ok(_) => Ok(()),
            Err(AdmissionError::Denied) => Err(PlanBridgeError::Denied),
            Err(AdmissionError::Unavailable) => Err(PlanBridgeError::Unavailable),
        }
    }
}

fn bridge<'a>(p: PlanProduct, sign: &'a SessionBridge, share: &'a SessionBridge) -> &'a SessionBridge {
    match p {
        PlanProduct::Sign => sign,
        PlanProduct::Share => share,
    }
}

fn client<'a>(p: PlanProduct, sign: &'a PlanClient, share: &'a PlanClient) -> &'a PlanClient {
    match p {
        PlanProduct::Sign => sign,
        PlanProduct::Share => share,
    }
}

fn bridge_err(e: linchpin_auth_client::Error) -> PlanBridgeError {
    use linchpin_auth_client::Error as E;
    match e {
        E::Rejected | E::Expired => PlanBridgeError::SessionExpired,
        E::AccountDisabled | E::DeviceRevoked => PlanBridgeError::Denied,
        _ => PlanBridgeError::Unavailable,
    }
}

fn plan_err(e: PlanError) -> PlanBridgeError {
    match e {
        PlanError::SignInRequired => PlanBridgeError::SessionExpired,
        PlanError::Denied => PlanBridgeError::Denied,
        PlanError::Unavailable => PlanBridgeError::Unavailable,
        PlanError::ReceiptRefused => PlanBridgeError::ReceiptRefused,
        PlanError::Conflict => PlanBridgeError::Conflict,
        PlanError::InvalidResponse => PlanBridgeError::Invalid,
    }
}

// ── rendering helpers (server-rendered HTML fragments) ────────────────────────

/// Formats a plan snapshot as an HTML fragment for embedding in `plan_page`.
pub fn render_plan_result(product: PlanProduct, result: Result<PlanSnapshot, PlanBridgeError>) -> String {
    let name = product_name(product);
    match result {
        Ok(snap) => {
            let kind = match snap.plan {
                PlanKind::Free => "Free",
                PlanKind::Active => "Paid",
                PlanKind::Expired => "Free (paid plan expired)",
            };
            let limit = match product {
                PlanProduct::Sign => snap.limit,
                PlanProduct::Share => snap
                    .modules
                    .as_ref()
                    .and_then(|rows| rows.iter().find(|row| row.module == linchpin_auth_client::entitlement::ModuleId::Share))
                    .and_then(|row| row.limit)
                    .or(snap.limit),
            };
            let used = match limit {
                Some(limit) => format!("{} of {limit} used this month", snap.used),
                None => format!("{} used this month, no limit", snap.used),
            };
            let resets = crate::router::time_html(snap.resets_at);
            let mut h = format!(
                "<p><strong>Plan:</strong> {kind}</p>\
                 <p><strong>Usage:</strong> {used}</p>\
                 <p><strong>Resets:</strong> {resets}</p>"
            );
            if let Some(exp) = snap.entitlement_expires_at {
                h.push_str(&format!("<p><strong>Receipt expiry:</strong> {}</p>", crate::router::time_html(exp)));
            }
            if let Some(modules) = &snap.modules {
                // The rows above already say what this product's own row says.
                for row in modules.iter().filter(|row| module_name(row.module) != name) {
                    h.push_str(&format!("<p><strong>{}:</strong> {}</p>", module_name(row.module), module_row_text(row)));
                }
            }
            h
        }
        Err(PlanBridgeError::SessionExpired) => Message::bad("Session expired. <a href=\"/login\">Sign in again.</a>").to_string(),
        Err(PlanBridgeError::Denied) => Message::bad(&format!("{name} plan management requires a firm administrator.")).to_string(),
        Err(PlanBridgeError::Unavailable) => {
            Message::bad(&format!("{name} plan service is unavailable. Check the connection and refresh.")).to_string()
        }
        Err(PlanBridgeError::ReceiptRefused) => {
            Message::bad(&format!("The {name} receipt was refused. Refresh to check the current plan.")).to_string()
        }
        Err(PlanBridgeError::Conflict) => {
            Message::bad("The receipt conflicts with the installed plan revision. Refresh to check the current plan.").to_string()
        }
        Err(PlanBridgeError::Invalid) => Message::bad(&format!("{name} returned an invalid response. Contact support.")).to_string(),
    }
}

fn module_name(module: linchpin_auth_client::entitlement::ModuleId) -> &'static str {
    use linchpin_auth_client::entitlement::ModuleId;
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
        ModuleId::Finance => "Finance",
        ModuleId::Time => "Time",
    }
}

/// One module row in the ADR 0019 wording. Display only: no authorization
/// decision is made from a row here.
fn module_row_text(row: &linchpin_auth_client::entitlement::ModuleRow) -> String {
    use linchpin_auth_client::entitlement::ModuleState;
    match row.state {
        ModuleState::Included => match row.expires_at.and_then(|expiry| chrono::DateTime::from_timestamp(expiry, 0)) {
            Some(expiry) => format!("Included \u{2014} expires {}", expiry.format("%Y-%m-%d")),
            None => "Included".to_owned(),
        },
        ModuleState::Free => match (row.used, row.limit) {
            (Some(used), Some(limit)) => format!("Free \u{2014} {used} of {limit} used this month"),
            _ => "Free (no publication limit)".to_owned(),
        },
        ModuleState::AllowanceUsed => "Allowance used".to_owned(),
        ModuleState::Expired => "Expired".to_owned(),
        ModuleState::NotIncluded => "Not included in your plan".to_owned(),
        ModuleState::Unavailable => "Unavailable".to_owned(),
    }
}

pub fn product_name(product: PlanProduct) -> &'static str {
    match product {
        PlanProduct::Sign => "Sign",
        PlanProduct::Share => "Share",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_auth_client::{
        admission::PlanProduct,
        entitlement::{ModuleId, ModuleRow, ModuleState},
        plan::PlanKind,
    };

    #[test]
    fn render_plan_result_includes_module_rows_when_present() {
        let included = ModuleRow {
            module: ModuleId::Sign,
            state: ModuleState::Included,
            expires_at: Some(1_800_000_000),
            used: None,
            limit: None,
            remaining: None,
            resets_at: None,
        };
        let plugins = ModuleRow {
            module: ModuleId::ExternalPlugins,
            state: ModuleState::Included,
            expires_at: Some(1_800_000_000),
            used: None,
            limit: None,
            remaining: None,
            resets_at: None,
        };
        let snapshot = PlanSnapshot {
            plan: PlanKind::Active,
            used: 0,
            limit: None,
            remaining: None,
            resets_at: 2_000_000_000,
            observed_at: 1_000_000_000,
            entitlement_expires_at: Some(1_800_000_000),
            modules: Some(vec![included, plugins]),
        };
        let html = render_plan_result(PlanProduct::Sign, Ok(snapshot));
        assert!(!html.contains("<strong>Sign:</strong>"), "the plan of Sign is above, so it is not repeated: {html}");
        assert!(html.contains("<strong>External plugins:</strong> Included \u{2014} expires 2027-01-15"), "{html}");
        assert!(!html.contains("External plugins:</strong> Free"), "{html}");
    }

    #[test]
    fn render_plan_result_keeps_legacy_text_without_modules() {
        let snapshot = PlanSnapshot {
            plan: PlanKind::Free,
            used: 1,
            limit: Some(5),
            remaining: Some(4),
            resets_at: 2_000_000_000,
            observed_at: 1_000_000_000,
            entitlement_expires_at: None,
            modules: None,
        };
        let sign = PlanSnapshot { limit: Some(10), remaining: Some(9), ..snapshot.clone() };
        let html = render_plan_result(PlanProduct::Sign, Ok(sign));
        assert!(html.contains("1 of 10 used this month"), "{html}");

        let html = render_plan_result(PlanProduct::Share, Ok(snapshot));
        assert!(!html.contains("Included"), "{html}");
        assert!(html.contains("1 of 5 used this month"), "{html}");
    }
}
