//! Single-use confirm tokens shared by admin pages (People, External Plugins).
//! Tokens are random, held only in memory, bound to one action, target and
//! admin session, and removed on every spend attempt.

use super::ui::Button;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

/// Lifetime of a confirm token; long enough to read the page, short enough to limit replay.
const CONFIRM_TTL: Duration = Duration::from_secs(300);
const MAX_PENDING_CONFIRMS: usize = 1024;

struct PendingConfirm {
    binding: [u8; 32],
    expires: Instant,
}

fn confirms() -> &'static Mutex<HashMap<String, PendingConfirm>> {
    static STORE: OnceLock<Mutex<HashMap<String, PendingConfirm>>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

/// Binds a token to one action, one target and one admin session.
/// Length prefixes keep distinct field tuples from hashing alike.
fn confirm_binding(action: &str, user_id: &str, target: &str, session: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in [action, user_id, target, session] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().into()
}

/// Mints a token for a confirm form. `None` when randomness is unavailable. A full store drops its
/// oldest token, so one person cannot stop another from confirming.
pub(super) fn mint_confirm(action: &str, user_id: &str, target: &str, session: &str) -> Option<String> {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).ok()?;
    let token = URL_SAFE_NO_PAD.encode(raw);
    let now = Instant::now();
    let pending = PendingConfirm { binding: confirm_binding(action, user_id, target, session), expires: now + CONFIRM_TTL };
    let mut store = confirms().lock().unwrap_or_else(|e| e.into_inner());
    if store.len() >= MAX_PENDING_CONFIRMS {
        store.retain(|_, p| p.expires > now);
        if store.len() >= MAX_PENDING_CONFIRMS
            && let Some(oldest) = store.iter().min_by_key(|(_, p)| p.expires).map(|(token, _)| token.clone())
        {
            store.remove(&oldest);
        }
    }
    store.insert(token.clone(), pending);
    Some(token)
}

/// Spends a token. Removal happens on every use, so a wrong or repeated POST burns it.
/// Check and removal share one lock, so two concurrent POSTs cannot both succeed.
pub(super) fn spend_confirm(token: &str, action: &str, user_id: &str, target: &str, session: &str) -> bool {
    let now = Instant::now();
    let mut store = confirms().lock().unwrap_or_else(|e| e.into_inner());
    store.remove(token).is_some_and(|p| p.expires > now && p.binding == confirm_binding(action, user_id, target, session))
}

pub(super) fn confirm_form(action: &str, fields: &str, token: &str, button: &str, cancel: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{action}\" data-guard>{fields}<input type=\"hidden\" name=\"confirm\" value=\"{}\"><p>{button_2} <a href=\"{cancel}\">Cancel</a></p></form>",
        crate::router::html_escape(token),
        button_2 = Button::main(button).submit()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_store_still_mints_for_another_person() {
        for _ in 0..MAX_PENDING_CONFIRMS {
            mint_confirm("draft-delete", "member", "doc", "session-a").unwrap();
        }
        let token = mint_confirm("state", "member", "disable", "session-b").unwrap();
        assert!(confirms().lock().unwrap().len() <= MAX_PENDING_CONFIRMS);
        assert!(spend_confirm(&token, "state", "member", "disable", "session-b"));
    }
}
