//! Who can change the firm mail setting, and the record of it (ADR 0023
//! amendment). A person who controls the mail server can read the sign-in codes
//! of all staff, so each change needs a passkey as well as an administrator
//! session. The passkey must be older than the session: a person with a stolen
//! session cannot approve a change with a passkey that they add to it. Each step
//! authorizes the session again. The setting itself, with its
//! password, never enters this database.

use super::Store;
use super::challenge::{consume_issuance, csrf_ct_eq, hmac_tag, sha256_hex};
use super::membership::{ActorProof, authorize_admin_proof};
use super::passkey::audit;
use crate::error::AuthError;
use rusqlite::{Transaction, TransactionBehavior, params};
use webauthn_rs::prelude::{Passkey, PasskeyAuthentication, PublicKeyCredential, RequestChallengeResponse, Webauthn};
use zeroize::Zeroizing;

/// Changes that one administrator can start in an hour. This also limits the
/// connections to servers that a person enters, and the audit rows.
const HOURLY_LIMIT: i64 = 10;
const HOUR: i64 = 3600;

/// An active administrator: the member id and the stored address.
#[derive(Debug, Clone)]
pub struct Administrator {
    pub id: String,
    pub email: String,
}

/// A finished passkey check: who approved the change, and the passkey row. The
/// later steps need that passkey to be live, so its removal stops the change.
#[derive(Debug, Clone)]
pub struct Approval {
    pub administrator: Administrator,
    passkey: String,
}

/// Which passkeys of an administrator can approve a mail change in one session.
#[derive(Debug, PartialEq, Eq)]
pub enum MailPasskey {
    Ready,
    /// Each passkey is newer than the session, so the person must sign in again.
    NewerThanSession,
    None,
}

impl Store {
    /// The injected time, for state that a caller keeps in memory.
    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    /// Whether this session has a passkey that can approve a change, or why it has none.
    pub fn mail_passkey(&mut self, token: &str, user_id: &str, rp_id: &str) -> Result<MailPasskey, AuthError> {
        let tx = self.conn.transaction()?;
        if !approving_passkeys(&tx, &sha256_hex(token.as_bytes()), user_id, rp_id)?.is_empty() {
            return Ok(MailPasskey::Ready);
        }
        let live = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM passkeys WHERE user_id = ?1 AND rp_id = ?2 AND revoked = 0)",
            params![user_id, rp_id],
            |row| row.get(0),
        )?;
        Ok(if live { MailPasskey::NewerThanSession } else { MailPasskey::None })
    }

    /// Starts the passkey check of one change. Only a live passkey of this
    /// administrator that is older than the session can answer it, with user verification. The caller keeps the
    /// returned state in memory, together with the settings that it approves. The
    /// last value is the id of the administrator.
    pub fn start_mail_check(
        &mut self,
        webauthn: &Webauthn,
        rp_id: &str,
        proof: ActorProof<'_>,
    ) -> Result<(RequestChallengeResponse, PasskeyAuthentication, String), AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let session = session_id(&proof);
        let actor = authorize_admin_proof(&tx, &key, proof, now)?;
        let passkeys: Vec<_> = approving_passkeys(&tx, &session, &actor, rp_id)?.into_iter().map(|(_, passkey)| passkey).collect();
        if passkeys.is_empty() {
            return Err(AuthError::PasskeyRequired);
        }
        let allowed = consume_issuance(
            &tx,
            now,
            "mail_change_rate_limited",
            Some(&actor),
            &[(hmac_tag(&key, b"mail-change", "", &actor)?, HOUR, HOURLY_LIMIT)],
        )?;
        tx.commit()?;
        if !allowed {
            return Err(AuthError::RateLimited);
        }
        let (options, state) = webauthn.start_passkey_authentication(&passkeys).map_err(|_| AuthError::PasskeyRejected)?;
        Ok((options, state, actor))
    }

    /// Verifies the answer to [`Store::start_mail_check`]. The caller has already
    /// removed `state` from its memory, so each state is used one time.
    pub fn finish_mail_check(
        &mut self,
        webauthn: &Webauthn,
        rp_id: &str,
        proof: ActorProof<'_>,
        state: &PasskeyAuthentication,
        response: &str,
    ) -> Result<Approval, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let session = session_id(&proof);
        let id = authorize_admin_proof(&tx, &key, proof, now)?;
        let verified = serde_json::from_str::<PublicKeyCredential>(response)
            .ok()
            .and_then(|assertion| webauthn.finish_passkey_authentication(&assertion, state).ok())
            .filter(|result| result.user_verified());
        // The passkey can be removed while the browser asks for it.
        let mut used = None;
        if let Some(result) = &verified {
            used = approving_passkeys(&tx, &session, &id, rp_id)?.into_iter().find(|(_, passkey)| passkey.cred_id() == result.cred_id());
        }
        let (Some(result), Some((row, mut passkey))) = (verified, used) else {
            audit(&tx, now, "mail_change", "rejected", Some(&id), None, None)?;
            tx.commit()?;
            return Err(AuthError::PasskeyRejected);
        };
        if result.needs_update() {
            passkey.update_credential(&result);
            let stored = serde_json::to_string(&passkey).map_err(|_| AuthError::Crypto("cannot persist the credential state"))?;
            tx.execute("UPDATE passkeys SET passkey = ?2 WHERE id = ?1", params![row, stored])?;
        }
        let email = tx.query_row("SELECT email FROM users WHERE id = ?1", params![id], |row| row.get(0))?;
        tx.commit()?;
        Ok(Approval { administrator: Administrator { id, email }, passkey: row })
    }

    /// Compares the emailed code in constant time. The right code records that the
    /// change starts; the caller goes on only after this succeeds.
    pub fn check_mail_code(&mut self, proof: ActorProof<'_>, approval: &Approval, expected: &str, entered: &str) -> Result<bool, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        authorize_change(&tx, &key, proof, approval, now)?;
        let right = csrf_ct_eq(&key, expected, entered)?;
        let (outcome, severity) = if right { ("started", Some("high")) } else { ("rejected", None) };
        audit(&tx, now, "mail_change", outcome, Some(&approval.administrator.id), None, severity)?;
        tx.commit()?;
        Ok(right)
    }

    /// The people who get the notice of a change: each active administrator.
    pub fn active_administrators(&self) -> Result<Vec<Administrator>, AuthError> {
        let mut stmt = self.conn.prepare("SELECT id, email FROM users WHERE is_admin = 1 AND active = 1 ORDER BY id")?;
        let rows = stmt.query_map([], |row| Ok(Administrator { id: row.get(0)?, email: row.get(1)? }))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(AuthError::from)
    }

    /// Records the result of each notice, authorizes again, and then replaces the
    /// setting with `save`. If a record fails, the setting stays. A refusal here is
    /// recorded too, because the notices are already sent.
    pub fn apply_mail_change(
        &mut self,
        proof: ActorProof<'_>,
        approval: &Approval,
        notices: &[(Administrator, bool)],
        save: impl FnOnce() -> bool,
    ) -> Result<bool, AuthError> {
        let now = self.clock.now();
        let key = Zeroizing::new(self.hmac_key.clone());
        let actor = &approval.administrator.id;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (administrator, sent) in notices {
            audit(&tx, now, "mail_change_notice", outcome(*sent), Some(actor), Some(&administrator.id), None)?;
        }
        let authorized = authorize_change(&tx, &key, proof, approval, now);
        tx.commit()?;
        let saved = authorized.is_ok() && save();
        // The start is recorded: a failure to record the end does not undo the change.
        let _ = self.record_mail("mail_change", outcome(saved), actor);
        authorized.map(|()| saved)
    }

    /// Records the result of a test message, or a refusal.
    pub fn record_mail(&mut self, event: &str, outcome: &str, actor: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let severity = (event == "mail_change" && outcome != "rejected").then_some("high");
        audit(&tx, now, event, outcome, Some(actor), None, severity)?;
        tx.commit()?;
        Ok(())
    }
}

/// The session is still of the administrator who used the passkey, and that
/// passkey is not removed.
fn authorize_change(tx: &Transaction<'_>, key: &[u8], proof: ActorProof<'_>, approval: &Approval, now: i64) -> Result<(), AuthError> {
    if authorize_admin_proof(tx, key, proof, now)? != approval.administrator.id {
        return Err(AuthError::NotAuthorized);
    }
    let live: bool =
        tx.query_row("SELECT EXISTS (SELECT 1 FROM passkeys WHERE id = ?1 AND revoked = 0)", params![approval.passkey], |row| row.get(0))?;
    if live { Ok(()) } else { Err(AuthError::PasskeyRejected) }
}

pub(crate) fn outcome(succeeded: bool) -> &'static str {
    if succeeded { "succeeded" } else { "failed" }
}

fn session_id(proof: &ActorProof<'_>) -> String {
    let (ActorProof::Browser { token, .. } | ActorProof::Service { session_token: token }) = proof;
    sha256_hex(token.as_bytes())
}

/// The live passkeys of one member under this RP ID that are not newer than the
/// session, with their row ids. The first-administrator link makes the passkey and
/// the session at the same time.
fn approving_passkeys(tx: &Transaction<'_>, session: &str, user_id: &str, rp_id: &str) -> Result<Vec<(String, Passkey)>, AuthError> {
    let mut stmt = tx.prepare(
        "SELECT id, passkey FROM passkeys WHERE user_id = ?1 AND rp_id = ?2 AND revoked = 0 \
         AND created_at <= (SELECT created_at FROM sessions WHERE id = ?3)",
    )?;
    let rows = stmt.query_map(params![user_id, rp_id, session], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let rows = rows.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().filter_map(|(id, passkey)| Some((id, serde_json::from_str(&passkey).ok()?))).collect())
}
