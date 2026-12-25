//! The browser email-code challenge core (#183, plan D1–D3, D6): issuance
//! limits, the pre-auth transaction, verification and the atomic session
//! creation. Every operation is exactly one write transaction. The core never
//! delivers mail: it returns the generated code to its caller, and the HTTP
//! layer, with the operator's sendmail transport, answers
//! unknown, disabled and limited clients identically.

use crate::error::AuthError;
use crate::store::Store;
use crate::{ids, validate};
use hmac::{Hmac, KeyInit, Mac};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use zeroize::Zeroizing;

/// An authorized browser session: returned by `authorize_session` for every
/// authenticated GET. The CSRF token is deterministic from the bearer token
/// (HMAC-derived) so it survives a reload without any DB mutation.
#[derive(Debug, Clone)]
pub struct AuthorizedSession {
    pub user_id: String,
    pub display_name: String,
    pub is_admin: bool,
    /// The session's CSRF token, re-derived on every call: embed in forms and
    /// require as `X-CSRF-Token` on state-changing POSTs.
    pub csrf_token: String,
}

type HmacSha256 = Hmac<Sha256>;

// Security parameters from the plan (D1/D2). These are recorded decisions, not
// configuration: changing one needs an ADR-level record.
const CODE_TTL: i64 = 600; // 10 minutes per code
const TRANSACTION_TTL: i64 = 1800; // 30 minutes per pre-auth transaction
const RESEND_COOLDOWN: i64 = 60; // 60 seconds between codes
const MAX_CODES_PER_TRANSACTION: i64 = 3;
const MAX_FAILED_ATTEMPTS: i64 = 5; // aggregate across resends
const EMAIL_HOURLY_LIMIT: i64 = 3;
const EMAIL_DAILY_LIMIT: i64 = 10;
const PEER_HOURLY_LIMIT: i64 = 10; // per client: the socket peer, or the device a trusted `staff_proxy` names
const SUBNET_HOURLY_LIMIT: i64 = 160; // 16× the peer limit (IPv4 /24, IPv6 /48)
const SESSION_ABSOLUTE_TTL: i64 = 43_200; // 12 hours, never slides
pub(crate) const SESSION_IDLE_TTL: i64 = 1800; // 30 minutes, slides on use
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;
/// Expired challenges and counters are purgeable after 24 hours (plan D3).
const RETENTION: i64 = DAY;
/// Pre-auth form tokens are valid for 30 minutes, matching the transaction TTL.
const PREAUTH_TTL: i64 = TRANSACTION_TTL;

/// How often a resend may redraw the code until it differs from the previous
/// one. One repeat has probability ≈ 1e-8 under an honest RNG; a wedged RNG
/// repeats constantly, so the bound turns that into an error, not a hang.
const MAX_CODE_REROLLS: u32 = 8;

/// A started pre-auth challenge.
#[derive(Debug, Clone)]
pub struct StartedChallenge {
    /// The random browser-bound transaction identifier.
    pub transaction_id: String,
    /// The pre-auth CSRF value; returned once, stored only as a hash.
    pub csrf_token: String,
    /// The generated code, and only when the address currently belongs to an
    /// active member. No in-process mail sink exists in the store: delivery is
    /// the transport layer's job. Unknown and disabled addresses get `None`
    /// and draw down the same limits; the HTTP layer must answer identically.
    pub code: Option<String>,
}

/// A freshly authenticated browser session.
#[derive(Debug, Clone)]
pub struct Session {
    /// The opaque bearer token; returned once, stored only as its SHA-256.
    pub token: String,
    /// The session's independent CSRF value; returned once, stored hashed.
    pub csrf_token: String,
    pub user_id: String,
}

/// The member a challenge was started for, only while they still exist, still
/// hold the claimed address and are active: `None` for a dummy transaction, a
/// moved address or a deactivated membership. Verification and resending both
/// resolve the user this way, never by address alone.
fn current_original_member(tx: &rusqlite::Transaction<'_>, row: &TransactionRow) -> Result<Option<String>, AuthError> {
    let Some(user_id) = row.user_id.clone() else { return Ok(None) };
    let member: Option<String> =
        tx.query_row("SELECT id FROM users WHERE id = ?1 AND email = ?2 AND active = 1", params![user_id, row.email], |row| row.get(0)).optional()?;
    Ok(member)
}

/// One row of `login_transactions`, as verification and resending need it.
struct TransactionRow {
    email: String,
    user_id: Option<String>,
    csrf_hash: Vec<u8>,
    code_hash: Vec<u8>,
    issued_count: i64,
    last_sent_at: i64,
    expires_at: i64,
    failed_attempts: i64,
    consumed: bool,
}

impl Store {
    /// Starts a pre-auth challenge for `email` from socket peer `peer`.
    /// All four issuance windows are consumed before membership is looked up,
    /// so unknown and disabled addresses spend an identical budget.
    pub fn start_login(&mut self, email: &str, peer: IpAddr) -> Result<StartedChallenge, AuthError> {
        let email = validate::email(email)?;
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let email_key = hmac_tag(&key, b"email", "", &email)?;
        let email_hour_key = hmac_tag(&key, b"email-hour", "", &email)?;
        let (peer_key, subnet_key) = peer_keys(&key, peer)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::purge_expired(&tx, now)?;
        if !consume_issuance(
            &tx,
            now,
            "code_rate_limited",
            &[
                (email_hour_key, HOUR, EMAIL_HOURLY_LIMIT),
                (email_key, DAY, EMAIL_DAILY_LIMIT),
                (peer_key.clone(), HOUR, PEER_HOURLY_LIMIT),
                (subnet_key, HOUR, SUBNET_HOURLY_LIMIT),
            ],
        )? {
            tx.commit()?;
            return Err(AuthError::RateLimited);
        }
        // Membership is only looked up after the limits are spent.
        let user_id: Option<String> =
            tx.query_row("SELECT id FROM users WHERE email = ?1 AND active = 1", params![email], |row| row.get(0)).optional()?;
        let transaction_id = ids::random_id()?;
        let csrf_token = ids::random_token()?;
        let code = ids::random_code()?;
        let csrf_hash = hmac_tag(&key, b"csrf", &transaction_id, &csrf_token)?;
        let code_hash = code_tag(&key, &transaction_id, &code)?;
        tx.execute(
            "INSERT INTO login_transactions \
             (id, firm_id, email, user_id, csrf_hash, code_hash, issued_count, last_sent_at, \
              expires_at, failed_attempts, consumed, created_at) \
             VALUES (?1, 'firm', ?2, ?3, ?4, ?5, 1, ?6, ?7, 0, 0, ?6)",
            params![transaction_id, email, user_id, csrf_hash, code_hash, now, now + TRANSACTION_TTL],
        )?;
        audit_code(&tx, now, "code_issued", "succeeded", user_id.as_deref())?;
        tx.commit()?;
        Ok(StartedChallenge { transaction_id, csrf_token, code: user_id.map(|_| code) })
    }

    /// Re-sends a code for an unconsumed, unexpired transaction: cooldown 60
    /// seconds, at most 3 codes, the earlier code is always invalidated
    /// whatever the fresh draw turns out to be, and every window is spent
    /// again. A code is delivered only while the member the challenge was
    /// started for still holds the address and is active; a dummy or disabled
    /// transaction spends the same windows and delivers nothing, so the two
    /// stay indistinguishable. Any rejection is the one generic outcome.
    pub fn resend_code(&mut self, transaction_id: &str, csrf_token: &str, peer: IpAddr) -> Result<Option<String>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let (peer_key, subnet_key) = peer_keys(&key, peer)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = read_transaction(&tx, transaction_id)?;
        let Some(row) = row else { return Err(AuthError::ChallengeRejected) };
        if row.consumed || row.failed_attempts >= MAX_FAILED_ATTEMPTS || now >= row.expires_at {
            return Err(AuthError::ChallengeRejected);
        }
        // Constant-time comparison through the vetted implementation.
        if !hmac_verify(&key, b"csrf", transaction_id, csrf_token, &row.csrf_hash)? {
            return Err(AuthError::ChallengeRejected);
        }
        if now < row.last_sent_at + RESEND_COOLDOWN || row.issued_count >= MAX_CODES_PER_TRANSACTION {
            return Err(AuthError::ChallengeRejected);
        }
        // The claimed address is already stored, so its email windows are
        // spent again here; a changed peer draws down its own and the subnet
        // window.
        let email_key = hmac_tag(&key, b"email", "", &row.email)?;
        let email_hour_key = hmac_tag(&key, b"email-hour", "", &row.email)?;
        if !consume_issuance(
            &tx,
            now,
            "code_rate_limited",
            &[
                (email_hour_key, HOUR, EMAIL_HOURLY_LIMIT),
                (email_key, DAY, EMAIL_DAILY_LIMIT),
                (peer_key, HOUR, PEER_HOURLY_LIMIT),
                (subnet_key, HOUR, SUBNET_HOURLY_LIMIT),
            ],
        )? {
            tx.commit()?;
            return Err(AuthError::RateLimited);
        }
        // Deterministic invalidation: a fresh code equal to the previous one
        // would leave both live, so redraw; tags match only for identical
        // codes (they are bound to this transaction).
        let mut code = ids::random_code()?;
        let mut code_hash = code_tag(&key, transaction_id, &code)?;
        let mut rerolls = 0;
        while code_hash == row.code_hash {
            if rerolls == MAX_CODE_REROLLS {
                return Err(AuthError::Random);
            }
            code = ids::random_code()?;
            code_hash = code_tag(&key, transaction_id, &code)?;
            rerolls += 1;
        }
        let delivers = current_original_member(&tx, &row)?.is_some();
        tx.execute(
            "UPDATE login_transactions SET code_hash = ?2, last_sent_at = ?3, issued_count = issued_count + 1 WHERE id = ?1",
            params![transaction_id, code_hash, now],
        )?;
        audit_code(&tx, now, "code_issued", "succeeded", row.user_id.as_deref())?;
        tx.commit()?;
        Ok(delivers.then_some(code))
    }

    /// Verifies a presented code and, on success, creates the browser session,
    /// the new-device notice and the audit event in this one transaction. The
    /// code is bound to the member the challenge was started for: that user
    /// must still exist, still hold the claimed address and be active, so a
    /// dummy transaction can never become real after a user appears at the
    /// address, and a moved or deactivated membership rejects. The consume is
    /// a single conditional update: exactly one verifier wins.
    ///
    /// This is the compatibility entry point without a recovery authorization:
    /// under the strict new-device policy it consumes the inbox proof and
    /// returns [`AuthError::PasskeyRequired`] exactly as #183 did.
    pub fn verify_code(&mut self, transaction_id: &str, csrf_token: &str, code: &str) -> Result<Session, AuthError> {
        self.verify_code_core(transaction_id, csrf_token, code, None)
    }

    /// Verifies an emailed code with the strict new-device policy's recovery
    /// path (plan D6). The inbox proof is checked first; only then, and only
    /// when the firm requires a registered credential for this member, is the
    /// optional administrator recovery authorization examined. A valid grant
    /// predates this login transaction, belongs to this member, is unexpired
    /// and is consumed in the same transaction that creates the session. A
    /// missing, expired, replayed or wrong-member grant fails closed with
    /// [`AuthError::RecoveryRequired`] after consuming the inbox proof.
    pub fn verify_code_with_recovery(
        &mut self,
        transaction_id: &str,
        csrf_token: &str,
        code: &str,
        recovery: Option<&str>,
    ) -> Result<Session, AuthError> {
        self.verify_code_core(transaction_id, csrf_token, code, recovery)
    }

    fn verify_code_core(&mut self, transaction_id: &str, csrf_token: &str, code: &str, recovery: Option<&str>) -> Result<Session, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = read_transaction(&tx, transaction_id)?;
        // Until a request can spend an attempt, nothing limits how often it
        // repeats, so these refusals write no audit row.
        let Some(row) = row else { return Err(AuthError::ChallengeRejected) };
        if row.consumed || row.failed_attempts >= MAX_FAILED_ATTEMPTS || now >= row.expires_at {
            return Err(AuthError::ChallengeRejected);
        }
        // A CSRF mismatch is not a code guess: reject without spending an
        // attempt, and without saying which check failed.
        if !hmac_verify(&key, b"csrf", transaction_id, csrf_token, &row.csrf_hash)? {
            return Err(AuthError::ChallengeRejected);
        }
        if now >= row.last_sent_at + CODE_TTL {
            record_failed_attempt(&tx, transaction_id)?;
            return reject_verification(tx, now);
        }
        // Constant-time comparison through the vetted implementation; the tag
        // is bound to this transaction, so a code value cannot be replayed
        // against another transaction.
        if !hmac_verify(&key, b"code", transaction_id, code, &row.code_hash)? {
            record_failed_attempt(&tx, transaction_id)?;
            return reject_verification(tx, now);
        }
        // The code proved inbox control; the membership the challenge was
        // started for must still hold right now.
        let Some(user_id) = current_original_member(&tx, &row)? else {
            record_failed_attempt(&tx, transaction_id)?;
            return reject_verification(tx, now);
        };
        audit_code(&tx, now, "code_verified", "succeeded", Some(&user_id))?;
        // Fail-closed strict-new-device policy (plan D6): if the firm requires
        // a registered credential, the inbox proof is consumed, but a session
        // is created only with a passkey (a different entry point) or a valid
        // single-use administrator recovery authorization presented here.
        let strict: i64 = tx.query_row(
            "SELECT f.strict_new_device AND u.ever_registered_passkey FROM firm f JOIN users u ON u.firm_id = f.id WHERE u.id = ?1",
            params![user_id],
            |row| row.get(0),
        )?;
        if strict != 0 && !consume_recovery_grant(&tx, &key, &user_id, recovery, now)? {
            let consumed = tx.execute(
                "UPDATE login_transactions SET consumed = 1 \
                 WHERE id = ?1 AND consumed = 0 AND failed_attempts < 5 AND expires_at > ?2",
                params![transaction_id, now],
            )?;
            if consumed != 1 {
                return reject_verification(tx, now);
            }
            audit_code(&tx, now, "sign_in", "passkey_required", Some(&user_id))?;
            tx.commit()?;
            // The policy-specific outcome is only reachable after the code
            // above proved inbox control.
            return Err(if recovery.is_some() { AuthError::RecoveryRequired } else { AuthError::PasskeyRequired });
        }
        // Atomic single use: exactly one verifier's conditional update wins.
        let won = tx.execute(
            "UPDATE login_transactions SET consumed = 1 \
             WHERE id = ?1 AND consumed = 0 AND failed_attempts < 5 AND expires_at > ?2",
            params![transaction_id, now],
        )?;
        if won != 1 {
            return reject_verification(tx, now);
        }
        if strict != 0 {
            audit_code(&tx, now, "recovery_used", "succeeded", Some(&user_id))?;
        }
        let session = create_session(&tx, &key, &user_id, now)?;
        tx.commit()?;
        Ok(session)
    }

    /// Checks a bearer token, slides its idle window, and returns the full
    /// session record for rendering a signed-in page. The CSRF token is
    /// re-derived from the bearer token hash each time — no DB write needed.
    /// Returns `None` for any invalid, expired, revoked or disabled session.
    pub fn authorize_session(&mut self, token: &str) -> Result<Option<AuthorizedSession>, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let token_hash = sha256_hex(token.as_bytes());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let live = tx.execute(
            "UPDATE sessions SET last_used_at = ?2, idle_expires_at = ?2 + ?3 \
             WHERE id = ?1 AND revoked = 0 AND absolute_expires_at > ?2 AND idle_expires_at > ?2 \
             AND user_id IN (SELECT id FROM users WHERE active = 1)",
            params![token_hash, now, SESSION_IDLE_TTL],
        )?;
        if live == 0 {
            return Ok(None);
        }
        let (user_id, display_name, is_admin): (String, String, bool) = tx.query_row(
            "SELECT u.id, u.display_name, u.is_admin \
             FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = ?1",
            params![token_hash],
            |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? != 0)),
        )?;
        let csrf_token = ids::hex(&hmac_tag(&key, b"session-csrf", &token_hash, "")?);
        tx.commit()?;
        Ok(Some(AuthorizedSession { user_id, display_name, is_admin, csrf_token }))
    }

    /// Compatibility wrapper: checks a bearer token and returns the user id.
    /// Prefer `authorize_session` for HTTP handler use.
    pub fn active_session(&mut self, token: &str) -> Result<Option<String>, AuthError> {
        Ok(self.authorize_session(token)?.map(|s| s.user_id))
    }

    /// Mints a stateless pre-auth form proof. No DB write. The browser
    /// receives a random nonce (set as `__Host-auth-preauth` cookie) and this
    /// signed proof (embedded in the GET form). The proof encodes the issued
    /// time and is HMAC-bound to the nonce, so it cannot be forged or
    /// transferred to a different nonce.
    ///
    /// Returns `"{issued_hex}.{hmac_hex}"`: 16 + 1 + 64 = 81 characters.
    pub fn mint_preauth_proof(&self, nonce: &str) -> Result<String, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let issued_hex = format!("{now:016x}");
        let tag = hmac_tag(&key, b"preauth-csrf", nonce, &issued_hex)?;
        Ok(format!("{issued_hex}.{}", ids::hex(&tag)))
    }

    /// Validates a pre-auth form proof against the nonce the browser holds.
    /// No DB write. Rejects: future-issued, expired (> 30 min), malformed,
    /// or HMAC-invalid proofs. Returns `Ok(())` on success.
    pub fn validate_preauth_proof(&self, nonce: &str, proof: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        // Parse: exactly "{16-hex-chars}.{64-hex-chars}"
        let (issued_hex, tag_hex) = proof.split_once('.').ok_or(AuthError::ChallengeRejected)?;
        if issued_hex.len() != 16 || tag_hex.len() != 64 {
            return Err(AuthError::ChallengeRejected);
        }
        let issued_secs = i64::from_str_radix(issued_hex, 16).map_err(|_| AuthError::ChallengeRejected)?;
        // Reject future-issued (clock skew > 0) and expired proofs.
        if issued_secs > now || now.saturating_sub(issued_secs) >= PREAUTH_TTL {
            return Err(AuthError::ChallengeRejected);
        }
        // Decode hex tag, then constant-time verify against re-derived expected.
        let presented_bytes = hex_decode_32(tag_hex).ok_or(AuthError::ChallengeRejected)?;
        if !hmac_verify(&key, b"preauth-csrf", nonce, issued_hex, &presented_bytes)? {
            return Err(AuthError::ChallengeRejected);
        }
        Ok(())
    }

    /// Signs out the current bearer token. One IMMEDIATE transaction:
    /// re-derives the expected CSRF from the bearer token hash, verifies it
    /// against the presented token in constant time (via HMAC CtOutput eq),
    /// checks the session is currently live, sets `revoked = 1`, and inserts
    /// an audit event. The session row is retained (never deleted). Returns
    /// `ChallengeRejected` on any failure — wrong CSRF, expired, revoked or
    /// disabled — without revealing which part failed.
    pub fn sign_out(&mut self, token: &str, csrf_token: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let token_hash = sha256_hex(token.as_bytes());
        // Re-derive the expected CSRF and constant-time compare to presented.
        let expected_csrf = ids::hex(&hmac_tag(&key, b"session-csrf", &token_hash, "")?);
        if !csrf_ct_eq(&key, csrf_token, &expected_csrf)? {
            return Err(AuthError::ChallengeRejected);
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Check live and revoke in one conditional update. Atomic: exactly one
        // sign-out wins if two requests race.
        let user_id: Option<String> = tx
            .query_row(
                "SELECT user_id FROM sessions \
             WHERE id = ?1 AND revoked = 0 AND absolute_expires_at > ?2 AND idle_expires_at > ?2 \
             AND user_id IN (SELECT id FROM users WHERE active = 1)",
                params![token_hash, now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(user_id) = user_id else {
            return Err(AuthError::ChallengeRejected);
        };
        let revoked = tx.execute(
            "UPDATE sessions SET revoked = 1 \
             WHERE id = ?1 AND revoked = 0 AND absolute_expires_at > ?2 AND idle_expires_at > ?2",
            params![token_hash, now],
        )?;
        if revoked != 1 {
            return Err(AuthError::ChallengeRejected);
        }
        tx.execute(
            "INSERT INTO audit_events (at, event, outcome, subject_id) \
             VALUES (?1, 'sign_out', 'succeeded', ?2)",
            params![now, user_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Resolves the recipient only after the browser proves transaction binding.
    /// No code or membership result is returned to the browser.
    pub fn challenge_recipient(&self, transaction_id: &str, csrf: &str) -> Result<String, AuthError> {
        let row: Option<(String, Vec<u8>)> = self
            .conn
            .query_row(
                "SELECT email, csrf_hash FROM login_transactions WHERE id = ?1 AND consumed = 0 AND expires_at > ?2",
                params![transaction_id, self.clock.now()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (email, tag) = row.ok_or(AuthError::ChallengeRejected)?;
        if !hmac_verify(&self.hmac_key, b"csrf", transaction_id, csrf, &tag)? {
            return Err(AuthError::ChallengeRejected);
        }
        Ok(email)
    }

    /// Deletes what retention allows to purge: transactions and counters that
    /// expired more than 24 hours ago. Amortized into `start_login`.
    fn purge_expired(tx: &rusqlite::Transaction<'_>, now: i64) -> Result<(), AuthError> {
        tx.execute("DELETE FROM login_transactions WHERE expires_at + ?2 <= ?1", params![now, RETENTION])?;
        tx.execute("DELETE FROM issuance_events WHERE at + ?2 <= ?1", params![now, RETENTION])?;
        Ok(())
    }
}

/// Creates one authenticated browser session, the new-device notice and the
/// `sign_in` audit event in the caller's transaction: the one shared path for
/// every successful emailed-code and passkey sign-in (plan D6). The CSRF token
/// is derived from the bearer token hash, so it survives a reload with no DB
/// write.
pub(crate) fn create_session(tx: &rusqlite::Transaction<'_>, key: &[u8], user_id: &str, now: i64) -> Result<Session, AuthError> {
    let token = ids::random_token()?;
    let token_hash = sha256_hex(token.as_bytes());
    let csrf = ids::hex(&hmac_tag(key, b"session-csrf", &token_hash, "")?);
    let csrf_hash = Sha256::digest(csrf.as_bytes()).to_vec();
    tx.execute(
        "INSERT INTO sessions \
         (id, firm_id, user_id, csrf_hash, created_at, absolute_expires_at, last_used_at, \
          idle_expires_at, revoked) \
         VALUES (?1, 'firm', ?2, ?3, ?4, ?5, ?4, ?6, 0)",
        params![token_hash, user_id, csrf_hash, now, now + SESSION_ABSOLUTE_TTL, now + SESSION_IDLE_TTL],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, outcome, subject_id) \
         VALUES (?1, 'sign_in', 'succeeded', ?2)",
        params![now, user_id],
    )?;
    let audit_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO notices (id, firm_id, user_id, event_id, event, created_at, delivered, attempts, deliver_after) \
         VALUES (?1, 'firm', ?2, ?3, 'new_session', ?4, 0, 0, ?4)",
        params![ids::random_id()?, user_id, audit_id, now],
    )?;
    Ok(Session { token, csrf_token: csrf, user_id: user_id.to_owned() })
}

/// Looks up a live session, slides the idle window, and returns `(user_id, is_admin)`.
/// Does NOT check the CSRF token; call `authorize_session_tx` for browser paths.
/// The slide is committed only if the caller's transaction commits.
pub(crate) fn lookup_and_slide_session(tx: &rusqlite::Transaction<'_>, token: &str, now: i64) -> Result<(String, bool), AuthError> {
    let token_hash = sha256_hex(token.as_bytes());
    let actor: Option<(String, bool)> = tx
        .query_row(
            "SELECT s.user_id, u.is_admin FROM sessions s JOIN users u ON u.id = s.user_id \
             WHERE s.id = ?1 AND s.revoked = 0 AND s.absolute_expires_at > ?2 AND s.idle_expires_at > ?2 \
             AND u.active = 1",
            params![token_hash, now],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? != 0)),
        )
        .optional()?;
    let Some((actor, is_admin)) = actor else { return Err(AuthError::NotAuthorized) };
    tx.execute("UPDATE sessions SET last_used_at = ?2, idle_expires_at = ?2 + ?3 WHERE id = ?1", params![token_hash, now, SESSION_IDLE_TTL])?;
    Ok((actor, is_admin))
}

/// Re-authorizes a bearer session inside the caller's write transaction: a
/// live, unrevoked session for an active member, the session's derived CSRF
/// token compared in constant time, and the idle window slid. Returns the
/// member id and whether they are an active administrator. Any failure is the
/// one generic outcome.
pub(crate) fn authorize_session_tx(
    tx: &rusqlite::Transaction<'_>,
    key: &[u8],
    token: &str,
    csrf: &str,
    now: i64,
) -> Result<(String, bool), AuthError> {
    let token_hash = sha256_hex(token.as_bytes());
    let actor: Option<(String, bool)> = tx
        .query_row(
            "SELECT s.user_id, u.is_admin FROM sessions s JOIN users u ON u.id = s.user_id \
             WHERE s.id = ?1 AND s.revoked = 0 AND s.absolute_expires_at > ?2 AND s.idle_expires_at > ?2 \
             AND u.active = 1",
            params![token_hash, now],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? != 0)),
        )
        .optional()?;
    let Some((actor, is_admin)) = actor else { return Err(AuthError::NotAuthorized) };
    let expected = ids::hex(&hmac_tag(key, b"session-csrf", &token_hash, "")?);
    if !csrf_ct_eq(key, csrf, &expected)? {
        return Err(AuthError::NotAuthorized);
    }
    tx.execute("UPDATE sessions SET last_used_at = ?2, idle_expires_at = ?2 + ?3 WHERE id = ?1", params![token_hash, now, SESSION_IDLE_TTL])?;
    Ok((actor, is_admin))
}

/// Consumes a live single-use administrator recovery authorization for
/// `user_id`, inside the sign-in transaction (plan D6): the grant must be
/// unexpired, unconsumed and bound to this member, and its keyed token tag must
/// match in constant time. The conditional consume makes two racing sign-ins
/// resolve to one session. Returns false without changing anything when no
/// usable grant matches; the caller then consumes the inbox proof and fails
/// closed.
fn consume_recovery_grant(tx: &rusqlite::Transaction<'_>, key: &[u8], user_id: &str, recovery: Option<&str>, now: i64) -> Result<bool, AuthError> {
    let Some(recovery) = recovery else { return Ok(false) };
    let row: Option<(String, Vec<u8>, i64)> = tx
        .query_row(
            "SELECT id, token_tag, expires_at FROM recovery_grants \
             WHERE user_id = ?1 AND consumed = 0 AND revoked = 0",
            params![user_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((id, tag, expires_at)) = row else { return Ok(false) };
    if now >= expires_at {
        return Ok(false);
    }
    if !hmac_verify(key, b"recovery", &id, recovery, &tag)? {
        return Ok(false);
    }
    Ok(tx.execute("UPDATE recovery_grants SET consumed = 1 WHERE id = ?1 AND consumed = 0 AND revoked = 0", params![id])? == 1)
}

/// Reads one transaction row, or `None` when the identifier matches nothing.
fn read_transaction(tx: &rusqlite::Transaction<'_>, id: &str) -> Result<Option<TransactionRow>, AuthError> {
    Ok(tx
        .query_row(
            "SELECT email, user_id, csrf_hash, code_hash, issued_count, last_sent_at, \
             expires_at, failed_attempts, consumed \
             FROM login_transactions WHERE id = ?1",
            params![id],
            |row| {
                Ok(TransactionRow {
                    email: row.get(0)?,
                    user_id: row.get(1)?,
                    csrf_hash: row.get(2)?,
                    code_hash: row.get(3)?,
                    issued_count: row.get(4)?,
                    last_sent_at: row.get(5)?,
                    expires_at: row.get(6)?,
                    failed_attempts: row.get(7)?,
                    consumed: row.get::<_, i64>(8)? != 0,
                })
            },
        )
        .optional()?)
}

/// One failed verification. The fifth kills the transaction in the same
/// update, so an exhausted transaction can never accept a later correct code.
fn record_failed_attempt(tx: &rusqlite::Transaction<'_>, id: &str) -> Result<(), AuthError> {
    tx.execute(
        &format!(
            "UPDATE login_transactions SET failed_attempts = failed_attempts + 1, \
             consumed = CASE WHEN failed_attempts + 1 >= {MAX_FAILED_ATTEMPTS} THEN 1 ELSE consumed END \
             WHERE id = ?1 AND consumed = 0"
        ),
        params![id],
    )?;
    Ok(())
}

/// Spends one issuance against every window, refusing before any insert when
/// any window is full. Returns false with a rejection audit ready to commit;
/// the caller commits that audit without spending any issuance window. An
/// event is recorded once an hour, so repeated refusals cannot fill the disk.
fn consume_issuance(tx: &rusqlite::Transaction<'_>, now: i64, event: &str, windows: &[(Vec<u8>, i64, i64)]) -> Result<bool, AuthError> {
    for (key, window, limit) in windows {
        let used: i64 =
            tx.query_row("SELECT COUNT(*) FROM issuance_events WHERE key = ?1 AND at > ?2", params![key, now - window], |row| row.get(0))?;
        if used >= *limit {
            let recorded: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM audit_events WHERE at > ?1 AND event = ?2 AND outcome = 'rejected')",
                params![now - HOUR, event],
                |row| row.get(0),
            )?;
            if !recorded {
                audit_code(tx, now, event, "rejected", None)?;
            }
            return Ok(false);
        }
    }
    for (key, ..) in windows {
        tx.execute("INSERT INTO issuance_events (key, at) VALUES (?1, ?2)", params![key, now])?;
    }
    Ok(true)
}

fn audit_code(tx: &rusqlite::Transaction<'_>, now: i64, event: &str, outcome: &str, subject: Option<&str>) -> Result<(), AuthError> {
    tx.execute("INSERT INTO audit_events (at, event, outcome, subject_id) VALUES (?1, ?2, ?3, ?4)", params![now, event, outcome, subject])?;
    Ok(())
}

fn reject_verification(tx: rusqlite::Transaction<'_>, now: i64) -> Result<Session, AuthError> {
    audit_code(&tx, now, "code_verified", "rejected", None)?;
    tx.commit()?;
    Err(AuthError::ChallengeRejected)
}

/// Unauthenticated passkey challenges share the socket-peer/subnet issuance
/// budgets; changing authentication method cannot bypass their resource bound.
pub(super) fn consume_peer_issuance(tx: &rusqlite::Transaction<'_>, key: &[u8], peer: IpAddr, now: i64) -> Result<bool, AuthError> {
    let (peer, subnet) = peer_keys(key, peer)?;
    consume_issuance(tx, now, "passkey_rate_limited", &[(peer, HOUR, PEER_HOURLY_LIMIT), (subnet, HOUR, SUBNET_HOURLY_LIMIT)])
}

/// The HMAC tag over a purpose, the transaction identifier and a value. The
/// code tag binds the code to its transaction; the CSRF tag binds the token.
pub(crate) fn hmac_tag(key: &[u8], purpose: &[u8], transaction_id: &str, value: &str) -> Result<Vec<u8>, AuthError> {
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(key).map_err(|_| AuthError::Crypto("HMAC key rejected"))?;
    mac.update(purpose);
    mac.update(b"\0");
    mac.update(transaction_id.as_bytes());
    mac.update(b"\0");
    mac.update(value.as_bytes());
    Ok(mac.finalize().into_bytes().to_vec())
}

/// The code tag: HMAC over the code and its transaction identifier (plan D1).
fn code_tag(key: &[u8], transaction_id: &str, code: &str) -> Result<Vec<u8>, AuthError> {
    hmac_tag(key, b"code", transaction_id, code)
}

/// Constant-time tag comparison through `verify_slice`; never a hand-rolled one.
pub(crate) fn hmac_verify(key: &[u8], purpose: &[u8], transaction_id: &str, value: &str, expected: &[u8]) -> Result<bool, AuthError> {
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(key).map_err(|_| AuthError::Crypto("HMAC key rejected"))?;
    mac.update(purpose);
    mac.update(b"\0");
    mac.update(transaction_id.as_bytes());
    mac.update(b"\0");
    mac.update(value.as_bytes());
    Ok(mac.verify_slice(expected).is_ok())
}

/// SHA-256, hex-encoded: how bearer tokens and CSRF values are stored.
pub(crate) fn sha256_hex(input: &[u8]) -> String {
    ids::hex(&Sha256::digest(input))
}

/// Constant-time equality of two byte strings via HMAC `CtOutput`: builds
/// `HMAC(key, a)` and `HMAC(key, b)`, then compares with `CtOutput::eq`
/// (backed by `ct_eq`). Both sides receive a fresh HMAC under the same key,
/// so the outputs are the same type and size and the comparison is meaningful.
pub(crate) fn csrf_ct_eq(key: &[u8], a: &str, b: &str) -> Result<bool, AuthError> {
    let mut mac_a = <HmacSha256 as KeyInit>::new_from_slice(key).map_err(|_| AuthError::Crypto("HMAC key rejected"))?;
    mac_a.update(a.as_bytes());
    let mut mac_b = <HmacSha256 as KeyInit>::new_from_slice(key).map_err(|_| AuthError::Crypto("HMAC key rejected"))?;
    mac_b.update(b.as_bytes());
    Ok(mac_a.finalize() == mac_b.finalize())
}

/// Decodes exactly 64 hex chars into 32 bytes, or returns `None`.
fn hex_decode_32(s: &str) -> Option<Vec<u8>> {
    if s.len() != 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    s.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let text = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(text, 16).ok()
        })
        .collect()
}

/// HMAC-normalized limiter keys for the socket peer and its subnet (IPv4 /24,
/// IPv6 /48, the share-service §6.2 convention). The raw addresses are never
/// stored in the limiter table.
fn peer_keys(key: &[u8], peer: IpAddr) -> Result<(Vec<u8>, Vec<u8>), AuthError> {
    let ip = peer.to_string();
    let subnet = match peer {
        IpAddr::V4(v4) => ids::hex(&v4.octets()[..3]),
        IpAddr::V6(v6) => ids::hex(&v6.octets()[..6]),
    };
    Ok((hmac_tag(key, b"ip", "", &ip)?, hmac_tag(key, b"subnet", "", &subnet)?))
}
