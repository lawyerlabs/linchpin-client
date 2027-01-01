//! Background poller: reads active submissions, advances lifecycle state,
//! sends invitations and owner notices, files completed records.
//!
//! Authority: no session, no Auth check. Acts only on the Send snapshot.
//! Never sends to any address not in the snapshot.

use std::collections::HashMap;
use std::sync::Arc;

use crate::{
    firm_sign::{ArtifactKind, Confirmation, EnvelopeState, FirmError, FirmForward, Settled, SignerStatus},
    sign_drafts::{
        DraftStore, LedgerEntry, LedgerKind, LedgerOutcome, LedgerSlot, SendSnapshot, SignerProgress, SignerState, Submission, SubmissionOutcome,
        SubmissionStatus,
    },
    sign_mail::{self, DeliveryOutcome, OwnerNoticeEvent},
    sign_records::{RecordError, RecordStore},
};
use linchpin_sendmail::MailTransport;

fn now_utc() -> chrono::DateTime<chrono::Utc> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    chrono::DateTime::from_timestamp(secs, 0).unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).unwrap())
}

pub fn poll_once(drafts: &Arc<DraftStore>, firm: &Arc<dyn FirmForward>, mail: &Arc<dyn MailTransport>) -> (usize, usize, usize, usize) {
    // While mail is off nothing moves: an attempt would use up its one ledger entry.
    if !mail.is_on() {
        return (0, 0, 0, 0);
    }
    poll_active(drafts, firm, Some(mail))
}

/// A restored snapshot can lack a delivery result written after backup. Keep the
/// request and filing work moving without reserving or delivering any mail.
pub fn poll_once_during_restore_pause(drafts: &Arc<DraftStore>, firm: &Arc<dyn FirmForward>) -> (usize, usize, usize, usize) {
    poll_active(drafts, firm, None)
}

fn poll_active(drafts: &Arc<DraftStore>, firm: &Arc<dyn FirmForward>, mail: Option<&Arc<dyn MailTransport>>) -> (usize, usize, usize, usize) {
    let active = match drafts.active_submissions() {
        Ok(v) => v,
        Err(e) => {
            log::warn!("sign poller: failed to list active submissions: {e:?}");
            return (0, 0, 0, 1);
        }
    };
    let mut checked = 0;
    let mut invitations = 0;
    let mut files = 0;
    let mut errors = 0;
    for id in active {
        match poll_submission(drafts, firm, mail, &id) {
            Ok((inv, fi)) => {
                checked += 1;
                invitations += inv;
                files += fi;
            }
            Err(()) => errors += 1,
        }
    }
    (checked, invitations, files, errors)
}

fn poll_submission(
    drafts: &Arc<DraftStore>,
    firm: &Arc<dyn FirmForward>,
    mail: Option<&Arc<dyn MailTransport>>,
    id: &str,
) -> Result<(usize, usize), ()> {
    let draft = drafts.read(id).map_err(|e| {
        log::warn!("sign poller {id}: read failed: {e:?}");
    })?;
    let Some(sub) = &draft.submission else { return Ok((0, 0)) };
    let Some(snapshot) = &sub.snapshot else {
        log::warn!("sign poller {id}: no Send snapshot, so it cannot be followed or filed");
        return Err(());
    };
    let snapshot = snapshot.clone();
    let request_id = sub.request_id.clone();
    match sub.status {
        SubmissionStatus::OutcomeUnknown => {
            poll_outcome_unknown(drafts, firm, id, &draft.owner, &request_id, sub.body_hash);
            Ok((0, 0))
        }
        SubmissionStatus::Accepted | SubmissionStatus::InProgress => poll_in_progress(drafts, firm, mail, id, &draft.owner, &request_id, &snapshot),
        SubmissionStatus::Completed => {
            let records = crate::sign_records::RecordStore::new(drafts.records_dir(), Arc::clone(drafts));
            // A stop after the record was written leaves it complete, so it is not filed twice.
            let filed = if records.exists(id) { Ok(()) } else { file_record(&records, firm, id, &draft.owner, sub, &snapshot) };
            if filed == Err(NotFiled::Erased) {
                let _ = drafts.record_hosted_erased(id, &draft.owner, &request_id);
                return Err(());
            }
            if filed.and_then(|()| drafts.mark_filed(id, &draft.owner, &request_id).map_err(|_| NotFiled::Failed)).is_err() {
                let _ = drafts.record_filing_failure(id, &draft.owner, &request_id);
                return Err(());
            }
            confirm_filing(drafts, firm, &records, id, &draft.owner, &request_id);
            if let Some(mail) = mail {
                send_completed_copies(drafts, mail, &records, id, &draft.owner, &snapshot)?;
            }
            Ok((0, 1))
        }
        SubmissionStatus::Filed => {
            let records = crate::sign_records::RecordStore::new(drafts.records_dir(), Arc::clone(drafts));
            if sub.confirm_pending {
                confirm_filing(drafts, firm, &records, id, &draft.owner, &request_id);
            }
            if sub.copies_pending
                && let Some(mail) = mail
            {
                send_completed_copies(drafts, mail, &records, id, &draft.owner, &snapshot)?;
            }
            Ok((0, 0))
        }
        SubmissionStatus::Declined | SubmissionStatus::Expired | SubmissionStatus::Cancelled => {
            if sub.owner_notice_pending
                && let Some(mail) = mail
            {
                send_owner_notice_once(drafts, mail, id, &draft.owner, &request_id, &snapshot, sub.status);
            }
            Ok((0, 0))
        }
        _ => Ok((0, 0)),
    }
}

const RECORD_FILES: [ArtifactKind; 3] = [ArtifactKind::Signed, ArtifactKind::Certificate, ArtifactKind::AuditLog];

/// The service can erase its copy after this, so it is sent only when all three files read
/// back from disk as they were filed. A service that cannot take the confirmation now, an
/// earlier version included, gets it again on a later poll.
fn confirm_filing(drafts: &Arc<DraftStore>, firm: &Arc<dyn FirmForward>, records: &RecordStore, id: &str, owner: &str, request_id: &str) {
    let meta = match records.read_meta(id) {
        Ok(Some(meta)) => meta,
        Ok(None) => {
            // Without the filed record there is no trusted hash to confirm.
            let _ = drafts.finish_confirmation(id, owner, request_id);
            return;
        }
        Err(_) => {
            let _ = drafts.record_confirmation_failure(id, owner, request_id);
            return;
        }
    };
    let saved = |kind: ArtifactKind| {
        let bytes = records.read_artifact(id, kind).ok()?;
        let sha = crate::firm_sign::sha256_hex(&bytes);
        (meta.artifact_sha256.get(kind.as_path()) == Some(&sha)).then_some(sha)
    };
    let damaged: Vec<ArtifactKind> = RECORD_FILES.into_iter().filter(|kind| saved(*kind).is_none()).collect();
    let answer = match saved(ArtifactKind::Signed).filter(|_| damaged.is_empty()) {
        Some(sha) => {
            if let Err(e) = records.sync_directory_entries(id) {
                log::warn!("sign poller {id}: cannot make the record directory durable: {e:?}");
                return;
            }
            firm.confirm_filed(request_id, owner, &sha)
        }
        None => Ok(Confirmation::HashMismatch),
    };
    match answer {
        Ok(Confirmation::Filed) => {
            let _ = drafts.finish_confirmation(id, owner, request_id);
        }
        Ok(Confirmation::HashMismatch) => {
            log::warn!("sign poller {id}: the saved files and the service's files do not agree");
            // Fetch again. Only a damaged file is replaced, and only by the bytes that were filed.
            for kind in if damaged.is_empty() { vec![ArtifactKind::Signed] } else { damaged } {
                let Ok(Some(reply)) = firm.artifact(request_id, owner, kind) else { continue };
                let sha = crate::firm_sign::sha256_hex(&reply.bytes);
                if meta.artifact_sha256.get(kind.as_path()) == Some(&sha) && saved(kind).is_none() {
                    let _ = records.write_artifact(id, kind, &reply.bytes);
                }
            }
            let _ = drafts.record_confirmation_failure(id, owner, request_id);
        }
        Err(e) => log::debug!("sign poller {id}: filing not confirmed yet: {e:?}"),
    }
}

/// Why a signed record was not filed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NotFiled {
    /// The service no longer has the documents.
    Erased,
    Failed,
}

fn poll_outcome_unknown(drafts: &Arc<DraftStore>, firm: &Arc<dyn FirmForward>, id: &str, owner: &str, request_id: &str, body_hash: [u8; 32]) {
    let Ok(reply) = firm.send(crate::firm_sign::Request {
        method: crate::firm_sign::Method::Get,
        submission_id: request_id,
        user_id: owner,
        body: &[],
        owner_id: None,
        actor_id: None,
    }) else {
        return;
    };
    #[derive(serde::Deserialize)]
    struct Wire {
        request_id: Option<String>,
        snapshot_sha256: Option<String>,
        status: Option<String>,
        reason: Option<String>,
    }
    let Ok(wire) = serde_json::from_slice::<Wire>(&reply.body) else { return };
    let hash: String = body_hash.iter().map(|n| format!("{n:02x}")).collect();
    if wire.request_id.as_deref() != Some(request_id) || wire.snapshot_sha256.as_deref() != Some(hash.as_str()) {
        return;
    }
    let outcome = match crate::firm_sign::settled(reply.status, wire.status.as_deref(), wire.reason.as_deref()) {
        Some(Settled::Accepted) => SubmissionOutcome::Accepted { request_id: request_id.to_owned(), body_hash },
        Some(Settled::Rejected(reason)) => SubmissionOutcome::Rejected(reason),
        Some(Settled::AllowanceExhausted) => SubmissionOutcome::Rejected(None),
        None => return,
    };
    let _ = drafts.resolve_submission(id, owner, request_id, outcome);
}

fn ledger_entry(drafts: &DraftStore, id: &str, kind: LedgerKind, slot: LedgerSlot) -> Option<LedgerEntry> {
    drafts.read(id).ok()?.submission?.ledger.into_iter().find(|e| e.kind == kind && e.slot == slot)
}

fn poll_in_progress(
    drafts: &Arc<DraftStore>,
    firm: &Arc<dyn FirmForward>,
    mail: Option<&Arc<dyn MailTransport>>,
    id: &str,
    owner: &str,
    request_id: &str,
    snapshot: &SendSnapshot,
) -> Result<(usize, usize), ()> {
    let mut ext = match firm.recipients_extended(request_id, owner) {
        Ok(v) => v,
        Err(FirmError::NotAccepted) => return Ok((0, 0)),
        Err(FirmError::Throttled) => {
            log::warn!("sign poller {id}: throttled");
            return Err(());
        }
        Err(e) => {
            log::warn!("sign poller {id}: recipients_extended failed: {e:?}");
            return Err(());
        }
    };
    // Snapshot match by order and mailbox before sending anything. The reply order is not
    // the signing order, and the service can return a mailbox in another letter case.
    ext.recipients.sort_by_key(|r| r.signing_order);
    if ext.recipients.len() != snapshot.signers.len()
        || ext.recipients.iter().zip(&snapshot.signers).any(|(r, s)| linchpin_sendmail::recipient(&r.email).as_ref() != Ok(&s.mailbox))
    {
        log::warn!("sign poller {id}: recipient mismatch, sending nothing");
        let _ = drafts.record_recipient_mismatch(id, owner, request_id, now_utc());
        return Ok((0, 0));
    }
    let progress: Vec<SignerProgress> = ext
        .recipients
        .iter()
        .enumerate()
        .map(|(i, r)| SignerProgress {
            slot: i as u8,
            state: match r.status {
                SignerStatus::Waiting => SignerState::Waiting,
                SignerStatus::Pending => SignerState::Pending,
                SignerStatus::Signed => SignerState::Signed,
                SignerStatus::Declined => SignerState::Declined,
                SignerStatus::Expired => SignerState::Expired,
            },
            signed_at: r.signed_at.as_deref().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&chrono::Utc))),
        })
        .collect();
    // Stop here if this write fails: filing takes each signing time from the stored progress.
    drafts.update_signer_progress(id, owner, request_id, progress, now_utc()).map_err(|e| {
        log::warn!("sign poller {id}: progress not stored: {e:?}");
    })?;
    let _ = drafts.advance_to_in_progress(id, owner, request_id);
    match ext.state {
        EnvelopeState::Completed => {
            let _ = drafts.advance_to_completed(id, owner, request_id);
            return Ok((0, 0));
        }
        EnvelopeState::Declined | EnvelopeState::Expired | EnvelopeState::Cancelled => {
            let status = match ext.state {
                EnvelopeState::Declined => SubmissionStatus::Declined,
                EnvelopeState::Expired => SubmissionStatus::Expired,
                _ => SubmissionStatus::Cancelled,
            };
            drafts.close_submission(id, owner, request_id, status).map_err(|_| ())?;
            if let Some(mail) = mail {
                send_owner_notice_once(drafts, mail, id, owner, request_id, snapshot, status);
            }
            return Ok((0, 0));
        }
        EnvelopeState::InProgress => {}
    }
    let Some(mail) = mail else { return Ok((0, 0)) };
    let mut sent = 0;
    for (slot, r) in ext.recipients.iter().enumerate() {
        if r.status != SignerStatus::Pending {
            continue;
        }
        let slot = LedgerSlot::Index(slot as u8);
        let earlier = ledger_entry(drafts, id, LedgerKind::Invitation, slot);
        if earlier.as_ref().is_some_and(|e| !e.retry_due(now_utc())) {
            continue;
        }
        // An error includes "not this signer's turn yet"; the next poll tries again.
        let Ok(link) = firm.recipient_link(request_id, owner, r.id) else { continue };
        let reserved = match earlier {
            Some(_) => drafts.retry_ledger_entry(id, owner, request_id, LedgerKind::Invitation, slot, false),
            None => drafts.reserve_ledger_entry(id, owner, request_id, LedgerKind::Invitation, slot),
        };
        if reserved.is_err() {
            continue;
        }
        let outcome = sign_mail::send_invitation(
            mail.as_ref(),
            &snapshot.owner_name,
            &snapshot.owner_mailbox,
            &r.email,
            &link,
            &snapshot.invitation_subject,
            &snapshot.invitation_message,
        );
        let _ = drafts.finish_ledger_entry(id, owner, request_id, LedgerKind::Invitation, slot, map_outcome(outcome));
        sent += 1;
    }
    Ok((sent, 0))
}

fn map_outcome(o: DeliveryOutcome) -> LedgerOutcome {
    match o {
        DeliveryOutcome::Accepted => LedgerOutcome::Accepted,
        DeliveryOutcome::Failed => LedgerOutcome::Failed,
        DeliveryOutcome::Incomplete => LedgerOutcome::Incomplete,
        DeliveryOutcome::Uncertain => LedgerOutcome::Uncertain,
    }
}

fn send_owner_notice_once(
    drafts: &Arc<DraftStore>,
    mail: &Arc<dyn MailTransport>,
    id: &str,
    owner: &str,
    request_id: &str,
    snapshot: &SendSnapshot,
    state: SubmissionStatus,
) {
    let slot = LedgerSlot::Index(0);
    let Some(closed) = drafts.read(id).ok().and_then(|d| d.submission) else { return };
    if closed.ledger.iter().any(|e| e.kind == LedgerKind::OwnerNotice && e.slot == slot) {
        return;
    }
    if drafts.reserve_ledger_entry(id, owner, request_id, LedgerKind::OwnerNotice, slot).is_err() {
        return;
    }
    let event = match state {
        SubmissionStatus::Declined => OwnerNoticeEvent::Declined,
        SubmissionStatus::Expired => OwnerNoticeEvent::Expired,
        _ => OwnerNoticeEvent::Cancelled,
    };
    let outcome = sign_mail::send_owner_notice(
        mail.as_ref(),
        &snapshot.owner_name,
        &snapshot.owner_mailbox,
        &snapshot.owner_mailbox,
        &snapshot.title,
        closed.closing_signer(),
        event,
    );
    let _ = drafts.finish_ledger_entry(id, owner, request_id, LedgerKind::OwnerNotice, slot, map_outcome(outcome));
}

fn file_record(
    records: &RecordStore,
    firm: &Arc<dyn FirmForward>,
    id: &str,
    owner: &str,
    sub: &Submission,
    snapshot: &SendSnapshot,
) -> Result<(), NotFiled> {
    let request_id = sub.request_id.as_str();
    let mut hashes = HashMap::new();
    for kind in RECORD_FILES {
        let reply = firm
            .artifact(request_id, owner, kind)
            .map_err(|e| {
                log::warn!("sign poller {id}: artifact {kind:?} failed: {e:?}");
                NotFiled::Failed
            })?
            .ok_or(NotFiled::Erased)?;
        if crate::firm_sign::sha256_hex(&reply.bytes) != reply.sha256_hex {
            log::warn!("sign poller {id}: hash mismatch for {kind:?}, filing nothing");
            return Err(NotFiled::Failed);
        }
        hashes.insert(kind.as_path().to_owned(), reply.sha256_hex.clone());
        records.write_artifact(id, kind, &reply.bytes).map_err(|_| NotFiled::Failed)?;
    }
    let signed_at = |slot: usize| sub.signer_progress.iter().find(|p| usize::from(p.slot) == slot).and_then(|p| p.signed_at);
    let meta = crate::sign_records::RecordMeta {
        id: id.to_owned(),
        owner_id: owner.to_owned(),
        sender_id: snapshot.sender_user_id.clone(),
        title: snapshot.title.clone(),
        signing_order: snapshot.signing_order.clone(),
        // The hosted service gives no completion time. Filing time is not a substitute.
        completed_at: None,
        filed_at: now_utc().to_rfc3339(),
        signers: snapshot
            .signers
            .iter()
            .enumerate()
            .map(|(i, s)| crate::sign_records::SignerMeta {
                name: s.name.clone(),
                email: s.mailbox.clone(),
                signed_at: signed_at(i).map(|t| t.to_rfc3339()),
            })
            .collect(),
        artifact_sha256: hashes,
    };
    records.write_meta(id, &meta).map_err(|_| NotFiled::Failed)
}

/// Sends each completed copy that has no ledger entry. A copy with an entry is never sent
/// again from here, also when it has no result: it may have gone out.
fn send_completed_copies(
    drafts: &Arc<DraftStore>,
    mail: &Arc<dyn MailTransport>,
    records: &RecordStore,
    id: &str,
    owner: &str,
    snapshot: &SendSnapshot,
) -> Result<(), ()> {
    let Some(sub) = drafts.read(id).ok().and_then(|d| d.submission) else { return Err(()) };
    let request_id = sub.request_id.as_str();
    let record = records.read_meta(id).and_then(|meta| {
        let meta = meta.ok_or(RecordError::NotFound)?;
        Ok((records.read_artifact(id, ArtifactKind::Signed)?, meta.last_signed_at()))
    });
    let (signed_bytes, last_signed_at) = match record {
        Ok(v) => v,
        Err(e) => {
            // Without the record no copy can go. Stop here, so staff see who has none.
            log::warn!("sign poller {id}: filed record not readable, sending no copy: {e:?}");
            let _ = drafts.finish_copies(id, owner, request_id);
            return Err(());
        }
    };
    let certificate = records.read_artifact(id, ArtifactKind::Certificate).ok();
    let audit_log = records.read_artifact(id, ArtifactKind::AuditLog).ok();
    let signing_record =
        certificate.as_deref().zip(audit_log.as_deref()).map(|(certificate, audit_log)| sign_mail::SigningRecord { certificate, audit_log });
    let mut all_tried = true;
    for target in snapshot.copy_targets() {
        if sub.completed_copy(target.slot).is_some() {
            continue;
        }
        if drafts.reserve_ledger_entry(id, owner, request_id, LedgerKind::CompletedCopy, target.slot).is_err() {
            // Another writer has this entry, or it could not be stored. The next poll looks again.
            all_tried = false;
            continue;
        }
        let staff_copy = !matches!(target.slot, LedgerSlot::Index(_));
        let outcome = if staff_copy && signing_record.is_none() {
            // Show this copy as failed rather than silently sending an incomplete staff record.
            DeliveryOutcome::Failed
        } else {
            sign_mail::send_completed_copy(
                mail.as_ref(),
                &sign_mail::CompletedCopy {
                    to_name: target.name,
                    to_mailbox: target.mailbox,
                    reply_to_mailbox: &snapshot.sender_mailbox,
                    title: &snapshot.title,
                    firm_name: &snapshot.firm_name,
                    owner_name: &snapshot.owner_name,
                    last_signed_at,
                    signed_pdf_bytes: Some(&signed_bytes),
                    record: signing_record.filter(|_| staff_copy),
                },
            )
        };
        let _ = drafts.finish_ledger_entry(id, owner, request_id, LedgerKind::CompletedCopy, target.slot, map_outcome(outcome));
    }
    if all_tried {
        drafts.finish_copies(id, owner, request_id).map_err(|_| ())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firm_sign::{ArtifactReply, Destination, Recipient, RecipientExtended, RecipientsExtended, Request, SigningOrder};
    use crate::share::Reply;
    use crate::sign_drafts::SnapshotSigner;
    use linchpin_sendmail::MailError;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    const OWNER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn test_store() -> Arc<DraftStore> {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("linchpin-poller-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Arc::new(DraftStore::open(&dir).unwrap())
    }

    fn snapshot(signers: &[(&str, &str)]) -> SendSnapshot {
        SendSnapshot {
            owner_name: "Owner One".into(),
            owner_mailbox: "owner@example.test".into(),
            sender_user_id: OWNER.into(),
            sender_name: "Owner One".into(),
            sender_mailbox: "owner@example.test".into(),
            title: "Synthetic Lease".into(),
            firm_name: "Synthetic Law LLP".into(),
            invitation_subject: "Please sign".into(),
            invitation_message: "Please sign the document.".into(),
            signing_order: "sequential".into(),
            signers: signers.iter().map(|(name, mailbox)| SnapshotSigner { name: name.to_string(), mailbox: mailbox.to_string() }).collect(),
        }
    }

    /// Creates an accepted submission with a Send snapshot, as Send leaves it.
    fn accepted(store: &DraftStore, signers: &[(&str, &str)]) -> (String, String) {
        let d = store.create(OWNER, OWNER, b"%PDF".to_vec(), serde_json::json!({})).unwrap();
        let start = store.start_submission(&d.id, OWNER, &d.revision, |_, _| Ok(b"{}".to_vec())).unwrap();
        store
            .resolve_submission(
                &d.id,
                OWNER,
                &start.submission.request_id,
                SubmissionOutcome::Accepted { request_id: start.submission.request_id.clone(), body_hash: start.submission.body_hash },
            )
            .unwrap();
        store.set_submission_snapshot(&d.id, OWNER, &start.submission.request_id, snapshot(signers)).unwrap();
        (d.id, start.submission.request_id)
    }

    fn ext(state: EnvelopeState, order: SigningOrder, recipients: Vec<(u64, &str, i32, SignerStatus)>) -> RecipientsExtended {
        RecipientsExtended {
            state,
            signing_order: order,
            recipients: recipients
                .into_iter()
                .map(|(id, email, signing_order, status)| RecipientExtended {
                    id,
                    email: email.into(),
                    signing_order,
                    status,
                    signed_at: (status == SignerStatus::Signed).then(|| "2026-12-20T15:04:05Z".to_string()),
                })
                .collect(),
        }
    }

    struct FakeFirm {
        extended: std::sync::Mutex<RecipientsExtended>,
        link_error: std::sync::Mutex<bool>,
        artifacts: std::sync::Mutex<std::collections::HashMap<ArtifactKind, (Vec<u8>, String)>>,
        confirmed: std::sync::Mutex<Vec<String>>,
        record_at_confirmation: Option<(std::sync::Weak<DraftStore>, String)>,
        confirm_refused: std::sync::atomic::AtomicBool,
        /// The service's signed file differs from what it gave.
        mismatch: std::sync::atomic::AtomicBool,
        erased: std::sync::atomic::AtomicBool,
    }

    impl FakeFirm {
        fn new(extended: RecipientsExtended) -> Self {
            Self {
                extended: std::sync::Mutex::new(extended),
                link_error: std::sync::Mutex::new(false),
                artifacts: std::sync::Mutex::new(Default::default()),
                confirmed: Default::default(),
                record_at_confirmation: None,
                confirm_refused: Default::default(),
                mismatch: Default::default(),
                erased: Default::default(),
            }
        }
        fn set(&self, extended: RecipientsExtended) {
            *self.extended.lock().unwrap() = extended;
        }
        fn with_artifact(&self, kind: ArtifactKind, bytes: &[u8], good_sha: bool) {
            let sha = if good_sha { crate::firm_sign::sha256_hex(bytes) } else { "0".repeat(64) };
            self.artifacts.lock().unwrap().insert(kind, (bytes.to_vec(), sha));
        }
    }

    impl FirmForward for FakeFirm {
        fn send(&self, _request: Request<'_>) -> Result<Reply, FirmError> {
            Err(FirmError::Unknown)
        }
        fn destination(&self, _user: &str) -> Result<Destination, FirmError> {
            Err(FirmError::Unknown)
        }
        fn recipients(&self, _id: &str, _user: &str) -> Result<Vec<Recipient>, FirmError> {
            Err(FirmError::Unknown)
        }
        fn recipient_link(&self, _id: &str, _user: &str, recipient: u64) -> Result<zeroize::Zeroizing<String>, FirmError> {
            if *self.link_error.lock().unwrap() {
                return Err(FirmError::NotYourTurn);
            }
            Ok(zeroize::Zeroizing::new(format!("https://sign.example.test/sign/{recipient}")))
        }
        fn recipients_extended(&self, _id: &str, _user: &str) -> Result<RecipientsExtended, FirmError> {
            Ok(self.extended.lock().unwrap().clone())
        }
        fn artifact(&self, _id: &str, _user: &str, kind: ArtifactKind) -> Result<Option<ArtifactReply>, FirmError> {
            if self.erased.load(Ordering::Relaxed) {
                return Ok(None);
            }
            self.artifacts
                .lock()
                .unwrap()
                .get(&kind)
                .map(|(bytes, sha)| Some(ArtifactReply { bytes: bytes.clone(), sha256_hex: sha.clone() }))
                .ok_or(FirmError::Unknown)
        }
        fn confirm_filed(&self, id: &str, _user: &str, sha256: &str) -> Result<Confirmation, FirmError> {
            if self.confirm_refused.load(Ordering::Relaxed) {
                return Err(FirmError::Unknown);
            }
            if self.mismatch.load(Ordering::Relaxed) {
                return Ok(Confirmation::HashMismatch);
            }
            if let Some((store, draft_id)) = &self.record_at_confirmation {
                let store = store.upgrade().unwrap();
                let records = RecordStore::new(store.records_dir(), Arc::clone(&store));
                for kind in RECORD_FILES {
                    assert_eq!(records.read_artifact(draft_id, kind).unwrap(), artifact_fixture(kind));
                }
            }
            self.confirmed.lock().unwrap().push(format!("{id} {sha256}"));
            Ok(Confirmation::Filed)
        }
    }

    #[derive(Default)]
    struct FakeMail {
        sent: std::sync::Mutex<Vec<(String, String)>>,
        off: std::sync::atomic::AtomicBool,
        /// The process stops during this delivery (1 is the first).
        stop_at: AtomicUsize,
        attempts: AtomicUsize,
        refuse: Option<&'static str>,
    }
    impl MailTransport for FakeMail {
        fn is_on(&self) -> bool {
            !self.off.load(std::sync::atomic::Ordering::Relaxed)
        }
        fn deliver(&self, recipient: &str, message: &str) -> Result<(), MailError> {
            let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
            assert_ne!(attempt, self.stop_at.load(Ordering::SeqCst), "simulated stop");
            if self.refuse == Some(recipient) {
                return Err(MailError::Failed);
            }
            self.sent.lock().unwrap().push((recipient.to_owned(), message.to_owned()));
            Ok(())
        }
    }

    fn poll(store: &Arc<DraftStore>, firm: &Arc<FakeFirm>, mail: &Arc<FakeMail>) -> (usize, usize, usize, usize) {
        let firm: Arc<dyn FirmForward> = Arc::<FakeFirm>::clone(firm);
        let mail: Arc<dyn MailTransport> = Arc::<FakeMail>::clone(mail);
        poll_once(store, &firm, &mail)
    }

    fn ledger(store: &DraftStore, id: &str) -> Vec<(LedgerKind, LedgerSlot, Option<LedgerOutcome>)> {
        store.read(id).unwrap().submission.unwrap().ledger.into_iter().map(|e| (e.kind, e.slot, e.outcome)).collect()
    }

    #[test]
    fn sequential_invitations_follow_earlier_signatures_once() {
        let store = test_store();
        let (id, _rid) =
            accepted(&store, &[("Signer One", "one@example.test"), ("Signer Two", "two@example.test"), ("Signer Three", "three@example.test")]);
        let firm = Arc::new(FakeFirm::new(ext(
            EnvelopeState::InProgress,
            SigningOrder::Sequential,
            vec![
                (11, "one@example.test", 1, SignerStatus::Pending),
                (12, "two@example.test", 2, SignerStatus::Waiting),
                (13, "three@example.test", 3, SignerStatus::Waiting),
            ],
        )));
        let mail = Arc::new(FakeMail::default());
        let (_, sent, _, _) = poll(&store, &firm, &mail);
        assert_eq!(sent, 1);
        assert_eq!(mail.sent.lock().unwrap().len(), 1);
        assert_eq!(mail.sent.lock().unwrap()[0].0, "one@example.test");
        // Restart-like second poll: no duplicate invitation.
        let (_, sent, _, _) = poll(&store, &firm, &mail);
        assert_eq!(sent, 0);
        // First signer signed: only the second is invited.
        firm.set(ext(
            EnvelopeState::InProgress,
            SigningOrder::Sequential,
            vec![
                (11, "one@example.test", 1, SignerStatus::Signed),
                (12, "two@example.test", 2, SignerStatus::Pending),
                (13, "three@example.test", 3, SignerStatus::Waiting),
            ],
        ));
        let (_, sent, _, _) = poll(&store, &firm, &mail);
        assert_eq!(sent, 1);
        assert_eq!(mail.sent.lock().unwrap().len(), 2);
        assert_eq!(mail.sent.lock().unwrap()[1].0, "two@example.test");
        let entries = ledger(&store, &id);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|(_, _, o)| *o == Some(LedgerOutcome::Accepted)));
    }

    #[test]
    fn invitations_wait_while_mail_is_off_and_go_out_when_it_is_on() {
        let store = test_store();
        let (id, _rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        let signers = vec![(11, "one@example.test", 1, SignerStatus::Pending)];
        let firm = Arc::new(FakeFirm::new(ext(EnvelopeState::InProgress, SigningOrder::Sequential, signers)));
        let mail = Arc::new(FakeMail { off: true.into(), ..Default::default() });
        poll(&store, &firm, &mail);
        assert!(ledger(&store, &id).is_empty(), "no attempt is used while mail is off");
        mail.off.store(false, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(poll(&store, &firm, &mail).1, 1);
        assert_eq!(mail.sent.lock().unwrap()[0].0, "one@example.test");
    }

    #[test]
    fn not_your_turn_is_not_a_failure_and_sends_nothing() {
        let store = test_store();
        let (id, _rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        let firm = Arc::new(FakeFirm::new(ext(
            EnvelopeState::InProgress,
            SigningOrder::Sequential,
            vec![(11, "one@example.test", 1, SignerStatus::Pending)],
        )));
        *firm.link_error.lock().unwrap() = true;
        let mail = Arc::new(FakeMail::default());
        let (checked, _, _, errors) = poll(&store, &firm, &mail);
        assert_eq!(checked, 1);
        assert_eq!(errors, 0);
        assert!(mail.sent.lock().unwrap().is_empty());
        assert!(ledger(&store, &id).is_empty(), "no ledger entry for a refused turn");
    }

    #[test]
    fn recipient_mismatch_sends_nothing() {
        let store = test_store();
        let (_id, _rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        let firm = Arc::new(FakeFirm::new(ext(
            EnvelopeState::InProgress,
            SigningOrder::Parallel,
            vec![(11, "other@example.test", 1, SignerStatus::Pending)],
        )));
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert!(mail.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn completion_files_artifacts_and_sends_each_completed_copy_once() {
        let store = test_store();
        let (id, rid) = accepted(&store, &[("Signer One", "one@example.test"), ("Signer Two", "two@example.test")]);
        store.advance_to_completed(&id, OWNER, &rid).unwrap();
        let firm = Arc::new(FakeFirm::new(ext(EnvelopeState::Completed, SigningOrder::Parallel, vec![])));
        firm.with_artifact(ArtifactKind::Signed, b"signed-pdf", true);
        firm.with_artifact(ArtifactKind::Certificate, b"certificate", true);
        firm.with_artifact(ArtifactKind::AuditLog, b"audit-log", true);
        let mail = Arc::new(FakeMail::default());
        let (_, _, filed, _) = poll(&store, &firm, &mail);
        assert_eq!(filed, 1);
        let records = crate::sign_records::RecordStore::new(store.records_dir(), Arc::clone(&store));
        let meta = records.read_meta(&id).unwrap().expect("filed record");
        assert_eq!(meta.signers.len(), 2);
        assert_eq!(records.read_artifact(&id, ArtifactKind::Signed).unwrap(), b"signed-pdf");
        assert_eq!(records.read_artifact(&id, ArtifactKind::AuditLog).unwrap(), b"audit-log");
        // Two signers plus the owner (sender is the owner).
        assert_eq!(mail.sent.lock().unwrap().len(), 3);
        // Filed requests leave the active set: a second poll sends nothing more.
        let (_, _, filed, _) = poll(&store, &firm, &mail);
        assert_eq!(filed, 0);
        assert_eq!(mail.sent.lock().unwrap().len(), 3);
    }

    /// A completed request: two signers, and a sender who is not the owner.
    fn completed(store: &DraftStore) -> (String, String, Arc<FakeFirm>) {
        completed_with_contacts(store, "owner@example.test", "clerk@example.test")
    }

    fn completed_with_contacts(store: &DraftStore, owner: &str, sender: &str) -> (String, String, Arc<FakeFirm>) {
        let signers = [("Signer One", "one@example.test"), ("Signer Two", "two@example.test")];
        let (id, rid) = accepted(store, &signers);
        let mut snap = snapshot(&signers);
        snap.owner_mailbox = owner.into();
        snap.sender_mailbox = sender.into();
        snap.sender_name = "Clerk One".into();
        store.set_submission_snapshot(&id, OWNER, &rid, snap).unwrap();
        store.advance_to_completed(&id, OWNER, &rid).unwrap();
        let firm = Arc::new(FakeFirm::new(ext(EnvelopeState::Completed, SigningOrder::Parallel, vec![])));
        for kind in RECORD_FILES {
            firm.with_artifact(kind, artifact_fixture(kind), true);
        }
        (id, rid, firm)
    }

    fn artifact_fixture(kind: ArtifactKind) -> &'static [u8] {
        match kind {
            ArtifactKind::Signed => b"pdf",
            ArtifactKind::Certificate => b"certificate",
            ArtifactKind::AuditLog => b"audit-log",
        }
    }

    const EVERYONE: [&str; 3] = ["one@example.test", "two@example.test", "clerk@example.test"];

    fn recipients(mail: &FakeMail) -> Vec<String> {
        mail.sent.lock().unwrap().iter().map(|(to, _)| to.clone()).collect()
    }

    /// The state that a stop right after filing leaves.
    fn filed_without_copies(store: &Arc<DraftStore>, id: &str, rid: &str) {
        let records = crate::sign_records::RecordStore::new(store.records_dir(), Arc::clone(store));
        let draft = store.read(id).unwrap();
        let sub = draft.submission.unwrap();
        let snapshot = sub.snapshot.as_ref().unwrap();
        let firm = FakeFirm::new(ext(EnvelopeState::Completed, SigningOrder::Parallel, vec![]));
        for kind in RECORD_FILES {
            firm.with_artifact(kind, artifact_fixture(kind), true);
        }
        let firm: Arc<dyn FirmForward> = Arc::new(firm);
        assert!(file_record(&records, &firm, id, OWNER, &sub, snapshot).is_ok());
        store.mark_filed(id, OWNER, rid).unwrap();
    }

    fn reopen(dir: &std::path::Path) -> Arc<DraftStore> {
        Arc::new(DraftStore::open(dir).unwrap())
    }

    fn state_dir(store: &DraftStore) -> std::path::PathBuf {
        store.records_dir().parent().unwrap().to_owned()
    }

    fn lifecycle(store: &DraftStore, id: &str) -> serde_json::Value {
        crate::router::sign::lifecycle(id, &store.read(id).unwrap().submission.unwrap())
    }

    #[test]
    fn restore_pause_saves_a_terminal_notice_before_the_hosted_request_disappears() {
        let store = test_store();
        let (id, _) = accepted(&store, &[("Signer One", "one@example.test")]);
        let firm =
            Arc::new(FakeFirm::new(ext(EnvelopeState::Declined, SigningOrder::Parallel, vec![(11, "one@example.test", 1, SignerStatus::Declined)])));
        let transport: Arc<dyn FirmForward> = firm.clone();

        assert_eq!(poll_once_during_restore_pause(&store, &transport).3, 0);
        let sub = store.read(&id).unwrap().submission.unwrap();
        assert_eq!(sub.status, SubmissionStatus::Declined);
        assert!(sub.owner_notice_pending);
        assert!(sub.ledger.is_empty());
        let dir = state_dir(&store);
        drop(store);

        let store = reopen(&dir);
        firm.set(ext(EnvelopeState::Cancelled, SigningOrder::Parallel, vec![]));
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), ["owner@example.test"]);
        assert!(store.active_submissions().unwrap().is_empty());
    }

    #[test]
    fn restore_pause_files_and_confirms_before_deferred_copies_resume() {
        let store = test_store();
        let (id, _, firm) = completed(&store);
        let transport: Arc<dyn FirmForward> = firm.clone();
        firm.confirm_refused.store(true, Ordering::Relaxed);
        assert_eq!(poll_once_during_restore_pause(&store, &transport).2, 1);
        let submission = store.read(&id).unwrap().submission.unwrap();
        assert!(submission.copies_pending && submission.confirm_pending);
        assert!(submission.ledger.is_empty());

        firm.confirm_refused.store(false, Ordering::Relaxed);
        assert_eq!(poll_once_during_restore_pause(&store, &transport).2, 0);
        assert_eq!(firm.confirmed.lock().unwrap().len(), 1);
        let submission = store.read(&id).unwrap().submission.unwrap();
        assert!(submission.copies_pending && !submission.confirm_pending);
        assert!(submission.ledger.is_empty());

        let mail = Arc::new(FakeMail::default());
        assert_eq!(poll(&store, &firm, &mail).2, 0);
        assert_eq!(recipients(&mail), EVERYONE);
        assert_eq!(poll(&store, &firm, &mail).2, 0);
        assert_eq!(recipients(&mail), EVERYONE);
        assert!(store.active_submissions().unwrap().is_empty());
    }

    #[test]
    fn a_normal_run_sends_exactly_one_copy_to_each_person() {
        let store = test_store();
        let dir = state_dir(&store);
        let (id, _rid, firm) = completed(&store);
        let mail = Arc::new(FakeMail::default());
        assert_eq!(poll(&store, &firm, &mail).2, 1);
        drop(store);
        let store = reopen(&dir);
        assert_eq!(poll(&store, &firm, &mail).2, 0);
        assert_eq!(recipients(&mail), EVERYONE);
        assert_eq!(lifecycle(&store, &id)["attention"], serde_json::Value::Null);
        assert!(store.active_submissions().unwrap().is_empty());
    }

    #[test]
    fn the_filing_is_confirmed_once_and_again_until_the_service_takes_it() {
        let store = test_store();
        let dir = state_dir(&store);
        let (_id, rid, firm) = completed(&store);
        firm.confirm_refused.store(true, Ordering::Relaxed);
        let mail = Arc::new(FakeMail::default());
        assert_eq!(poll(&store, &firm, &mail).2, 1, "filing does not wait for the confirmation");
        assert_eq!(recipients(&mail), EVERYONE);
        drop(store);
        let store = reopen(&dir);
        assert_eq!(store.active_submissions().unwrap().len(), 1);
        firm.confirm_refused.store(false, Ordering::Relaxed);
        poll(&store, &firm, &mail);
        poll(&store, &firm, &mail);
        assert_eq!(*firm.confirmed.lock().unwrap(), [format!("{rid} {}", crate::firm_sign::sha256_hex(b"pdf"))]);
        assert_eq!(recipients(&mail), EVERYONE, "a confirmation sends no mail");
        assert!(store.active_submissions().unwrap().is_empty());
    }

    #[test]
    fn nothing_is_confirmed_until_all_three_files_are_saved() {
        for (index, kind) in RECORD_FILES.into_iter().enumerate().skip(1) {
            let store = test_store();
            let dir = state_dir(&store);
            let (id, rid, mut firm) = completed(&store);
            let record_dir = store.records_dir().join(&id);
            let blocked = record_dir.join(kind.filename());
            std::fs::create_dir_all(&blocked).unwrap();
            let mail = Arc::new(FakeMail::default());
            assert_eq!(poll(&store, &firm, &mail).2, 0);
            assert!(firm.confirmed.lock().unwrap().is_empty());
            assert!(recipients(&mail).is_empty());
            for earlier in &RECORD_FILES[..index] {
                assert!(record_dir.join(earlier.filename()).is_file());
            }

            drop(store);
            std::fs::remove_dir(&blocked).unwrap();
            let store = reopen(&dir);
            Arc::get_mut(&mut firm).unwrap().record_at_confirmation = Some((Arc::downgrade(&store), id.clone()));
            assert_eq!(poll(&store, &firm, &mail).2, 1);
            assert_eq!(*firm.confirmed.lock().unwrap(), [format!("{rid} {}", crate::firm_sign::sha256_hex(b"pdf"))]);
            drop(store);
            poll(&reopen(&dir), &firm, &mail);
            assert_eq!(firm.confirmed.lock().unwrap().len(), 1);
            assert_eq!(recipients(&mail), EVERYONE);
        }
    }

    #[test]
    fn a_mismatch_keeps_the_saved_files_and_is_shown_until_the_service_agrees() {
        let store = test_store();
        let (id, _rid, firm) = completed(&store);
        firm.mismatch.store(true, Ordering::Relaxed);
        let mail = Arc::new(FakeMail::default());
        for _ in 0..3 {
            poll(&store, &firm, &mail);
        }
        assert_eq!(lifecycle(&store, &id)["attention"], "copy_differs");
        let records = crate::sign_records::RecordStore::new(store.records_dir(), Arc::clone(&store));
        assert_eq!(records.read_artifact(&id, ArtifactKind::Signed).unwrap(), b"pdf");
        firm.mismatch.store(false, Ordering::Relaxed);
        poll(&store, &firm, &mail);
        assert_eq!(lifecycle(&store, &id)["attention"], serde_json::Value::Null);
        assert!(store.active_submissions().unwrap().is_empty());
    }

    #[test]
    fn a_damaged_saved_file_is_fetched_again_before_the_confirmation() {
        let store = test_store();
        let (id, _rid, firm) = completed(&store);
        firm.confirm_refused.store(true, Ordering::Relaxed);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        let records = crate::sign_records::RecordStore::new(store.records_dir(), Arc::clone(&store));
        records.write_artifact(&id, ArtifactKind::Certificate, b"damaged").unwrap();
        firm.confirm_refused.store(false, Ordering::Relaxed);
        poll(&store, &firm, &mail);
        assert!(firm.confirmed.lock().unwrap().is_empty(), "not with a damaged file");
        assert_eq!(records.read_artifact(&id, ArtifactKind::Certificate).unwrap(), b"certificate");
        poll(&store, &firm, &mail);
        assert_eq!(firm.confirmed.lock().unwrap().len(), 1);
    }

    #[test]
    fn erased_documents_are_reported_when_this_server_has_no_copy() {
        let store = test_store();
        let (id, _rid, firm) = completed(&store);
        firm.erased.store(true, Ordering::Relaxed);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert_eq!(lifecycle(&store, &id)["attention"], "hosted_erased");
        assert!(store.active_submissions().unwrap().is_empty(), "no later check can file them");
    }

    #[test]
    fn erased_documents_do_not_matter_once_the_record_is_saved() {
        let store = test_store();
        let (id, rid, firm) = completed(&store);
        filed_without_copies(&store, &id, &rid);
        firm.erased.store(true, Ordering::Relaxed);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), EVERYONE);
    }

    #[test]
    fn completion_attachments_follow_the_snapshot_roles_even_when_mailboxes_overlap() {
        use base64::Engine as _;
        for (owner, sender) in
            [("owner@example.test", "clerk@example.test"), ("one@example.test", "two@example.test"), ("one@example.test", "one@example.test")]
        {
            let store = test_store();
            let (_, _, firm) = completed_with_contacts(&store, owner, sender);
            let mail = Arc::new(FakeMail::default());
            poll(&store, &firm, &mail);

            let expected = [("one@example.test", false), ("two@example.test", false), (sender, true)];
            let sent = mail.sent.lock().unwrap();
            assert_eq!(sent.len(), expected.len());
            for ((to, message), (mailbox, staff_copy)) in sent.iter().zip(expected) {
                assert_eq!(to, mailbox);
                for kind in RECORD_FILES {
                    let attached = kind == ArtifactKind::Signed || staff_copy;
                    let payload = base64::engine::general_purpose::STANDARD.encode(artifact_fixture(kind));
                    let filename = match kind {
                        ArtifactKind::Signed => "signed-document.pdf",
                        ArtifactKind::Certificate => "signing-certificate.pdf",
                        ArtifactKind::AuditLog => "audit-log.pdf",
                    };
                    assert_eq!(message.contains(filename), attached, "{to}");
                    assert_eq!(message.lines().any(|line| line == payload), attached, "{to}");
                }
            }
        }
    }

    #[test]
    fn staff_copies_with_an_unreadable_attachment_are_shown_and_not_sent() {
        let store = test_store();
        let (id, rid, firm) = completed(&store);
        filed_without_copies(&store, &id, &rid);
        std::fs::remove_file(store.records_dir().join(&id).join(ArtifactKind::AuditLog.filename())).unwrap();
        firm.erased.store(true, Ordering::Relaxed);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), EVERYONE[..2]);
        assert!(firm.confirmed.lock().unwrap().is_empty());
        assert_eq!(lifecycle(&store, &id)["attention"], "copy_not_sent");
        assert_eq!(lifecycle(&store, &id)["unsent_copies"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn an_oversized_sender_copy_stays_incomplete_after_restart() {
        let store = test_store();
        let dir = state_dir(&store);
        let (id, _, firm) = completed(&store);
        let large = vec![0; linchpin_sendmail::MAX_LARGE_MESSAGE_BYTES * 3 / 8];
        firm.with_artifact(ArtifactKind::Certificate, &large, true);
        firm.with_artifact(ArtifactKind::AuditLog, &large, true);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), EVERYONE[..2]);
        assert_eq!(firm.confirmed.lock().unwrap().len(), 1);
        drop(store);

        let store = reopen(&dir);
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), EVERYONE[..2]);
        let status = lifecycle(&store, &id);
        assert_eq!(status["completed_copies"], "incomplete");
        assert_eq!(status["attention"], "copy_incomplete");
        assert_eq!(status["unsent_copies"], serde_json::json!(["Clerk One <clerk@example.test>"]));
    }

    #[test]
    fn a_refused_email_does_not_change_the_confirmation() {
        let store = test_store();
        let (_id, _rid, firm) = completed(&store);
        let mail = Arc::new(FakeMail { refuse: Some("one@example.test"), ..Default::default() });
        poll(&store, &firm, &mail);
        assert_eq!(firm.confirmed.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_stop_after_filing_and_before_the_first_copy_loses_none() {
        let store = test_store();
        let dir = state_dir(&store);
        let (id, rid, firm) = completed(&store);
        filed_without_copies(&store, &id, &rid);
        drop(store);
        let store = reopen(&dir);
        let mail = Arc::new(FakeMail::default());
        assert_eq!(poll(&store, &firm, &mail).2, 0, "not filed a second time");
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), EVERYONE);
    }

    #[test]
    fn a_stop_between_two_copies_sends_only_the_rest() {
        let store = test_store();
        let dir = state_dir(&store);
        let (id, rid, firm) = completed(&store);
        filed_without_copies(&store, &id, &rid);
        store.reserve_ledger_entry(&id, OWNER, &rid, LedgerKind::CompletedCopy, LedgerSlot::Index(0)).unwrap();
        store.finish_ledger_entry(&id, OWNER, &rid, LedgerKind::CompletedCopy, LedgerSlot::Index(0), LedgerOutcome::Accepted).unwrap();
        drop(store);
        let store = reopen(&dir);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), EVERYONE[1..]);
    }

    #[test]
    fn a_copy_cut_off_during_the_send_is_not_repeated_and_is_shown() {
        let store = test_store();
        let dir = state_dir(&store);
        let (id, _rid, firm) = completed(&store);
        let stopping = Arc::new(FakeMail { stop_at: 2.into(), ..Default::default() });
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| poll(&store, &firm, &stopping))).is_err());
        drop(store);
        let store = reopen(&dir);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail), EVERYONE[2..]);
        assert_eq!(lifecycle(&store, &id)["attention"], "copy_not_sent");
        assert_eq!(lifecycle(&store, &id)["unsent_copies"], serde_json::json!(["Signer Two <two@example.test>"]));
    }

    #[test]
    fn a_refused_copy_is_shown_to_staff() {
        let store = test_store();
        let (id, _rid, firm) = completed(&store);
        let mail = Arc::new(FakeMail { refuse: Some("two@example.test"), ..Default::default() });
        poll(&store, &firm, &mail);
        poll(&store, &firm, &mail);
        assert_eq!(recipients(&mail).len(), 2);
        assert_eq!(lifecycle(&store, &id)["attention"], "copy_not_sent");
    }

    #[test]
    fn a_copy_without_its_filed_record_is_shown_and_not_sent() {
        let store = test_store();
        let (id, rid, firm) = completed(&store);
        filed_without_copies(&store, &id, &rid);
        std::fs::remove_dir_all(store.records_dir().join(&id)).unwrap();
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert!(recipients(&mail).is_empty());
        assert!(firm.confirmed.lock().unwrap().is_empty());
        assert_eq!(lifecycle(&store, &id)["attention"], "copy_not_sent");
        assert_eq!(lifecycle(&store, &id)["unsent_copies"].as_array().unwrap().len(), EVERYONE.len());
        assert!(store.active_submissions().unwrap().is_empty());
    }

    #[test]
    fn a_request_filed_by_an_older_version_sends_nothing_and_is_shown() {
        let store = test_store();
        let (id, rid, firm) = completed(&store);
        filed_without_copies(&store, &id, &rid);
        // An older record has no marker for copies that are still to send.
        store.finish_copies(&id, OWNER, &rid).unwrap();
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert!(recipients(&mail).is_empty());
        assert_eq!(lifecycle(&store, &id)["attention"], "copy_not_sent");
    }

    #[test]
    fn a_restored_filed_record_causes_no_mail() {
        let store = test_store();
        let (id, rid, firm) = completed(&store);
        filed_without_copies(&store, &id, &rid);
        // A backup has the records, but not the drafts or their ledger.
        std::fs::remove_file(state_dir(&store).join("drafts").join(format!("{id}.bin"))).unwrap();
        let dir = state_dir(&store);
        drop(store);
        let mail = Arc::new(FakeMail::default());
        poll(&reopen(&dir), &firm, &mail);
        assert!(recipients(&mail).is_empty());
    }

    #[test]
    fn hash_mismatch_files_nothing_and_keeps_completed_state() {
        let store = test_store();
        let (id, rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        store.advance_to_completed(&id, OWNER, &rid).unwrap();
        let firm = Arc::new(FakeFirm::new(ext(EnvelopeState::Completed, SigningOrder::Parallel, vec![])));
        firm.with_artifact(ArtifactKind::Signed, b"signed-pdf", false);
        firm.with_artifact(ArtifactKind::Certificate, b"certificate", true);
        firm.with_artifact(ArtifactKind::AuditLog, b"audit-log", true);
        let mail = Arc::new(FakeMail::default());
        let (_, _, filed, errors) = poll(&store, &firm, &mail);
        assert_eq!(filed, 0);
        assert_eq!(errors, 1);
        let records = crate::sign_records::RecordStore::new(store.records_dir(), Arc::clone(&store));
        assert!(!records.exists(&id));
        assert_eq!(store.read(&id).unwrap().submission.unwrap().status, SubmissionStatus::Completed);
    }

    /// What the status reply tells the Sign page, read from a store opened again as after a restart.
    fn attention_after_restart(dir: &std::path::Path, id: &str) -> serde_json::Value {
        let store = DraftStore::open(dir).unwrap();
        crate::router::sign::lifecycle(id, &store.read(id).unwrap().submission.unwrap())["attention"].clone()
    }

    fn pending(email: &str) -> RecipientsExtended {
        ext(EnvelopeState::InProgress, SigningOrder::Parallel, vec![(11, email, 1, SignerStatus::Pending)])
    }

    #[test]
    fn a_recipient_mismatch_is_shown_until_the_lists_match() {
        let store = test_store();
        let dir = store.records_dir().parent().unwrap().to_owned();
        let (id, _rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        let firm = Arc::new(FakeFirm::new(pending("other@example.test")));
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        drop(store);
        assert_eq!(attention_after_restart(&dir, &id), "recipients_mismatch");
        assert!(mail.sent.lock().unwrap().is_empty());
        let store = Arc::new(DraftStore::open(&dir).unwrap());
        firm.set(pending("one@example.test"));
        poll(&store, &firm, &mail);
        drop(store);
        assert_eq!(attention_after_restart(&dir, &id), serde_json::Value::Null);
    }

    #[test]
    fn repeated_filing_failure_is_shown_until_the_record_is_filed() {
        let store = test_store();
        let dir = store.records_dir().parent().unwrap().to_owned();
        let (id, rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        store.advance_to_completed(&id, OWNER, &rid).unwrap();
        let firm = Arc::new(FakeFirm::new(ext(EnvelopeState::Completed, SigningOrder::Parallel, vec![])));
        firm.with_artifact(ArtifactKind::Signed, b"signed-pdf", false);
        firm.with_artifact(ArtifactKind::Certificate, b"certificate", true);
        firm.with_artifact(ArtifactKind::AuditLog, b"audit-log", true);
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        let sub = store.read(&id).unwrap().submission.unwrap();
        assert_eq!(crate::router::sign::lifecycle(&id, &sub)["attention"], serde_json::Value::Null, "one failure is not yet a fault");
        poll(&store, &firm, &mail);
        poll(&store, &firm, &mail);
        drop(store);
        assert_eq!(attention_after_restart(&dir, &id), "filing_failed");
        assert!(mail.sent.lock().unwrap().is_empty());
        let store = Arc::new(DraftStore::open(&dir).unwrap());
        firm.with_artifact(ArtifactKind::Signed, b"signed-pdf", true);
        assert_eq!(poll(&store, &firm, &mail).2, 1);
        drop(store);
        assert_eq!(attention_after_restart(&dir, &id), serde_json::Value::Null);
    }

    #[test]
    fn the_filed_record_has_the_hosted_signing_times_and_no_invented_completion_time() {
        let store = test_store();
        let (id, _rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        let signed = vec![(11, "one@example.test", 1, SignerStatus::Signed)];
        let firm = Arc::new(FakeFirm::new(ext(EnvelopeState::Completed, SigningOrder::Parallel, signed)));
        for kind in RECORD_FILES {
            firm.with_artifact(kind, artifact_fixture(kind), true);
        }
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        poll(&store, &firm, &mail);
        let records = crate::sign_records::RecordStore::new(store.records_dir(), Arc::clone(&store));
        let meta = records.read_meta(&id).unwrap().expect("filed record");
        assert_eq!(meta.signers[0].signed_at.as_deref(), Some("2026-12-20T15:04:05+00:00"));
        assert_eq!(meta.completed_at, None, "the hosted service gives no completion time");
        let sent = mail.sent.lock().unwrap();
        assert!(sent[0].1.contains("Last signature: December 20, 2026 at 15:04 UTC") && !sent[0].1.contains("Completed:"), "{}", sent[0].1);
    }

    #[test]
    fn decline_closes_and_sends_one_owner_notice() {
        let store = test_store();
        let (id, _rid) = accepted(&store, &[("Signer One", "one@example.test")]);
        let firm =
            Arc::new(FakeFirm::new(ext(EnvelopeState::Declined, SigningOrder::Parallel, vec![(11, "one@example.test", 1, SignerStatus::Declined)])));
        let mail = Arc::new(FakeMail::default());
        poll(&store, &firm, &mail);
        assert_eq!(store.read(&id).unwrap().submission.unwrap().status, SubmissionStatus::Declined);
        assert_eq!(mail.sent.lock().unwrap().len(), 1);
        assert_eq!(mail.sent.lock().unwrap()[0].0, "owner@example.test");
        poll(&store, &firm, &mail);
        assert_eq!(mail.sent.lock().unwrap().len(), 1, "closed requests are not polled again");
    }

    #[test]
    fn the_owner_notice_names_the_signer_who_closed_the_request() {
        for (state, status, line) in [
            (EnvelopeState::Declined, SignerStatus::Declined, "Declined: Signer Two"),
            (EnvelopeState::Expired, SignerStatus::Expired, "Expired: Signer Two"),
        ] {
            let store = test_store();
            let (id, _rid) = accepted(&store, &[("Signer One", "one@example.test"), ("Signer Two", "two@example.test")]);
            // The reply is not in signing order.
            let recipients = vec![(12, "two@example.test", 2, status), (11, "one@example.test", 1, SignerStatus::Pending)];
            let firm = Arc::new(FakeFirm::new(ext(state, SigningOrder::Parallel, recipients)));
            let mail = Arc::new(FakeMail::default());
            poll(&store, &firm, &mail);
            let sent = mail.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert!(sent[0].1.contains(line) && !sent[0].1.contains("Signer One"), "{}", sent[0].1);
            // A resend from the page uses the same name.
            assert_eq!(store.read(&id).unwrap().submission.unwrap().closing_signer(), "Signer Two");
        }
    }
}
