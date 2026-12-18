//! The limits the firm can change (spec §6.6, §6.10). Each is stored in `settings` under
//! `limit.<name>`. The service applies them when it opens its store, and again at each sweep, so
//! a change reaches a running service within a minute.

use super::{Result, Store};
use crate::ApiError;
use crate::config::Limits;
use linchpin_share_workflow::wire::{EXPIRY_CHOICES, ErrorCode};
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::PoisonError;

/// The limit names, in the order `admin limits show` prints them.
pub const LIMIT_NAMES: [&str; 4] = ["max_expiry_secs", "max_share_bytes", "max_wrong_attempts", "public_requests_per_minute"];

fn key(name: &str) -> String {
    format!("limit.{name}")
}

/// Whether `value` is a value the admin may set for `name`.
fn valid(name: &str, value: u64) -> bool {
    match name {
        // The admin can only lower the maximum, and only to an expiry the senders offer.
        "max_expiry_secs" => value <= Limits::default().max_expiry_secs && EXPIRY_CHOICES.contains(&value),
        "max_share_bytes" => (1..=Limits::default().max_share_bytes).contains(&value),
        "max_wrong_attempts" => (1..=100).contains(&value),
        "public_requests_per_minute" => (1..=100_000).contains(&value),
        _ => false,
    }
}

/// Writes a validated value onto `limits`.
fn apply(limits: &mut Limits, name: &str, value: u64) {
    match name {
        "max_expiry_secs" => limits.max_expiry_secs = value,
        "max_share_bytes" => limits.max_share_bytes = value,
        "max_wrong_attempts" => {
            if let Ok(value) = u32::try_from(value) {
                limits.max_wrong_attempts = value;
            }
        }
        "public_requests_per_minute" => {
            if let Ok(value) = u32::try_from(value) {
                limits.public_requests_per_minute = value;
            }
        }
        _ => {}
    }
}

fn stored_value(conn: &Connection, name: &str) -> Result<Option<u64>> {
    let stored: Option<i64> = conn.query_row("SELECT value FROM settings WHERE key = ?1", [key(name)], |r| r.get(0)).optional()?;
    Ok(stored.and_then(|value| u64::try_from(value).ok()))
}

/// Applies every valid stored limit on top of `limits`.
pub(super) fn apply_stored(conn: &Connection, limits: &mut Limits) -> Result<()> {
    for name in LIMIT_NAMES {
        if let Some(value) = stored_value(conn, name)?
            && valid(name, value)
        {
            apply(limits, name, value);
        }
    }
    Ok(())
}

impl Store {
    /// Sets the limit `name`. An unknown name or a value out of range is `invalid_request`.
    pub fn set_limit(&self, name: &str, value: u64) -> Result<()> {
        if !valid(name, value) {
            return Err(ApiError(ErrorCode::InvalidRequest));
        }
        let value = i64::try_from(value).map_err(|_| ApiError(ErrorCode::InvalidRequest))?;
        self.tx(|tx, _| {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key(name), value],
            )?;
            Ok(())
        })
    }

    /// Reads the stored limits again and applies them on top of the limits the service started
    /// with. The sweeper calls this, so `admin limits set` reaches a running service.
    pub fn reload_limits(&self) -> Result<()> {
        let limits = self.tx(|tx, _| {
            let mut limits = (*self.base).clone();
            apply_stored(tx, &mut limits)?;
            Ok(limits)
        })?;
        *self.limits.write().unwrap_or_else(PoisonError::into_inner) = limits;
        Ok(())
    }

    /// The defaults with every stored limit applied.
    pub fn effective_limits(&self) -> Result<Limits> {
        self.tx(|tx, _| {
            let mut limits = Limits::default();
            apply_stored(tx, &mut limits)?;
            Ok(limits)
        })
    }
}
