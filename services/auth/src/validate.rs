//! Input validation for the bootstrap command, per the plan's contract: ASCII
//! emails normalized to lowercase and trimmed, and a bounded plain display name.
//! Error cases never echo the rejected input.

use crate::error::AuthError;

/// Maximum stored size of a display name, in bytes. The plan requires a bound
/// without fixing a number; 128 bytes covers a long real name.
const MAX_DISPLAY_NAME_BYTES: usize = 128;

/// Maximum length of an email address, in bytes, per the plan.
const MAX_EMAIL_BYTES: usize = 254;

/// Normalizes and validates an email address: trimmed, ASCII-only, lowercased,
/// exactly one `@` with nonempty local and domain parts, no control characters or
/// internal whitespace, at most [`MAX_EMAIL_BYTES`] bytes. Internationalized
/// addresses are explicitly out of scope for the pilot.
pub fn email(raw: &str) -> Result<String, AuthError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.is_ascii() {
        return Err(AuthError::InvalidEmail);
    }
    let normalized = trimmed.to_ascii_lowercase();
    if normalized.len() > MAX_EMAIL_BYTES || normalized.chars().any(|c| c.is_ascii_control() || c.is_whitespace()) {
        return Err(AuthError::InvalidEmail);
    }
    let Some((local, domain)) = normalized.split_once('@') else {
        return Err(AuthError::InvalidEmail);
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return Err(AuthError::InvalidEmail);
    }
    Ok(normalized)
}

/// Normalizes and validates a display name: trimmed, nonempty, no control
/// characters, at most [`MAX_DISPLAY_NAME_BYTES`] bytes. Internal spaces are plain
/// text and allowed; a name may hold non-ASCII letters.
pub fn display_name(raw: &str) -> Result<String, AuthError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DISPLAY_NAME_BYTES {
        return Err(AuthError::InvalidDisplayName);
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AuthError::InvalidDisplayName);
    }
    Ok(trimmed.to_string())
}
