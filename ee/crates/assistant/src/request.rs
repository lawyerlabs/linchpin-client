//! Inbound `answer-from-sources` requests and their limits.
//!
//! Validation runs before the guard and before any provider call, and
//! errors carry a contract reason code only — never request content.

use crate::answer::RunError;

/// Maximum question length, in Unicode scalar values.
pub const MAX_QUESTION_CHARS: usize = 8_000;
/// Maximum number of sources per request.
pub const MAX_SOURCES: usize = 10;

/// One selected source. The service resolves the id to text before the
/// request reaches this crate; the core only sees the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub text: String,
}

impl Source {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self { id: id.into(), text: text.into() }
    }
}

/// A single `answer-from-sources` request: one question over selected
/// sources. No history in v1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerRequest {
    pub question: String,
    pub sources: Vec<Source>,
}

impl AnswerRequest {
    pub fn new(question: impl Into<String>, sources: Vec<Source>) -> Self {
        Self { question: question.into(), sources }
    }

    /// Check the request against the field limits and the configured
    /// total source-text budget. Field problems are `InvalidRequest`;
    /// an over-budget source set is `TooLarge`.
    pub fn validate(&self, max_source_bytes: usize) -> Result<(), RunError> {
        if self.question.trim().is_empty() || self.question.chars().count() > MAX_QUESTION_CHARS {
            return Err(RunError::InvalidRequest);
        }
        if self.sources.is_empty() || self.sources.len() > MAX_SOURCES {
            return Err(RunError::InvalidRequest);
        }
        let mut ids: Vec<&str> = Vec::with_capacity(self.sources.len());
        for source in &self.sources {
            if source.id.trim().is_empty() || ids.contains(&source.id.as_str()) {
                return Err(RunError::InvalidRequest);
            }
            ids.push(source.id.as_str());
        }
        let total: usize = self.sources.iter().fold(0usize, |sum, source| sum.saturating_add(source.text.len()));
        if total > max_source_bytes {
            return Err(RunError::TooLarge);
        }
        Ok(())
    }
}
