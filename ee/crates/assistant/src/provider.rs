//! Provider boundary: one call per model round, with streaming deltas.
//!
//! Errors carry a kind only. Provider and host text never reaches an
//! error, a log line, or a caller.

use serde_json::Value;

/// One message sent to a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderMessage {
    System(String),
    User(String),
    Assistant { text: String, tool_calls: Vec<ToolCall> },
    Tool { call_id: String, text: String },
}

impl ProviderMessage {
    pub fn text(&self) -> &str {
        match self {
            ProviderMessage::System(text)
            | ProviderMessage::User(text)
            | ProviderMessage::Assistant { text, .. }
            | ProviderMessage::Tool { text, .. } => text,
        }
    }
}

/// A tool call the model requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// JSON-encoded arguments, as received from the provider.
    pub arguments: String,
}

impl ToolCall {
    pub fn new(id: impl Into<String>, name: impl Into<String>, arguments: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), arguments: arguments.into() }
    }
}

/// A tool offered to the provider for one call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// The provider's reply to one call. `text` is authoritative over the
/// deltas streamed through the sink.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderReply {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
}

/// Why a provider call failed. No provider or host text is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderErrorKind {
    /// The endpoint could not be reached or answered with an error status.
    Unavailable,
    /// The response was not a well-formed completion.
    BadResponse,
    /// A connect or read timeout expired.
    Timeout,
    /// The response exceeded the configured size cap.
    TooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderError {
    pub kind: ProviderErrorKind,
}

impl ProviderError {
    pub fn new(kind: ProviderErrorKind) -> Self {
        Self { kind }
    }
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self.kind {
            ProviderErrorKind::Unavailable => "provider unavailable",
            ProviderErrorKind::BadResponse => "bad provider response",
            ProviderErrorKind::Timeout => "provider timeout",
            ProviderErrorKind::TooLarge => "provider response too large",
        };
        write!(f, "{label}")
    }
}

impl std::error::Error for ProviderError {}

/// One model round. Implementations stream text fragments through `sink`
/// as they arrive and return the assembled reply.
pub trait ChatProvider {
    fn complete(&self, messages: &[ProviderMessage], tools: &[ToolDefinition], sink: &mut dyn FnMut(&str)) -> Result<ProviderReply, ProviderError>;
}
