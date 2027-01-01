//! Native client's private product plan requests. Only a delegated bearer for
//! the configured product and issuer is sent, never the Auth device credential.
use crate::admission::PlanProduct;
use crate::entitlement::{ModuleId, ModuleRow, present_or_absent, validate_modules};
use crate::{Delegated, Server, Trust, transport::Transport};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanError {
    SignInRequired,
    Denied,
    Unavailable,
    ReceiptRefused,
    Conflict,
    InvalidResponse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    Free,
    Active,
    Expired,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanSnapshot {
    pub plan: PlanKind,
    pub used: u64,
    #[serde(deserialize_with = "present")]
    pub limit: Option<u64>,
    #[serde(deserialize_with = "present")]
    pub remaining: Option<u64>,
    pub resets_at: i64,
    pub observed_at: i64,
    #[serde(deserialize_with = "present")]
    pub entitlement_expires_at: Option<i64>,
    #[serde(default, deserialize_with = "present_or_absent")]
    pub modules: Option<Vec<ModuleRow>>,
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

impl PlanSnapshot {
    pub(crate) fn validate(self, product: PlanProduct) -> Result<Self, PlanError> {
        let uncapped = self.limit.is_none() && self.remaining.is_none();
        let free = match (product, self.limit) {
            (_, Some(limit @ 5)) | (PlanProduct::Sign, Some(limit @ 10)) => self.remaining == Some(limit.saturating_sub(self.used)),
            (PlanProduct::Share, None) => uncapped,
            _ => false,
        };
        let valid_plan = match self.plan {
            PlanKind::Free => free && self.entitlement_expires_at.is_none(),
            PlanKind::Active => uncapped && self.entitlement_expires_at.is_some_and(|expiry| expiry > self.observed_at),
            PlanKind::Expired => free && self.entitlement_expires_at.is_some_and(|expiry| expiry > 0 && expiry <= self.observed_at),
        };
        if self.observed_at <= 0 || self.resets_at <= self.observed_at || !valid_plan {
            return Err(PlanError::InvalidResponse);
        }
        if let Some(modules) = &self.modules
            && !validate_modules(modules, self.observed_at)
        {
            return Err(PlanError::InvalidResponse);
        }
        Ok(self)
    }

    /// Whether a module is currently enabled. Answers *enabled*, not quota
    /// and not capability. Legacy responses without `modules` fall back to
    /// LP2 semantics: `sign` and `share` exactly when the plan is `Active`.
    pub fn has_module(&self, module: ModuleId) -> bool {
        if let Some(modules) = &self.modules {
            return modules.iter().find(|row| row.module == module).is_some_and(|row| row.state.enabled());
        }
        self.plan == PlanKind::Active && matches!(module, ModuleId::Sign | ModuleId::Share)
    }
}

pub struct PlanClient {
    transport: Transport,
    product: PlanProduct,
    issuer: String,
}

impl PlanClient {
    pub fn new(origin: Server, trust: &Trust, product: PlanProduct, issuer: String) -> crate::Result<Self> {
        Ok(Self { transport: Transport::new(origin, trust)?, product, issuer })
    }

    pub fn read(&self, staff: &Delegated) -> Result<PlanSnapshot, PlanError> {
        self.check(staff)?;
        self.transport.product_plan(self.product, &staff.token, None)
    }

    pub fn activate(&self, staff: &Delegated, receipt: &str) -> Result<PlanSnapshot, PlanError> {
        self.check(staff)?;
        if receipt.is_empty() || receipt.len() > 4096 {
            return Err(PlanError::ReceiptRefused);
        }
        self.transport.product_plan(self.product, &staff.token, Some(receipt))
    }

    fn check(&self, staff: &Delegated) -> Result<(), PlanError> {
        if staff.audience != self.product.audience() || staff.auth_installation_id != self.issuer || !crate::secret::is_hex64(staff.token.expose()) {
            return Err(PlanError::Denied);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entitlement::ModuleId;
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[derive(Deserialize)]
    struct Fixture {
        vectors: Vec<Vector>,
    }
    #[derive(Deserialize)]
    struct Vector {
        name: String,
        response: serde_json::Value,
        expected: String,
        has_module: Option<BTreeMap<String, bool>>,
    }

    #[test]
    fn plan_modules_vectors() {
        let fixture: Fixture =
            serde_json::from_str(include_str!("../../../linchpin/contracts/firm-apps/fixtures/plan-modules-vectors-v1.json")).unwrap();
        let all = [
            ModuleId::Sign,
            ModuleId::Share,
            ModuleId::Redaction,
            ModuleId::BatchConversion,
            ModuleId::McpGateway,
            ModuleId::Chat,
            ModuleId::Extraction,
            ModuleId::ExternalPlugins,
            ModuleId::Draft,
            ModuleId::Finance,
            ModuleId::Time,
        ];
        let names =
            ["sign", "share", "redaction", "batch_conversion", "mcp_gateway", "chat", "extraction", "external_plugins", "draft", "finance", "time"];
        for vector in fixture.vectors {
            let parsed: Result<PlanSnapshot, _> = serde_json::from_value(vector.response);
            match vector.expected.as_str() {
                "valid" => {
                    let snapshot = parsed
                        .unwrap_or_else(|e| panic!("{}: {e}", vector.name))
                        .validate(PlanProduct::Share)
                        .unwrap_or_else(|e| panic!("{}: {e:?}", vector.name));
                    for (module, name) in all.iter().zip(names) {
                        assert_eq!(snapshot.has_module(*module), vector.has_module.as_ref().unwrap()[name], "{}: {name}", vector.name);
                    }
                }
                "invalid" => {
                    let refused = match parsed {
                        Ok(snapshot) => snapshot.validate(PlanProduct::Share).is_err(),
                        Err(_) => true,
                    };
                    assert!(refused, "expected refusal: {}", vector.name);
                }
                other => panic!("unknown expected: {other}"),
            }
        }
    }

    #[test]
    fn sign_accepts_ops_ten_send_free_and_expired_snapshots() {
        // Synthetic planUsage responses captured from Ops 17f2c0d0.
        let free =
            r#"{"plan":"free","used":10,"limit":10,"remaining":0,"resets_at":1775001600,"observed_at":1773576000,"entitlement_expires_at":null}"#;
        let expired = r#"{"plan":"expired","used":11,"limit":10,"remaining":0,"resets_at":1775001600,"observed_at":1773579600,"entitlement_expires_at":1773579600}"#;
        let snapshots = [free, expired].map(|response| serde_json::from_str::<PlanSnapshot>(response).unwrap());
        let accepted = snapshots.clone().map(|snapshot| snapshot.validate(PlanProduct::Sign).is_ok());
        assert_eq!(accepted, [true, true], "Ops Free and Expired snapshots");
        for snapshot in snapshots {
            assert_eq!(snapshot.clone().validate(PlanProduct::Share), Err(PlanError::InvalidResponse));

            for (limit, used, remaining, valid) in [
                (Some(5), 2, Some(3), true),
                (Some(5), 8, Some(0), true),
                (Some(10), 2, Some(8), true),
                (Some(10), 2, Some(7), false),
                (Some(10), 11, Some(1), false),
                (Some(10), 2, None, false),
                (None, 2, Some(8), false),
                (None, 2, None, false),
                (Some(9), 2, Some(7), false),
            ] {
                let candidate = PlanSnapshot { limit, used, remaining, ..snapshot.clone() };
                assert_eq!(candidate.clone().validate(PlanProduct::Sign).is_ok(), valid, "{limit:?}/{used}/{remaining:?}");
                let valid_share = matches!((limit, remaining), (Some(5), _) if valid) || (limit.is_none() && remaining.is_none());
                assert_eq!(candidate.validate(PlanProduct::Share).is_ok(), valid_share, "{limit:?}/{used}/{remaining:?}");
            }
        }
    }

    #[test]
    fn paid_plan_requires_uncapped_usage_and_a_current_expiry() {
        let paid = PlanSnapshot {
            plan: PlanKind::Active,
            used: 11,
            limit: None,
            remaining: None,
            resets_at: 100,
            observed_at: 50,
            entitlement_expires_at: Some(51),
            modules: None,
        };
        for product in [PlanProduct::Sign, PlanProduct::Share] {
            assert!(paid.clone().validate(product).is_ok());
            for invalid in [
                PlanSnapshot { limit: Some(10), remaining: Some(0), ..paid.clone() },
                PlanSnapshot { remaining: Some(0), ..paid.clone() },
                PlanSnapshot { entitlement_expires_at: Some(50), ..paid.clone() },
                PlanSnapshot { entitlement_expires_at: None, ..paid.clone() },
            ] {
                assert_eq!(invalid.validate(product), Err(PlanError::InvalidResponse));
            }
        }
    }

    #[test]
    fn uncapped_free_snapshot_is_valid_for_share_only() {
        let response = r#"{
            "plan":"free","used":6,"limit":null,"remaining":null,
            "resets_at":2000000000,"observed_at":1000000000,
            "entitlement_expires_at":null,"modules":[{"module":"share","state":"free"}]
        }"#;
        let snapshot: PlanSnapshot = serde_json::from_str(response).unwrap();
        assert!(snapshot.has_module(ModuleId::Share));
        assert!(snapshot.clone().validate(PlanProduct::Share).is_ok());
        assert_eq!(snapshot.validate(PlanProduct::Sign), Err(PlanError::InvalidResponse));
    }

    #[test]
    fn has_module_legacy_fallback_free_is_disabled() {
        let snapshot = PlanSnapshot {
            plan: PlanKind::Free,
            used: 0,
            limit: Some(5),
            remaining: Some(5),
            resets_at: 2_000_000_000,
            observed_at: 1_000_000_000,
            entitlement_expires_at: None,
            modules: None,
        };
        assert!(!snapshot.has_module(ModuleId::Sign));
        assert!(!snapshot.has_module(ModuleId::Share));
        assert!(!snapshot.has_module(ModuleId::Extraction));
        assert!(!snapshot.has_module(ModuleId::ExternalPlugins));
        assert!(!snapshot.has_module(ModuleId::Draft));

        let active_legacy = PlanSnapshot {
            plan: PlanKind::Active,
            used: 0,
            limit: None,
            remaining: None,
            resets_at: 2_000_000_000,
            observed_at: 1_000_000_000,
            entitlement_expires_at: Some(1_800_000_000),
            modules: None,
        };
        assert!(active_legacy.has_module(ModuleId::Sign));
        assert!(active_legacy.has_module(ModuleId::Share));
        assert!(!active_legacy.has_module(ModuleId::ExternalPlugins), "LP2 does not grant external_plugins");
        assert!(!active_legacy.has_module(ModuleId::Draft), "LP2 does not grant draft");
    }
}
