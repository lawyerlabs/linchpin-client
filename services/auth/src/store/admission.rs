//! Online admission for product management operations (ADR 0013).
//!
//! Auth owns identity, session validity, the administrator role and operation
//! policy. linchpin-app exchanges a live browser session for a short-lived
//! delegated credential for exactly one audience. A product installation then asks Auth, with its
//! own service credential, to decide one operation for one typed target in one
//! phase. The model is product-neutral: only the [`Registry`] differs per
//! audience. Every decision is one read transaction and nothing is cached.

use super::Store;
use super::challenge::sha256_hex;
use crate::error::AuthError;
use crate::ids;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Delegated credential lifetime in seconds, capped by the browser session.
pub const DELEGATED_TTL: i64 = 300;
/// Live delegated credentials one session may hold for one audience; bounds table growth.
/// At the limit, Auth refuses a new one, or ends the oldest for the audiences in `session_delegate`.
const DELEGATED_PER_SESSION_AUDIENCE: i64 = 32;
/// Expired delegated rows are purgeable a day after expiry.
const RETENTION: i64 = 86_400;
/// Live service credentials per binding: one in use, one for rotation.
const CREDENTIALS_PER_BINDING: i64 = 2;
pub const PROTOCOL_VERSION: u32 = 1;
pub const POLICY_VERSION: u32 = 5;
/// The local firm key. It never identifies a firm alone.
const FIRM_KEY: &str = "firm";
/// The only target allowed to disclose a fixed error code.
pub const ERROR_TARGET: &str = "operation_error";
const MAX_ID: usize = 128;

/// Why a check is made: before preparing, before writing, before disclosing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Admission,
    Effect,
    Disclosure,
}

/// One registered operation of an audience.
#[derive(Debug, Clone)]
pub struct Operation {
    pub name: String,
    pub phases: Vec<Phase>,
    pub target_types: Vec<String>,
    /// The target names an Auth user, which Auth must find active.
    pub target_user: bool,
    /// `auth_user_id` is required at EVERY phase, including Admission.
    /// Used for operations where the owner is known from the first check.
    pub all_phases_user: bool,
    /// The target names the subject's own Auth user, required in every phase.
    pub owner: bool,
    /// Only for administrators, also when the audience is for all staff.
    pub admin: bool,
}

impl Operation {
    fn new(name: &str, phases: &[Phase], target_types: &[&str], target_user: bool, all_phases_user: bool) -> Self {
        Self {
            name: name.to_owned(),
            phases: phases.to_vec(),
            target_types: target_types.iter().map(|t| (*t).to_owned()).collect(),
            target_user,
            all_phases_user,
            owner: false,
            admin: false,
        }
    }

    /// A read: `admission` and `disclosure` only. No owner required.
    pub fn read(name: &str, target_types: &[&str]) -> Self {
        Self::new(name, &[Phase::Admission, Phase::Disclosure], target_types, false, false)
    }

    /// A read requiring an owner at Effect and Disclosure phases only.
    pub fn read_user(name: &str, target_types: &[&str]) -> Self {
        Self::new(name, &[Phase::Admission, Phase::Disclosure], target_types, true, false)
    }

    /// A read requiring an owner in every phase including Admission.
    pub fn read_user_all(name: &str, target_types: &[&str]) -> Self {
        Self::new(name, &[Phase::Admission, Phase::Disclosure], target_types, true, true)
    }

    /// Limits the operation to administrators.
    fn admin_only(mut self) -> Self {
        self.admin = true;
        self
    }

    /// A mutation: all three phases, no owner.
    pub fn mutation(name: &str, target_types: &[&str], target_user: bool) -> Self {
        Self::new(name, &[Phase::Admission, Phase::Effect, Phase::Disclosure], target_types, target_user, false)
    }

    /// A mutation requiring an owner in every phase including Admission.
    pub fn mutation_user_all(name: &str, target_types: &[&str]) -> Self {
        Self::new(name, &[Phase::Admission, Phase::Effect, Phase::Disclosure], target_types, true, true)
    }

    /// The target names the subject's own Auth user in every phase. A link to another member
    /// never satisfies it.
    fn own(mut self) -> Self {
        self.owner = true;
        self
    }
}

/// The audiences this service admits, each with its fixed operations.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    audiences: Vec<(String, Vec<Operation>)>,
}

impl Registry {
    /// Registers an audience and its operations.
    pub fn with_audience(mut self, audience: &str, operations: Vec<Operation>) -> Self {
        self.audiences.push((audience.to_owned(), operations));
        self
    }

    /// Product management registrations for policy version 1.
    pub fn builtin() -> Self {
        Self::default()
            .with_audience(
                SHARE_AUDIENCE,
                vec![
                    Operation::read("share.readiness.read", &["share_installation"]),
                    Operation::read("share.sender.list", &["share_installation"]),
                    Operation::mutation("share.sender.add", &["auth_user"], true),
                    Operation::mutation("share.sender.disable", &["share_sender"], false),
                    Operation::mutation("share.sender.enable", &["share_sender"], false),
                    Operation::mutation("share.enrolment_code.issue", &["share_sender"], true),
                    Operation::read("share.device.list", &["share_installation", "share_sender"]),
                    Operation::mutation("share.device.revoke", &["share_device"], false),
                    Operation::mutation("share.verification.synthetic", &["share_installation"], false),
                    Operation::read("share.plan.read", &["plan_installation"]),
                    Operation::mutation("share.plan.activate", &["plan_installation"], false),
                ],
            )
            .with_audience(
                SIGN_AUDIENCE,
                vec![
                    Operation::read("sign.plan.read", &["plan_installation"]),
                    Operation::mutation("sign.plan.activate", &["plan_installation"], false),
                ],
            )
            .with_audience(
                SHARE_STAFF_AUDIENCE,
                vec![
                    Operation::mutation("share.own.publish", &["share"], false),
                    Operation::read("share.own.list", &["share_installation"]),
                    Operation::mutation("share.own.delete", &["share"], false),
                ],
            )
            .with_audience(
                SIGN_STAFF_AUDIENCE,
                vec![
                    Operation::mutation_user_all("sign.submission.send", &["sign_submission"]),
                    Operation::read_user_all("sign.submission.read", &["sign_submission"]),
                    // create: the draft is new; the product assigns its owner.
                    // Owner is not known at Admission; required at Effect/Disclosure.
                    Operation::mutation("sign.draft.create", &["sign_draft"], true),
                    // save/read/delete/list: the draft belongs to an owner
                    // already known at Admission. Owner required in every phase.
                    Operation::mutation_user_all("sign.draft.save", &["sign_draft"]),
                    Operation::read_user_all("sign.draft.read", &["sign_draft"]),
                    // list: target is the installation; owner is the member whose
                    // drafts are listed and must be supplied in every phase.
                    Operation::read_user_all("sign.draft.list", &["sign_installation"]),
                    Operation::mutation_user_all("sign.draft.delete", &["sign_draft"]),
                    Operation::read_user_all("sign.record.list", &["sign_installation"]),
                    Operation::read_user_all("sign.record.read", &["sign_record"]),
                    Operation::mutation_user_all("sign.record.delete", &["sign_record"]),
                ],
            )
            .with_audience(
                DRAFT_STAFF_AUDIENCE,
                vec![
                    Operation::mutation("draft.document.create", &["draft_document"], true),
                    Operation::mutation_user_all("draft.document.save", &["draft_document"]),
                    Operation::read_user_all("draft.document.read", &["draft_document"]),
                    Operation::read_user_all("draft.document.list", &["draft_installation"]),
                    Operation::read_user_all("draft.document.export", &["draft_document"]),
                    Operation::mutation_user_all("draft.document.delete", &["draft_document"]),
                    Operation::mutation_user_all("draft.document.recover", &["draft_document"]),
                    Operation::mutation("draft.proceeding.create", &["draft_proceeding"], true),
                    Operation::mutation_user_all("draft.proceeding.save", &["draft_proceeding"]),
                    Operation::read_user_all("draft.proceeding.read", &["draft_proceeding"]),
                    Operation::read_user_all("draft.proceeding.list", &["draft_installation"]),
                    Operation::mutation_user_all("draft.proceeding.delete", &["draft_proceeding"]),
                    // Firm templates have no owner, so each names the caller and a link gives nothing.
                    // Draft checks who may publish.
                    Operation::read_user_all("draft.template.list", &["draft_installation"]).own(),
                    Operation::read_user_all("draft.template.read", &["draft_template"]).own(),
                    Operation::mutation_user_all("draft.template.create", &["draft_template"]).own(),
                    Operation::mutation_user_all("draft.template.publish", &["draft_template"]).own(),
                    Operation::mutation_user_all("draft.template.save", &["draft_template"]).own(),
                    Operation::mutation_user_all("draft.template.delete", &["draft_template"]).own(),
                ],
            )
            .with_audience(REGISTER_STAFF_AUDIENCE, vec![Operation::read("register.matter.read", &["register_matter"])])
            .with_audience(FINANCE_STAFF_AUDIENCE, app_operations("finance"))
            .with_audience(TIME_STAFF_AUDIENCE, app_operations("time"))
            .with_audience(
                AI_AUDIENCE,
                vec![
                    Operation::read("ai.activity.read", &["ai_installation"]),
                    Operation::read("ai.provider.read", &["ai_installation"]),
                    Operation::mutation("ai.provider.connect", &["ai_installation"], false),
                    Operation::mutation("ai.provider.disconnect", &["ai_installation"], false),
                    Operation::read("ai.model.read", &["ai_installation"]),
                    Operation::mutation("ai.model.update", &["ai_installation"], false),
                    Operation::mutation("ai.model.test", &["ai_installation"], false),
                ],
            )
            .with_audience(
                PLUGINS_AUDIENCE,
                vec![
                    Operation::read("plugins.inspect", &["plan_installation"]),
                    Operation::mutation("plugins.manage", &["plan_installation"], false),
                ],
            )
            .with_audience(
                PLUGINS_STAFF_AUDIENCE,
                vec![Operation::read("plugins.list", &["plan_installation"]), Operation::mutation("plugins.run", &["plan_installation"], false)],
            )
            // linchpin-app's session gate: a token proves only a live session and admits no operation.
            .with_audience(LINCHPIN_APP_SESSION_AUDIENCE, vec![])
    }

    pub fn has_audience(&self, audience: &str) -> bool {
        self.audiences.iter().any(|(name, _)| name == audience)
    }

    fn operation(&self, audience: &str, operation: &str) -> Option<&Operation> {
        self.audiences.iter().find(|(name, _)| name == audience)?.1.iter().find(|o| o.name == operation)
    }
}

/// The audience of Share staff management (admin operations).
pub const SHARE_AUDIENCE: &str = "linchpin:share:management";
/// The audience of Sign staff management (admin operations).
pub const SIGN_AUDIENCE: &str = "linchpin:sign:management";
/// The audience of Share staff PWA sender operations.
pub const SHARE_STAFF_AUDIENCE: &str = "linchpin:share:staff";
/// The audience of Sign staff PWA submission operations.
pub const SIGN_STAFF_AUDIENCE: &str = "linchpin:sign:staff";
/// The audience of Draft staff operations.
pub const DRAFT_STAFF_AUDIENCE: &str = "linchpin:draft:staff";
/// The audience of Finance staff operations.
pub const FINANCE_STAFF_AUDIENCE: &str = "linchpin:finance:staff";
/// The audience for a staff read of an authorized Register matter.
pub const REGISTER_STAFF_AUDIENCE: &str = "linchpin:register:staff";
/// The audience of Time staff operations.
pub const TIME_STAFF_AUDIENCE: &str = "linchpin:time:staff";

/// The audience of AI management (administrator operations, ADR 0023 T3).
pub const AI_AUDIENCE: &str = "linchpin:ai:management";
/// The administrator audience for plugin management.
pub const PLUGINS_AUDIENCE: &str = "linchpin:plugins:management";
/// The staff audience for plugin discovery and dispatch.
pub const PLUGINS_STAFF_AUDIENCE: &str = "linchpin:plugins:staff";
/// Cap on the linked-owners reply; over the cap the call is refused, never truncated.
pub const MAX_LINKED_OWNERS: usize = 32;

/// The audience linchpin-app exchanges a browser session for, to check it is live (ADR 0014).
pub const LINCHPIN_APP_SESSION_AUDIENCE: &str = "linchpin:app:session";

/// The audience of an app that draws its own pages.
pub fn app_audience(app: &str) -> Option<&'static str> {
    match app {
        "finance" => Some(FINANCE_STAFF_AUDIENCE),
        "time" => Some(TIME_STAFF_AUDIENCE),
        _ => None,
    }
}

/// The operations of an app that draws its own pages.
fn app_operations(app: &str) -> Vec<Operation> {
    let target = format!("{app}_installation");
    vec![
        Operation::read(&format!("{app}.use"), &[&target]),
        // The app asks this to know whether the person is an administrator.
        Operation::read(&format!("{app}.administer"), &[&target]).admin_only(),
    ]
}

/// A delegated credential as issued. Debug never shows the token.
pub struct Delegated {
    pub token: Zeroizing<String>,
    pub audience: String,
    pub auth_installation_id: String,
    pub expires_at: i64,
}

impl std::fmt::Debug for Delegated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Delegated").field("audience", &self.audience).field("expires_at", &self.expires_at).finish_non_exhaustive()
    }
}

/// A session-derived delegated credential plus the user it was issued for.
/// `user_id` is returned only to the trusted server caller, never a browser.
/// `is_admin` reflects the user's administrator role at delegation time.
pub struct SessionDelegated {
    pub delegated: Delegated,
    pub user_id: String,
    pub is_admin: bool,
}

/// The typed target of a check. Auth never interprets product IDs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_user_id: Option<String>,
}

/// One admission check request, exactly as the product sends it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRequest {
    pub version: u32,
    pub request_id: String,
    pub audience: String,
    pub product_installation_id: String,
    pub operation: String,
    pub phase: Phase,
    pub target: Target,
    pub subject_token: String,
}

/// Why a check was denied. The wire spelling is the contract's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DenyReason {
    NotAuthenticated,
    WrongAudience,
    Expired,
    /// The browser session was signed out. The wire name predates ADR 0028.
    DeviceRevoked,
    AccountDisabled,
    UnknownOperation,
    InvalidTarget,
    TargetUserInactive,
    NotPermitted,
}

/// The decision body. A deny never discloses identity.
#[derive(Debug, Serialize)]
pub struct Decision {
    pub version: u32,
    pub request_id: String,
    pub decision: &'static str,
    pub deny_reason: Option<DenyReason>,
    pub auth_installation_id: String,
    pub firm_id: Option<String>,
    pub user_id: Option<String>,
    /// Set only when the caller acts through a member link: the owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_user_id: Option<String>,
    /// The browser session. The wire name predates ADR 0028.
    pub device_id: Option<String>,
    pub audience: String,
    pub product_installation_id: String,
    pub operation: String,
    pub phase: Phase,
    pub target: Target,
    pub policy_version: u32,
    pub decided_at: i64,
}

/// What the check API answers. Only `Decided` is HTTP 200.
#[derive(Debug)]
pub enum CheckOutcome {
    /// The service credential is unknown or revoked: no decision.
    Unauthenticated,
    /// The request names another audience or product installation than the
    /// credential's binding: no decision.
    Forbidden,
    Decided(Box<Decision>),
}

struct Subject {
    audience: String,
    expires_at: i64,
    session_id: String,
    session_revoked: bool,
    session_expires_at: i64,
    user_id: String,
    active: bool,
    is_admin: bool,
}

/// The shape of every bearer value: exactly 64 lowercase hex characters.
fn is_token(value: &str) -> bool {
    lower_hex(value, 64)
}

fn lower_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `prefix` plus 32 lowercase hex characters.
pub fn is_installation_id(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|rest| lower_hex(rest, 32))
}

fn register_target(value: &str) -> bool {
    let Some((company, matter)) = value.split_once(':') else { return false };
    let bytes = matter.as_bytes();
    lower_hex(company, 32)
        && bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { matches!(b, b'0'..=b'9' | b'a'..=b'f') })
        && bytes.iter().any(|b| matches!(b, b'1'..=b'9' | b'a'..=b'f'))
}

fn plain_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_ID && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

pub(super) fn insert_installation(conn: &rusqlite::Connection, id: &str, now: i64) -> Result<(), AuthError> {
    conn.execute("INSERT INTO installation (id, auth_installation_id, created_at) VALUES (1, ?1, ?2)", params![id, now])?;
    conn.execute("INSERT INTO audit_events (at, event, outcome) VALUES (?1, 'installation_initialized', 'succeeded')", params![now])?;
    Ok(())
}

impl Store {
    /// Mints the installation identity once. Refuses when one exists.
    pub fn init_installation(&mut self) -> Result<String, AuthError> {
        let id = format!("lpa_{}", ids::random_id()?);
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: i64 = tx.query_row("SELECT COUNT(*) FROM installation", [], |r| r.get(0))?;
        if existing > 0 {
            return Err(AuthError::AlreadyInstalled);
        }
        insert_installation(&tx, &id, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// The installation identity, if the operator has minted one.
    pub fn installation_id(&self) -> Result<Option<String>, AuthError> {
        Ok(self.conn.query_row("SELECT auth_installation_id FROM installation WHERE id = 1", [], |r| r.get(0)).optional()?)
    }

    /// Issues a delegated credential for one registered audience from a live
    /// browser session token (ADR 0014). Only its hash is stored. Expiry is
    /// capped by the session's absolute expiry.
    pub fn session_delegate(&mut self, session_token: &str, audience: &str) -> Result<SessionDelegated, AuthError> {
        let Some(installation) = self.installation_id()? else { return Err(AuthError::AdmissionUnavailable) };
        if !self.registry.has_audience(audience) || !is_token(session_token) {
            return Err(AuthError::InvalidRequest);
        }
        let token = Zeroizing::new(ids::random_token()?);
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let token_hash = sha256_hex(session_token.as_bytes());
        // Look up a live, unrevoked session for an active user.
        let row: Option<(String, String, i64, bool)> = tx
            .query_row(
                "SELECT s.id, u.id, s.absolute_expires_at, u.is_admin \
                 FROM sessions s JOIN users u ON u.id = s.user_id \
                 WHERE s.id = ?1 AND s.revoked = 0 \
                   AND s.absolute_expires_at > ?2 AND s.idle_expires_at > ?2 \
                   AND u.active = 1",
                params![token_hash, now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3).map(|v| v != 0)?)),
            )
            .optional()?;
        let Some((session_id, user_id, abs_exp, is_admin)) = row else { return Err(AuthError::ChallengeRejected) };
        // Management audiences require an administrator.
        let management_audience = matches!(audience, SHARE_AUDIENCE | SIGN_AUDIENCE | AI_AUDIENCE | PLUGINS_AUDIENCE);
        if management_audience && !is_admin {
            return Err(AuthError::AdminRequired);
        }
        // A protected request is activity: slide the idle window as `authorize_session` does.
        tx.execute(
            "UPDATE sessions SET last_used_at = ?2, idle_expires_at = ?2 + ?3 WHERE id = ?1",
            params![session_id, now, super::challenge::SESSION_IDLE_TTL],
        )?;
        tx.execute("DELETE FROM delegated_tokens WHERE expires_at + ?2 <= ?1", params![now, RETENTION])?;
        // Shell checks and other workspaces must not consume Sign's recovery budget.
        // Audience names are limited by the registry and the caller's service binding.
        let live: i64 = tx.query_row(
            "SELECT COUNT(*) FROM delegated_tokens WHERE session_id = ?1 AND audience = ?2 AND expires_at > ?3",
            params![session_id, audience, now],
            |r| r.get(0),
        )?;
        if live >= DELEGATED_PER_SESSION_AUDIENCE {
            if !matches!(
                audience,
                LINCHPIN_APP_SESSION_AUDIENCE
                    | SHARE_STAFF_AUDIENCE
                    | SIGN_STAFF_AUDIENCE
                    | PLUGINS_STAFF_AUDIENCE
                    | FINANCE_STAFF_AUDIENCE
                    | REGISTER_STAFF_AUDIENCE
                    | TIME_STAFF_AUDIENCE
            ) {
                return Err(AuthError::RateLimited);
            }
            // The app takes one new token for each page check, each page of Finance or Time and each Share, Sign or plugin request.
            // One publication, signing request or lookup is several requests. A refusal here would
            // stop a person who works quickly, so the oldest tokens end early instead.
            tx.execute(
                "DELETE FROM delegated_tokens WHERE session_id = ?1 AND audience = ?2 AND rowid NOT IN \
                 (SELECT rowid FROM delegated_tokens WHERE session_id = ?1 AND audience = ?2 ORDER BY rowid DESC LIMIT ?3)",
                params![session_id, audience, DELEGATED_PER_SESSION_AUDIENCE - 1],
            )?;
        }
        let expires_at = (now + DELEGATED_TTL).min(abs_exp);
        tx.execute(
            "INSERT INTO delegated_tokens (hash, session_id, user_id, audience, expires_at, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![sha256_hex(token.as_bytes()), session_id, user_id, audience, expires_at, now],
        )?;
        tx.execute(
            "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id) VALUES (?1, 'session_delegation_issued', 'succeeded', ?2, ?3)",
            params![now, session_id, user_id],
        )?;
        tx.commit()?;
        Ok(SessionDelegated {
            delegated: Delegated { token, audience: audience.to_owned(), auth_installation_id: installation, expires_at },
            user_id,
            is_admin,
        })
    }

    /// Mints a service credential for one audience and one product
    /// installation, returning its record ID and the value, shown once.
    pub fn mint_service_credential(&mut self, audience: &str, product_installation_id: &str) -> Result<(String, Zeroizing<String>), AuthError> {
        if !self.registry.has_audience(audience) || !plain_id(product_installation_id) || product_installation_id.len() > 64 {
            return Err(AuthError::InvalidRequest);
        }
        if self.installation_id()?.is_none() {
            return Err(AuthError::AdmissionUnavailable);
        }
        let secret = Zeroizing::new(ids::random_token()?);
        let id = ids::random_id()?;
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let live: i64 = tx.query_row(
            "SELECT COUNT(*) FROM service_credentials WHERE audience = ?1 AND product_installation_id = ?2 AND revoked_at IS NULL",
            params![audience, product_installation_id],
            |r| r.get(0),
        )?;
        if live >= CREDENTIALS_PER_BINDING {
            return Err(AuthError::CredentialLimit);
        }
        tx.execute(
            "INSERT INTO service_credentials (id, hash, audience, product_installation_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, sha256_hex(secret.as_bytes()), audience, product_installation_id, now],
        )?;
        tx.execute(
            "INSERT INTO audit_events (at, event, outcome, subject_id) VALUES (?1, 'service_credential_minted', 'succeeded', ?2)",
            params![now, id],
        )?;
        tx.commit()?;
        Ok((id, secret))
    }

    /// Revokes one service credential by its record ID.
    pub fn revoke_service_credential(&mut self, id: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute("UPDATE service_credentials SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL", params![id, now])?;
        if changed != 1 {
            return Err(AuthError::CredentialNotFound);
        }
        tx.execute(
            "INSERT INTO audit_events (at, event, outcome, subject_id) VALUES (?1, 'service_credential_revoked', 'succeeded', ?2)",
            params![now, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Returns `true` when the service-credential bearer matches a live
    /// credential bound to `audience`. Used by the session-delegate handler
    /// before it touches session rows.
    pub fn service_credential_bound(&self, service_token: &str, audience: &str) -> Result<bool, AuthError> {
        if !is_token(service_token) {
            return Ok(false);
        }
        let found: Option<bool> = self
            .conn
            .query_row(
                "SELECT 1 FROM service_credentials WHERE hash = ?1 AND audience = ?2 AND revoked_at IS NULL",
                params![sha256_hex(service_token.as_bytes()), audience],
                |_| Ok(true),
            )
            .optional()?;
        Ok(found.unwrap_or(false))
    }

    /// Decides one check in one read transaction. The order of the denials is
    /// the contract's, except that a disabled account is reported before a
    /// revoked or expired session: disabling a user revokes the user's sessions
    /// in the same transaction.
    pub fn admission_check(&mut self, service_token: &str, request: &CheckRequest) -> Result<CheckOutcome, AuthError> {
        let Some(installation) = self.installation_id()? else { return Err(AuthError::AdmissionUnavailable) };
        if request.version != PROTOCOL_VERSION
            || !lower_hex(&request.request_id, 32)
            || !is_installation_id(&request.product_installation_id, "lps_")
            || !is_token(service_token)
        {
            return Err(AuthError::InvalidRequest);
        }
        let now = self.clock.now();
        let millis = self.clock.now_millis();
        let registry = self.registry.clone();
        let tx = self.conn.transaction()?;
        let binding = service_binding(&tx, service_token)?;
        let Some((bound_audience, bound_product)) = binding else { return Ok(CheckOutcome::Unauthenticated) };
        if bound_audience != request.audience || bound_product != request.product_installation_id {
            return Ok(CheckOutcome::Forbidden);
        }
        let deny = |reason| Ok(CheckOutcome::Decided(Box::new(decision(request, &installation, Err(reason), millis))));
        if !is_token(&request.subject_token) {
            return deny(DenyReason::NotAuthenticated);
        }
        let subject = load_subject(&tx, &request.subject_token)?;
        let Some(subject) = subject else { return deny(DenyReason::NotAuthenticated) };
        if subject.audience != bound_audience {
            return deny(DenyReason::WrongAudience);
        }
        if !subject.active {
            return deny(DenyReason::AccountDisabled);
        }
        if subject.session_revoked {
            return deny(DenyReason::DeviceRevoked);
        }
        if now >= subject.expires_at || now >= subject.session_expires_at {
            return deny(DenyReason::Expired);
        }
        let Some(operation) = registry.operation(&bound_audience, &request.operation) else { return deny(DenyReason::UnknownOperation) };
        if !operation.phases.contains(&request.phase) {
            return deny(DenyReason::InvalidTarget);
        }
        let target = &request.target;
        let error_target = target.kind == ERROR_TARGET;
        if error_target {
            if request.phase != Phase::Disclosure || target.id != bound_product || target.auth_user_id.is_some() {
                return deny(DenyReason::InvalidTarget);
            }
        } else {
            let mut link_owner = None;
            // user_phase: operations with target_user=true only validate the
            // owner at Effect and Disclosure unless all_phases_user is set.
            let user_phase = operation.all_phases_user || matches!(request.phase, Phase::Effect | Phase::Disclosure);
            let shape_ok = operation.target_types.contains(&target.kind)
                && plain_id(&target.id)
                && (!matches!(target.kind.as_str(), "plan_installation" | "finance_installation" | "time_installation")
                    || target.id == bound_product)
                && (bound_audience != REGISTER_STAFF_AUDIENCE || register_target(&target.id));
            let user_ok = if operation.owner {
                target.auth_user_id.as_deref() == Some(subject.user_id.as_str())
            } else {
                match (&target.auth_user_id, operation.target_user && user_phase) {
                    (Some(user), true) => plain_id(user) && (target.kind != "auth_user" || *user == target.id),
                    (None, true) => false,
                    (Some(_), false) => false,
                    (None, false) => true,
                }
            };
            if !shape_ok || !user_ok {
                return deny(DenyReason::InvalidTarget);
            }
            if let Some(user) = &target.auth_user_id {
                let found: Option<(bool, String)> = tx
                    .query_row("SELECT active, firm_id FROM users WHERE id = ?1", params![user], |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?)))
                    .optional()?;
                if !found.is_some_and(|(active, firm)| active && firm == FIRM_KEY) {
                    return deny(DenyReason::TargetUserInactive);
                }
                // Policy version 4: on Sign staff, a member acts on another
                // member's target only through a live administrator-granted
                // link. An administrator has no implicit link. The link check
                // runs whenever auth_user_id is validated (all phases for
                // all_phases_user operations; Effect/Disclosure for others).
                // Sign uses member_links; Draft uses draft_links. A link in
                // one table never satisfies the other audience.
                let (link_table, link_event) = match bound_audience.as_str() {
                    SIGN_STAFF_AUDIENCE => ("member_links", "member_link_used"),
                    DRAFT_STAFF_AUDIENCE => ("draft_links", "draft_link_used"),
                    _ => ("", ""),
                };
                if !link_table.is_empty() && *user != subject.user_id {
                    let link: Option<(String, String)> = tx
                        .query_row(
                            &format!("SELECT id, created_by FROM {link_table} WHERE caller_id = ?1 AND owner_id = ?2 AND revoked_at IS NULL"),
                            params![subject.user_id, user],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    let Some((link_id, link_admin)) = link else { return deny(DenyReason::NotPermitted) };
                    link_owner = Some((user.clone(), link_id, link_admin, link_event));
                }
            }
            if let Some((owner, link_id, link_admin, link_event)) = link_owner {
                tx.execute(
                    "INSERT INTO audit_events \
                     (at, event, outcome, actor_id, subject_id, related_id, link_id) \
                     VALUES (?1, ?2, 'succeeded', ?3, ?4, ?5, ?6)",
                    params![now, link_event, subject.user_id, owner, link_admin, link_id],
                )?;
                tx.commit()?;
                let mut linked = decision(request, &installation, Ok((&subject.user_id, &subject.session_id)), millis);
                linked.owner_user_id = Some(owner);
                return Ok(CheckOutcome::Decided(Box::new(linked)));
            }
        }
        // Policy version 2: management audiences require an administrator;
        // staff audiences allow any active firm member.
        // An administrator operation of a staff audience also requires one.
        let staff_audience = matches!(
            bound_audience.as_str(),
            SIGN_STAFF_AUDIENCE
                | DRAFT_STAFF_AUDIENCE
                | SHARE_STAFF_AUDIENCE
                | PLUGINS_STAFF_AUDIENCE
                | FINANCE_STAFF_AUDIENCE
                | REGISTER_STAFF_AUDIENCE
                | TIME_STAFF_AUDIENCE
        );
        if !subject.is_admin && (!staff_audience || operation.admin) {
            return deny(DenyReason::NotPermitted);
        }
        Ok(CheckOutcome::Decided(Box::new(decision(request, &installation, Ok((&subject.user_id, &subject.session_id)), millis))))
    }

    /// Read-only: ACTIVE owners with a live Draft link to the delegated-token
    /// subject. Same service-credential and subject checks as an admission
    /// check for `draft.document.list`; grants no access by itself.
    pub fn draft_linked_owners(
        &mut self,
        service_token: &str,
        product_installation_id: &str,
        subject_token: &str,
    ) -> Result<Vec<(String, String)>, AuthError> {
        let Some(_) = self.installation_id()? else { return Err(AuthError::AdmissionUnavailable) };
        if !is_token(service_token) || !is_installation_id(product_installation_id, "lps_") || !is_token(subject_token) {
            return Err(AuthError::InvalidRequest);
        }
        let now = self.clock.now();
        let tx = self.conn.transaction()?;
        let binding = service_binding(&tx, service_token)?;
        let Some((bound_audience, bound_product)) = binding else { return Err(AuthError::NotAuthorized) };
        if bound_audience != DRAFT_STAFF_AUDIENCE || bound_product != product_installation_id {
            return Err(AuthError::NotAuthorized);
        }
        let subject = load_subject(&tx, subject_token)?;
        let Some(subject) = subject else { return Err(AuthError::NotAuthorized) };
        if subject.audience != DRAFT_STAFF_AUDIENCE
            || !subject.active
            || subject.session_revoked
            || now >= subject.expires_at
            || now >= subject.session_expires_at
        {
            return Err(AuthError::NotAuthorized);
        }
        let mut stmt = tx.prepare(
            "SELECT u.id, u.display_name FROM draft_links l JOIN users u ON u.id = l.owner_id \
             WHERE l.caller_id = ?1 AND l.revoked_at IS NULL AND u.active = 1 AND u.firm_id = ?2 AND u.id != ?1 \
             ORDER BY l.created_at, l.id",
        )?;
        let rows = stmt.query_map(params![subject.user_id, FIRM_KEY], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let owners: Vec<(String, String)> = rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)?;
        if owners.len() > MAX_LINKED_OWNERS {
            return Err(AuthError::AdmissionUnavailable);
        }
        Ok(owners)
    }

    /// Read-only: the ID, display name and active state of everybody in the firm, for the
    /// service of an app. It includes people who left, because the records of an app show names.
    pub fn app_people(&self, audience: &str, service_token: &str, product_installation_id: &str) -> Result<Vec<(String, String, bool)>, AuthError> {
        if !is_token(service_token) {
            return Err(AuthError::InvalidRequest);
        }
        let tx = self.conn.unchecked_transaction()?;
        let binding = service_binding(&tx, service_token)?;
        if binding != Some((audience.to_owned(), product_installation_id.to_owned())) {
            return Err(AuthError::NotAuthorized);
        }
        let mut stmt = tx.prepare("SELECT id, display_name, active FROM users WHERE firm_id = ?1 ORDER BY display_name, id")?;
        let rows = stmt.query_map(params![FIRM_KEY], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)))?;
        rows.collect::<Result<_, _>>().map_err(AuthError::from)
    }
}

fn service_binding(tx: &rusqlite::Transaction, service_token: &str) -> Result<Option<(String, String)>, AuthError> {
    tx.query_row(
        "SELECT audience, product_installation_id FROM service_credentials WHERE hash = ?1 AND revoked_at IS NULL",
        params![sha256_hex(service_token.as_bytes())],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(AuthError::from)
}

fn load_subject(tx: &rusqlite::Transaction, subject_token: &str) -> Result<Option<Subject>, AuthError> {
    tx.query_row(
        "SELECT t.audience, t.expires_at, s.id, s.revoked, s.absolute_expires_at, u.id, u.active, u.is_admin \
         FROM delegated_tokens t JOIN sessions s ON s.id = t.session_id JOIN users u ON u.id = t.user_id WHERE t.hash = ?1",
        params![sha256_hex(subject_token.as_bytes())],
        |r| {
            Ok(Subject {
                audience: r.get(0)?,
                expires_at: r.get(1)?,
                session_id: r.get(2)?,
                session_revoked: r.get::<_, i64>(3)? != 0,
                session_expires_at: r.get(4)?,
                user_id: r.get(5)?,
                active: r.get::<_, i64>(6)? != 0,
                is_admin: r.get::<_, i64>(7)? != 0,
            })
        },
    )
    .optional()
    .map_err(AuthError::from)
}

fn decision(request: &CheckRequest, installation: &str, outcome: Result<(&str, &str), DenyReason>, millis: i64) -> Decision {
    let (decision, deny_reason, firm_id, user_id, device_id) = match outcome {
        Ok((user, session)) => ("allow", None, Some(FIRM_KEY.to_owned()), Some(user.to_owned()), Some(session.to_owned())),
        Err(reason) => ("deny", Some(reason), None, None, None),
    };
    Decision {
        version: PROTOCOL_VERSION,
        request_id: request.request_id.clone(),
        decision,
        deny_reason,
        auth_installation_id: installation.to_owned(),
        firm_id,
        user_id,
        owner_user_id: None,
        device_id,
        audience: request.audience.clone(),
        product_installation_id: request.product_installation_id.clone(),
        operation: request.operation.clone(),
        phase: request.phase,
        target: request.target.clone(),
        policy_version: POLICY_VERSION,
        decided_at: millis,
    }
}
