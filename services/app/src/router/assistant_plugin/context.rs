//! One saved Draft field per thread. Draft cases and Register matters have separate identifiers.
use super::super::{
    AppState, AuthError,
    draft::{Fail, call, delegate},
    session_cookie,
};
use axum::http::{HeaderMap, StatusCode as Code};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const SOURCE: &str = "saved-draft-field";
pub(super) const TITLE: &str = "Selected saved Draft field";
const MAX_FIELD_BYTES: usize = 8192;

pub(super) fn enabled() -> bool {
    std::env::var("LINCHPIN_CHAT_DRAFT_CONTEXT").as_deref() == Ok("1")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub document: String,
    pub revision: u64,
    pub field: String,
}

#[derive(Deserialize, Eq, PartialEq)]
struct RecordVersion {
    id: String,
    revision: u64,
}

#[derive(Deserialize)]
struct DraftRecord {
    document: Metadata,
    details: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
struct Metadata {
    #[serde(flatten)]
    version: RecordVersion,
    linked_proceeding: Option<RecordVersion>,
    deleted_at: Option<String>,
}

#[derive(Deserialize)]
struct CaseRecord {
    proceeding: RecordVersion,
}

pub(super) struct DraftContext {
    selection: Selection,
    proceeding: Option<RecordVersion>,
    revision: String,
    text: String,
}

impl Selection {
    fn valid(&self) -> bool {
        crate::firm_sign::valid_hex32(&self.document) && self.revision > 0 && valid_field(&self.field)
    }
}

fn valid_field(field: &str) -> bool {
    (1..=64).contains(&field.len())
        && field.starts_with(|c: char| c.is_ascii_lowercase())
        && field.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn bounded_text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty() && text.len() <= MAX_FIELD_BYTES)
}

pub(super) fn choices(details: &serde_json::Map<String, Value>) -> Vec<&str> {
    details.iter().filter(|(field, value)| valid_field(field) && bounded_text(value).is_some()).map(|(field, _)| field.as_str()).collect()
}

async fn read(state: &AppState, headers: &HeaderMap, actor: &str, selection: &Selection) -> Result<(String, Option<RecordVersion>), Code> {
    if !enabled() {
        return Err(Code::FORBIDDEN);
    }
    if !selection.valid() {
        return Err(Code::BAD_REQUEST);
    }
    let draft = state.draft.as_ref().ok_or(Code::SERVICE_UNAVAILABLE)?;
    let session = session_cookie(headers).ok_or(Code::UNAUTHORIZED)?;
    let read = async {
        let (token, delegated_actor) = delegate(draft, session).await.map_err(|error| match error {
            AuthError::Rejected | AuthError::Expired | AuthError::AccountDisabled | AuthError::DeviceRevoked | AuthError::Denied => Code::FORBIDDEN,
            _ => Code::SERVICE_UNAVAILABLE,
        })?;
        if actor != delegated_actor {
            return Err(Code::FORBIDDEN);
        }
        let opened: DraftRecord = call(draft, &token, "documents/read", &json!({"id": selection.document})).await.map_err(refuse)?;
        if opened.document.version.id != selection.document || opened.document.deleted_at.is_some() {
            return Err(Code::GONE);
        }
        if opened.document.version.revision != selection.revision {
            return Err(Code::CONFLICT);
        }
        let text = opened.details.get(&selection.field).and_then(bounded_text).ok_or(Code::UNPROCESSABLE_ENTITY)?.to_owned();
        let proceeding = if let Some(link) = opened.document.linked_proceeding {
            let case: CaseRecord = call(draft, &token, "proceedings/read", &json!({"id": link.id})).await.map_err(refuse)?;
            if case.proceeding.id != link.id || case.proceeding.revision != link.revision {
                return Err(Code::CONFLICT);
            }
            Some(case.proceeding)
        } else {
            None
        };
        Ok((text, proceeding))
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.map_err(|_| Code::SERVICE_UNAVAILABLE)?
}

fn refuse(error: Fail) -> Code {
    match error {
        Fail::Refused { status: 401 | 403 | 404, .. } => Code::FORBIDDEN,
        _ => Code::SERVICE_UNAVAILABLE,
    }
}

impl DraftContext {
    pub(super) async fn open(state: &AppState, headers: &HeaderMap, actor: &str, selection: Selection) -> Result<Self, Code> {
        let (text, proceeding) = read(state, headers, actor, &selection).await?;
        let revision = super::session_tag(&format!("draft-field\0{}\0{}\0{}", selection.document, selection.revision, selection.field));
        Ok(Self { revision, selection, proceeding, text })
    }

    pub(super) async fn recheck(&self, state: &AppState, headers: &HeaderMap, actor: &str) -> Result<(), Code> {
        let (text, proceeding) = read(state, headers, actor, &self.selection).await?;
        if text != self.text || proceeding != self.proceeding {
            return Err(Code::CONFLICT);
        }
        Ok(())
    }

    pub(super) async fn checked_target(&self, state: &AppState, headers: &HeaderMap, actor: &str) -> Result<(&str, u64), Code> {
        self.recheck(state, headers, actor).await?;
        Ok((&self.selection.document, self.selection.revision))
    }

    pub(super) fn passage(&self) -> (&'static str, &str) {
        (TITLE, &self.text)
    }

    pub(super) fn evidence(&self) -> Evidence<'_> {
        Evidence { revision: &self.revision, text: &self.text }
    }
}

#[derive(serde::Serialize)]
pub(super) struct Evidence<'a> {
    revision: &'a str,
    text: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_accepts_only_a_current_draft_field_reference() {
        let mut selection = Selection { document: "3".repeat(32), revision: 1, field: "particulars_2".into() };
        assert!(selection.valid());
        selection.field = "file/path".into();
        assert!(!selection.valid());
        selection.field = "particulars_2".into();
        selection.revision = 0;
        assert!(!selection.valid());
    }
}
