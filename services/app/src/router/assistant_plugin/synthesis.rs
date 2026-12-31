//! A temporary selection is local to this gateway, staff session and Assistant generation.
//! A review is single-use and binds the exact ordered selection to the local deployment.
use super::{AppState, AssistantGateway, Staff, TTL, admit_current, confirm_access, forward_json, opaque_id};
use crate::router::{
    plugin_pages::Client,
    research::{self, Scope, Search},
    ui::Button,
};
use axum::{
    Extension, Json,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode as Code},
    response::{IntoResponse, Response},
};
use linchpin_plugin_contract::wire::{Item, Section, WireResult};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Default)]
pub(super) struct Selections(Mutex<HashMap<String, Basket>>);
struct Basket {
    staff: Staff,
    until: Instant,
    items: HashMap<String, Excerpt>,
    reviewed: Option<(Vec<String>, String)>,
}
#[derive(Clone)]
struct Excerpt {
    package: String,
    revision: String,
    text: String,
}

impl Selections {
    pub(super) fn forget(&self, actor: &str) -> Result<(), Code> {
        self.0.lock().map_err(|_| Code::SERVICE_UNAVAILABLE)?.retain(|_, b| b.staff.actor != actor);
        Ok(())
    }
}

pub(in crate::router) struct Picker {
    gateway: Arc<AssistantGateway>,
    session: String,
}

pub(in crate::router) async fn picker(gateway: Arc<AssistantGateway>, s: &AppState, headers: &HeaderMap) -> Option<Picker> {
    let staff = admit_current(s, headers, &gateway).await.ok()?;
    let session = staff.session.clone();
    let now = Instant::now();
    let mut baskets = gateway.selections.0.lock().ok()?;
    baskets.retain(|_, b| b.until > now);
    if !baskets.contains_key(&session) {
        if baskets.len() >= super::MAX_SESSIONS {
            return None;
        }
        let until = now + TTL;
        baskets.insert(session.clone(), Basket { staff, until, items: HashMap::new(), reviewed: None });
        let weak = Arc::downgrade(&gateway);
        let key = session.clone();
        tokio::spawn(async move {
            tokio::time::sleep_until(until.into()).await;
            if let Some(gateway) = weak.upgrade()
                && let Ok(mut all) = gateway.selections.0.lock()
                && all.get(&key).is_some_and(|b| b.until == until)
            {
                all.remove(&key);
            }
        });
    }
    drop(baskets);
    Some(Picker { gateway, session })
}

impl Picker {
    pub(in crate::router) fn button(&self, search: &Search, card: &WireResult, section: &Section, item: &Item) -> Option<String> {
        let WireResult::Card { title, fields, source, sections } = card else { return None };
        let url = item.url.as_deref().or_else(|| sections.iter().find(|s| s.label == "Source")?.items.iter().find_map(|i| i.url.as_deref()))?;
        if !url.starts_with("https://") {
            return None;
        }
        let mut text = format!("{} — {title}", source.name);
        if section.label == "Source" {
            for field in fields {
                text += &format!("\n{}: {}", field.label, field.value);
            }
        } else {
            text += &format!("\n{}: {}", section.label, item.text);
        }
        if section.truncated {
            text += "\nIncomplete result.";
        }
        if text.len() > 4096 {
            return None;
        }
        let id = opaque_id().ok()?;
        let mut baskets = self.gateway.selections.0.lock().ok()?;
        let basket = baskets.get_mut(&self.session)?;
        if basket.items.len() >= 128 {
            return None;
        }
        basket.items.insert(id.clone(), Excerpt { package: search.package.clone(), revision: search.revision.clone(), text: text.clone() });
        Some(
            Button::soft("Select for Assistant")
                .attr("data-research-select", &id)
                .attr("data-excerpt", &text)
                .attr("data-name", &source.name)
                .attr("data-url", url)
                .to_string(),
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    mode: String,
    sources: Vec<String>,
    deployment: Option<String>,
}

impl Basket {
    fn resolve(&mut self, staff: &Staff, wanted: &Selection) -> Result<Vec<Excerpt>, Code> {
        if self.until <= Instant::now() || &self.staff != staff {
            return Err(Code::FORBIDDEN);
        }
        let ids = &wanted.sources;
        if !(1..=4).contains(&ids.len()) || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
            return Err(Code::BAD_REQUEST);
        }
        match wanted.mode.as_str() {
            "preview" if wanted.deployment.is_none() => {
                self.reviewed = None;
            }
            "memo" | "compare" if wanted.mode == "memo" || ids.len() == 2 => {
                let Some((seen, model)) = self.reviewed.take() else {
                    return Err(Code::CONFLICT);
                };
                if &seen != ids || wanted.deployment.as_ref() != Some(&model) {
                    return Err(Code::CONFLICT);
                }
            }
            _ => return Err(Code::BAD_REQUEST),
        }
        ids.iter().map(|id| self.items.get(id).cloned().ok_or(Code::FORBIDDEN)).collect()
    }
}

async fn check(plugins: &Client, items: &[Excerpt]) -> Result<(), Code> {
    for item in items {
        let view = plugins.view(&item.package).await.map_err(|_| Code::FORBIDDEN)?;
        if !Scope::Panel.allows(&view) || view.setup_required || view.revision != item.revision {
            return Err(Code::CONFLICT);
        }
    }
    Ok(())
}

pub(super) async fn submit(
    State(s): State<AppState>,
    Extension(gateway): Extension<Arc<AssistantGateway>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(wanted): Json<Selection>,
) -> Result<Response, Code> {
    let (plugins, tag) = research::client(&s, &headers, query, true).await?;
    let staff = admit_current(&s, &headers, &gateway).await?;
    let items =
        gateway.selections.0.lock().map_err(|_| Code::SERVICE_UNAVAILABLE)?.get_mut(&staff.session).ok_or(Code::GONE)?.resolve(&staff, &wanted)?;
    check(&plugins, &items).await?;
    confirm_access(&s, &headers, &gateway, &staff).await?;
    let mut body = json!({"firm":s.auth_installation_id,"staff":staff.actor,"session":staff.session,"mode":wanted.mode});
    if let Some(model) = wanted.deployment {
        body["deployment"] = json!(model);
        body["excerpts"] = json!(items.iter().map(|item| &item.text).collect::<Vec<_>>());
    }
    let upstream = gateway.clone();
    let reply: Value = tokio::task::spawn_blocking(move || forward_json(&upstream, "/v1/research", body.to_string().into_bytes()))
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)??;
    check(&plugins, &items).await?;
    confirm_access(&s, &headers, &gateway, &staff).await?;
    let mut baskets = gateway.selections.0.lock().map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let basket = baskets.get_mut(&staff.session).filter(|b| b.staff == staff && b.until > Instant::now()).ok_or(Code::GONE)?;
    let read = |key: &str| reply[key].as_str().filter(|v| !v.is_empty() && v.len() <= 8192).ok_or(Code::BAD_GATEWAY);
    let result = if wanted.mode == "preview" {
        let (model, deployment) = (read("model")?, read("deployment")?);
        basket.reviewed = Some((wanted.sources, deployment.to_owned()));
        json!({"model":model,"deployment":deployment})
    } else {
        json!({"answer":read("answer")?})
    };
    Ok(([(research::TAG, tag.as_str()), ("cache-control", "no-store")], Json(result)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn research_handles_expire_and_never_cross_staff_or_session_boundaries() {
        let staff = |actor: &str, session: &str| Staff { actor: actor.into(), session: session.into(), shell_tag: "tag".into(), generation: 0 };
        let owner = staff("one", "first");
        let mut basket = Basket {
            staff: staff("one", "first"),
            until: Instant::now() + TTL,
            items: HashMap::from([("source".into(), Excerpt { package: "provider".into(), revision: "one".into(), text: "sample".into() })]),
            reviewed: None,
        };
        let request = Selection { mode: "preview".into(), sources: vec!["source".into()], deployment: None };
        assert!(basket.resolve(&owner, &request).is_ok());
        for other in [staff("two", "first"), staff("one", "second")] {
            assert_eq!(basket.resolve(&other, &request).err(), Some(Code::FORBIDDEN));
        }
        basket.until = Instant::now();
        assert_eq!(basket.resolve(&owner, &request).err(), Some(Code::FORBIDDEN));
    }
}
