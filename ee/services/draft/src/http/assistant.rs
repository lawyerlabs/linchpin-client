//! Publisher-only Assistant routes. The hosted identifier is scoped to the authenticated
//! staff member and stays stable across firm server restarts.

use std::collections::BTreeMap;
use std::sync::Weak;

use sha2::{Digest, Sha256};

use super::*;
use crate::assistant::{Reply as HostedReply, Request, screen, valid_uuid};

pub(super) struct Assistant {
    hosted: Box<dyn Hosted>,
    locks: Mutex<BTreeMap<Id, Weak<Mutex<()>>>>,
}

impl Assistant {
    pub(super) fn new(hosted: impl Hosted + 'static) -> Self {
        Self { hosted: Box::new(hosted), locks: Mutex::new(BTreeMap::new()) }
    }

    fn lock(&self, id: Id) -> Outcome<Arc<Mutex<()>>> {
        let mut locks = self.locks.lock().map_err(|_| Fail::Unavailable)?;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(&id).and_then(Weak::upgrade) {
            return Ok(lock);
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(id, Arc::downgrade(&lock));
        Ok(lock)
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

    fn cleanup(&self, hosted_id: &str) -> bool {
        self.hosted.call(hosted_id, Request::Cancel).is_some_and(|reply| reply.status == StatusCode::NO_CONTENT)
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
    #[serde(default)]
    confirmed_finds: Option<String>,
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
    #[serde(default)]
    confirmed_finds: Option<String>,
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

/// Bind the browser's retry ID to the authenticated owner. The host only sees the derived UUID.
/// The two fixed-width inputs make the mapping stable after a process restart.
fn scoped_id(id: &str, owner: &Id) -> Outcome<(Id, String)> {
    if !valid_uuid(id) {
        return Err(Fail::Invalid);
    }
    let mut digest = Sha256::new();
    digest.update(b"linchpin-draft-template-conversion/v1");
    digest.update(owner.as_str());
    digest.update(id);
    let mut bytes = digest.finalize();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes[..16].iter().map(|byte| format!("{byte:02x}")).collect();
    let hosted = format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]);
    Ok((Id::parse(&hex)?, hosted))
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

fn disclose(service: &Service, token: &Secret, first: &DraftGrant, id: &Id, caller: &Id) -> Outcome<()> {
    let last = service.check(token, OP, Phase::Disclosure, id.as_str(), Some(caller))?;
    if !last.same_actor(first) {
        return Err(Fail::Denied);
    }
    require_publisher(service.plugin_answer(&last)?.1)?;
    in_time(&last)
}

/// Pass the public conversion report, never the accepted package.
fn conversion_view(id: &str, hosted_id: &str, mut value: Value) -> Outcome<Reply> {
    if value["id"].as_str() != Some(hosted_id) || !matches!(value["state"].as_str(), Some("preparing" | "ready" | "failed" | "accepted")) {
        return Err(Fail::Unavailable);
    }
    value["id"] = id.into();
    let output = ["id", "state", "expires_at", "name", "revision", "proposed_by", "notices", "table", "changes", "reply", "error"]
        .into_iter()
        .filter_map(|field| value.get(field).map(|item| (field.into(), item.clone())))
        .collect();
    ok(Value::Object(output))
}

/// A value that binds a confirmation to exactly what was shown: the domain
/// label, then each variable part with a length prefix. A different label is
/// used for an upload and for a correction.
fn confirm_value(label: &str, parts: &[&[u8]]) -> String {
    let mut digest = Sha256::new();
    digest.update(label.as_bytes());
    for part in parts {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part);
    }
    digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Nothing with a hit leaves the firm, unless every hit can be confirmed and
/// the request carries the value for exactly what was shown. Without it, the reply
/// gives that value, so the page can ask for the confirmation.
fn screened(code: &str, hits: &[screen::Hit], confirmed_finds: Option<&str>, expected: &str) -> Outcome<()> {
    if hits.is_empty() {
        // A value is given only with a list, so this one is for something else.
        return if confirmed_finds.is_none() { Ok(()) } else { Err(Fail::Invalid) };
    }
    let confirmable = hits.iter().all(|hit| screen::confirmable(hit.kind));
    if confirmable && confirmed_finds == Some(expected) {
        return Ok(());
    }
    let mut error = json!({"code": code, "hits": hits});
    if confirmable {
        error["confirm"] = expected.into();
    }
    Err(Fail::Assistant(StatusCode::UNPROCESSABLE_ENTITY, json!({"error": error})))
}

fn upload(service: &Service, token: &Secret, body: Upload) -> Outcome<Reply> {
    let name = body.name.trim();
    if !body.confirmed || name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err(Fail::Invalid);
    }
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    let (id, hosted_id) = scoped_id(&body.id, &person)?;
    if service.template_keys.is_empty() {
        return Err(Error::refused("no_trusted_key").into());
    }
    let docx = STANDARD.decode(body.docx).map_err(|_| Fail::Invalid)?;
    let (mut hits, copy) = screen::prepare(&docx)?;
    hits.extend(screen::check_name(name)?);
    let serialized = serde_json::to_vec(&hits).map_err(|_| Fail::Unavailable)?;
    let expected = confirm_value("linchpin-draft-upload-confirm/v1", &[id.as_str().as_bytes(), name.as_bytes(), &docx, &serialized]);
    screened("upload_screening", &hits, body.confirmed_finds.as_deref(), &expected)?;
    let lock = assistant.lock(id)?;
    let _busy = lock.try_lock().map_err(|_| Fail::Store(Error::Conflict))?;
    let grant = effect(service, token, &first, &body.caller)?;
    let result = assistant.call(&hosted_id, Request::Upload { name, docx: &copy });
    disclose(service, token, &grant, &id, &body.caller).map_err(|_| Fail::OutcomeUnknown)?;
    // The host did the work, so an answer that is not usable is not a refusal.
    conversion_view(&body.id, &hosted_id, result?).map_err(|_| Fail::OutcomeUnknown)
}

fn read(service: &Service, token: &Secret, body: One) -> Outcome<Reply> {
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    let (id, hosted_id) = scoped_id(&body.id, &person)?;
    let result = assistant.call(&hosted_id, Request::Read);
    disclose(service, token, &first, &id, &body.caller)?;
    conversion_view(&body.id, &hosted_id, result?)
}

fn message(service: &Service, token: &Secret, body: Message) -> Outcome<Reply> {
    let text = body.text.trim();
    if body.revision == 0 || text.is_empty() || text.chars().count() > 1000 {
        return Err(Fail::Invalid);
    }
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    let (id, hosted_id) = scoped_id(&body.id, &person)?;
    let lock = assistant.lock(id)?;
    let _busy = lock.try_lock().map_err(|_| Fail::Store(Error::Conflict))?;
    let hits = screen::check_text(text)?;
    let serialized = serde_json::to_vec(&hits).map_err(|_| Fail::Unavailable)?;
    let expected = confirm_value(
        "linchpin-draft-message-confirm/v1",
        &[id.as_str().as_bytes(), body.revision.to_string().as_bytes(), text.as_bytes(), &serialized],
    );
    screened("message_screening", &hits, body.confirmed_finds.as_deref(), &expected)?;
    let grant = effect(service, token, &first, &body.caller)?;
    let result = assistant.call(&hosted_id, Request::Message(json!({"revision": body.revision, "text": text})));
    disclose(service, token, &grant, &id, &body.caller).map_err(|_| Fail::OutcomeUnknown)?;
    // The host did the work, so an answer that is not usable is not a refusal.
    conversion_view(&body.id, &hosted_id, result?).map_err(|_| Fail::OutcomeUnknown)
}

fn accept(service: &Service, token: &Secret, body: Accept) -> Outcome<Reply> {
    if body.revision == 0 {
        return Err(Fail::Invalid);
    }
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    let (id, hosted_id) = scoped_id(&body.id, &person)?;
    let revision = (body.revision, body.keep_blanks_as_text);
    let lock = assistant.lock(id)?;
    let _busy = lock.try_lock().map_err(|_| Fail::Store(Error::Conflict))?;
    if !service.store().assistant_receipt(&person, &id, revision)? {
        effect(service, token, &first, &body.caller)?;
        let result = assistant.call(&hosted_id, Request::Accept(json!({"revision": revision.0, "keep_blanks_as_text": revision.1})));
        // A hosted wait can outlive the original admission. Obtain a fresh decision before saving.
        let grant = effect(service, token, &first, &body.caller)?;
        let result = result?;
        if result["state"] != "accepted" {
            return Err(Fail::Unavailable);
        }
        let decode = |key: &str| result["package"][key].as_str().and_then(|encoded| STANDARD.decode(encoded).ok()).ok_or(Fail::Unavailable);
        let files = PackageFiles { manifest: decode("template_json")?, docx: decode("template_docx")?, signature: decode("signature_json")? };
        service.commit(&grant, |store| store.import_template_at(&person, id, Some(revision), &files, &service.template_keys))?;
    } else {
        effect(service, token, &first, &body.caller)?;
    }
    let clean = assistant.cleanup(&hosted_id);
    disclose(service, token, &first, &id, &body.caller).map_err(|_| Fail::OutcomeUnknown)?;
    ok(json!({"id": id, "cleanup_pending": !clean}))
}

fn cancel(service: &Service, token: &Secret, body: One) -> Outcome<Reply> {
    let (assistant, first, person) = admit(service, token, &body.caller)?;
    let (id, hosted_id) = scoped_id(&body.id, &person)?;
    let lock = assistant.lock(id)?;
    let _busy = lock.try_lock().map_err(|_| Fail::Store(Error::Conflict))?;
    let grant = effect(service, token, &first, &body.caller)?;
    if !assistant.cleanup(&hosted_id) {
        return Err(Fail::OutcomeUnknown);
    }
    disclose(service, token, &grant, &id, &body.caller).map_err(|_| Fail::OutcomeUnknown)?;
    ok(json!({}))
}
