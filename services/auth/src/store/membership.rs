//! Membership administration (#184): create, disable and re-enable staff.
//!
//! Every mutation runs in one SQLite `IMMEDIATE` transaction that re-authorizes
//! the acting administrator, resolves the target, checks the last-active-admin
//! invariant, changes state and writes the fixed audit event. Nothing is
//! pre-checked outside the transaction, so two racing administrators serialize
//! and the loser sees the winner's committed state.
//!
//! Disablement revokes every retained browser session and consumes every
//! pending login transaction bound to the target in that same transaction.
//! Re-enablement changes the active flag and writes an audit event only; it
//! restores no session, challenge or credential.
//!
//! Disablement also consumes pending passkey ceremonies and revokes recovery
//! grants, while retaining registered passkeys, and revokes pending desktop
//! codes and every device credential family (#186).

use super::{
    Store, UserRecord,
    admission::MAX_LINKED_OWNERS,
    challenge::{authorize_session_tx, lookup_and_slide_session},
    user_from_row,
};
use crate::error::AuthError;
use crate::{ids, validate};
use rusqlite::{ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params};
use zeroize::Zeroizing;

/// One live link: (caller_id, caller display_name, caller email, created_at).
pub type MemberLink = (String, String, String, i64);

fn users(conn: &rusqlite::Connection) -> Result<Vec<UserRecord>, AuthError> {
    let mut stmt = conn.prepare("SELECT id, email, display_name, active, is_admin, created_at FROM users ORDER BY created_at, id")?;
    let rows = stmt.query_map([], user_from_row)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)
}

fn links_for_owner_in(conn: &rusqlite::Connection, table: &str, owner_id: &str) -> Result<Vec<MemberLink>, AuthError> {
    // Table is a fixed internal literal ("member_links" or "draft_links").
    let mut stmt = conn.prepare(&format!(
        "SELECT l.caller_id, u.display_name, u.email, l.created_at \
         FROM {table} l JOIN users u ON u.id = l.caller_id \
         WHERE l.owner_id = ?1 AND l.revoked_at IS NULL \
         ORDER BY l.created_at, l.id"
    ))?;
    let rows = stmt.query_map(params![owner_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)
}

/// How the acting administrator proves their identity for a mutation.
/// `Browser` requires a CSRF token from the form/header; `Service` is called
/// server-side by linchpin-app with a plain session token (no CSRF).
pub enum ActorProof<'a> {
    Browser { token: &'a str, csrf: &'a str },
    Service { session_token: &'a str },
}

pub const MAX_ACTIVE_STAFF: i64 = 10;

fn require_staff_capacity(tx: &Transaction<'_>) -> Result<(), AuthError> {
    let active: i64 = tx.query_row("SELECT COUNT(*) FROM users WHERE firm_id = 'firm' AND active = 1", [], |row| row.get(0))?;
    if active >= MAX_ACTIVE_STAFF { Err(AuthError::StaffLimitReached) } else { Ok(()) }
}

impl Store {
    /// Profile for a subject already authenticated by session delegation.
    pub(crate) fn sign_session_profile(&self, user_id: &str) -> Result<(String, String), AuthError> {
        let row: Option<(String, String)> = self
            .conn
            .query_row("SELECT display_name, email FROM users WHERE id = ?1 AND active = 1 AND firm_id = 'firm'", [user_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let (name, email) = row.ok_or(AuthError::ChallengeRejected)?;
        if validate::display_name(&name).ok().as_deref() != Some(name.as_str())
            || linchpin_sendmail::recipient(&email).ok().as_deref() != Some(email.as_str())
        {
            return Err(AuthError::InvalidRequest);
        }
        Ok((name, email))
    }

    /// Every member, oldest first, for the administrator page. A plain read;
    /// no transaction and no secrets in the rows.
    pub fn list_users(&self) -> Result<Vec<UserRecord>, AuthError> {
        users(&self.conn)
    }

    /// Admin-authorized member list for internal/service callers. Uses an
    /// IMMEDIATE transaction so the idle-window slide and the read are atomic.
    pub fn list_members(&mut self, proof: ActorProof<'_>) -> Result<Vec<UserRecord>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize_admin_proof(&tx, &key, proof, now)?;
        let members = users(&tx)?;
        tx.commit()?;
        Ok(members)
    }

    /// Creates one active member after normalizing and validating the email and
    /// display name. The unique index, not a prior lookup, decides duplicate
    /// email. The acting administrator is re-authorized inside the transaction;
    /// a failure leaves no row and no audit event.
    pub fn create_user(&mut self, proof: ActorProof<'_>, email: &str, display_name: &str, is_admin: bool) -> Result<UserRecord, AuthError> {
        let email = validate::email(email)?;
        let display_name = validate::display_name(display_name)?;
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let id = ids::random_id()?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        require_staff_capacity(&tx)?;
        tx.execute(
            "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) \
             VALUES (?1, 'firm', ?2, ?3, 1, ?4, ?5)",
            params![id, email, display_name, if is_admin { 1 } else { 0 }, now],
        )
        .map_err(user_insert_error)?;
        write_audit(&tx, now, "user_created", &actor, &id)?;
        tx.commit()?;
        Ok(UserRecord { id, email, display_name, active: true, is_admin, created_at: now })
    }

    /// Enables or disables one member. Disablement is one transaction: it sets
    /// the active flag, revokes every retained session, consumes every pending
    /// login transaction bound to the target, and writes the audit event. The
    /// last active administrator cannot be disabled, including when two
    /// administrators race. Re-enablement changes the active flag and writes
    /// the audit event only.
    pub fn set_user_active(&mut self, proof: ActorProof<'_>, target_id: &str, active: bool) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        let target: Option<(bool, bool)> = tx
            .query_row("SELECT active, is_admin FROM users WHERE id = ?1", params![target_id], |row| {
                Ok((row.get::<_, i64>(0)? != 0, row.get::<_, i64>(1)? != 0))
            })
            .optional()?;
        let Some((target_active, target_admin)) = target else { return Err(AuthError::UserNotFound) };
        if target_active == active {
            // No membership change or audit row; commit the session use.
            tx.commit()?;
            return Ok(());
        }
        if active {
            require_staff_capacity(&tx)?;
            tx.execute("UPDATE users SET active = 1 WHERE id = ?1", params![target_id])?;
            write_audit(&tx, now, "user_reenabled", &actor, target_id)?;
        } else {
            if target_admin {
                let active_admins: i64 = tx.query_row("SELECT COUNT(*) FROM users WHERE is_admin = 1 AND active = 1", [], |row| row.get(0))?;
                if active_admins <= 1 {
                    return Err(AuthError::LastActiveAdmin);
                }
            }
            tx.execute("UPDATE users SET active = 0 WHERE id = ?1", params![target_id])?;
            tx.execute("UPDATE sessions SET revoked = 1 WHERE user_id = ?1 AND revoked = 0", params![target_id])?;
            tx.execute("UPDATE login_transactions SET consumed = 1 WHERE user_id = ?1 AND consumed = 0", params![target_id])?;
            // #185 ceremony and recovery state joins the same transaction.
            // Discovery sign-in ceremonies carry no user id (the member is only
            // known at finish), so every outstanding ceremony is cancelled
            // conservatively: a ceremony started before disablement must not
            // survive re-enablement. Registered passkeys are retained.
            tx.execute("UPDATE passkey_ceremonies SET consumed = 1 WHERE consumed = 0 AND (user_id = ?1 OR user_id IS NULL)", params![target_id])?;
            tx.execute(
                "UPDATE recovery_grants SET revoked = 1 WHERE (user_id = ?1 OR granted_by = ?1) AND consumed = 0 AND revoked = 0",
                params![target_id],
            )?;
            // #186: pending desktop codes and every device family die here too;
            // re-enablement restores none of them.
            tx.execute("UPDATE native_codes SET consumed = 1 WHERE user_id = ?1 AND consumed = 0", params![target_id])?;
            let devices: Vec<String> = {
                let mut stmt = tx.prepare("SELECT id FROM devices WHERE user_id = ?1 AND revoked = 0")?;
                stmt.query_map(params![target_id], |row| row.get(0))?.collect::<Result<_, _>>()?
            };
            for device in devices {
                super::native::revoke_device_tx(&tx, &device, now)?;
            }
            write_audit(&tx, now, "user_disabled", &actor, target_id)?;
        }
        tx.commit()?;
        Ok(())
    }
    /// Grants a Draft link so `caller_id` may act for `owner_id` on the
    /// draft:staff audience only. Idempotent, as `grant_member_link`.
    pub fn grant_draft_link(&mut self, proof: ActorProof<'_>, caller_id: &str, owner_id: &str) -> Result<(), AuthError> {
        self.grant_link_in(proof, caller_id, owner_id, "draft_links", "draft_link")
    }

    pub fn revoke_draft_link(&mut self, proof: ActorProof<'_>, caller_id: &str, owner_id: &str) -> Result<(), AuthError> {
        self.revoke_link_in(proof, caller_id, owner_id, "draft_links", "draft_link")
    }

    pub fn list_draft_links(&mut self, proof: ActorProof<'_>, owner_id: &str) -> Result<Vec<MemberLink>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize_admin_proof(&tx, &key, proof, now)?;
        let links = links_for_owner_in(&tx, "draft_links", owner_id)?;
        tx.commit()?;
        Ok(links)
    }

    /// Grants a member-to-member auth link so `caller_id` may act for
    /// `owner_id` on the sign:staff audience. Idempotent: a live link already
    /// exists → no-op (the link's created_by and created_at are not updated).
    /// Self-links and links to inactive or non-firm users are refused.
    pub fn grant_member_link(&mut self, proof: ActorProof<'_>, caller_id: &str, owner_id: &str) -> Result<(), AuthError> {
        self.grant_link_in(proof, caller_id, owner_id, "member_links", "member_link")
    }

    fn grant_link_in(&mut self, proof: ActorProof<'_>, caller_id: &str, owner_id: &str, table: &str, event: &str) -> Result<(), AuthError> {
        if caller_id == owner_id {
            return Err(AuthError::SelfLink);
        }
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let id = ids::random_id()?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        // Both users must be active firm members.
        for uid in [caller_id, owner_id] {
            let found: Option<(bool, String)> = tx
                .query_row("SELECT active, firm_id FROM users WHERE id = ?1", params![uid], |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?)))
                .optional()?;
            if !found.is_some_and(|(active, firm)| active && firm == "firm") {
                return Err(AuthError::UserNotFound);
            }
        }
        // Draft grants are capped per caller (the linked-owners reply cap):
        // refuse a NEW live link once the caller already holds the maximum.
        // An already-live pair is an idempotent regrant and is not capped.
        if table == "draft_links" {
            let existing: i64 = tx.query_row(
                "SELECT COUNT(*) FROM draft_links WHERE caller_id = ?1 AND owner_id = ?2 AND revoked_at IS NULL",
                params![caller_id, owner_id],
                |r| r.get(0),
            )?;
            if existing == 0 {
                let live: i64 =
                    tx.query_row("SELECT COUNT(*) FROM draft_links WHERE caller_id = ?1 AND revoked_at IS NULL", params![caller_id], |r| r.get(0))?;
                if live as usize >= MAX_LINKED_OWNERS {
                    return Err(AuthError::DraftLinkLimitReached);
                }
            }
        }
        // INSERT OR IGNORE: the partial unique index covers only live rows, so
        // a previously-revoked pair inserts a fresh row; an already-live pair
        // is silently skipped (idempotent grant).
        tx.execute(
            &format!(
                "INSERT OR IGNORE INTO {table} (id, caller_id, owner_id, firm_id, created_by, created_at) \
             VALUES (?1, ?2, ?3, 'firm', ?4, ?5)"
            ),
            params![id, caller_id, owner_id, actor, now],
        )?;
        // Only write an audit row when a row was actually inserted.
        let was_inserted: i64 = tx.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE caller_id = ?1 AND owner_id = ?2 AND id = ?3"),
            params![caller_id, owner_id, id],
            |r| r.get(0),
        )?;
        if was_inserted == 1 {
            write_link_audit(&tx, now, &format!("{event}_granted"), &actor, owner_id, caller_id, (table == "draft_links").then_some(id.as_str()))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Revokes the live auth link from `caller_id` to `owner_id`. No-op when
    /// no live link exists (idempotent revoke). The audit event is only written
    /// when a row was actually changed.
    pub fn revoke_member_link(&mut self, proof: ActorProof<'_>, caller_id: &str, owner_id: &str) -> Result<(), AuthError> {
        self.revoke_link_in(proof, caller_id, owner_id, "member_links", "member_link")
    }

    fn revoke_link_in(&mut self, proof: ActorProof<'_>, caller_id: &str, owner_id: &str, table: &str, event: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        let link_id: Option<String> = if table == "draft_links" {
            tx.query_row(
                "SELECT id FROM draft_links WHERE caller_id = ?1 AND owner_id = ?2 AND revoked_at IS NULL",
                params![caller_id, owner_id],
                |r| r.get(0),
            )
            .optional()?
        } else {
            None
        };
        let changed = tx.execute(
            &format!("UPDATE {table} SET revoked_at = ?3 WHERE caller_id = ?1 AND owner_id = ?2 AND revoked_at IS NULL"),
            params![caller_id, owner_id, now],
        )?;
        if changed > 0 {
            write_link_audit(&tx, now, &format!("{event}_revoked"), &actor, owner_id, caller_id, link_id.as_deref())?;
        }
        tx.commit()?;
        Ok(())
    }

    /// All live links whose owner is `owner_id`, for the admin page. Each entry
    /// is (caller_id, caller display_name, caller email, created_at).
    pub fn list_member_links_for_owner(&self, owner_id: &str) -> Result<Vec<MemberLink>, AuthError> {
        links_for_owner_in(&self.conn, "member_links", owner_id)
    }

    /// Admin-authorized `list_member_links_for_owner` for internal/service callers.
    pub fn list_member_links(&mut self, proof: ActorProof<'_>, owner_id: &str) -> Result<Vec<MemberLink>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize_admin_proof(&tx, &key, proof, now)?;
        let links = links_for_owner_in(&tx, "member_links", owner_id)?;
        tx.commit()?;
        Ok(links)
    }

    /// Reads the firm-wide strict new-device policy for the administrator page.
    pub fn strict_new_device(&self) -> Result<bool, AuthError> {
        Ok(self.conn.query_row("SELECT strict_new_device FROM firm", [], |row| row.get::<_, i64>(0))? != 0)
    }

    /// Admin-authorized `strict_new_device` for internal/service callers.
    pub fn get_strict_new_device(&mut self, proof: ActorProof<'_>) -> Result<bool, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize_admin_proof(&tx, &key, proof, now)?;
        let enabled = tx.query_row("SELECT strict_new_device FROM firm", [], |row| row.get::<_, i64>(0))? != 0;
        tx.commit()?;
        Ok(enabled)
    }

    /// Enables or disables the strict new-device policy (plan D6). Enabling
    /// additionally requires a second active administrator who can recover
    /// independently: one with a current authenticated session who has never
    /// registered a passkey (so email sign-in
    /// still works for them under the policy) or who holds a live passkey for the configured RP ID. An
    /// active but credential-less member is not recovery readiness. Either
    /// direction records a high-severity audit event; disabling never clears
    /// the policy for anyone and the last-passkey marker is independent.
    pub fn set_strict_new_device(&mut self, proof: ActorProof<'_>, enabled: bool, current_rp_id: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        let current: i64 = tx.query_row("SELECT strict_new_device FROM firm", [], |row| row.get(0))?;
        if (current != 0) == enabled {
            tx.commit()?;
            return Ok(());
        }
        if enabled {
            let independent: i64 = tx.query_row(
                "SELECT COUNT(*) FROM users u WHERE u.active = 1 AND u.is_admin = 1 AND u.id <> ?1 \
                 AND EXISTS (SELECT 1 FROM sessions s WHERE s.user_id = u.id AND s.revoked = 0 \
                             AND s.absolute_expires_at > ?2 AND s.idle_expires_at > ?2) \
                 AND (u.ever_registered_passkey = 0 \
                      OR EXISTS (SELECT 1 FROM passkeys p WHERE p.user_id = u.id AND p.revoked = 0 AND p.rp_id = ?3))",
                params![actor, now, current_rp_id],
                |row| row.get(0),
            )?;
            if independent == 0 {
                return Err(AuthError::RecoveryNotReady);
            }
        }
        tx.execute("UPDATE firm SET strict_new_device = ?1", params![if enabled { 1 } else { 0 }])?;
        tx.execute(
            "INSERT INTO audit_events (at, event, outcome, actor_id, severity) \
             VALUES (?1, 'strict_new_device', ?2, ?3, 'high')",
            params![now, if enabled { "enabled" } else { "disabled" }, actor],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Promotes or demotes one member's administrator role. The last active
    /// administrator cannot be demoted. Inactive target → `UserNotFound`.
    /// No change → commit and return `Ok`.
    pub fn set_user_admin(&mut self, proof: ActorProof<'_>, target_id: &str, is_admin: bool) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        let target: Option<(bool, bool)> = tx
            .query_row("SELECT active, is_admin FROM users WHERE id = ?1", params![target_id], |row| {
                Ok((row.get::<_, i64>(0)? != 0, row.get::<_, i64>(1)? != 0))
            })
            .optional()?;
        let Some((target_active, target_admin)) = target else { return Err(AuthError::UserNotFound) };
        if !target_active {
            return Err(AuthError::UserNotFound);
        }
        if target_admin == is_admin {
            tx.commit()?;
            return Ok(());
        }
        if !is_admin {
            // Demoting: guard the last-active-admin invariant.
            let active_admins: i64 = tx.query_row("SELECT COUNT(*) FROM users WHERE is_admin = 1 AND active = 1", [], |row| row.get(0))?;
            if active_admins <= 1 {
                return Err(AuthError::LastActiveAdmin);
            }
        }
        tx.execute("UPDATE users SET is_admin = ?2 WHERE id = ?1", params![target_id, if is_admin { 1i64 } else { 0i64 }])?;
        let event = if is_admin { "user_made_admin" } else { "user_admin_removed" };
        write_audit(&tx, now, event, &actor, target_id)?;
        tx.commit()?;
        Ok(())
    }
}

/// Re-authorizes the acting administrator inside the mutation transaction using
/// either a browser session (token + CSRF) or a service session (token only).
/// Any failure returns the one generic outcome.
pub(crate) fn authorize_admin_proof(tx: &rusqlite::Transaction<'_>, key: &[u8], proof: ActorProof<'_>, now: i64) -> Result<String, AuthError> {
    let (actor, is_admin) = match proof {
        ActorProof::Browser { token, csrf } => authorize_session_tx(tx, key, token, csrf, now)?,
        ActorProof::Service { session_token } => lookup_and_slide_session(tx, session_token, now)?,
    };
    if !is_admin {
        return Err(AuthError::NotAuthorized);
    }
    Ok(actor)
}

/// One fixed, secret-free audit row: internal actor and subject identifiers,
/// a fixed event and outcome, and the injected time.
fn write_audit(tx: &rusqlite::Transaction<'_>, now: i64, event: &str, actor: &str, subject: &str) -> Result<(), AuthError> {
    tx.execute(
        "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id) VALUES (?1, ?2, 'succeeded', ?3, ?4)",
        params![now, event, actor, subject],
    )?;
    Ok(())
}

/// A link audit row: the administrator, the owner and the caller.
fn write_link_audit(
    tx: &rusqlite::Transaction<'_>,
    now: i64,
    event: &str,
    actor: &str,
    owner: &str,
    caller: &str,
    link_id: Option<&str>,
) -> Result<(), AuthError> {
    tx.execute(
        "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id, related_id, link_id) VALUES (?1, ?2, 'succeeded', ?3, ?4, ?5, ?6)",
        params![now, event, actor, owner, caller, link_id],
    )?;
    Ok(())
}

/// The unique email index is the duplicate-email decision; map its violation
/// to the typed outcome so the browser page can say the address is taken.
fn user_insert_error(error: rusqlite::Error) -> AuthError {
    if let rusqlite::Error::SqliteFailure(code, _) = &error
        && code.code == ErrorCode::ConstraintViolation
    {
        return AuthError::EmailInUse;
    }
    AuthError::Database(error)
}
