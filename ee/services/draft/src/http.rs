//! The staff routes. IDs and revisions travel only in the JSON body, never in a URL.
//!
//! Each request goes in this order: request shape, Auth Admission, plugin access and
//! licence, Auth Effect immediately before a change, the store, Auth Disclosure, reply.
//! Log lines are fixed text: `log` takes only `&'static str`.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, post};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use linchpin_auth_client::Secret;
use linchpin_auth_client::admission::{AdmissionError, DraftGrant, DraftOperation as Op, Phase};
use linchpin_draft_contract::Values;
use linchpin_draft_contract::firm::TrustedKey;
use linchpin_draft_document::firm::Piece;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::access::{Auth, PluginAccess, Plugins};
use crate::assistant::Hosted;

mod assistant;
use crate::apply_child::{Applied, ApplyRunner};
use crate::audit::{AuditAction, AuditKind};
use crate::docx::{MAX_DOCX_BYTES, append_proposal};
use crate::error::Error;
use crate::ids::Id;
use crate::records::{
    ContentValues, DraftSummary, ListOutcome, MAX_SOURCES_BYTES, MAX_VALUES_BYTES, ProceedingLink, ProceedingSummary, Source, ValuesFrom,
};
use crate::store::{PackageFiles, SaveKind, Store, TemplateSummary};

/// Requests that hold a DOCX or form values at one time, in the body or in the reply.
pub const MAX_LARGE_REQUESTS: usize = 4;
const MAX_ASSISTANT_REQUESTS: usize = 3;
const LARGE_WAIT: Duration = Duration::from_secs(5);
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
/// The target that Auth sees for a record that has no ID yet, as in Sign.
const NEW: &str = "new";

pub struct Service {
    store: Mutex<Store>,
    auth: Box<dyn Auth>,
    plugins: Box<dyn Plugins>,
    installation: String,
    apply: ApplyRunner,
    large_slots: Arc<Semaphore>,
    assistant_slots: Arc<Semaphore>,
    /// The keys that may sign a firm template. With none, no package is accepted.
    template_keys: Vec<TrustedKey>,
    assistant: Option<assistant::Assistant>,
}

#[derive(Debug)]
enum Fail {
    Invalid,
    ContentType,
    TooLarge,
    Denied,
    NotFound,
    LicenceInactive,
    Unavailable,
    /// The change was committed, or may be, and Auth did not confirm the reply.
    OutcomeUnknown,
    Store(Error),
    Assistant(StatusCode, Value),
}
type Outcome<T> = Result<T, Fail>;

impl From<Error> for Fail {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound => Self::NotFound,
            error => Self::Store(error),
        }
    }
}

impl From<AdmissionError> for Fail {
    fn from(error: AdmissionError) -> Self {
        match error {
            AdmissionError::Denied => Self::Denied,
            AdmissionError::Unavailable => {
                log("auth gave no valid answer");
                Self::Unavailable
            }
        }
    }
}

/// For an existing record: a refusal by Auth must look like an unknown ID.
fn hide(fail: Fail) -> Fail {
    if matches!(fail, Fail::Denied) { Fail::NotFound } else { fail }
}

fn log(line: &'static str) {
    eprintln!("draft: {line}");
}

/// The standard panic message can hold document text, for example from a string slice.
pub fn log_panics_without_text() {
    std::panic::set_hook(Box::new(|info| match info.location() {
        Some(at) => eprintln!("draft: internal error at {}:{}", at.file(), at.line()),
        None => log("internal error"),
    }));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Licence {
    Needed,
    NotNeeded,
}

impl Service {
    pub fn new(store: Store, auth: impl Auth, plugins: impl Plugins, installation: String, apply: ApplyRunner) -> Self {
        Self {
            store: Mutex::new(store),
            auth: Box::new(auth),
            plugins: Box::new(plugins),
            installation,
            apply,
            large_slots: Arc::new(Semaphore::new(MAX_LARGE_REQUESTS)),
            assistant_slots: Arc::new(Semaphore::new(MAX_ASSISTANT_REQUESTS)),
            template_keys: Vec::new(),
            assistant: None,
        }
    }

    #[must_use]
    pub fn with_template_keys(mut self, keys: Vec<TrustedKey>) -> Self {
        self.template_keys = keys;
        self
    }

    #[must_use]
    pub fn with_template_assistant(mut self, hosted: impl Hosted + 'static) -> Self {
        self.assistant = Some(assistant::Assistant::new(hosted));
        self
    }

    /// Deletes what is past its recovery time. An error does not stop the service.
    pub fn purge(&self) {
        if self.store().purge_expired().is_err() {
            log("purge failed");
        }
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        // A panic is the same as a crash for the store: its files are safe at every step.
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One Auth decision, for the named owner, that is still valid now.
    fn check(&self, token: &Secret, op: Op, phase: Phase, target: &str, owner: Option<&Id>) -> Outcome<DraftGrant> {
        let grant = self.auth.check(token, op, phase, target, owner.map(Id::as_str))?;
        if let Some(owner) = owner {
            let linked = (grant.user_id != owner.as_str()).then_some(owner.as_str());
            if grant.owner_user_id.as_deref() != linked {
                return Err(Fail::Denied);
            }
        }
        in_time(&grant)?;
        Ok(grant)
    }

    /// Admission for an existing record; its owner comes from the store. Auth is also asked
    /// for an unknown ID, with an owner that is no member: without that, a stopped Auth
    /// would give another reply for an unknown ID than for a real one.
    fn admit_record(&self, token: &Secret, kind: AuditKind, op: Op, id: &Id) -> Outcome<(DraftGrant, Id)> {
        let owner = match self.store().owner_of(kind, id) {
            Ok(owner) => Some(owner),
            Err(Error::NotFound) => None,
            Err(Error::Damaged) => {
                // Without an owner nobody can be admitted. The list reports the damage.
                log("a record is damaged");
                None
            }
            Err(error) => return Err(error.into()),
        };
        let grant = self.check(token, op, Phase::Admission, id.as_str(), Some(&owner.unwrap_or(Id::SYSTEM))).map_err(hide)?;
        Ok((grant, owner.ok_or(Fail::NotFound)?))
    }

    /// The same person can read the proceeding, and it has the owner of the document. So no client
    /// data moves from one owner to another.
    fn admit_linked(&self, token: &Secret, first: &DraftGrant, owner: &Id, link: &ProceedingLink) -> Outcome<()> {
        let (read, linked_owner) = self.admit_record(token, AuditKind::Proceeding, Op::ProceedingRead, &link.id)?;
        if linked_owner == *owner && read.same_actor(first) { Ok(()) } else { Err(Fail::NotFound) }
    }

    /// The plugin approval, staff access and licence. Returns the person for the store.
    fn admit_plugin(&self, grant: &DraftGrant, licence: Licence) -> Outcome<Id> {
        let (person, active) = self.plugin_state(grant)?;
        if licence == Licence::Needed && !active { Err(Fail::LicenceInactive) } else { Ok(person) }
    }

    /// The person, and whether the licence is active. A person without Draft access is refused.
    fn plugin_state(&self, grant: &DraftGrant) -> Outcome<(Id, bool)> {
        let (person, answer) = self.plugin_answer(grant)?;
        Ok((person, answer.licence_active))
    }

    fn plugin_answer(&self, grant: &DraftGrant) -> Outcome<(Id, PluginAccess)> {
        let person = Id::parse(&grant.user_id).map_err(|_| Fail::Denied)?;
        let Some(answer) = self.plugins.access(&person) else {
            log("the plugin service gave no valid answer");
            return Err(Fail::Unavailable);
        };
        if !answer.access {
            return Err(Fail::Denied);
        }
        Ok((person, answer))
    }

    /// Admission for a request that is the caller's own: a template operation. A Draft link gives
    /// nothing, so the caller must be the person that Auth admits.
    fn admit_caller(&self, token: &Secret, op: Op, target: &str, caller: &Id) -> Outcome<(DraftGrant, Id, PluginAccess)> {
        let first = self.check(token, op, Phase::Admission, target, Some(caller))?;
        if first.user_id != caller.as_str() {
            return Err(Fail::Denied);
        }
        let (person, answer) = self.plugin_answer(&first)?;
        Ok((first, person, answer))
    }

    /// Admission for an import or a publish: the tick of the administrator, and the licence.
    fn admit_publisher(&self, token: &Secret, op: Op, target: &str, caller: &Id) -> Outcome<(DraftGrant, Id)> {
        let (first, person, answer) = self.admit_caller(token, op, target, caller)?;
        require_publisher(answer)?;
        Ok((first, person))
    }

    /// Disclosure for a read. Nothing has changed, so a refusal is a plain refusal.
    fn disclose(&self, token: &Secret, first: &DraftGrant, op: Op, target: &str, owner: &Id) -> Outcome<()> {
        let last = self.check(token, op, Phase::Disclosure, target, Some(owner))?;
        if last.same_actor(first) { Ok(()) } else { Err(Fail::Denied) }
    }

    /// Disclosure after a commit. The change exists, so a refusal must not say "refused".
    /// Both grants name the owner, so the strict comparison is right for creates too.
    fn disclose_commit(&self, token: &Secret, effect: &DraftGrant, op: Op, id: &Id, owner: &Id) -> Outcome<()> {
        match self.check(token, op, Phase::Disclosure, id.as_str(), Some(owner)) {
            Ok(last) if last.same_actor(effect) && last.same_actor_create(effect) => Ok(()),
            _ => Err(Fail::OutcomeUnknown),
        }
    }

    /// Effect, commit and Disclosure for a change of an existing record.
    fn change<T>(
        &self,
        token: &Secret,
        first: &DraftGrant,
        op: Op,
        id: &Id,
        owner: &Id,
        work: impl FnOnce(&mut Store) -> Result<T, Error>,
    ) -> Outcome<T> {
        let effect = self.effect(token, first, op, id, owner)?;
        let done = self.commit(&effect, work)?;
        self.disclose_commit(token, &effect, op, id, owner)?;
        Ok(done)
    }

    fn effect(&self, token: &Secret, first: &DraftGrant, op: Op, id: &Id, owner: &Id) -> Outcome<DraftGrant> {
        let effect = self.check(token, op, Phase::Effect, id.as_str(), Some(owner)).map_err(hide)?;
        if effect.same_actor(first) { Ok(effect) } else { Err(Fail::NotFound) }
    }

    /// Effect, commit and Disclosure for a new record. Admission named no owner.
    fn create(&self, token: &Secret, first: &DraftGrant, op: Op, owner: &Id, work: impl FnOnce(&mut Store) -> Result<Id, Error>) -> Outcome<Reply> {
        let effect = self.check(token, op, Phase::Effect, NEW, Some(owner))?;
        if !effect.same_actor_create(first) {
            return Err(Fail::Denied);
        }
        let id = self.commit(&effect, work)?;
        self.disclose_commit(token, &effect, op, &id, owner)?;
        Ok((StatusCode::CREATED, json!({"id": id, "revision": 1})))
    }

    fn commit<T>(&self, effect: &DraftGrant, work: impl FnOnce(&mut Store) -> Result<T, Error>) -> Outcome<T> {
        let mut store = self.store();
        // The wait for the store counts: an old decision must not permit a change.
        in_time(effect)?;
        Ok(work(&mut store)?)
    }
}

fn require_publisher(answer: PluginAccess) -> Outcome<()> {
    if !answer.templates {
        return Err(Fail::Denied);
    }
    if !answer.licence_active {
        return Err(Fail::LicenceInactive);
    }
    Ok(())
}

fn in_time(grant: &DraftGrant) -> Outcome<()> {
    if Instant::now() < grant.deadline { Ok(()) } else { Err(Fail::Unavailable) }
}

/// The only caller of Apply. The child runs without the store lock; Auth Effect comes after it,
/// immediately before the commit.
fn run_apply(service: &Service, effect: impl FnOnce() -> Outcome<DraftGrant>, person: &Id, body: ApplyDocument) -> Outcome<(Applied, DraftGrant)> {
    let from = match (body.linked_proceeding, &body.proceeding) {
        (Some(link), None) => ValuesFrom::Proceeding(link),
        (None, Some(_)) => ValuesFrom::Request,
        (None, None) => ValuesFrom::Draft,
        (Some(_), Some(_)) => return Err(Fail::Invalid),
    };
    let values = ContentValues { proceeding: body.proceeding.unwrap_or_default(), details: body.details, kept: body.kept, sources: Vec::new() };
    service.apply.apply(&service.store, person, &body.id, body.revision, values, from, effect, in_time)
}

type Reply = (StatusCode, Value);

fn ok(value: Value) -> Outcome<Reply> {
    Ok((StatusCode::OK, value))
}

// ---- transport ----

#[derive(Clone, Copy)]
enum Size {
    /// IDs and revisions only.
    Small,
    /// Small request with large document processing or a large reply.
    SmallWithLargeWork,
    Values,
    Docx,
}

impl Size {
    fn limit(self) -> usize {
        match self {
            Self::Small | Self::SmallWithLargeWork => 1024,
            Self::Values => MAX_VALUES_BYTES + 1024,
            Self::Docx => MAX_DOCX_BYTES.div_ceil(3) * 4 + MAX_SOURCES_BYTES + 1024,
        }
    }
    fn large(self) -> bool {
        !matches!(self, Self::Small)
    }
}

pub fn routes(service: Arc<Service>) -> Router {
    Router::new()
        .route("/staff/v1/owners", route(Size::Small, owners))
        .merge(assistant::routes())
        .route("/staff/v1/templates/import", route(Size::Docx, template_import))
        .route("/staff/v1/templates/list", route(Size::Small, template_list))
        .route("/staff/v1/templates/read", route(Size::SmallWithLargeWork, template_read))
        .route("/staff/v1/templates/publish", route(Size::SmallWithLargeWork, template_publish))
        .route("/staff/v1/templates/withdraw", route(Size::Small, template_withdraw))
        .route("/staff/v1/templates/delete", route(Size::Small, template_delete))
        .route("/staff/v1/documents/create", route(Size::Values, document_create))
        .route("/staff/v1/documents/copy", route(Size::Docx, document_copy))
        .route("/staff/v1/documents/list", route(Size::Small, document_list))
        .route("/staff/v1/documents/read", route(Size::SmallWithLargeWork, document_read))
        .route("/staff/v1/documents/save", route(Size::Docx, document_save))
        .route("/staff/v1/documents/append-proposal", route(Size::Values, document_append_proposal))
        .route("/staff/v1/documents/apply", route(Size::Values, document_apply))
        .route("/staff/v1/documents/keep-values", route(Size::Small, document_keep_values))
        .route("/staff/v1/documents/export", route(Size::SmallWithLargeWork, document_export))
        .route("/staff/v1/documents/delete", route(Size::Small, document_delete))
        .route("/staff/v1/documents/recover", route(Size::Small, document_recover))
        .route("/staff/v1/documents/versions/read", route(Size::SmallWithLargeWork, version_read))
        .route("/staff/v1/documents/versions/restore", route(Size::Small, version_restore))
        .route("/staff/v1/proceedings/create", route(Size::Values, proceeding_create))
        .route("/staff/v1/proceedings/list", route(Size::Small, proceeding_list))
        .route("/staff/v1/proceedings/read", route(Size::SmallWithLargeWork, proceeding_read))
        .route("/staff/v1/proceedings/save", route(Size::Values, proceeding_save))
        .route("/staff/v1/proceedings/delete", route(Size::Small, proceeding_delete))
        .route("/staff/v1/proceedings/recover", route(Size::Small, proceeding_recover))
        .fallback(|| async { failure(Fail::NotFound) })
        .method_not_allowed_fallback(|| async { failure(Fail::NotFound) })
        .with_state(service)
}

fn route<B: DeserializeOwned + Send + 'static>(size: Size, work: fn(&Service, &Secret, B) -> Outcome<Reply>) -> MethodRouter<Arc<Service>> {
    route_with_slots(size, |service| &service.large_slots, work)
}

fn route_with_slots<B: DeserializeOwned + Send + 'static>(
    size: Size,
    slots: fn(&Service) -> &Arc<Semaphore>,
    work: fn(&Service, &Secret, B) -> Outcome<Reply>,
) -> MethodRouter<Arc<Service>> {
    post(move |State(service): State<Arc<Service>>, request: Request| async move {
        let pool = slots(&service).clone();
        handle(service, request, size, pool, work).await.unwrap_or_else(failure)
    })
}

async fn handle<B: DeserializeOwned + Send + 'static>(
    service: Arc<Service>,
    request: Request,
    size: Size,
    pool: Arc<Semaphore>,
    work: fn(&Service, &Secret, B) -> Outcome<Reply>,
) -> Outcome<Response> {
    let (parts, body) = request.into_parts();
    let token = bearer(&parts.headers).ok_or(Fail::Denied)?;
    if !single_header(&parts.headers, header::CONTENT_TYPE)
        .is_some_and(|value| value.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json")))
    {
        return Err(Fail::ContentType);
    }
    let permit = if size.large() {
        let slot = tokio::time::timeout(LARGE_WAIT, pool.acquire_owned()).await;
        Some(slot.ok().and_then(Result::ok).ok_or(Fail::Unavailable)?)
    } else {
        None
    };
    let bytes = tokio::time::timeout(BODY_TIMEOUT, to_bytes(body, size.limit())).await.map_err(|_| Fail::Invalid)?.map_err(|_| Fail::TooLarge)?;
    tokio::task::spawn_blocking(move || {
        let body: B = serde_json::from_slice(&bytes).map_err(|_| Fail::Invalid)?;
        drop(bytes);
        let (status, value) = work(&service, &token, body)?;
        // The change can be committed at this point.
        let bytes = serde_json::to_vec(&value).map_err(|_| Fail::OutcomeUnknown)?;
        Ok(reply(status, Bytes::from_owner(Held { bytes, _permit: permit })))
    })
    .await
    // A panic can come after the commit.
    .unwrap_or(Err(Fail::OutcomeUnknown))
}

/// Keeps the slot until the last byte of the reply is sent.
struct Held {
    bytes: Vec<u8>,
    _permit: Option<OwnedSemaphorePermit>,
}
impl AsRef<[u8]> for Held {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

fn single_header(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn bearer(headers: &HeaderMap) -> Option<Secret> {
    let token = single_header(headers, header::AUTHORIZATION)?.strip_prefix("Bearer ")?;
    crate::config::is_hex64(token).then(|| Secret::from_string(token.to_owned()))
}

fn reply(status: StatusCode, body: impl Into<Body>) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], body.into()).into_response()
}

fn failure(fail: Fail) -> Response {
    let (status, code) = match &fail {
        Fail::Assistant(status, body) => return reply(*status, body.to_string()),
        Fail::Invalid => (400, "invalid_input"),
        Fail::ContentType => (415, "unsupported_type"),
        Fail::TooLarge => (413, "too_large"),
        Fail::Denied => (403, "not_authorized"),
        Fail::NotFound => (404, "not_found"),
        Fail::LicenceInactive => (403, "licence_inactive"),
        Fail::Unavailable => (503, "unavailable"),
        Fail::OutcomeUnknown => {
            log("a change was made or may be made, but the reply was not permitted");
            (503, "outcome_unknown")
        }
        Fail::Store(error) => match error {
            Error::Conflict => (409, "conflict"),
            Error::NotFound => (404, "not_found"),
            Error::Refused { .. } => (422, "refused"),
            Error::Damaged => {
                log("saved content is damaged");
                (500, "damaged")
            }
            Error::Unavailable | Error::KeyMissing | Error::StateIncomplete => {
                log("the store is not available");
                (503, "unavailable")
            }
            // The ID stays out of the error. The list shows a record that was saved.
            Error::Unconfirmed(_) => {
                log("a write is not confirmed");
                (503, "unconfirmed")
            }
        },
    };
    let body = match &fail {
        Fail::Store(Error::Refused { code: reason, at }) => json!({"error": {"code": code, "reason": reason, "at": at}}),
        _ => json!({"error": {"code": code}}),
    };
    reply(StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE), body.to_string())
}

// ---- request bodies ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Caller {
    caller: Id,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    owner: Id,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: Id,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateDocument {
    owner: Id,
    /// None: staff start with the document, and choose or make the proceeding later.
    proceeding: Option<Id>,
    template: String,
    details: Values,
    kept: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppendProposal {
    id: Id,
    revision: u64,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Manual,
    Autosave,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveDocument {
    id: Id,
    revision: u64,
    kind: Kind,
    docx: String,
    /// The citations of this tab. Sources that the draft has already do not need to be here.
    #[serde(default)]
    sources: Vec<Source>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Format {
    Word,
    Pdf,
    ShareWord,
    SharePdf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportDocument {
    id: Id,
    revision: u64,
    /// The revision is an earlier version that Draft kept.
    #[serde(default)]
    version: bool,
    format: Format,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyDocument {
    id: Id,
    /// The revision that the text started from.
    revision: u64,
    docx: String,
    #[serde(default)]
    sources: Vec<Source>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyDocument {
    id: Id,
    revision: u64,
    /// The values, or the proceeding that they come from. With neither, the document keeps its own.
    proceeding: Option<Values>,
    linked_proceeding: Option<ProceedingLink>,
    details: Values,
    kept: BTreeSet<String>,
    /// For a firm template: replace text that staff typed in a field.
    #[serde(default)]
    replace_edited: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepValues {
    id: Id,
    revision: u64,
    /// The proceeding of the document, at the revision whose values staff saw.
    linked_proceeding: ProceedingLink,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadVersion {
    id: Id,
    version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreVersion {
    id: Id,
    revision: u64,
    version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateProceeding {
    owner: Id,
    values: Values,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveProceeding {
    id: Id,
    revision: u64,
    values: Values,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportTemplate {
    caller: Id,
    manifest: String,
    signature: String,
    docx: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OneTemplate {
    caller: Id,
    id: Id,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishTemplate {
    caller: Id,
    id: Id,
    replaces: Option<Id>,
}

// ---- firm templates ----

fn template_view(t: TemplateSummary) -> Value {
    json!({
        "id": t.id, "name": t.name, "imported_at": t.imported_at, "published_at": t.published_at,
        "version": t.version, "withdrawn_at": t.withdrawn_at, "can_replace": t.can_replace,
    })
}

fn template_import(service: &Service, token: &Secret, body: ImportTemplate) -> Outcome<Reply> {
    let decode = |text: String| STANDARD.decode(text).map_err(|_| Fail::Invalid);
    let files = PackageFiles { manifest: decode(body.manifest)?, signature: decode(body.signature)?, docx: decode(body.docx)? };
    let op = Op::TemplateCreate;
    let caller = body.caller;
    let (first, person) = service.admit_publisher(token, op, NEW, &caller)?;
    let effect = service.check(token, op, Phase::Effect, NEW, Some(&caller))?;
    if !effect.same_actor(&first) {
        return Err(Fail::Denied);
    }
    let id = service.commit(&effect, |store| store.import_template(&person, &files, &service.template_keys))?;
    service.disclose_commit(token, &effect, op, &id, &caller)?;
    Ok((StatusCode::CREATED, json!({"id": id})))
}

fn change_template(
    service: &Service,
    token: &Secret,
    op: Op,
    id: &Id,
    caller: &Id,
    change: impl FnOnce(&mut Store, &Id) -> Result<(), Error>,
) -> Outcome<Reply> {
    let (first, person) = service.admit_publisher(token, op, id.as_str(), caller)?;
    let effect = service.effect(token, &first, op, id, caller)?;
    require_publisher(service.plugin_answer(&effect)?.1)?;
    service.commit(&effect, |store| change(store, &person))?;
    service.disclose_commit(token, &effect, op, id, caller)?;
    ok(json!({"id": id}))
}

fn template_publish(service: &Service, token: &Secret, body: PublishTemplate) -> Outcome<Reply> {
    change_template(service, token, Op::TemplatePublish, &body.id, &body.caller, |store, person| {
        store.publish_template(person, &body.id, body.replaces, &service.template_keys)
    })
}

fn template_withdraw(service: &Service, token: &Secret, body: OneTemplate) -> Outcome<Reply> {
    change_template(service, token, Op::TemplateSave, &body.id, &body.caller, |store, person| store.remove_template(person, &body.id, false))
}

fn template_delete(service: &Service, token: &Secret, body: OneTemplate) -> Outcome<Reply> {
    change_template(service, token, Op::TemplateDelete, &body.id, &body.caller, |store, person| store.remove_template(person, &body.id, true))
}

fn template_list(service: &Service, token: &Secret, body: Caller) -> Outcome<Reply> {
    let op = Op::TemplateList;
    let (first, person, answer) = service.admit_caller(token, op, &service.installation, &body.caller)?;
    let found = service.store().list_templates(&person, answer.templates)?;
    service.disclose(token, &first, op, &service.installation, &body.caller)?;
    let entries: Vec<Value> = found.entries.into_iter().map(template_view).collect();
    ok(json!({
        "templates": entries, "damaged": found.damaged.len(), "unavailable": found.unavailable.len(),
        "publisher": answer.templates, "licence_active": answer.licence_active,
    }))
}

/// The whole template: its groups and its Word file.
fn template_read(service: &Service, token: &Secret, body: OneTemplate) -> Outcome<Reply> {
    let op = Op::TemplateRead;
    let (first, person, answer) = service.admit_caller(token, op, body.id.as_str(), &body.caller)?;
    let (summary, files) = service.store().read_template(&person, &body.id, answer.templates)?;
    service.disclose(token, &first, op, body.id.as_str(), &body.caller)?;
    let manifest: Value = serde_json::from_slice(&files.manifest).map_err(|_| Fail::Store(Error::Damaged))?;
    let mut view = template_view(summary);
    view["groups"] = manifest["groups"].clone();
    view["sections"] = service
        .store()
        .template_outline(&body.id)?
        .into_iter()
        .map(|section| {
            let piece = |p: Piece| json!({"text": p.text, "field": p.field});
            let paragraphs: Vec<Vec<Value>> = section.paragraphs.into_iter().map(|p| p.into_iter().map(piece).collect()).collect();
            json!({"part": section.part, "paragraphs": paragraphs})
        })
        .collect();
    view["docx"] = STANDARD.encode(files.docx).into();
    ok(view)
}

// ---- owners and lists ----

fn owners(service: &Service, token: &Secret, body: Caller) -> Outcome<Reply> {
    let op = Op::DocumentList;
    let first = service.check(token, op, Phase::Admission, &service.installation, Some(&body.caller))?;
    // A Draft link also admits a list, but only the caller may ask for the caller's links.
    if first.user_id != body.caller.as_str() {
        return Err(Fail::Denied);
    }
    let (_, licence_active) = service.plugin_state(&first)?;
    let owners = service.auth.linked_owners(token)?;
    service.disclose(token, &first, op, &service.installation, &body.caller)?;
    let owners: Vec<Value> = owners.into_iter().map(|o| json!({"user_id": o.user_id, "display_name": o.display_name})).collect();
    ok(json!({"owners": owners, "licence_active": licence_active}))
}

fn list<T>(
    service: &Service,
    token: &Secret,
    op: Op,
    owner: &Id,
    read: fn(&Store, &Id, &Id) -> Result<ListOutcome<T>, Error>,
    name: &str,
    view: fn(T) -> Value,
) -> Outcome<Reply> {
    let first = service.check(token, op, Phase::Admission, &service.installation, Some(owner))?;
    let person = service.admit_plugin(&first, Licence::NotNeeded)?;
    let found = read(&service.store(), &person, owner)?;
    service.disclose(token, &first, op, &service.installation, owner)?;
    let entries: Vec<Value> = found.entries.into_iter().map(view).collect();
    // Counts only: the owner of an unreadable record is not known, so its ID could be another person's.
    ok(json!({name: entries, "damaged": found.damaged.len(), "unavailable": found.unavailable.len()}))
}

fn document_list(service: &Service, token: &Secret, body: Owner) -> Outcome<Reply> {
    list(service, token, Op::DocumentList, &body.owner, Store::list_drafts, "documents", draft_view)
}

fn proceeding_list(service: &Service, token: &Secret, body: Owner) -> Outcome<Reply> {
    list(service, token, Op::ProceedingList, &body.owner, Store::list_proceedings, "proceedings", proceeding_view)
}

fn draft_view(s: DraftSummary) -> Value {
    json!({
        "id": s.id, "owner": s.owner, "last_person": s.last_person, "created": s.created, "updated": s.updated,
        "revision": s.revision, "template": s.template_slug, "template_version": s.template_version,
        "versions": s.versions, "saved": s.saved, "template_name": s.template_name, "incomplete": s.incomplete, "missing": s.missing,
        "linked_proceeding": s.proceeding.map(|p| json!({"id": p.link.id, "revision": p.link.revision, "current": p.current})), "deleted_at": s.deleted_at, "title": s.caption.title, "court_file_number": s.caption.court_file_number,
    })
}

fn proceeding_view(s: ProceedingSummary) -> Value {
    json!({
        "id": s.id, "owner": s.owner, "last_person": s.last_person, "created": s.created, "updated": s.updated,
        "revision": s.revision, "deleted_at": s.deleted_at, "proceeding_type": s.proceeding_type, "title": s.caption.title, "court_file_number": s.caption.court_file_number,
    })
}

// ---- documents ----

fn document_create(service: &Service, token: &Secret, body: CreateDocument) -> Outcome<Reply> {
    let op = Op::DocumentCreate;
    let first = service.check(token, op, Phase::Admission, NEW, None)?;
    if let Some(proceeding) = &body.proceeding {
        // Without this, a linked person could copy client data from one owner to another.
        let (read, owner) = service.admit_record(token, AuditKind::Proceeding, Op::ProceedingRead, proceeding)?;
        if owner != body.owner || !read.same_actor_create(&first) {
            return Err(Fail::NotFound);
        }
    }
    let owner = body.owner;
    let person = service.admit_plugin(&first, Licence::Needed)?;
    service.create(token, &first, op, &owner, |store| {
        store.create_draft(&owner, &person, body.proceeding.as_ref(), &body.template, body.details, body.kept)
    })
}

/// Admission, plugin check, read and Disclosure for one document.
fn read_document<T>(service: &Service, token: &Secret, op: Op, id: &Id, read: impl FnOnce(&Store, &Id) -> Result<T, Error>) -> Outcome<T> {
    let (first, owner) = service.admit_record(token, AuditKind::Draft, op, id)?;
    let person = service.admit_plugin(&first, Licence::NotNeeded)?;
    let content = read(&service.store(), &person)?;
    service.disclose(token, &first, op, id.as_str(), &owner).map_err(hide)?;
    Ok(content)
}

fn document_read(service: &Service, token: &Secret, body: Record) -> Outcome<Reply> {
    let (content, template) = read_document(service, token, Op::DocumentRead, &body.id, |store, person| {
        let content = store.read_draft(person, &body.id)?;
        let template = store.document_template(&content.summary.template_slug, content.summary.template_version);
        Ok((content, template.ok().flatten()))
    })?;
    let mut view = json!({
        "document": draft_view(content.summary), "proceeding": content.proceeding, "details": content.details,
        "kept": content.kept, "sources": content.sources, "docx": STANDARD.encode(content.docx),
    });
    if let Some(template) = template {
        view["firm_template"] = template;
    }
    ok(view)
}

/// The file only, for the revision that the page shows, without the prompts that staff did not replace. The stored values can hold answers
/// that do not apply any more. The page makes a PDF itself, so for a PDF this is the record of it.
fn document_export(service: &Service, token: &Secret, body: ExportDocument) -> Outcome<Reply> {
    let (action, file) = match body.format {
        Format::Word => (AuditAction::ExportWord, true),
        Format::Pdf => (AuditAction::ExportPdf, false),
        Format::ShareWord => (AuditAction::ShareWord, true),
        Format::SharePdf => (AuditAction::SharePdf, false),
    };
    let op = Op::DocumentExport;
    let (first, owner) = service.admit_record(token, AuditKind::Draft, op, &body.id)?;
    // A firm can always download its documents. A hand-off to Share needs the licence.
    let licence = if matches!(body.format, Format::Word | Format::Pdf) { Licence::NotNeeded } else { Licence::Needed };
    let person = service.admit_plugin(&first, licence)?;
    let saved = service.store().export_file(&body.id, body.revision, body.version);
    // The store is not locked here. The PDF comes from the editor, which leaves out the prompts too.
    let docx = if file { saved.and_then(|docx| service.apply.without_prompts(docx)) } else { saved };
    let docx = service.store().export_draft(&person, &body.id, (body.revision, body.version), action, docx)?;
    service.disclose(token, &first, op, body.id.as_str(), &owner).map_err(hide)?;
    let mut value = json!({"id": body.id, "revision": body.revision});
    if file {
        value["docx"] = STANDARD.encode(docx).into();
    }
    ok(value)
}

/// The new draft belongs to the owner of the first one, so no client data moves to another owner.
fn document_copy(service: &Service, token: &Secret, body: CopyDocument) -> Outcome<Reply> {
    let docx = STANDARD.decode(body.docx).map_err(|_| Fail::Invalid)?;
    let op = Op::DocumentCreate;
    let first = service.check(token, op, Phase::Admission, NEW, None)?;
    let (read, owner) = service.admit_record(token, AuditKind::Draft, Op::DocumentRead, &body.id)?;
    if !read.same_actor_create(&first) {
        return Err(Fail::NotFound);
    }
    let person = service.admit_plugin(&first, Licence::Needed)?;
    service.create(token, &first, op, &owner, |store| store.copy_draft(&person, &body.id, body.revision, docx, body.sources))
}

fn version_read(service: &Service, token: &Secret, body: ReadVersion) -> Outcome<Reply> {
    let content = read_document(service, token, Op::DocumentRead, &body.id, |store, person| store.read_version(person, &body.id, body.version))?;
    ok(json!({
        "id": body.id, "version": content.revision, "proceeding": content.proceeding, "details": content.details,
        "kept": content.kept, "sources": content.sources, "docx": STANDARD.encode(content.docx),
    }))
}

fn document_save(service: &Service, token: &Secret, body: SaveDocument) -> Outcome<Reply> {
    let docx = STANDARD.decode(body.docx).map_err(|_| Fail::Invalid)?;
    let kind = match body.kind {
        Kind::Manual => SaveKind::Manual,
        Kind::Autosave => SaveKind::Autosave,
    };
    let op = Op::DocumentSave;
    let (first, owner) = service.admit_record(token, AuditKind::Draft, op, &body.id)?;
    let person = service.admit_plugin(&first, Licence::Needed)?;
    let (revision, sources, kept) = service.change(token, &first, op, &body.id, &owner, |store| {
        let (revision, sources) = store.save_cited(&person, &body.id, body.revision, kind, docx, body.sources)?;
        // The text is saved. A problem with the list must not say that it is not.
        Ok((revision, sources, store.draft_versions(&body.id).ok()))
    })?;
    let (versions, saved) = kept.unzip();
    ok(json!({"id": body.id, "revision": revision, "versions": versions, "saved": saved, "sources": sources}))
}

/// Append explicitly reviewed text to the saved revision. Existing open editor changes are never read or replaced.
fn document_append_proposal(service: &Service, token: &Secret, body: AppendProposal) -> Outcome<Reply> {
    let op = Op::DocumentSave;
    let (first, owner) = service.admit_record(token, AuditKind::Draft, op, &body.id)?;
    let person = service.admit_plugin(&first, Licence::Needed)?;
    let current = {
        let store = service.store();
        in_time(&first)?;
        store.read_draft(&person, &body.id)?
    };
    if current.summary.revision != body.revision {
        return Err(Error::Conflict.into());
    }
    let docx = append_proposal(&current.docx, &body.text)?;
    let revision =
        service.change(token, &first, op, &body.id, &owner, |store| store.save_draft(&person, &body.id, body.revision, SaveKind::Manual, docx))?;
    ok(json!({"id": body.id, "revision": revision}))
}

fn document_apply(service: &Service, token: &Secret, body: ApplyDocument) -> Outcome<Reply> {
    let op = Op::DocumentSave;
    let id = body.id;
    let (first, owner) = service.admit_record(token, AuditKind::Draft, op, &id)?;
    if let Some(link) = &body.linked_proceeding {
        service.admit_linked(token, &first, &owner, link)?;
    }
    let person = service.admit_plugin(&first, Licence::Needed)?;
    if service.store().from_firm_template(&id)? {
        // A firm template has no proceeding.
        if body.proceeding.is_some() || body.linked_proceeding.is_some() || !body.kept.is_empty() {
            return Err(Fail::Invalid);
        }
        let (revision, absent) = service
            .change(token, &first, op, &id, &owner, |store| store.apply_firm(&person, &id, body.revision, body.details, body.replace_edited))?;
        let disconnected: Vec<Value> = absent.into_iter().map(|field| json!({"block": "document", "field": field})).collect();
        return ok(json!({"id": id, "revision": revision, "disconnected": disconnected}));
    }
    let (applied, effect) = run_apply(service, || service.effect(token, &first, op, &id, &owner), &person, body)?;
    service.disclose_commit(token, &effect, op, &id, &owner)?;
    ok(json!({"id": id, "revision": applied.revision, "disconnected": applied.disconnected}))
}

fn document_keep_values(service: &Service, token: &Secret, body: KeepValues) -> Outcome<Reply> {
    let op = Op::DocumentSave;
    let (first, owner) = service.admit_record(token, AuditKind::Draft, op, &body.id)?;
    service.admit_linked(token, &first, &owner, &body.linked_proceeding)?;
    let person = service.admit_plugin(&first, Licence::Needed)?;
    service.change(token, &first, op, &body.id, &owner, |store| store.keep_values(&person, &body.id, body.revision, &body.linked_proceeding))?;
    ok(json!({"id": body.id, "revision": body.revision}))
}

fn version_restore(service: &Service, token: &Secret, body: RestoreVersion) -> Outcome<Reply> {
    let op = Op::DocumentSave;
    let (first, owner) = service.admit_record(token, AuditKind::Draft, op, &body.id)?;
    let person = service.admit_plugin(&first, Licence::Needed)?;
    let revision =
        service.change(token, &first, op, &body.id, &owner, |store| store.restore_version(&person, &body.id, body.revision, body.version))?;
    ok(json!({"id": body.id, "revision": revision}))
}

/// Delete and recover: they need no licence and no revision.
fn flag(service: &Service, token: &Secret, kind: AuditKind, op: Op, id: &Id, work: fn(&mut Store, &Id, &Id) -> Result<(), Error>) -> Outcome<Reply> {
    let (first, owner) = service.admit_record(token, kind, op, id)?;
    let person = service.admit_plugin(&first, Licence::NotNeeded)?;
    service.change(token, &first, op, id, &owner, |store| work(store, &person, id))?;
    ok(json!({"id": id}))
}

fn document_delete(service: &Service, token: &Secret, body: Record) -> Outcome<Reply> {
    flag(service, token, AuditKind::Draft, Op::DocumentDelete, &body.id, Store::delete_draft)
}

fn document_recover(service: &Service, token: &Secret, body: Record) -> Outcome<Reply> {
    flag(service, token, AuditKind::Draft, Op::DocumentRecover, &body.id, Store::recover_draft)
}

// ---- proceedings ----

fn proceeding_create(service: &Service, token: &Secret, body: CreateProceeding) -> Outcome<Reply> {
    let op = Op::ProceedingCreate;
    let first = service.check(token, op, Phase::Admission, NEW, None)?;
    let person = service.admit_plugin(&first, Licence::Needed)?;
    service.create(token, &first, op, &body.owner, |store| store.create_proceeding(&body.owner, &person, body.values))
}

fn proceeding_read(service: &Service, token: &Secret, body: Record) -> Outcome<Reply> {
    let op = Op::ProceedingRead;
    let (first, owner) = service.admit_record(token, AuditKind::Proceeding, op, &body.id)?;
    let person = service.admit_plugin(&first, Licence::NotNeeded)?;
    let content = service.store().read_proceeding(&person, &body.id)?;
    service.disclose(token, &first, op, body.id.as_str(), &owner).map_err(hide)?;
    ok(json!({"proceeding": proceeding_view(content.summary), "values": content.values}))
}

fn proceeding_save(service: &Service, token: &Secret, body: SaveProceeding) -> Outcome<Reply> {
    let op = Op::ProceedingSave;
    let (first, owner) = service.admit_record(token, AuditKind::Proceeding, op, &body.id)?;
    let person = service.admit_plugin(&first, Licence::Needed)?;
    let revision =
        service.change(token, &first, op, &body.id, &owner, |store| store.save_proceeding(&person, &body.id, body.revision, body.values))?;
    ok(json!({"id": body.id, "revision": revision}))
}

fn proceeding_delete(service: &Service, token: &Secret, body: Record) -> Outcome<Reply> {
    flag(service, token, AuditKind::Proceeding, Op::ProceedingDelete, &body.id, Store::delete_proceeding)
}

fn proceeding_recover(service: &Service, token: &Secret, body: Record) -> Outcome<Reply> {
    flag(service, token, AuditKind::Proceeding, Op::ProceedingDelete, &body.id, Store::recover_proceeding)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::PluginAccess;
    use linchpin_auth_client::admission::{LinkedOwner, OwnedGrant};

    struct Closed;
    impl Auth for Closed {
        fn check(&self, _: &Secret, _: Op, _: Phase, _: &str, _: Option<&str>) -> Result<DraftGrant, AdmissionError> {
            Err(AdmissionError::Denied)
        }
        fn linked_owners(&self, _: &Secret) -> Result<Vec<LinkedOwner>, AdmissionError> {
            Err(AdmissionError::Denied)
        }
    }
    impl Plugins for Closed {
        fn access(&self, _: &Id) -> Option<PluginAccess> {
            None
        }
    }

    #[test]
    fn a_decision_that_expires_in_the_wait_for_the_store_permits_no_change() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(Store::open(&dir.path().join("state")).unwrap(), Closed, Closed, String::new(), ApplyRunner::current().unwrap());
        let held = service.store();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                let grant = OwnedGrant::new(Instant::now() + Duration::from_millis(50), String::new(), String::new(), None, None);
                service.commit(&grant, |_| -> Result<(), Error> { panic!("the change ran") })
            });
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
            assert!(matches!(waiting.join().unwrap(), Err(Fail::Unavailable)));
        });
    }
}
