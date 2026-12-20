//! Inbound chat requests and their limits.
//!
//! Replayed history can only carry plain user/assistant turns: system and
//! tool messages are server-authored, so the type makes them
//! unrepresentable here. Validation runs once, before any provider call,
//! and never echoes request content in its errors.

use serde::{Deserialize, Serialize};

/// Maximum serialized request size, in bytes.
pub const MAX_REQUEST_BYTES: usize = 256 << 10;
/// Maximum number of replayed history turns.
pub const MAX_HISTORY_TURNS: usize = 20;
/// Maximum length of one message, in Unicode scalar values.
pub const MAX_MESSAGE_CHARS: usize = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnRole {
    User,
    Assistant,
}

/// One replayed history turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub role: TurnRole,
    pub text: String,
}

impl Turn {
    pub fn user(text: impl Into<String>) -> Self {
        Self { role: TurnRole::User, text: text.into() }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self { role: TurnRole::Assistant, text: text.into() }
    }
}

/// A single inbound chat request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatRequest {
    pub message: String,
    pub history: Vec<Turn>,
}

impl ChatRequest {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), history: Vec::new() }
    }

    /// Check the request against the limits. The error carries a stable
    /// code only; it never contains request content.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.message.trim().is_empty() {
            return Err(ValidationError::new("empty_message"));
        }
        if self.message.chars().count() > MAX_MESSAGE_CHARS {
            return Err(ValidationError::new("message_too_long"));
        }
        if self.history.len() > MAX_HISTORY_TURNS {
            return Err(ValidationError::new("history_too_many_turns"));
        }
        for turn in &self.history {
            if turn.text.chars().count() > MAX_MESSAGE_CHARS {
                return Err(ValidationError::new("history_turn_too_long"));
            }
        }
        // Serialized size is the last check: it subsumes the per-message
        // limits for very long multi-byte text only when those pass.
        match serde_json::to_vec(self) {
            Ok(bytes) if bytes.len() > MAX_REQUEST_BYTES => Err(ValidationError::new("request_too_large")),
            Ok(_) => Ok(()),
            Err(_) => Err(ValidationError::new("request_not_serializable")),
        }
    }
}

/// Why a request was rejected. The code is stable and content-free.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    code: &'static str,
}

impl ValidationError {
    pub fn new(code: &'static str) -> Self {
        Self { code }
    }

    pub fn code(&self) -> &'static str {
        self.code
    }
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid chat request ({})", self.code)
    }
}

impl std::error::Error for ValidationError {}
