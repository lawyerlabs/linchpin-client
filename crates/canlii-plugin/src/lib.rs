//! Canlii firm-app plugin (lawyerlabs/linchpin-ops#37).
//!
//! Plugin shape per ADR 0007: a declarative JSON manifest (no code,
//! no endpoint, no credential) plus a separate service-side adapter.
//! The adapter maps form-v1 operations to `tools/call` on the
//! server-agnostic `linchpin-mcp-client` core. Canlii is outside
//! LegalX: its own registry entry, `HeaderKey` BYOK credential held
//! server-side, and its own tool allowlist.
//!
//! Gate 1 (lawyerlabs/linchpin-ops#56) has not verified the real
//! Canlii tool catalogue or auth, so the operation → tool mapping is
//! configuration supplied at deployment, never asserted here. Tests
//! use synthetic data and a fake transport only.

#![forbid(unsafe_code)]

use linchpin_mcp_client::{AdmissionGate, ClientError, CredentialProvider, McpClient, Transport};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The plugin manifest, embedded so the host and the service agree on
/// one source. Contains no destination, header, or credential.
pub const MANIFEST: &str = include_str!("manifest.json");

/// One form-v1 operation bound to a server tool by deployment config.
/// `tool` must be in the server's allowlist or the core refuses.
#[derive(Debug, Clone)]
pub struct OperationBinding {
    pub operation: &'static str,
    pub tool: String,
}

/// Service-side adapter: form-v1 request in, bounded form-v1 response
/// out. Generic over the core's transport/credential/gate so tests
/// never touch the network and production wires the HTTP transport
/// plus the server-side BYOK store.
pub struct CanliiService<T: Transport, C: CredentialProvider, G: AdmissionGate> {
    client: McpClient<T, C, G>,
    server_id: String,
    bindings: BTreeMap<&'static str, OperationBinding>,
}

impl<T: Transport, C: CredentialProvider, G: AdmissionGate> CanliiService<T, C, G> {
    pub fn new(
        client: McpClient<T, C, G>,
        server_id: String,
        bindings: Vec<OperationBinding>,
    ) -> Self {
        Self {
            client,
            server_id,
            bindings: bindings
                .into_iter()
                .map(|b| (b.operation, b))
                .collect(),
        }
    }

    /// Handle one form-v1 request: `{"version":1,"operation":…,
    /// "inputs":{…}}`. Returns `(http_status, body)`.
    pub fn handle(&self, request: &Value, agent: &str, staff: &str) -> (u16, Value) {
        let Some(operation) = request.get("operation").and_then(Value::as_str) else {
            return err(400, "invalid_input");
        };
        let Some(binding) = self.bindings.get(operation) else {
            return err(404, "operation_unavailable");
        };
        let Some(inputs) = request.get("inputs").and_then(Value::as_object) else {
            return err(400, "invalid_input");
        };
        let args = json!({
            "query": inputs.get("query").and_then(Value::as_str).unwrap_or(""),
            "jurisdiction": inputs.get("jurisdiction").and_then(Value::as_str).unwrap_or(""),
        });
        match self.client.call_tool(&self.server_id, &binding.tool, args, agent, staff) {
            Ok(_) => (
                200,
                json!({"version": 1, "result": {"type": "status/v1", "status": "accepted"}}),
            ),
            Err(ClientError::Denied) | Err(ClientError::AdmissionUnavailable) => {
                err(403, "not_authorized")
            }
            Err(ClientError::ToolDenied(_)) => err(404, "operation_unavailable"),
            Err(ClientError::NoCredential)
            | Err(ClientError::Unavailable(_))
            | Err(ClientError::Registry(_))
            | Err(ClientError::ServerError(_)) => err(503, "unavailable"),
        }
    }
}

fn err(status: u16, code: &str) -> (u16, Value) {
    (status, json!({"version": 1, "error": {"code": code}}))
}
