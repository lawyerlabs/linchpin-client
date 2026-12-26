//! Session admission (ADR 0010, contract v1): the decision and its access event.

use chrono::{DateTime, SecondsFormat, Utc};
use linchpin_mcp_access::{AdmissionInput, CONTRACT_VERSION, CredentialKind, PolicyState, Verdict, decide};
use serde_json::{Value, json};

/// Who asks to start a session, and what was established about them.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub firm: &'a str,
    pub agent: &'a str,
    pub input: AdmissionInput,
}

impl Request<'static> {
    /// The request of a process that nothing has verified. ADR 0010 leaves the agent credential,
    /// its verifier and the policy file location open, so this is the only request the binary can
    /// truthfully make, and it is always refused. The caller's own environment or arguments must
    /// never supply these facts: whoever launches the process controls both.
    pub const fn unverified() -> Self {
        Self {
            firm: "unconfigured",
            agent: "unverified",
            input: AdmissionInput { credential: CredentialKind::Agent, credential_verified: false, policy: PolicyState::Missing },
        }
    }
}

/// Decide `request`, with the contract's access event for that decision. The event holds the
/// contract fields only: never a credential, policy contents, or a database path.
pub fn admit(request: &Request<'_>, now: DateTime<Utc>) -> (Verdict, Value) {
    let verdict = decide(request.input);
    let event = json!({
        "timestamp": now.to_rfc3339_opts(SecondsFormat::Millis, true),
        "firm": request.firm,
        "product": "capture",
        "entry_point": "mcp",
        "agent": request.agent,
        "decision": verdict.decision.as_str(),
        "reason": verdict.reason.0,
        "contract_version": CONTRACT_VERSION,
    });
    (verdict, event)
}
