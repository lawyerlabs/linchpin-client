//! Provider boundary for one `answer-from-sources` run.
//!
//! Errors carry a kind only. No provider, host or content text appears
//! in an error or its `Display`.

use std::ops::ControlFlow;

/// One message sent to a provider. Sources are untrusted data, numbered
/// 1..n in request order; the model cites them by number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderMessage {
    System(String),
    Source { id: String, number: usize, text: String },
    User(String),
}

impl ProviderMessage {
    pub fn text(&self) -> &str {
        match self {
            ProviderMessage::System(text) | ProviderMessage::User(text) => text,
            ProviderMessage::Source { text, .. } => text,
        }
    }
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
    /// The caller stopped the stream by returning `Break` from the sink.
    Cancelled,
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
            ProviderErrorKind::Cancelled => "provider call cancelled",
        };
        write!(f, "{label}")
    }
}

impl std::error::Error for ProviderError {}

/// One model call. Text fragments stream through `sink`; returning
/// `Break` stops the call and yields a `Cancelled` error. The returned
/// text is authoritative over the streamed fragments.
pub trait ChatProvider {
    fn complete(&self, messages: &[ProviderMessage], sink: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<String, ProviderError>;
}
