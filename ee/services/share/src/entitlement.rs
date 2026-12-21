//! Verification of deployment-bound plan receipts lives in
//! `linchpin-auth-client` (ADR 0019); Share re-exports it so existing call
//! sites keep working.

pub use linchpin_auth_client::entitlement::{InvalidReceipt, Validity, VerifiedReceipt, verify, verify_module};

pub(crate) use linchpin_auth_client::entitlement::valid_installation_id;
