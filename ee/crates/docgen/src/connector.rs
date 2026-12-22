//! Outbound MCP connector boundary for LegalX.
//!
//! Pure, fail-closed dispatch over a caller-supplied transport. No HTTP,
//! no OAuth, no network calls: the transport and token lifecycle are
//! supplied by the hosting client. Any tool not on the allowlist is denied
//! before the transport is touched, and a disconnected connector denies
//! every call. DocGen generation tools are deliberately absent from the
//! allowlist: whole-document generation is out of the component epic.

use serde::{Deserialize, Serialize};

/// Tools the connector may invoke. Research tools only, plus the
/// read-only component catalogue once upstream exposes one (A0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum McpTool {
    CasesSearch,
    LegislationSearch,
    ClauseSearch,
    PleadingsSearch,
    CrossSearch,
    ListComponents,
}

impl McpTool {
    /// Hard-coded allowlist. DocGen tools (`create_draft`,
    /// `generate_document`, …) and any approve/reject tool are never
    /// permitted through this connector.
    pub fn is_allowed(self) -> bool {
        matches!(
            self,
            McpTool::CasesSearch
                | McpTool::LegislationSearch
                | McpTool::ClauseSearch
                | McpTool::PleadingsSearch
                | McpTool::CrossSearch
                | McpTool::ListComponents
        )
    }
}

/// Why a call was denied without reaching the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// Tool is not on the hard-coded allowlist.
    NotAllowlisted,
    /// Connector is disconnected (token revoked / never connected).
    Disconnected,
    /// Transport reported the tool unavailable upstream.
    Unavailable,
}

/// Transport supplied by the hosting client. Implementations perform the
/// actual MCP call with the user's OAuth token; this crate never sees it.
pub trait McpTransport {
    fn call(&self, tool: McpTool, args: serde_json::Value) -> Result<serde_json::Value, DenyReason>;
}

/// Connection lifecycle. Disconnect is terminal for the current session:
/// the hosting client revokes the token and clears caches; this type
/// only guarantees subsequent calls fail closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connected,
}

pub struct Connector<T: McpTransport> {
    transport: T,
    state: ConnectionState,
}

impl<T: McpTransport> Connector<T> {
    pub fn new(transport: T) -> Self {
        Self { transport, state: ConnectionState::Disconnected }
    }

    pub fn connect(&mut self) {
        self.state = ConnectionState::Connected;
    }

    pub fn disconnect(&mut self) {
        self.state = ConnectionState::Disconnected;
    }

    pub fn is_connected(&self) -> bool {
        self.state == ConnectionState::Connected
    }

    /// Dispatch a tool call. Denies, in order: disconnected, then
    /// non-allowlisted tools. The transport is only invoked for an
    /// allowed tool while connected.
    pub fn call(&self, tool: McpTool, args: serde_json::Value) -> Result<serde_json::Value, DenyReason> {
        if self.state != ConnectionState::Connected {
            return Err(DenyReason::Disconnected);
        }
        if !tool.is_allowed() {
            return Err(DenyReason::NotAllowlisted);
        }
        self.transport.call(tool, args)
    }
}
