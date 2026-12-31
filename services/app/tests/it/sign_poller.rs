//! Poller behaviour with a stub hosted service and fake mail.

use linchpin_app::firm_sign::{
    ArtifactKind, ArtifactReply, Confirmation, Destination, EnvelopeState, FirmError, FirmForward, Recipient, RecipientExtended, RecipientsExtended,
    Request, SignerStatus, SigningOrder,
};
use linchpin_app::sign_drafts::{DraftStore, LedgerOutcome, SendSnapshot, SignerState, SnapshotSigner, SubmissionOutcome};
use linchpin_app::sign_poller::poll_once;
use linchpin_sendmail::{FakeSink, MailTransport};
use std::sync::{Arc, Mutex};

const OWNER: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
const PDF: &[u8] = b"%PDF-1.7 synthetic";

pub(super) struct Stub {
    state: Mutex<StubState>,
}
struct StubState {
    statuses: Vec<SignerStatus>,
    envelope: EnvelopeState,
    artifact_hash_ok: bool,
    /// Reply last signer first, with mailboxes in upper case.
    scrambled: bool,
}

impl Stub {
    pub(super) fn new(statuses: Vec<SignerStatus>, envelope: EnvelopeState) -> Self {
        Self { state: Mutex::new(StubState { statuses, envelope, artifact_hash_ok: true, scrambled: false }) }
    }
    pub(super) fn set(&self, statuses: Vec<SignerStatus>, envelope: EnvelopeState) {
        let mut s = self.state.lock().unwrap();
        s.statuses = statuses;
        s.envelope = envelope;
    }
}

impl FirmForward for Stub {
    fn confirm_filed(&self, _id: &str, _u: &str, _sha256: &str) -> Result<Confirmation, FirmError> {
        Ok(Confirmation::Filed)
    }
    fn send(&self, _r: Request<'_>) -> Result<linchpin_app::share::Reply, FirmError> {
        Err(FirmError::Unknown)
    }
    fn destination(&self, _u: &str) -> Result<Destination, FirmError> {
        Err(FirmError::Unknown)
    }
    fn recipients(&self, _id: &str, _u: &str) -> Result<Vec<Recipient>, FirmError> {
        Err(FirmError::Unknown)
    }
    fn recipient_link(&self, _id: &str, _u: &str, recipient: u64) -> Result<zeroize::Zeroizing<String>, FirmError> {
        let s = self.state.lock().unwrap();
        let idx = (recipient - 1) as usize;
        if s.statuses.get(idx) == Some(&SignerStatus::Pending) {
            Ok(zeroize::Zeroizing::new(format!("https://sign.example.invalid/sign/token-{recipient}")))
        } else {
            Err(FirmError::NotYourTurn)
        }
    }
    fn recipients_extended(&self, _id: &str, _u: &str) -> Result<RecipientsExtended, FirmError> {
        let s = self.state.lock().unwrap();
        let mut reply = RecipientsExtended {
            state: s.envelope,
            signing_order: SigningOrder::Sequential,
            recipients: s
                .statuses
                .iter()
                .enumerate()
                .map(|(i, st)| RecipientExtended {
                    id: (i + 1) as u64,
                    email: format!("signer{}@example.invalid", i + 1),
                    signing_order: (i + 1) as i32,
                    status: *st,
                    signed_at: (*st == SignerStatus::Signed).then(|| "2026-12-20T15:04:05Z".to_owned()),
                })
                .collect(),
        };
        if s.scrambled {
            reply.recipients.reverse();
            reply.recipients.iter_mut().for_each(|r| r.email = r.email.to_uppercase());
        }
        Ok(reply)
    }
    fn artifact(&self, _id: &str, _u: &str, kind: ArtifactKind) -> Result<Option<ArtifactReply>, FirmError> {
        let bytes = format!("synthetic-{kind:?}").into_bytes();
        let sha = if self.state.lock().unwrap().artifact_hash_ok { linchpin_app::firm_sign::sha256_hex(&bytes) } else { "0".repeat(64) };
        Ok(Some(ArtifactReply { bytes, sha256_hex: sha }))
    }
}

fn setup(dir: &std::path::Path, signers: usize) -> (Arc<DraftStore>, String, String) {
    setup_in(DraftStore::open(dir).unwrap(), signers)
}

/// The store writes each result as two hours old, so each wait before a retry is over.
fn setup_long_ago(dir: &std::path::Path, signers: usize) -> (Arc<DraftStore>, String, String) {
    setup_in(DraftStore::open_with_clock(dir, || chrono::Utc::now() - chrono::Duration::hours(2)).unwrap(), signers)
}

fn setup_in(store: DraftStore, signers: usize) -> (Arc<DraftStore>, String, String) {
    let store = Arc::new(store);
    let draft = store.create(OWNER, OWNER, PDF.to_vec(), serde_json::json!({"synthetic": true})).unwrap();
    let start = store.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(vec![])).unwrap();
    let req = start.submission.request_id.clone();
    store
        .resolve_submission(&draft.id, OWNER, &req, SubmissionOutcome::Accepted { request_id: req.clone(), body_hash: start.submission.body_hash })
        .unwrap();
    store
        .set_submission_snapshot(
            &draft.id,
            OWNER,
            &req,
            SendSnapshot {
                owner_name: "Synthetic Owner".into(),
                owner_mailbox: "owner@example.invalid".into(),
                sender_user_id: OWNER.into(),
                sender_name: "Synthetic Owner".into(),
                sender_mailbox: "owner@example.invalid".into(),
                title: "Synthetic Lease".into(),
                firm_name: "Synthetic Law LLP".into(),
                invitation_subject: "Synthetic invitation".into(),
                invitation_message: "Synthetic message".into(),
                signing_order: "sequential".into(),
                signers: (1..=signers)
                    .map(|i| SnapshotSigner { name: format!("Signer {i}"), mailbox: format!("signer{i}@example.invalid") })
                    .collect(),
            },
        )
        .unwrap();
    (store, draft.id, req)
}

struct Dir(std::path::PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).unwrap();
        let suffix: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        Self(std::env::temp_dir().join(format!("linchpin-{name}-{suffix}")))
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str) -> Dir {
    Dir::new(name)
}

#[test]
fn sequential_three_signers_one_invitation_per_turn() {
    let d = dir("poller-seq");
    let (store, _id, _req) = setup(&d.0, 3);
    let firm = Arc::new(Stub::new(vec![SignerStatus::Pending, SignerStatus::Waiting, SignerStatus::Waiting], EnvelopeState::InProgress));
    let mail = Arc::new(FakeSink::new());
    let f: Arc<dyn FirmForward> = firm.clone();
    let m: Arc<dyn MailTransport> = mail.clone();
    poll_once(&store, &f, &m);
    assert_eq!(mail.deliveries().len(), 1);
    assert!(mail.deliveries()[0].0.contains("signer1"));
    firm.set(vec![SignerStatus::Signed, SignerStatus::Pending, SignerStatus::Waiting], EnvelopeState::InProgress);
    poll_once(&store, &f, &m);
    assert_eq!(mail.deliveries().len(), 2);
    assert!(mail.deliveries()[1].0.contains("signer2"));
    firm.set(vec![SignerStatus::Signed, SignerStatus::Signed, SignerStatus::Pending], EnvelopeState::InProgress);
    poll_once(&store, &f, &m);
    assert_eq!(mail.deliveries().len(), 3);
    assert!(mail.deliveries()[2].0.contains("signer3"));
    poll_once(&store, &f, &m);
    assert_eq!(mail.deliveries().len(), 3, "no duplicates on re-poll");
}

#[test]
fn signers_match_by_signing_order_and_normalized_mailbox() {
    let d = dir("poller-order");
    let (store, id, _req) = setup(&d.0, 2);
    let stub = Stub::new(vec![SignerStatus::Signed, SignerStatus::Pending], EnvelopeState::InProgress);
    stub.state.lock().unwrap().scrambled = true;
    let firm: Arc<dyn FirmForward> = Arc::new(stub);
    let mail = Arc::new(FakeSink::new());
    let m: Arc<dyn MailTransport> = mail.clone();
    poll_once(&store, &firm, &m);
    assert_eq!(mail.deliveries().iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["signer2@example.invalid"]);
    let progress = store.read(&id).unwrap().submission.unwrap().signer_progress;
    assert_eq!(progress.iter().map(|p| (p.slot, p.state)).collect::<Vec<_>>(), [(0, SignerState::Signed), (1, SignerState::Pending)]);
}

#[test]
fn a_request_without_a_send_snapshot_is_an_error_not_a_silent_skip() {
    let d = dir("poller-no-snapshot");
    let store = Arc::new(DraftStore::open(&d.0).unwrap());
    let draft = store.create(OWNER, OWNER, PDF.to_vec(), serde_json::json!({})).unwrap();
    let sub = store.start_submission(&draft.id, OWNER, &draft.revision, |_, _| Ok(vec![])).unwrap().submission;
    let accepted = SubmissionOutcome::Accepted { request_id: sub.request_id.clone(), body_hash: sub.body_hash };
    store.resolve_submission(&draft.id, OWNER, &sub.request_id, accepted).unwrap();
    let firm: Arc<dyn FirmForward> = Arc::new(Stub::new(vec![SignerStatus::Signed], EnvelopeState::Completed));
    let mail: Arc<dyn MailTransport> = Arc::new(FakeSink::new());
    assert_eq!(poll_once(&store, &firm, &mail), (0, 0, 0, 1));
}

#[test]
fn completed_files_artifacts_and_sends_copies() {
    let d = dir("poller-done");
    let (store, id, _req) = setup(&d.0, 2);
    store.advance_to_completed(&id, OWNER, &store.read(&id).unwrap().submission.as_ref().unwrap().request_id.clone()).unwrap();
    let firm = Arc::new(Stub::new(vec![SignerStatus::Signed, SignerStatus::Signed], EnvelopeState::Completed));
    let mail = Arc::new(FakeSink::new());
    let f: Arc<dyn FirmForward> = firm;
    let m: Arc<dyn MailTransport> = mail.clone();
    let (_c, _i, files, _e) = poll_once(&store, &f, &m);
    assert_eq!(files, 1);
    let rec = store.records_dir().join(&id);
    assert!(
        rec.join("signed.bin").exists()
            && rec.join("certificate.bin").exists()
            && rec.join("audit-log.bin").exists()
            && rec.join("meta.bin").exists()
    );
    // 2 signers + owner (sender == owner).
    assert_eq!(mail.deliveries().len(), 3);
    poll_once(&store, &f, &m);
    assert_eq!(mail.deliveries().len(), 3, "copies sent once");
}

#[test]
fn hash_mismatch_files_nothing() {
    let d = dir("poller-hash");
    let (store, id, _req) = setup(&d.0, 1);
    let req = store.read(&id).unwrap().submission.as_ref().unwrap().request_id.clone();
    store.advance_to_completed(&id, OWNER, &req).unwrap();
    let stub = Stub::new(vec![SignerStatus::Signed], EnvelopeState::Completed);
    stub.state.lock().unwrap().artifact_hash_ok = false;
    let firm: Arc<dyn FirmForward> = Arc::new(stub);
    let mail = Arc::new(FakeSink::new());
    let m: Arc<dyn MailTransport> = mail.clone();
    poll_once(&store, &firm, &m);
    assert!(!store.records_dir().join(&id).join("meta.bin").exists());
    assert!(mail.deliveries().is_empty());
}

#[test]
fn uncertain_not_retried_by_poller() {
    let d = dir("poller-uncertain");
    let (store, _id, _req) = setup(&d.0, 1);
    let firm: Arc<dyn FirmForward> = Arc::new(Stub::new(vec![SignerStatus::Pending], EnvelopeState::InProgress));
    let mail = Arc::new(FakeSink::failing(1, linchpin_sendmail::MailError::Timeout));
    let m: Arc<dyn MailTransport> = mail.clone();
    poll_once(&store, &firm, &m);
    assert_eq!(mail.deliveries().len(), 0, "timeout recorded as uncertain, not delivered");
    poll_once(&store, &firm, &m);
    assert_eq!(mail.deliveries().len(), 0, "uncertain entry must not be retried");
}

fn invitation(store: &DraftStore, id: &str) -> (u32, Option<LedgerOutcome>) {
    let ledger = store.read(id).unwrap().submission.unwrap().ledger;
    let [entry] = ledger.as_slice() else { panic!("expected one ledger entry") };
    (entry.attempts, entry.outcome)
}

#[test]
fn refused_invitation_goes_out_on_a_later_poll_once() {
    let d = dir("poller-refused");
    let (store, id, _req) = setup_long_ago(&d.0, 1);
    let firm: Arc<dyn FirmForward> = Arc::new(Stub::new(vec![SignerStatus::Pending], EnvelopeState::InProgress));
    let mail = Arc::new(FakeSink::failing(1, linchpin_sendmail::MailError::Failed));
    let m: Arc<dyn MailTransport> = mail.clone();
    poll_once(&store, &firm, &m);
    assert_eq!(invitation(&store, &id), (1, Some(LedgerOutcome::Failed)));
    for _ in 0..3 {
        poll_once(&store, &firm, &m);
        assert_eq!(mail.deliveries().len(), 1);
        assert_eq!(invitation(&store, &id), (2, Some(LedgerOutcome::Accepted)));
    }
}

#[test]
fn refused_invitation_waits_and_stops_after_three_retries() {
    let firm: Arc<dyn FirmForward> = Arc::new(Stub::new(vec![SignerStatus::Pending], EnvelopeState::InProgress));
    let refusing: Arc<dyn MailTransport> = Arc::new(FakeSink::failing(u32::MAX, linchpin_sendmail::MailError::Failed));
    let d = dir("poller-refused-wait");
    let (store, id, _req) = setup(&d.0, 1);
    for _ in 0..3 {
        poll_once(&store, &firm, &refusing);
        assert_eq!(invitation(&store, &id), (1, Some(LedgerOutcome::Failed)), "no retry before the wait is over");
    }

    let d = dir("poller-refused-stop");
    let (store, id, _req) = setup_long_ago(&d.0, 1);
    for _ in 0..8 {
        poll_once(&store, &firm, &refusing);
    }
    assert_eq!(invitation(&store, &id), (4, Some(LedgerOutcome::Failed)));
}

#[test]
fn declined_sends_owner_notice_once() {
    let d = dir("poller-declined");
    let (store, _id, _req) = setup(&d.0, 2);
    let firm = Arc::new(Stub::new(vec![SignerStatus::Declined, SignerStatus::Waiting], EnvelopeState::Declined));
    let mail = Arc::new(FakeSink::new());
    let f: Arc<dyn FirmForward> = firm;
    let m: Arc<dyn MailTransport> = mail.clone();
    poll_once(&store, &f, &m);
    assert_eq!(mail.deliveries().len(), 1);
    assert!(mail.deliveries()[0].0.contains("owner"));
    poll_once(&store, &f, &m);
    assert_eq!(mail.deliveries().len(), 1);
}
