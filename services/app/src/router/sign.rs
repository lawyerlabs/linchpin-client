//! Staff Sign draft and submission HTTP boundary. Browser bodies cannot choose a submission ID,
//! user header, provider path, or message recipient after review.
use super::{
    AppState, NOSNIFF, SignIdentity, SignState, admission_error, api_error, bounded, sign_firm_error, sign_front, sign_identity, single_header_is,
};
use crate::{
    firm_sign::{self, FirmError},
    share,
    sign_drafts::{Draft, DraftError, DraftStore, InvitationStatus, Submission, SubmissionOutcome, SubmissionStatus},
    sign_mail::{self, DeliveryOutcome},
};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_auth_client::admission::{Phase, SignGrant, SignOperation};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const JSON: &str = "application/json";
type Fault = Box<Response>;

fn failure(status: StatusCode, code: &str) -> Fault {
    Box::new(api_error(status, code))
}

struct Access {
    sign: Arc<SignState>,
    store: Arc<DraftStore>,
    identity: SignIdentity,
    firm_settings: Option<Arc<crate::firm_settings::FirmSettingsStore>>,
    plan: Option<Arc<dyn crate::plan::PlanExchange>>,
    session: String,
}

impl Access {
    async fn open(s: &AppState, headers: &HeaderMap, write: bool) -> Result<Self, Fault> {
        let (sign, session) = sign_front(s, headers, write)?;
        let store = sign.drafts.clone().ok_or_else(|| failure(StatusCode::NOT_FOUND, "not_found"))?;
        let identity = sign_identity(&sign, session.clone()).await?;
        Ok(Self { sign, store, identity, firm_settings: s.firm_settings.clone(), plan: s.plan.clone(), session })
    }

    fn check(&self, operation: SignOperation, phase: Phase, id: &str, owner: Option<&str>) -> Result<SignGrant, Fault> {
        let grant = self.sign.admission.check(&self.identity.delegated, operation, phase, id, owner).map_err(|e| Box::new(admission_error(e)))?;
        let linked = owner.filter(|id| *id != self.identity.user_id);
        if grant.user_id != self.identity.user_id || grant.owner_user_id.as_deref() != linked || grant.deadline <= std::time::Instant::now() {
            return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "disconnected"));
        }
        Ok(grant)
    }

    fn phase(&self, first: &SignGrant, operation: SignOperation, phase: Phase, id: &str, owner: Option<&str>) -> Result<(), Fault> {
        let next = self.check(operation, phase, id, owner)?;
        if next.user_id != first.user_id || next.device_id != first.device_id {
            return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "disconnected"));
        }
        Ok(())
    }
}

async fn run(access: Access, f: impl FnOnce(Access) -> Result<Response, Fault> + Send + 'static) -> Response {
    tokio::task::spawn_blocking(move || f(access).unwrap_or_else(|r| *r))
        .await
        .unwrap_or_else(|_| api_error(StatusCode::SERVICE_UNAVAILABLE, "disconnected"))
}

fn fixed(status: StatusCode, body: impl Serialize) -> Response {
    match serde_json::to_vec(&body) {
        Ok(bytes) => (status, [(header::CONTENT_TYPE, JSON), (header::CACHE_CONTROL, "no-store"), (NOSNIFF, "nosniff")], bytes).into_response(),
        Err(_) => api_error(StatusCode::SERVICE_UNAVAILABLE, "disconnected"),
    }
}

fn store_error(e: DraftError) -> Fault {
    Box::new(match e {
        DraftError::NotFound => api_error(StatusCode::NOT_FOUND, "not_found"),
        DraftError::SubmissionConflict => api_error(StatusCode::CONFLICT, "stale_draft"),
        DraftError::SubmissionLocked => api_error(StatusCode::CONFLICT, "outcome_unknown"),
        DraftError::PdfTooLarge | DraftError::PackageTooLarge | DraftError::RecordTooLarge => api_error(StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
        DraftError::InvalidId | DraftError::OwnerActorInvalid => return invalid(),
        _ => api_error(StatusCode::SERVICE_UNAVAILABLE, "disconnected"),
    })
}

fn invalid() -> Fault {
    failure(StatusCode::BAD_REQUEST, "invalid_request")
}

async fn input<T: serde::de::DeserializeOwned>(headers: &HeaderMap, body: Body, limit: usize) -> Result<T, Fault> {
    if !single_header_is(headers, header::CONTENT_TYPE, JSON) {
        return Err(failure(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type"));
    }
    let bytes = bounded(body, limit).await?;
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

fn check_id(id: &str) -> Result<(), Fault> {
    if firm_sign::valid_hex32(id) { Ok(()) } else { Err(invalid()) }
}

#[derive(Serialize)]
struct DraftView<'a> {
    id: &'a str,
    revision: &'a str,
    status: &'static str,
}

fn draft_state(submission: Option<&Submission>) -> &'static str {
    match submission.map(|s| &s.status) {
        Some(SubmissionStatus::Accepted) => "send_accepted",
        Some(SubmissionStatus::OutcomeUnknown) => "outcome_unknown",
        Some(SubmissionStatus::Rejected) => "rejected",
        Some(SubmissionStatus::NotSent) => "not_sent",
        Some(_) => "draft",
        None => "draft",
    }
}

fn view(d: &Draft) -> DraftView<'_> {
    DraftView { id: &d.id, revision: &d.revision, status: draft_state(d.submission.as_ref()) }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftInput {
    pdf: String,
    package: serde_json::Value,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    revision: Option<String>,
}

impl DraftInput {
    fn decode_pdf(&self) -> Result<Vec<u8>, Fault> {
        let pdf = zeroize::Zeroizing::new(STANDARD.decode(&self.pdf).map_err(|_| invalid())?);
        if pdf.len() > (10 << 20) {
            return Err(failure(StatusCode::PAYLOAD_TOO_LARGE, "too_large"));
        }
        if !pdf.starts_with(b"%PDF-") || !self.package.is_object() {
            return Err(invalid());
        }
        let mut pdf = pdf;
        Ok(std::mem::take(&mut *pdf))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Revision {
    revision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirm {
    revision: String,
    destination_id: String,
}

pub(super) async fn list(State(s): State<AppState>, headers: HeaderMap, uri: axum::http::Uri) -> Response {
    let access = match Access::open(&s, &headers, false).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let owner = if let Some(query) = uri.query() {
        let mut fields = url::form_urlencoded::parse(query.as_bytes());
        match (fields.next(), fields.next()) {
            (Some((key, id)), None) if key == "owner" && firm_sign::valid_hex32(&id) => id.into_owned(),
            _ => return *invalid(),
        }
    } else {
        access.identity.user_id.clone()
    };
    run(access, move |a| {
        let id = &a.sign.installation_id;
        let op = SignOperation::DraftList;
        let first = a.check(op, Phase::Admission, id, Some(&owner))?;
        let drafts = a.store.list(&[&owner]).map_err(store_error)?;
        a.phase(&first, op, Phase::Disclosure, id, Some(&owner))?;
        let views: Vec<_> = drafts
            .iter()
            .filter(|d| owner == a.identity.user_id || d.submission.is_none())
            .map(|d| DraftView { id: &d.id, revision: &d.revision, status: draft_state(d.submission.as_ref()) })
            .collect();
        Ok(fixed(StatusCode::OK, views))
    })
    .await
}

/// Filing destination after admission and disclosure checks. Shared by the JSON route and the admin page.
pub(super) struct DestinationView {
    pub destination_id: String,
    pub destination_name: String,
    pub firm_mail_ready: bool,
}

pub(super) async fn destination_view(s: &AppState, headers: &HeaderMap) -> Result<DestinationView, Fault> {
    let access = Access::open(s, headers, false).await?;
    tokio::task::spawn_blocking(move || {
        let a = access;
        let user = &a.identity.user_id;
        let id = &a.sign.installation_id;
        let op = SignOperation::DraftList;
        let first = a.check(op, Phase::Admission, id, Some(user))?;
        let d = a.sign.firm.destination(user).map_err(|e| Box::new(sign_firm_error(e)))?;
        a.phase(&first, op, Phase::Disclosure, id, Some(user))?;
        let name = d.destination_name.as_deref().filter(|name| !name.is_empty()).unwrap_or(&d.destination_id).to_owned();
        Ok(DestinationView { destination_id: d.destination_id, destination_name: name, firm_mail_ready: d.firm_mail_ready && a.sign.mail.is_some() })
    })
    .await
    .unwrap_or_else(|_| Err(failure(StatusCode::SERVICE_UNAVAILABLE, "disconnected")))
}

pub(super) async fn destination(State(s): State<AppState>, headers: HeaderMap) -> Response {
    match destination_view(&s, &headers).await {
        Ok(d) => fixed(
            StatusCode::OK,
            serde_json::json!({ "destination_id": d.destination_id, "destination_name": d.destination_name, "firm_mail_ready": d.firm_mail_ready }),
        ),
        Err(r) => *r,
    }
}

/// Firm default message template for a new draft, unfilled. Staff may read it; it holds no secret.
pub(super) async fn defaults(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let access = match Access::open(&s, &headers, false).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    run(access, |a| {
        let settings = read_firm_settings(a.firm_settings.as_deref())?;
        Ok(fixed(
            StatusCode::OK,
            serde_json::json!({ "message": settings.invite_message.as_deref().unwrap_or(crate::invite_template::DEFAULT_MESSAGE) }),
        ))
    })
    .await
}

pub(super) async fn create(State(s): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    let access = match Access::open(&s, &headers, true).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let draft: DraftInput = match input(&headers, body, firm_sign::MAX_BODY).await {
        Ok(d) => d,
        Err(r) => return *r,
    };
    run(access, |a| {
        if draft.revision.is_some() {
            return Err(invalid());
        }
        let user = &a.identity.user_id;
        let owner = draft.owner.as_deref().unwrap_or(user);
        check_id(owner)?;
        let op = SignOperation::DraftCreate;
        let target = "new";
        let first = a.check(op, Phase::Admission, target, None)?;
        let pdf = zeroize::Zeroizing::new(draft.decode_pdf()?);
        a.phase(&first, op, Phase::Effect, target, Some(owner))?;
        let mut pdf = pdf;
        let d = a.store.create(owner, user, std::mem::take(&mut *pdf), draft.package).map_err(store_error)?;
        a.phase(&first, op, Phase::Disclosure, &d.id, Some(owner))?;
        Ok(fixed(StatusCode::CREATED, view(&d)))
    })
    .await
}

pub(super) async fn read(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let access = match Access::open(&s, &headers, false).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    run(access, move |a| {
        check_id(&id)?;
        let d = a.store.read(&id).map_err(store_error)?;
        let op = SignOperation::DraftRead;
        let first = a.check(op, Phase::Admission, &id, Some(&d.owner))?;
        a.phase(&first, op, Phase::Disclosure, &id, Some(&d.owner))?;
        // Linked members can prepare drafts, but cannot see a submission's recovery state or source PDF after Send starts.
        if d.owner != a.identity.user_id && d.submission.is_some() {
            return Err(failure(StatusCode::NOT_FOUND, "not_found"));
        }
        let view = view(&d);
        let pdf = zeroize::Zeroizing::new(STANDARD.encode(&d.pdf));
        #[derive(Serialize)]
        struct Reopen<'a> {
            #[serde(flatten)]
            meta: DraftView<'a>,
            pdf: &'a str,
            package: &'a serde_json::Value,
        }
        Ok(fixed(StatusCode::OK, Reopen { meta: view, pdf: &pdf, package: &d.package }))
    })
    .await
}

pub(super) async fn save(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Response {
    let access = match Access::open(&s, &headers, true).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let draft: DraftInput = match input(&headers, body, firm_sign::MAX_BODY).await {
        Ok(d) => d,
        Err(r) => return *r,
    };
    run(access, move |a| {
        check_id(&id)?;
        let revision = draft.revision.as_deref().ok_or_else(invalid)?;
        if draft.owner.is_some() {
            return Err(invalid());
        }
        let d = a.store.read(&id).map_err(store_error)?;
        let op = SignOperation::DraftSave;
        let first = a.check(op, Phase::Admission, &id, Some(&d.owner))?;
        let mut pdf = zeroize::Zeroizing::new(draft.decode_pdf()?);
        a.phase(&first, op, Phase::Effect, &id, Some(&d.owner))?;
        let saved = a.store.save_if_revision(&id, &a.identity.user_id, revision, std::mem::take(&mut *pdf), draft.package).map_err(store_error)?;
        a.phase(&first, op, Phase::Disclosure, &id, Some(&d.owner))?;
        Ok(fixed(StatusCode::OK, view(&saved)))
    })
    .await
}

pub(super) async fn delete(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Response {
    let access = match Access::open(&s, &headers, true).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let input: Revision = match input(&headers, body, 4096).await {
        Ok(d) => d,
        Err(r) => return *r,
    };
    run(access, move |a| {
        check_id(&id)?;
        let d = a.store.read(&id).map_err(store_error)?;
        let op = SignOperation::DraftDelete;
        let first = a.check(op, Phase::Admission, &id, Some(&d.owner))?;
        a.phase(&first, op, Phase::Effect, &id, Some(&d.owner))?;
        a.store.delete_if_revision(&id, &d.owner, &input.revision).map_err(store_error)?;
        a.phase(&first, op, Phase::Disclosure, &id, Some(&d.owner))?;
        Ok(fixed(StatusCode::OK, serde_json::json!({"status": "deleted"})))
    })
    .await
}

#[derive(Serialize)]
struct NativeInput<'a> {
    pdf: &'a str,
    package: &'a serde_json::Value,
    destination_id: &'a str,
    destination_note: &'static str,
}

fn native_input(draft: &Draft, destination: &str) -> Result<Vec<u8>, DraftError> {
    let pdf = zeroize::Zeroizing::new(STANDARD.encode(&draft.pdf));
    let bytes = serde_json::to_vec(&NativeInput { pdf: &pdf, package: &draft.package, destination_id: destination, destination_note: "" })
        .map_err(|_| DraftError::Corrupt)?;
    if bytes.len() > firm_sign::MAX_BODY {
        return Err(DraftError::RecordTooLarge);
    }
    Ok(bytes)
}

pub(super) async fn send(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Response {
    let access = match Access::open(&s, &headers, true).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let confirm: Confirm = match input(&headers, body, 4096).await {
        Ok(d) => d,
        Err(r) => return *r,
    };
    run(access, move |a| {
        check_id(&id)?;
        let existing = a.store.read(&id).map_err(store_error)?;
        let owner = &existing.owner;
        let actor = &a.identity.user_id;
        a.check(SignOperation::DraftRead, Phase::Admission, &id, Some(owner))?;
        if matches!(existing.submission.as_ref().map(|s| &s.status), Some(SubmissionStatus::OutcomeUnknown | SubmissionStatus::Accepted)) {
            return Err(failure(StatusCode::CONFLICT, "outcome_unknown"));
        }
        if a.sign.mail.is_none() {
            return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "firm_mail_unavailable"));
        }
        if is_sequential_multi(&existing.package) && !sequential_entitled(&a) {
            return Err(failure(StatusCode::UNPROCESSABLE_ENTITY, "sequential_unavailable"));
        }
        mailboxes(&existing.package)?;
        // Read before reservation: unreadable firm settings must not start an irreversible send.
        let text = invitation_text(&a, &existing.package)?;
        let request_id = DraftStore::new_submission_id().map_err(store_error)?;
        let op = SignOperation::SubmissionSend;
        let first = a.check(op, Phase::Admission, &request_id, Some(owner))?;
        let destination = a.sign.firm.destination(owner).map_err(|e| Box::new(sign_firm_error(e)))?;
        if !destination.firm_mail_ready || destination.destination_id.is_empty() {
            return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "firm_mail_unavailable"));
        }
        if confirm.destination_id != destination.destination_id {
            return Err(failure(StatusCode::CONFLICT, "destination_mismatch"));
        }
        let effect = a.check(op, Phase::Effect, &request_id, Some(owner))?;
        if !effect.same_actor(&first) {
            return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "disconnected"));
        }
        let start = a
            .store
            .start_submission_for(&id, owner, &confirm.revision, request_id, |_, draft| native_input(draft, &destination.destination_id))
            .map_err(store_error)?;
        let request_id = &start.submission.request_id;
        if effect.deadline <= std::time::Instant::now() {
            a.store.resolve_submission(&id, owner, request_id, SubmissionOutcome::NotSent).map_err(store_error)?;
            return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "disconnected"));
        }
        let response = a.sign.firm.send(firm_sign::Request {
            method: firm_sign::Method::Post,
            submission_id: request_id,
            user_id: owner,
            body: &start.body,
            owner_id: Some(owner),
            actor_id: Some(actor),
        });
        let outcome = match response {
            Ok(reply) => classify(reply, &start.submission, true),
            Err(FirmError::NotSent | FirmError::Invalid) => Known::NotSent("service_unavailable"),
            Err(_) => Known::Unknown,
        };
        let outcome = settle(&a, &id, owner, &start.submission, outcome);
        a.phase(&first, op, Phase::Disclosure, request_id, Some(owner)).map_err(|_| Box::new(outcome_response(Known::Unknown)))?;
        if matches!(outcome, Known::Accepted) {
            deliver(&a, &id, owner, &start.submission, &existing.package, (text.0.as_str(), text.1.as_str()));
            a.phase(&first, op, Phase::Disclosure, request_id, Some(owner)).map_err(|_| Box::new(outcome_response(Known::Unknown)))?;
            return Ok(accepted(&a, &id));
        }
        Ok(outcome_response(outcome))
    })
    .await
}

pub(super) async fn status(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let access = match Access::open(&s, &headers, false).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    run(access, move |a| {
        check_id(&id)?;
        let draft = a.store.read(&id).map_err(store_error)?;
        let owner = draft.owner.clone();
        let Some(sub) = a.store.submission(&id, &owner).map_err(store_error)? else {
            a.check(SignOperation::DraftRead, Phase::Disclosure, &id, Some(&owner))?;
            return Ok(fixed(StatusCode::OK, serde_json::json!({"status": "draft"})));
        };
        let op = SignOperation::SubmissionRead;
        let first = a.check(op, Phase::Admission, &sub.request_id, Some(&owner))?;
        let outcome = match sub.status {
            SubmissionStatus::Accepted => Known::Accepted,
            SubmissionStatus::Rejected => Known::Rejected("rejected"),
            SubmissionStatus::NotSent => {
                a.phase(&first, op, Phase::Disclosure, &sub.request_id, Some(&owner))?;
                return Ok(fixed(StatusCode::OK, serde_json::json!({"status": "not_sent"})));
            }
            SubmissionStatus::OutcomeUnknown => match a.sign.firm.send(firm_sign::Request {
                method: firm_sign::Method::Get,
                submission_id: &sub.request_id,
                user_id: &owner,
                body: &[],
                owner_id: None,
                actor_id: None,
            }) {
                Ok(reply) => classify(reply, &sub, false),
                Err(_) => Known::Unknown,
            },
            _ => Known::Unknown,
        };
        let outcome = if sub.status == SubmissionStatus::OutcomeUnknown { settle(&a, &id, &owner, &sub, outcome) } else { outcome };
        a.phase(&first, op, Phase::Disclosure, &sub.request_id, Some(&owner))?;
        Ok(if matches!(outcome, Known::Accepted) { accepted(&a, &id) } else { outcome_response(outcome) })
    })
    .await
}

#[derive(Clone, Copy)]
enum Known {
    Accepted,
    Rejected(&'static str),
    NotSent(&'static str),
    Unknown,
}

fn classify(reply: share::Reply, sub: &Submission, post: bool) -> Known {
    #[derive(Deserialize)]
    struct Wire<'a> {
        request_id: Option<&'a str>,
        snapshot_sha256: Option<&'a str>,
        status: Option<&'a str>,
        reason: Option<&'a str>,
        error: Option<&'a str>,
    }
    let body = zeroize::Zeroizing::new(reply.body);
    let Ok(wire) = serde_json::from_slice::<Wire<'_>>(&body) else { return Known::Unknown };
    if post && reply.status == 503 && wire.status.is_none() && wire.error == Some("firm_mail_unavailable") {
        return Known::NotSent("firm_mail_unavailable");
    }
    let hash: String = sub.body_hash.iter().map(|n| format!("{n:02x}")).collect();
    if wire.request_id != Some(&sub.request_id) || wire.snapshot_sha256 != Some(&hash) {
        return Known::Unknown;
    }
    match (reply.status, wire.status, wire.reason) {
        (200, Some("send_accepted"), Some("")) => Known::Accepted,
        (429, Some("rejected"), Some("allowance_exhausted")) => Known::Rejected("allowance_exhausted"),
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
        ) => Known::Rejected("rejected"),
        _ => Known::Unknown,
    }
}

fn settle(a: &Access, draft_id: &str, owner: &str, sub: &Submission, outcome: Known) -> Known {
    let resolved = match outcome {
        Known::Accepted => SubmissionOutcome::Accepted { request_id: sub.request_id.clone(), body_hash: sub.body_hash },
        Known::Rejected(_) => SubmissionOutcome::Rejected,
        Known::NotSent(_) => SubmissionOutcome::NotSent,
        Known::Unknown => return outcome,
    };
    match a.store.resolve_submission(draft_id, owner, &sub.request_id, resolved) {
        Ok(()) => outcome,
        Err(_) => Known::Unknown,
    }
}

/// True when the package asks for sequential signing with more than one recipient.
fn is_sequential_multi(package: &serde_json::Value) -> bool {
    package.get("signing_order").and_then(serde_json::Value::as_str) == Some("sequential")
        && package.get("recipients").and_then(serde_json::Value::as_array).is_some_and(|r| r.len() > 1)
}

/// Sequential multi-signer sending is an entitlement: only a Sign plan in
/// `Active` state may send it. Fail closed: no plan configured or a failed
/// read refuses sequential sending. Single-recipient and parallel sends
/// never reach here.
fn sequential_entitled(a: &Access) -> bool {
    sequential_entitled_for(a.plan.as_ref(), &a.session)
}

fn sequential_entitled_for(plan: Option<&Arc<dyn crate::plan::PlanExchange>>, session: &str) -> bool {
    let Some(plan) = plan else { return false };
    let session = linchpin_auth_client::Secret::from_string(session.to_owned());
    matches!(plan.read(linchpin_auth_client::admission::PlanProduct::Sign, session), Ok(snap) if snap.plan == linchpin_auth_client::plan::PlanKind::Active)
}

fn mailboxes(package: &serde_json::Value) -> Result<Vec<String>, Fault> {
    let recipients = package.get("recipients").and_then(serde_json::Value::as_array).ok_or_else(invalid)?;
    if recipients.is_empty() || recipients.len() > 10 {
        return Err(invalid());
    }
    // Backstop: send() gates this on entitlement first.
    match package.get("signing_order").and_then(serde_json::Value::as_str) {
        Some("parallel" | "sequential") => {}
        _ => return Err(invalid()),
    }
    let mut expected = Vec::with_capacity(recipients.len());
    for recipient in recipients {
        let email = recipient.get("email").and_then(serde_json::Value::as_str).ok_or_else(invalid)?;
        let email = linchpin_sendmail::recipient(email).map_err(|_| invalid())?;
        if expected.contains(&email) {
            return Err(invalid());
        }
        expected.push(email);
    }
    Ok(expected)
}

/// No store configured means the built-in defaults. A configured but unreadable store
/// is an error: callers must not silently change the invitation text.
fn read_firm_settings(store: Option<&crate::firm_settings::FirmSettingsStore>) -> Result<crate::firm_settings::FirmSettings, Fault> {
    let Some(store) = store else { return Ok(Default::default()) };
    store.read().map_err(|_| failure(StatusCode::SERVICE_UNAVAILABLE, "firm_settings_unavailable"))
}

/// Filled invitation subject and message, read before any irreversible step.
/// An absent draft `message` (legacy) takes the firm default. A present draft
/// `message` is used exactly, even when blank.
fn invitation_text(a: &Access, package: &serde_json::Value) -> Result<(String, String), Fault> {
    use crate::invite_template::{DEFAULT_SUBJECT, Fields, fill};
    let settings = read_firm_settings(a.firm_settings.as_deref())?;
    let text = |key: &str| package.get(key).and_then(serde_json::Value::as_str);
    let fields = Fields {
        sender_name: &a.identity.profile.display_name,
        document_title: text("title").filter(|t| !t.trim().is_empty()).unwrap_or("a document"),
        firm_name: settings.firm_name.as_deref().unwrap_or(""),
    };
    let mut subject = fill(settings.invite_subject.as_deref().unwrap_or(DEFAULT_SUBJECT), &fields);
    // A long draft title must not make every invitation fail: cut at a character boundary.
    if subject.len() > sign_mail::SUBJECT_MAX_BYTES {
        let cut = (0..=sign_mail::SUBJECT_MAX_BYTES).rev().find(|&i| subject.is_char_boundary(i)).unwrap_or(0);
        subject.truncate(cut);
    }
    let template = message_template(package.get("message"), settings.invite_message.as_deref()).ok_or_else(invalid)?;
    Ok((subject, fill(template, &fields)))
}

/// Draft `message` wins when present, even blank; absent (or null) falls back to the firm default.
/// `None` means the draft value is present but not a string.
fn message_template<'a>(draft: Option<&'a serde_json::Value>, firm: Option<&'a str>) -> Option<&'a str> {
    use crate::invite_template::DEFAULT_MESSAGE;
    match draft.filter(|v| !v.is_null()) {
        None => Some(firm.unwrap_or(DEFAULT_MESSAGE)),
        Some(v) => v.as_str(),
    }
}

/// Only mail slots that have never been attempted. Read/status never calls this.
fn deliver(a: &Access, id: &str, owner: &str, sub: &Submission, package: &serde_json::Value, (subject, message): (&str, &str)) {
    let Some(mail) = &a.sign.mail else { return };
    let Ok(expected) = mailboxes(package) else { return };
    let request = &sub.request_id;
    let Ok(recipients) = a.sign.firm.recipients(request, owner) else { return };
    if recipients.len() != expected.len() {
        return;
    }
    let mut mapped = vec![None; expected.len()];
    for recipient in recipients {
        let Ok(slot) = usize::try_from(recipient.signing_order.saturating_sub(1)) else { return };
        if recipient.signing_order < 1 || recipient.id == 0 || mapped.contains(&Some(recipient.id)) {
            return;
        }
        let Some(email) = expected.get(slot) else { return };
        if linchpin_sendmail::recipient(&recipient.email).as_ref() != Ok(email) || mapped[slot].replace(recipient.id).is_some() {
            return;
        }
    }
    for (index, (email, recipient)) in expected.iter().zip(mapped).enumerate() {
        let (Ok(slot), Some(recipient)) = (u8::try_from(index), recipient) else { continue };
        if sub.invitations[index].is_some() {
            continue;
        }
        let Ok(link) = a.sign.firm.recipient_link(request, owner, recipient) else { continue };
        if a.check(SignOperation::SubmissionSend, Phase::Effect, request, Some(owner)).is_err() {
            break;
        }
        if a.store
            .reserve_ledger_entry(id, owner, request, crate::sign_drafts::LedgerKind::Invitation, crate::sign_drafts::LedgerSlot::Index(slot))
            .is_err()
        {
            continue;
        }
        let outcome =
            sign_mail::send_invitation(mail.as_ref(), &a.identity.profile.display_name, &a.identity.profile.email, email, &link, subject, message);
        let finished = match outcome {
            DeliveryOutcome::Accepted => crate::sign_drafts::LedgerOutcome::Accepted,
            DeliveryOutcome::Failed => crate::sign_drafts::LedgerOutcome::Failed,
            DeliveryOutcome::Uncertain => continue,
        };
        let _ = a.store.finish_ledger_entry(
            id,
            owner,
            request,
            crate::sign_drafts::LedgerKind::Invitation,
            crate::sign_drafts::LedgerSlot::Index(slot),
            finished,
        );
    }
}

fn accepted(a: &Access, id: &str) -> Response {
    let mail = a
        .store
        .read(id)
        .ok()
        .and_then(|draft| {
            let count = mailboxes(&draft.package).ok()?.len();
            let sub = draft.submission?;
            let states = sub.invitations.get(..count)?;
            Some(if states.contains(&Some(InvitationStatus::Uncertain)) {
                "uncertain"
            } else if states.contains(&None) {
                "pending"
            } else if states.contains(&Some(InvitationStatus::Failed)) {
                "failed"
            } else {
                "accepted"
            })
        })
        .unwrap_or("uncertain");
    fixed(StatusCode::OK, serde_json::json!({"status": "send_accepted", "mail": mail}))
}

pub(super) async fn invitations(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Response {
    #[derive(Deserialize, Default)]
    #[serde(deny_unknown_fields, default)]
    struct InvitationBody {
        kind: Option<InvitationBodyKind>,
        slot: Option<u8>,
        confirm_duplicate: Option<bool>,
    }
    #[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
    #[serde(rename_all = "snake_case")]
    enum InvitationBodyKind {
        Invitation,
        CompletedCopy,
        OwnerNotice,
    }
    let access = match Access::open(&s, &headers, true).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let parsed: InvitationBody = match bounded(body, 4096).await {
        Ok(bytes) if bytes.is_empty() => InvitationBody::default(),
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(b) => b,
            Err(_) => return *invalid(),
        },
        Err(r) => return *r,
    };
    let kind = parsed.kind.unwrap_or(InvitationBodyKind::Invitation);
    let slot = parsed.slot.unwrap_or(0);
    let confirm_duplicate = parsed.confirm_duplicate.unwrap_or(false);
    run(access, move |a| {
        check_id(&id)?;
        let draft = a.store.read(&id).map_err(store_error)?;
        let owner = draft.owner.clone();
        let sub = a.store.submission(&id, &owner).map_err(store_error)?;
        let Some(sub) = sub.filter(|s| s.status == SubmissionStatus::Accepted) else {
            return Err(failure(StatusCode::CONFLICT, "not_accepted"));
        };
        if slot >= 10 {
            return Err(invalid());
        }
        match kind {
            InvitationBodyKind::CompletedCopy | InvitationBodyKind::OwnerNotice => {
                // TODO(PR6): load filed record and attach PDF.
                return Err(failure(StatusCode::NOT_IMPLEMENTED, "not_implemented"));
            }
            InvitationBodyKind::Invitation => {}
        }
        if sub.ledger.iter().any(|e| {
            e.kind == crate::sign_drafts::LedgerKind::Invitation && e.slot == crate::sign_drafts::LedgerSlot::Index(slot) && e.outcome.is_none()
        }) && !confirm_duplicate
        {
            return Err(failure(StatusCode::CONFLICT, "confirm_required"));
        }
        let op = SignOperation::SubmissionSend;
        let first = a.check(op, Phase::Admission, &sub.request_id, Some(&owner))?;
        if a.sign.mail.is_none() {
            return Err(failure(StatusCode::SERVICE_UNAVAILABLE, "firm_mail_unavailable"));
        }
        let text = invitation_text(&a, &draft.package)?;
        deliver_slot(&a, &id, &owner, &sub, &draft.package, (text.0.as_str(), text.1.as_str()), (slot, confirm_duplicate));
        a.phase(&first, op, Phase::Disclosure, &sub.request_id, Some(&owner))?;
        Ok(accepted(&a, &id))
    })
    .await
}

/// Deliver one slot through the ledger: reserve before the mail call, finish after.
fn deliver_slot(
    a: &Access,
    id: &str,
    owner: &str,
    sub: &Submission,
    package: &serde_json::Value,
    (subject, message): (&str, &str),
    (slot, confirm_duplicate): (u8, bool),
) {
    let Some(mail) = &a.sign.mail else { return };
    let Ok(expected) = mailboxes(package) else { return };
    let Some(email) = expected.get(usize::from(slot)) else { return };
    let request = &sub.request_id;
    let Ok(recipients) = a.sign.firm.recipients(request, owner) else { return };
    let Some(recipient) =
        recipients.iter().find(|r| r.signing_order == i32::from(slot) + 1 && linchpin_sendmail::recipient(&r.email).as_ref() == Ok(email))
    else {
        return;
    };
    let existing =
        sub.ledger.iter().find(|e| e.kind == crate::sign_drafts::LedgerKind::Invitation && e.slot == crate::sign_drafts::LedgerSlot::Index(slot));
    if let Some(entry) = existing
        && (entry.outcome.is_some() || !confirm_duplicate)
    {
        return;
    }
    let Ok(link) = a.sign.firm.recipient_link(request, owner, recipient.id) else { return };
    if a.check(SignOperation::SubmissionSend, Phase::Effect, request, Some(owner)).is_err() {
        return;
    }
    let reserved = if existing.is_some() {
        a.store.increment_ledger_attempts(id, owner, request, crate::sign_drafts::LedgerKind::Invitation, crate::sign_drafts::LedgerSlot::Index(slot))
    } else {
        a.store.reserve_ledger_entry(id, owner, request, crate::sign_drafts::LedgerKind::Invitation, crate::sign_drafts::LedgerSlot::Index(slot))
    };
    if reserved.is_err() {
        return;
    }
    let outcome =
        sign_mail::send_invitation(mail.as_ref(), &a.identity.profile.display_name, &a.identity.profile.email, email, &link, subject, message);
    let finished = match outcome {
        DeliveryOutcome::Accepted => crate::sign_drafts::LedgerOutcome::Accepted,
        DeliveryOutcome::Failed => crate::sign_drafts::LedgerOutcome::Failed,
        DeliveryOutcome::Uncertain => return,
    };
    let _ = a.store.finish_ledger_entry(
        id,
        owner,
        request,
        crate::sign_drafts::LedgerKind::Invitation,
        crate::sign_drafts::LedgerSlot::Index(slot),
        finished,
    );
}

fn record_store(a: &Access) -> Result<Arc<crate::sign_records::RecordStore>, Fault> {
    a.sign.records.clone().ok_or_else(|| failure(StatusCode::NOT_FOUND, "not_found"))
}

fn record_error(e: crate::sign_records::RecordError) -> Fault {
    Box::new(match e {
        crate::sign_records::RecordError::NotFound => api_error(StatusCode::NOT_FOUND, "not_found"),
        crate::sign_records::RecordError::TooLarge => api_error(StatusCode::BAD_GATEWAY, "provider_error"),
        crate::sign_records::RecordError::Corrupt | crate::sign_records::RecordError::Io(_) => {
            api_error(StatusCode::SERVICE_UNAVAILABLE, "disconnected")
        }
    })
}

pub(super) async fn records_list(State(s): State<AppState>, headers: HeaderMap, uri: axum::http::Uri) -> Response {
    let access = match Access::open(&s, &headers, false).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let owner = if let Some(query) = uri.query() {
        let mut fields = url::form_urlencoded::parse(query.as_bytes());
        match (fields.next(), fields.next()) {
            (Some((key, id)), None) if key == "owner" && firm_sign::valid_hex32(&id) => id.into_owned(),
            _ => return *invalid(),
        }
    } else {
        access.identity.user_id.clone()
    };
    run(access, move |a| {
        let store = record_store(&a)?;
        let id = &a.sign.installation_id;
        let op = SignOperation::RecordList;
        let first = a.check(op, Phase::Admission, id, Some(&owner))?;
        let records = store.list().map_err(record_error)?;
        a.phase(&first, op, Phase::Disclosure, id, Some(&owner))?;
        let views: Vec<_> = records
            .iter()
            .filter(|m| m.owner_id == owner)
            .map(|m| {
                serde_json::json!({"id": m.id, "title": m.title, "owner_id": m.owner_id, "filed_at": m.filed_at, "signing_order": m.signing_order})
            })
            .collect();
        Ok(fixed(StatusCode::OK, views))
    })
    .await
}

pub(super) async fn record_meta(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let access = match Access::open(&s, &headers, false).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    run(access, move |a| {
        check_id(&id)?;
        let store = record_store(&a)?;
        let Some(meta) = store.read_meta(&id).map_err(record_error)? else {
            return Err(failure(StatusCode::NOT_FOUND, "not_found"));
        };
        let op = SignOperation::RecordRead;
        let first = a.check(op, Phase::Admission, &id, Some(&meta.owner_id))?;
        a.phase(&first, op, Phase::Disclosure, &id, Some(&meta.owner_id))?;
        Ok(fixed(StatusCode::OK, meta))
    })
    .await
}

pub(super) async fn record_artifact(State(s): State<AppState>, Path((id, kind)): Path<(String, String)>, headers: HeaderMap) -> Response {
    let access = match Access::open(&s, &headers, false).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    run(access, move |a| {
        check_id(&id)?;
        let kind = match kind.as_str() {
            "signed" => firm_sign::ArtifactKind::Signed,
            "certificate" => firm_sign::ArtifactKind::Certificate,
            "audit-log" => firm_sign::ArtifactKind::AuditLog,
            _ => return Err(invalid()),
        };
        let store = record_store(&a)?;
        let Some(meta) = store.read_meta(&id).map_err(record_error)? else {
            return Err(failure(StatusCode::NOT_FOUND, "not_found"));
        };
        let op = SignOperation::RecordRead;
        let first = a.check(op, Phase::Admission, &id, Some(&meta.owner_id))?;
        let bytes = store.read_artifact(&id, kind).map_err(record_error)?;
        a.phase(&first, op, Phase::Disclosure, &id, Some(&meta.owner_id))?;
        let mut resp = Response::new(Body::from(bytes));
        *resp.status_mut() = StatusCode::OK;
        let headers = resp.headers_mut();
        for (key, value) in [(header::CONTENT_TYPE, "application/pdf"), (header::CACHE_CONTROL, "no-store"), (NOSNIFF, "nosniff")] {
            if let Ok(v) = value.parse() {
                headers.insert(key, v);
            }
        }
        if let Ok(v) = format!("attachment; filename=\"{}.pdf\"", kind.as_path()).parse() {
            headers.insert(header::CONTENT_DISPOSITION, v);
        }
        Ok(resp)
    })
    .await
}

pub(super) async fn record_delete(State(s): State<AppState>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Response {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ConfirmDelete {
        confirm: bool,
    }
    let access = match Access::open(&s, &headers, true).await {
        Ok(a) => a,
        Err(r) => return *r,
    };
    let parsed = input::<ConfirmDelete>(&headers, body, 4096).await;
    let parsed = match parsed {
        Ok(p) if p.confirm => p,
        Ok(_) => return api_error(StatusCode::BAD_REQUEST, "confirm_required"),
        Err(r) => return *r,
    };
    let _ = parsed;
    run(access, move |a| {
        check_id(&id)?;
        let store = record_store(&a)?;
        let Some(meta) = store.read_meta(&id).map_err(record_error)? else {
            return Err(failure(StatusCode::NOT_FOUND, "not_found"));
        };
        let op = SignOperation::RecordDelete;
        let first = a.check(op, Phase::Admission, &id, Some(&meta.owner_id))?;
        a.phase(&first, op, Phase::Effect, &id, Some(&meta.owner_id))?;
        store.delete(&id, &a.identity.user_id).map_err(record_error)?;
        a.phase(&first, op, Phase::Disclosure, &id, Some(&meta.owner_id))?;
        Ok((StatusCode::NO_CONTENT, [(header::CACHE_CONTROL, "no-store")]).into_response())
    })
    .await
}

fn outcome_response(outcome: Known) -> Response {
    match outcome {
        Known::Accepted => fixed(StatusCode::OK, serde_json::json!({"status": "send_accepted"})),
        Known::Rejected("allowance_exhausted") => api_error(StatusCode::TOO_MANY_REQUESTS, "allowance_exhausted"),
        Known::Rejected(code) => api_error(StatusCode::UNPROCESSABLE_ENTITY, code),
        Known::NotSent(code) => api_error(StatusCode::SERVICE_UNAVAILABLE, code),
        Known::Unknown => api_error(StatusCode::CONFLICT, "outcome_unknown"),
    }
}

#[cfg(test)]
mod tests {
    use super::{is_sequential_multi, message_template, sequential_entitled_for};
    use crate::invite_template::DEFAULT_MESSAGE;
    use crate::plan::{PlanBridgeError, PlanExchange};
    use linchpin_auth_client::{
        Secret,
        admission::PlanProduct,
        plan::{PlanKind, PlanSnapshot},
    };
    use serde_json::json;
    use std::sync::Arc;

    fn package(order: Option<&str>, recipients: usize) -> serde_json::Value {
        let mut v = json!({ "recipients": vec![json!({}); recipients] });
        if let Some(o) = order {
            v["signing_order"] = json!(o);
        }
        v
    }

    #[test]
    fn is_sequential_multi_only_for_sequential_with_multiple() {
        assert!(is_sequential_multi(&package(Some("sequential"), 2)));
        assert!(!is_sequential_multi(&package(Some("sequential"), 1)));
        assert!(!is_sequential_multi(&package(Some("parallel"), 2)));
        assert!(!is_sequential_multi(&package(None, 2)));
        assert!(!is_sequential_multi(&json!({})));
    }

    struct StubPlan(Result<PlanKind, PlanBridgeError>);
    impl PlanExchange for StubPlan {
        fn read(&self, _product: PlanProduct, _session: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
            self.0.map(|plan| PlanSnapshot {
                plan,
                used: 0,
                limit: None,
                remaining: None,
                resets_at: 0,
                observed_at: 0,
                entitlement_expires_at: None,
            })
        }
        fn activate(&self, _product: PlanProduct, _session: Secret, _receipt: &str) -> Result<PlanSnapshot, PlanBridgeError> {
            Err(PlanBridgeError::Unavailable)
        }
        fn admit_activation(&self, _product: PlanProduct, _session: Secret) -> Result<(), PlanBridgeError> {
            Err(PlanBridgeError::Unavailable)
        }
    }

    fn entitled(result: Result<PlanKind, PlanBridgeError>) -> bool {
        let plan: Arc<dyn PlanExchange> = Arc::new(StubPlan(result));
        sequential_entitled_for(Some(&plan), "session")
    }

    #[test]
    fn sequential_entitled_only_for_active_plan() {
        assert!(entitled(Ok(PlanKind::Active)));
        assert!(!entitled(Ok(PlanKind::Free)));
        assert!(!entitled(Ok(PlanKind::Expired)));
        assert!(!entitled(Err(PlanBridgeError::Unavailable)));
        assert!(!sequential_entitled_for(None, "session"));
    }

    #[test]
    fn absent_draft_message_takes_firm_default() {
        assert_eq!(message_template(None, Some("Firm text")), Some("Firm text"));
        assert_eq!(message_template(None, None), Some(DEFAULT_MESSAGE));
        assert_eq!(message_template(Some(&json!(null)), Some("Firm text")), Some("Firm text"));
    }

    #[test]
    fn present_draft_message_is_kept_even_when_blank() {
        let blank = json!("   ");
        assert_eq!(message_template(Some(&blank), Some("Firm text")), Some("   "));
        let empty = json!("");
        assert_eq!(message_template(Some(&empty), None), Some(""));
    }

    #[test]
    fn non_string_draft_message_is_refused() {
        assert_eq!(message_template(Some(&json!(3)), Some("Firm text")), None);
    }
}
