//! Background poller: reads active submissions, advances lifecycle state,
//! sends invitations and owner notices, files completed records.
//!
//! Authority: no session, no Auth check. Acts only on the Send snapshot.
//! Never sends to any address not in the snapshot.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::{
    firm_sign::{ArtifactKind, EnvelopeState, FirmError, FirmForward, SignerStatus},
    sign_drafts::{
        DraftStore, LedgerKind, LedgerOutcome, LedgerSlot, SendSnapshot, SignerProgress, SignerState, SubmissionOutcome, SubmissionStatus,
    },
    sign_mail::{self, DeliveryOutcome, OwnerNoticeEvent},
};
use linchpin_sendmail::MailTransport;

fn now_utc() -> chrono::DateTime<chrono::Utc> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    chrono::DateTime::from_timestamp(secs, 0).unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).unwrap())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RecordMeta {
    id: String,
    owner_id: String,
    sender_id: String,
    title: String,
    signing_order: String,
    completed_at: Option<String>,
    filed_at: String,
    signers: Vec<SignerMeta>,
    artifact_sha256: HashMap<String, String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SignerMeta {
    name: String,
    email: String,
    signed_at: Option<String>,
}

pub fn poll_once(drafts: &Arc<DraftStore>, firm: &Arc<dyn FirmForward>, mail: &Arc<dyn MailTransport>) -> (usize, usize, usize, usize) {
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

fn poll_submission(drafts: &Arc<DraftStore>, firm: &Arc<dyn FirmForward>, mail: &Arc<dyn MailTransport>, id: &str) -> Result<(usize, usize), ()> {
    let draft = drafts.read(id).map_err(|e| {
        log::warn!("sign poller {id}: read failed: {e:?}");
    })?;
    let Some(sub) = &draft.submission else { return Ok((0, 0)) };
    let Some(snapshot) = &sub.snapshot else { return Ok((0, 0)) };
    let snapshot = snapshot.clone();
    let request_id = sub.request_id.clone();
    match sub.status {
        SubmissionStatus::OutcomeUnknown => poll_outcome_unknown(drafts, firm, id, &draft.owner, &request_id, sub.body_hash),
        SubmissionStatus::Accepted | SubmissionStatus::InProgress => poll_in_progress(drafts, firm, mail, id, &draft.owner, &request_id, &snapshot),
        SubmissionStatus::Completed => poll_completed(drafts, firm, mail, id, &draft.owner, &request_id, &snapshot),
        _ => Ok((0, 0)),
    }
}

fn poll_outcome_unknown(
    drafts: &Arc<DraftStore>,
    firm: &Arc<dyn FirmForward>,
    id: &str,
    owner: &str,
    request_id: &str,
    body_hash: [u8; 32],
) -> Result<(usize, usize), ()> {
    let reply =
        match firm.send(crate::firm_sign::Request { method: crate::firm_sign::Method::Get, submission_id: request_id, user_id: owner, body: &[], owner_id: None, actor_id: None }) {
            Ok(r) => r,
            Err(_) => return Ok((0, 0)),
        };
    #[derive(serde::Deserialize)]
    struct Wire {
        request_id: Option<String>,
        snapshot_sha256: Option<String>,
        status: Option<String>,
        reason: Option<String>,
    }
    let Ok(wire) = serde_json::from_slice::<Wire>(&reply.body) else { return Ok((0, 0)) };
    let hash: String = body_hash.iter().map(|n| format!("{n:02x}")).collect();
    if wire.request_id.as_deref() != Some(request_id) || wire.snapshot_sha256.as_deref() != Some(hash.as_str()) {
        return Ok((0, 0));
    }
    let outcome = match (reply.status, wire.status.as_deref(), wire.reason.as_deref()) {
        (200, Some("send_accepted"), Some("")) => Some(SubmissionOutcome::Accepted { request_id: request_id.to_owned(), body_hash }),
        (429, Some("rejected"), Some("allowance_exhausted")) => Some(SubmissionOutcome::Rejected),
        (
            400 | 409 | 413 | 415,
            Some("rejected"),
            Some(
                "invalid_request"
                | "invalid_package"
                | "not_canonical"
                | "invalid_pdf"
                | "pdf_hash_mismatch"
                | "pdf_too_large"
                | "destination_mismatch"
                | "unsupported_media_type",
            ),
        ) => Some(SubmissionOutcome::Rejected),
        _ => None,
    };
    if let Some(outcome) = outcome {
        let _ = drafts.resolve_submission(id, owner, request_id, outcome);
    }
    Ok((0, 0))
}

fn ledger_has(drafts: &DraftStore, id: &str, kind: LedgerKind, slot: LedgerSlot) -> bool {
    drafts.read(id).ok().and_then(|d| d.submission).is_some_and(|s| s.ledger.iter().any(|e| e.kind == kind && e.slot == slot))
}

fn poll_in_progress(
    drafts: &Arc<DraftStore>,
    firm: &Arc<dyn FirmForward>,
    mail: &Arc<dyn MailTransport>,
    id: &str,
    owner: &str,
    request_id: &str,
    snapshot: &SendSnapshot,
) -> Result<(usize, usize), ()> {
    let ext = match firm.recipients_extended(request_id, owner) {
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
    // Snapshot match by order and mailbox before sending anything.
    if ext.recipients.len() != snapshot.signers.len() || ext.recipients.iter().zip(&snapshot.signers).any(|(r, s)| r.email != s.mailbox) {
        log::warn!("sign poller {id}: recipient mismatch, sending nothing");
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
    let _ = drafts.update_signer_progress(id, owner, request_id, progress, now_utc());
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
            let _ = drafts.close_submission(id, owner, request_id, status);
            send_owner_notice_once(drafts, mail, id, owner, request_id, snapshot, ext.state);
            return Ok((0, 0));
        }
        EnvelopeState::InProgress => {}
    }
    let mut sent = 0;
    for (slot, r) in ext.recipients.iter().enumerate() {
        if r.status != SignerStatus::Pending {
            continue;
        }
        let slot = LedgerSlot::Index(slot as u8);
        if ledger_has(drafts, id, LedgerKind::Invitation, slot) {
            continue;
        }
        let link = match firm.recipient_link(request_id, owner, r.id) {
            Ok(l) => l,
            Err(FirmError::NotYourTurn) => continue,
            Err(_) => continue,
        };
        if drafts.reserve_ledger_entry(id, owner, request_id, LedgerKind::Invitation, slot).is_err() {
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
    state: EnvelopeState,
) {
    let slot = LedgerSlot::Index(0);
    if ledger_has(drafts, id, LedgerKind::OwnerNotice, slot) {
        return;
    }
    if drafts.reserve_ledger_entry(id, owner, request_id, LedgerKind::OwnerNotice, slot).is_err() {
        return;
    }
    let event = match state {
        EnvelopeState::Declined => OwnerNoticeEvent::Declined,
        EnvelopeState::Expired => OwnerNoticeEvent::Expired,
        _ => OwnerNoticeEvent::Cancelled,
    };
    let signer = snapshot.signers.first().map(|s| s.name.as_str()).unwrap_or("");
    let outcome = sign_mail::send_owner_notice(
        mail.as_ref(),
        &snapshot.owner_name,
        &snapshot.owner_mailbox,
        &snapshot.owner_mailbox,
        &snapshot.invitation_subject,
        signer,
        event,
    );
    let _ = drafts.finish_ledger_entry(id, owner, request_id, LedgerKind::OwnerNotice, slot, map_outcome(outcome));
}

fn poll_completed(
    drafts: &Arc<DraftStore>,
    firm: &Arc<dyn FirmForward>,
    mail: &Arc<dyn MailTransport>,
    id: &str,
    owner: &str,
    request_id: &str,
    snapshot: &SendSnapshot,
) -> Result<(usize, usize), ()> {
    let mut hashes = HashMap::new();
    let mut signed_bytes: Option<Vec<u8>> = None;
    for kind in [ArtifactKind::Signed, ArtifactKind::Certificate, ArtifactKind::AuditLog] {
        let reply = firm.artifact(request_id, owner, kind).map_err(|e| {
            log::warn!("sign poller {id}: artifact {kind:?} failed: {e:?}");
        })?;
        if crate::firm_sign::sha256_hex(&reply.bytes) != reply.sha256_hex {
            log::warn!("sign poller {id}: hash mismatch for {kind:?}, filing nothing");
            return Err(());
        }
        if kind == ArtifactKind::Signed {
            signed_bytes = Some(reply.bytes.clone());
        }
        hashes.insert(kind.as_path().to_owned(), reply.sha256_hex.clone());
        write_artifact_raw(&drafts.records_dir(), id, kind, &reply.bytes).map_err(|_| ())?;
    }
    let now = now_utc();
    let meta = RecordMeta {
        id: id.to_owned(),
        owner_id: owner.to_owned(),
        sender_id: snapshot.sender_user_id.clone(),
        title: snapshot.invitation_subject.clone(),
        signing_order: snapshot.signing_order.clone(),
        completed_at: Some(now.to_rfc3339()),
        filed_at: now.to_rfc3339(),
        signers: snapshot.signers.iter().map(|s| SignerMeta { name: s.name.clone(), email: s.mailbox.clone(), signed_at: None }).collect(),
        artifact_sha256: hashes,
    };
    write_meta_raw(&drafts.records_dir(), id, &serde_json::to_vec(&meta).map_err(|_| ())?).map_err(|_| ())?;
    drafts.mark_filed(id, owner, request_id).map_err(|_| ())?;
    // Completed copies: signers, owner, sender if different.
    let mut targets: Vec<(LedgerSlot, &str, String)> =
        snapshot.signers.iter().enumerate().map(|(i, s)| (LedgerSlot::Index(i as u8), s.name.as_str(), s.mailbox.clone())).collect();
    targets.push((LedgerSlot::Owner, snapshot.owner_name.as_str(), snapshot.owner_mailbox.clone()));
    if snapshot.sender_mailbox != snapshot.owner_mailbox {
        targets.push((LedgerSlot::Sender, snapshot.sender_name.as_str(), snapshot.sender_mailbox.clone()));
    }
    for (slot, to_name, to) in targets {
        if ledger_has(drafts, id, LedgerKind::CompletedCopy, slot) {
            continue;
        }
        if drafts.reserve_ledger_entry(id, owner, request_id, LedgerKind::CompletedCopy, slot).is_err() {
            continue;
        }
        let outcome = sign_mail::send_completed_copy(
            mail.as_ref(),
            &sign_mail::CompletedCopy {
                to_name,
                to_mailbox: &to,
                reply_to_mailbox: &snapshot.owner_mailbox,
                title: &snapshot.invitation_subject,
                firm_name: &snapshot.owner_name,
                owner_name: &snapshot.owner_name,
                completed_at: now,
                signed_pdf_bytes: signed_bytes.as_deref(),
            },
        );
        let _ = drafts.finish_ledger_entry(id, owner, request_id, LedgerKind::CompletedCopy, slot, map_outcome(outcome));
    }
    Ok((0, 1))
}

fn write_artifact_raw(records_dir: &Path, id: &str, kind: ArtifactKind, bytes: &[u8]) -> std::io::Result<()> {
    // TODO(PR6): encrypt with draft key; PR 5 writes raw bytes.
    let dir = records_dir.join(id);
    std::fs::create_dir_all(&dir)?;
    atomic_write(&dir, &dir.join(kind.filename()), bytes)
}

fn write_meta_raw(records_dir: &Path, id: &str, meta_bytes: &[u8]) -> std::io::Result<()> {
    // shortcut: meta.bin is unencrypted JSON in PR 5; PR6 adds draft-key encryption with associated data
    let dir = records_dir.join(id);
    std::fs::create_dir_all(&dir)?;
    atomic_write(&dir, &dir.join("meta.bin"), meta_bytes)
}

fn atomic_write(dir: &Path, dest: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = dir.join(format!("{}.tmp", dest.file_name().unwrap().to_string_lossy()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, dest)
}
