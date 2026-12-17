//! Native client's private product plan requests. Only a delegated bearer for
//! the configured product and issuer is sent, never the Auth device credential.
use crate::admission::PlanProduct;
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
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
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

impl PlanSnapshot {
    pub(crate) fn validate(self) -> Result<Self, PlanError> {
        let free = self.limit == Some(5) && self.remaining == Some(5_u64.saturating_sub(self.used));
        let valid_plan = match self.plan {
            PlanKind::Free => free && self.entitlement_expires_at.is_none(),
            PlanKind::Active => {
                self.limit.is_none() && self.remaining.is_none() && self.entitlement_expires_at.is_some_and(|expiry| expiry > self.observed_at)
            }
            PlanKind::Expired => free && self.entitlement_expires_at.is_some_and(|expiry| expiry > 0 && expiry <= self.observed_at),
        };
        if self.observed_at <= 0 || self.resets_at <= self.observed_at || !valid_plan {
            return Err(PlanError::InvalidResponse);
        }
        Ok(self)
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
        self.transport.product_plan(&staff.token, None)
    }

    pub fn activate(&self, staff: &Delegated, receipt: &str) -> Result<PlanSnapshot, PlanError> {
        self.check(staff)?;
        if receipt.is_empty() || receipt.len() > 4096 {
            return Err(PlanError::ReceiptRefused);
        }
        self.transport.product_plan(&staff.token, Some(receipt))
    }

    fn check(&self, staff: &Delegated) -> Result<(), PlanError> {
        if staff.audience != self.product.audience() || staff.auth_installation_id != self.issuer || !crate::secret::is_hex64(staff.token.expose()) {
            return Err(PlanError::Denied);
        }
        Ok(())
    }
}
