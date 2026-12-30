//! Publisher-only Assistant routes. In-progress conversations are owned by the staff member
//! who uploaded the file. After a firm restart, unfinished hosted conversions expire on the host.

use std::collections::BTreeMap;

use super::*;
use crate::assistant::{Reply as HostedReply, Request, screen, valid_uuid};

const TTL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_PENDING: usize = 64;

pub(super) struct Assistant {
    hosted: Box<dyn Hosted>,
    conversions: Mutex<BTreeMap<Id, Conversion>>,
}

struct Conversion {
    owner: Id,
    expires: Instant,
    lock: Arc<Mutex<()>>,
}

impl Assistant {
    pub(super) fn new(hosted: impl Hosted + 'static) -> Self {
        Self { hosted: Box::new(hosted), conversions: Mutex::new(BTreeMap::new()) }
    }

    fn conversion(&self, id: Id, owner: Id, upload: bool) -> Outcome<Arc<Mutex<()>>> {
        let mut conversions = self.conversions.lock().map_err(|_| Fail::Unavailable)?;
        let now = Instant::now();
        conversions.retain(|_, entry| entry.expires > now || Arc::strong_count(&entry.lock) > 1);
        if let Some(entry) = conversions.get(&id) {
            return if entry.owner == owner { Ok(entry.lock.clone()) } else { Err(Fail::NotFound) };
        }
        if !upload {
            return Err(Fail::NotFound);
        }
        if conversions.len() >= MAX_PENDING {
            return Err(Fail::Unavailable);
        }
        let lock = Arc::new(Mutex::new(()));
        conversions.insert(id, Conversion { owner, expires: now + TTL, lock: lock.clone() });
        Ok(lock)
    }

    fn remove(&self, id: &Id) {
        if let Ok(mut conversions) = self.conversions.lock() {
            conversions.remove(id);
        }
    }

    fn call(&self, id: &str, request: Request<'_>) -> Outcome<Value> {
        let response = self.hosted.call(id, request).ok_or(Fail::OutcomeUnknown)?;
        if response.status.is_success() {
            return Ok(response.body);
        }
        let HostedReply { status, body } = response;
        if !matches!(status.as_u16(), 400 | 401 | 403 | 404 | 409 | 413 | 422 | 429 | 503) {
            return Err(Fail::Unavailable);
        }
        let error = body.get("error").ok_or(Fail::Unavailable)?;
        let code = error["code"].as_str().filter(|s| s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
        let message = error["message"].as_str().filter(|s| s.len() <= 4096);
        match (code, message) {
            (Some(code), Some(message)) => Err(Fail::Assistant(status, json!({"error": {"code": code, "message": message}}))),
            _ => Err(Fail::Unavailable),
        }
    }

    fn cleanup(&self, raw_id: &str, key: &Id) -> bool {
        if self.hosted.call(raw_id, Request::Cancel).is_some_and(|reply| reply.status == StatusCode::NO_CONTENT) {
            self.remove(key);
            true
        } else {
            false
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    caller: Id,
    id: String,
    name: String,
    docx: String,
    confirmed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct One {
    caller: Id,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    caller: Id,
    id: String,
    revision: u64,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Accept {
    caller: Id,
    id: String,
    revision: u64,
    keep_blanks_as_text: bool,
}

pub(super) fn routes() -> Router<Arc<Service>> {
    Router::new()
        .route("/staff/v1/templates/conversions/upload", hosted_route(Size::Docx, upload))
        .route("/staff/v1/templates/conversions/read", hosted_route(Size::SmallWithLargeWork, read))
        .route("/staff/v1/templates/conversions/message", hosted_route(Size::Values, message))
        .route("/staff/v1/templates/conversions/accept", hosted_route(Size::SmallWithLargeWork, accept))
        .route("/staff/v1/templates/conversions/cancel", hosted_route(Size::SmallWithLargeWork, cancel))
}

fn hosted_route<B: DeserializeOwned + Send + 'static>(size: Size, work: fn(&Service, &Secret, B) -> Outcome<Reply>) -> MethodRouter<Arc<Service>> {
    route_with_slots(size, |service| &service.assistant_slots, work)
}

fn key(id: &str) -> Outcome<Id> {
    if !valid_uuid(id) {
        return Err(Fail::Invalid);
    }
    Id::parse(&id.replace('-', "")).map_err(|_| Fail::Invalid)
}

const OP: Op = Op::TemplateCreate;

fn admit<'a>(service: &'a Service, token: &Secret, caller: &Id) -> Outcome<(&'a Assistant, DraftGrant, Id)> {
    let (first, person) = service.admit_publisher(token, OP, NEW, caller)?;
    let assistant = service.assistant.as_ref().ok_or(Fail::Unavailable)?;
    Ok((assistant, first, person))
}

fn effect(service: &Service, token: &Secret, first: &DraftGrant, caller: &Id) -> Outcome<DraftGrant> {
    let effect = service.check(token, OP, Phase::Effect, NEW, Some(caller))?;
    if !effect.same_actor(first) {
        return Err(Fail::Denied);
    }
    require_publisher(service.plugin_answer(&effect)?.1)?;
    in_time(&effect)?;
    Ok(effect)
}

/// Pass the public conversion report, never the accepted package.
fn conversion_view(id: &str, value: Value) -> Outcome<Reply> {
    if value["id"].as_str() != Some(id) || !matches!(value["state"].as_str(), Some("preparing" | "ready" | "failed" | "accepted")) {
        return Err(Fail::Unavailable);
    }
    let output = ["id", "state", "expires_at", "name", "revision", "proposed_by", "notices", "table", "changes", "reply", "error"]
        .into_iter()
        .filter_map(|field| value.get(field).map(|item| (field.into(), item.clone())))
        .collect();
    ok(Value::Object(output))
}

fn upload(service: &Service, token: &Secret, body: Upload) -> Outcome<Reply> {
    let id = key(&body.id)?;
    let name = body.name.trim();
    if !body.confirmed || name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err(Fail::Invalid);
    }
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    if service.template_keys.is_empty() {
        return Err(Error::refused("no_trusted_key").into());
    }
    let docx = STANDARD.decode(body.docx).map_err(|_| Fail::Invalid)?;
    let hits = screen::check(&docx)?;
    if !hits.is_empty() {
        return Err(Fail::Assistant(StatusCode::UNPROCESSABLE_ENTITY, json!({"error":{"code":"upload_screening","hits":hits}})));
    }
    let lock = assistant.conversion(id, person, true)?;
    let _busy = lock.try_lock().map_err(|_| Fail::Store(Error::Conflict))?;
    let grant = effect(service, token, &first, &body.caller)?;
    let result = assistant.call(&body.id, Request::Upload { name, docx: &docx }).inspect_err(|error| {
        if matches!(error, Fail::Assistant(status, _) if status.is_client_error() && *status != StatusCode::CONFLICT) {
            assistant.remove(&id);
        }
    })?;
    service.disclose_commit(token, &grant, OP, &id, &body.caller)?;
    conversion_view(&body.id, result)
}

fn read(service: &Service, token: &Secret, body: One) -> Outcome<Reply> {
    let id = key(&body.id)?;
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    assistant.conversion(id, person, false)?;
    let result = assistant.call(&body.id, Request::Read)?;
    service.disclose(token, &first, OP, id.as_str(), &body.caller)?;
    conversion_view(&body.id, result)
}

fn message(service: &Service, token: &Secret, body: Message) -> Outcome<Reply> {
    let id = key(&body.id)?;
    let text = body.text.trim();
    if body.revision == 0 || text.is_empty() || text.chars().count() > 1000 {
        return Err(Fail::Invalid);
    }
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    let lock = assistant.conversion(id, person, false)?;
    let _busy = lock.try_lock().map_err(|_| Fail::Store(Error::Conflict))?;
    let grant = effect(service, token, &first, &body.caller)?;
    let result = assistant.call(&body.id, Request::Message(json!({"revision": body.revision, "text": text})))?;
    service.disclose_commit(token, &grant, OP, &id, &body.caller)?;
    conversion_view(&body.id, result)
}

fn accept(service: &Service, token: &Secret, body: Accept) -> Outcome<Reply> {
    let id = key(&body.id)?;
    if body.revision == 0 {
        return Err(Fail::Invalid);
    }
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    let revision = (body.revision, body.keep_blanks_as_text);
    if !service.store().assistant_receipt(&person, &id, revision)? {
        let lock = assistant.conversion(id, person, false)?;
        let _busy = lock.try_lock().map_err(|_| Fail::Store(Error::Conflict))?;
        effect(service, token, &first, &body.caller)?;
        let result = assistant.call(&body.id, Request::Accept(json!({"revision": revision.0, "keep_blanks_as_text": revision.1})))?;
        if result["state"] != "accepted" {
            return Err(Fail::Unavailable);
        }
        let decode = |key: &str| result["package"][key].as_str().and_then(|encoded| STANDARD.decode(encoded).ok()).ok_or(Fail::Unavailable);
        let files = PackageFiles { manifest: decode("template_json")?, docx: decode("template_docx")?, signature: decode("signature_json")? };
        // A hosted wait can outlive the original admission. Obtain a fresh decision before saving.
        let grant = effect(service, token, &first, &body.caller)?;
        assistant.conversion(id, person, false)?;
        service.commit(&grant, |store| store.import_template_at(&person, id, Some(revision), &files, &service.template_keys))?;
    }
    let clean = assistant.cleanup(&body.id, &id);
    service.disclose(token, &first, OP, id.as_str(), &body.caller).map_err(|_| Fail::OutcomeUnknown)?;
    ok(json!({"id": id, "cleanup_pending": !clean}))
}

fn cancel(service: &Service, token: &Secret, body: One) -> Outcome<Reply> {
    let id = key(&body.id)?;
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    assistant.conversion(id, person, false)?;
    let grant = effect(service, token, &first, &body.caller)?;
    if !assistant.cleanup(&body.id, &id) {
        return Err(Fail::OutcomeUnknown);
    }
    service.disclose_commit(token, &grant, OP, &id, &body.caller)?;
    ok(json!({}))
}
