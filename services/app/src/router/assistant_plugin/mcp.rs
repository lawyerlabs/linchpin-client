//! One explicit Research read. The module owns its connection and never receives model context.
use super::{AppState, Button, HeaderMap, StatusCode as Code, admit as authorize, exact_origin, frame, html_escape};
use crate::router::plugin_pages::Client as PluginClient;
use crate::router::session_cookie;
use axum::{
    Extension, Form, Router,
    extract::{DefaultBodyLimit, RawQuery, State},
    response::{IntoResponse, Response},
    routing::get,
};
use linchpin_auth_client::{Secret, admission::PlanProduct, entitlement::ModuleId};
use linchpin_mcp_client::{
    Admission, AuthKind, ServerConfig, Transport, parse_response,
    tools::{AdvertisedTool, Client, Limits, SchemaValidator, ToolDispatch, ToolError, ToolGate, ToolPage, ToolResponse},
};
use linchpin_mcp_http_transport::HttpTransport;
use linchpin_plugin_contract::{Effect, manifest::Control};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};

pub(super) const SEARCH: &str = "/app/assistant/panel/research";
const SERVER: &str = "firm-research";
const TOOL: &str = "search_research";
const MAX_QUERY: usize = 256;
const MAX_ROWS: usize = 10;
const MAX_REPLY: usize = 24 * 1024;
const AUTH_WAIT: Duration = Duration::from_secs(2);
const WIRE_WAIT: Duration = Duration::from_secs(4);
static READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: String,
    package: String,
    operation: String,
    approved_destination: String,
    credential_file: PathBuf,
}

pub(super) struct Module {
    server: ServerConfig,
    package: String,
    operation: String,
    approved_destination: String,
    credential_file: PathBuf,
}

impl Module {
    fn new(config: Config) -> Option<Self> {
        let origin = config.endpoint.strip_suffix("/mcp")?;
        let destination = url::Url::parse(&config.approved_destination).ok()?;
        if origin.ends_with('/')
            || !crate::share::is_loopback_origin(origin)
            || !super::super::plugins::valid_id(&config.package)
            || config.operation.is_empty()
            || config.operation.len() > 128
            || !config.credential_file.is_absolute()
            || destination.scheme() != "https"
            || destination.host_str().is_none()
            || !destination.username().is_empty()
            || destination.password().is_some()
            || destination.query().is_some()
            || destination.fragment().is_some()
        {
            return None;
        }
        Some(Self {
            server: ServerConfig {
                id: SERVER.into(),
                endpoint: config.endpoint,
                auth: AuthKind::Bearer,
                header_name: None,
                timeout: WIRE_WAIT,
                allowlist: [TOOL.to_owned()].into(),
            },
            package: config.package,
            operation: config.operation,
            approved_destination: config.approved_destination,
            credential_file: config.credential_file,
        })
    }

    fn credential(&self) -> Result<Secret, ToolError> {
        super::credential(&self.credential_file).ok_or(ToolError::Unavailable)
    }

    async fn admit(&self, s: &AppState, headers: &HeaderMap) -> Result<AdmissionStamp, ToolError> {
        let check = async {
            let key = research_admission(s, headers).await?;
            let session = session_cookie(headers).ok_or(ToolError::Denied)?;
            // The staff view checks installation, External Plugins licence and this person's package grant in the plugin service.
            let client = PluginClient::new(s, session).ok_or(ToolError::Denied)?;
            let view = client.view(&self.package).await.map_err(|why| match why {
                super::super::plugin_pages::Unread::NotActivated | super::super::plugin_pages::Unread::Problem(Code::FORBIDDEN, _) => {
                    ToolError::Denied
                }
                _ => ToolError::AuthorizationUnavailable,
            })?;
            let approved = view.manifest.actions().iter().any(|action| {
                let [input] = action.inputs() else { return false };
                action.operation() == self.operation
                    && action.effect() == Effect::Read
                    && view.manifest.pane().iter().any(|field| matches!(field, Control::Text { id, .. } if id == input))
            });
            if view.setup_required || view.destination != self.approved_destination || !approved {
                return Err(ToolError::Denied);
            }
            Ok(AdmissionStamp { key, revision: view.revision })
        };
        tokio::time::timeout(AUTH_WAIT, check).await.map_err(|_| ToolError::AuthorizationUnavailable)?
    }
}

#[derive(PartialEq, Eq)]
struct AdmissionStamp {
    key: super::Staff,
    revision: String,
}

pub(super) fn configured() -> Option<Arc<Module>> {
    Module::new(serde_json::from_str(&std::env::var("LINCHPIN_CHAT_MCP_RESEARCH").ok()?).ok()?).map(Arc::new)
}

pub(super) fn routes(module: Option<Arc<Module>>) -> Router<AppState> {
    if let Some(module) = module {
        Router::new().route(SEARCH, get(form).post(search)).layer(DefaultBodyLimit::max(1024)).layer(Extension(module))
    } else {
        Router::new()
    }
}

async fn form(State(s): State<AppState>, Extension(module): Extension<Arc<Module>>, headers: HeaderMap) -> Response {
    if module.admit(&s, &headers).await.is_err() {
        return super::refusal(Code::FORBIDDEN);
    }
    let submit = Button::soft("Search Research").submit();
    frame(
        Code::OK,
        &format!(
            r#"<h1>Research</h1><p>Use invented search terms only. The approved research connector receives your query. Results stay separate from chat.</p>
        <form method="post" action="{SEARCH}"><label>Case name or citation <input name="query" maxlength="{MAX_QUERY}" required></label>{submit}</form>
        <a href="{}">Back to Assistant chat</a>"#,
            super::PANEL
        ),
    )
}

struct Wire {
    module: Arc<Module>,
    transport: Arc<HttpTransport>,
    credential: Arc<Secret>,
    permit: Arc<tokio::sync::SemaphorePermit<'static>>,
}

impl Wire {
    async fn request(&self, method: &'static str, params: Value) -> Result<Value, ToolError> {
        let module = Arc::clone(&self.module);
        let transport = Arc::clone(&self.transport);
        let credential = Arc::clone(&self.credential);
        let permit = Arc::clone(&self.permit);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let response = transport.request(&module.server, Some(credential.expose()), method, params).map_err(|_| ToolError::Unavailable)?;
            parse_response(&response).map_err(|_| ToolError::InvalidResponse)
        })
        .await
        .map_err(|_| ToolError::Unavailable)?
    }
}

struct Authorized<'a> {
    wire: Wire,
    state: &'a AppState,
    headers: &'a HeaderMap,
    stamp: AdmissionStamp,
}

impl Authorized<'_> {
    async fn recheck(&self) -> Result<(), ToolError> {
        if self.wire.module.admit(self.state, self.headers).await? == self.stamp { Ok(()) } else { Err(ToolError::Denied) }
    }

    async fn initialize(&self) -> Result<(), ToolError> {
        self.recheck().await?;
        let result = self
            .wire
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "linchpin-assistant", "version": "1" }
                }),
            )
            .await?;
        if result.get("protocolVersion").and_then(Value::as_str) != Some("2025-03-26") || !result["capabilities"]["tools"].is_object() {
            return Err(ToolError::InvalidResponse);
        }
        Ok(())
    }
}

impl ToolGate for &Authorized<'_> {
    fn check(&self, server: &str, tool: Option<&str>) -> Admission {
        if server == self.wire.module.server.id && tool.is_none_or(|name| self.wire.module.server.allowlist.contains(name)) {
            Admission::Allowed
        } else {
            Admission::Denied
        }
    }
}

fn query_valid(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= MAX_QUERY && !value.chars().any(char::is_control)
}

fn schema() -> Value {
    json!({"type": "object", "properties": {"query": {"type":"string","minLength":1,"maxLength":MAX_QUERY}},
        "required":["query"], "additionalProperties":false})
}

impl SchemaValidator for &Authorized<'_> {
    fn validate(&self, advertised: &Value, arguments: &Value) -> bool {
        // This route knows one complete schema. Any changed or unsupported schema is refused.
        advertised == &schema()
            && arguments.as_object().is_some_and(|args| args.len() == 1 && args.get("query").and_then(Value::as_str).is_some_and(query_valid))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    tools: Vec<ListedTool>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedTool {
    name: String,
    description: Option<String>,
    input_schema: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Called {
    structured_content: Option<Value>,
    #[serde(default)]
    is_error: bool,
}

impl ToolDispatch for &Authorized<'_> {
    async fn list_page(&self, server: &str, cursor: Option<&str>) -> Result<ToolPage, ToolError> {
        if server != self.wire.module.server.id || cursor.is_some() {
            return Err(ToolError::Denied);
        }
        self.recheck().await?;
        let value = self.wire.request("tools/list", json!({})).await?;
        let page: Listed = serde_json::from_value(value).map_err(|_| ToolError::InvalidResponse)?;
        Ok(ToolPage {
            tools: page
                .tools
                .into_iter()
                .map(|tool| AdvertisedTool { name: tool.name, description: tool.description, input_schema: tool.input_schema })
                .collect(),
            next_cursor: page.next_cursor,
        })
    }

    async fn call(&self, server: &str, name: &str, arguments: Value) -> Result<ToolResponse, ToolError> {
        if server != self.wire.module.server.id || name != TOOL {
            return Err(ToolError::Denied);
        }
        self.recheck().await?;
        let value = self.wire.request("tools/call", json!({"name":TOOL,"arguments":arguments})).await?;
        let reply: Called = serde_json::from_value(value).map_err(|_| ToolError::InvalidResponse)?;
        self.recheck().await?;
        Ok(ToolResponse { content: reply.structured_content.unwrap_or(Value::Null), is_error: reply.is_error })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Results {
    results: Vec<ResultRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultRow {
    title: String,
    citation: String,
    excerpt: String,
}

async fn read(s: &AppState, headers: &HeaderMap, module: Arc<Module>, query: String) -> Result<String, ToolError> {
    let permit = READS.try_acquire().map_err(|_| ToolError::Unavailable)?;
    let stamp = module.admit(s, headers).await?;
    let loader = Arc::clone(&module);
    let credential = tokio::task::spawn_blocking(move || loader.credential()).await.map_err(|_| ToolError::Unavailable)??;
    let wire =
        Wire { module, transport: Arc::new(HttpTransport::direct(MAX_REPLY as u64)), credential: Arc::new(credential), permit: Arc::new(permit) };
    let access = Authorized { wire, state: s, headers, stamp };
    access.initialize().await?;
    let client = Client::new(&access, &access, &access, Limits { pages: 1, tools: 16, bytes: MAX_REPLY })?;
    let tools = client.discover(SERVER).await?;
    let tool = tools.iter().find(|tool| tool.name() == TOOL).ok_or(ToolError::Denied)?;
    let reply = client.call(tool, json!({"query":query})).await?;
    let result: Results = serde_json::from_value(reply).map_err(|_| ToolError::InvalidResponse)?;
    if result.results.len() > MAX_ROWS
        || result.results.iter().any(|row| row.title.len() > 256 || row.citation.len() > 128 || row.excerpt.len() > 1024)
    {
        return Err(ToolError::Limit);
    }
    let session = session_cookie(headers).ok_or(ToolError::Denied)?;
    let credential = access.wire.credential.expose();
    if result
        .results
        .iter()
        .any(|row| [&row.title, &row.citation, &row.excerpt].into_iter().any(|field| field.contains(&session) || field.contains(credential)))
    {
        return Err(ToolError::InvalidResponse);
    }
    access.recheck().await?;
    let mut body = String::new();
    for row in result.results {
        body.push_str(&format!(
            "<article><h2>{}</h2><p>{}</p><p>{}</p></article>",
            html_escape(&row.title),
            html_escape(&row.citation),
            html_escape(&row.excerpt)
        ));
    }
    if body.is_empty() {
        body.push_str("<p>No matching decisions.</p>");
    }
    Ok(body)
}

async fn search(
    State(s): State<AppState>,
    Extension(module): Extension<Arc<Module>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Form(search): Form<Search>,
) -> Response {
    if query.is_some() || !exact_origin(&headers, &s.expected_hostname) {
        return Code::FORBIDDEN.into_response();
    }
    let text = search.query.trim().to_owned();
    if !query_valid(&text) {
        return Code::BAD_REQUEST.into_response();
    }
    match read(&s, &headers, module, text).await {
        Ok(body) => frame(
            Code::OK,
            &format!(
                r#"<h1>Research results</h1><p>Provider summaries may contain errors. Verify the decision and citation at the original source.</p>{body}<a href="{SEARCH}">New search</a> <a href="{}">Back to Assistant chat</a>"#,
                super::PANEL
            ),
        ),
        Err(ToolError::Denied) => super::refusal(Code::FORBIDDEN),
        Err(ToolError::AuthorizationUnavailable) => super::refusal(Code::SERVICE_UNAVAILABLE),
        Err(_) => super::refusal(Code::BAD_GATEWAY),
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;

// The model can request only a host-validated Research lookup, never a URL or a connection.
struct SharedResearch<'a> {
    state: &'a AppState,
    headers: &'a HeaderMap,
    plugins: &'a PluginClient,
    staff: super::Staff,
    search: &'a crate::router::research::Search,
    arguments: Value,
    result: std::sync::Mutex<Option<Result<linchpin_plugin_contract::wire::WireResult, super::super::plugin_pages::Notice>>>,
}

async fn research_admission(s: &AppState, headers: &HeaderMap) -> Result<super::Staff, ToolError> {
    tokio::time::timeout(AUTH_WAIT, async {
        let staff = authorize(s, headers).await.map_err(|code| match code {
            Code::UNAUTHORIZED | Code::FORBIDDEN | Code::MISDIRECTED_REQUEST => ToolError::Denied,
            _ => ToolError::AuthorizationUnavailable,
        })?;
        let session = session_cookie(headers).ok_or(ToolError::Denied)?;
        let plan = s.plan.clone().ok_or(ToolError::AuthorizationUnavailable)?;
        let snapshot = tokio::task::spawn_blocking(move || plan.read(PlanProduct::Share, Secret::from_string(session)))
            .await
            .map_err(|_| ToolError::AuthorizationUnavailable)?
            .map_err(|_| ToolError::AuthorizationUnavailable)?;
        if !snapshot.has_module(ModuleId::Chat) || !snapshot.has_module(ModuleId::McpGateway) {
            return Err(ToolError::Denied);
        }
        Ok(staff)
    })
    .await
    .map_err(|_| ToolError::AuthorizationUnavailable)?
}

pub(in crate::router) async fn permitted(s: &AppState, headers: &HeaderMap) -> bool {
    research_admission(s, headers).await.is_ok()
}

impl SharedResearch<'_> {
    async fn recheck(&self) -> Result<(), ToolError> {
        if research_admission(self.state, self.headers).await? == self.staff { Ok(()) } else { Err(ToolError::Denied) }
    }
}

impl ToolGate for &SharedResearch<'_> {
    fn check(&self, server: &str, tool: Option<&str>) -> Admission {
        if server == SERVER && tool.is_none_or(|name| name == TOOL) { Admission::Allowed } else { Admission::Denied }
    }
}

fn shared_schema() -> Value {
    json!({"type":"object", "properties":{"package":{"type":"string"},"revision":{"type":"string"},"action":{"type":"string"},"values":{"type":"object"}}, "required":["package","revision","action","values"], "additionalProperties":false})
}

impl SchemaValidator for &SharedResearch<'_> {
    fn validate(&self, schema: &Value, arguments: &Value) -> bool {
        schema == &shared_schema()
            && arguments == &self.arguments
            && self.search.values.values().all(|value| {
                let lower = value.to_ascii_lowercase();
                !lower.contains("://")
                    && !lower.contains("http:")
                    && !lower.contains("https:")
                    && !lower.contains("www.")
                    && !value.chars().any(char::is_control)
            })
    }
}

impl ToolDispatch for &SharedResearch<'_> {
    async fn list_page(&self, server: &str, cursor: Option<&str>) -> Result<ToolPage, ToolError> {
        if server != SERVER || cursor.is_some() {
            return Err(ToolError::Denied);
        }
        self.recheck().await?;
        Ok(ToolPage { tools: vec![AdvertisedTool { name: TOOL.into(), description: None, input_schema: shared_schema() }], next_cursor: None })
    }
    async fn call(&self, server: &str, name: &str, _: Value) -> Result<ToolResponse, ToolError> {
        if server != SERVER || name != TOOL {
            return Err(ToolError::Denied);
        }
        self.recheck().await?;
        let result = crate::router::research::lookup(self.plugins, crate::router::research::Scope::Panel, self.search).await;
        self.recheck().await?;
        if let Ok(linchpin_plugin_contract::wire::WireResult::Card { title, fields, sections, source }) = &result {
            let mut bytes =
                title.len().saturating_add(source.name.len()).saturating_add(source.operation.len()).saturating_add(source.fetched_at.len());
            for field in fields {
                bytes = bytes.saturating_add(field.label.len()).saturating_add(field.value.len());
            }
            for section in sections {
                bytes = bytes.saturating_add(section.label.len());
                for item in &section.items {
                    bytes = bytes.saturating_add(item.text.len()).saturating_add(item.url.as_ref().map_or(0, String::len));
                }
            }
            if bytes > MAX_REPLY {
                return Err(ToolError::Limit);
            }
        }
        *self.result.lock().map_err(|_| ToolError::Unavailable)? = Some(result);
        Ok(ToolResponse { content: Value::Null, is_error: false })
    }
}

pub(in crate::router) async fn assisted(
    s: &AppState,
    headers: &HeaderMap,
    plugins: &PluginClient,
    search: &crate::router::research::Search,
) -> Result<linchpin_plugin_contract::wire::WireResult, super::super::plugin_pages::Notice> {
    let refused = || super::super::plugin_pages::Notice::problem(Code::FORBIDDEN, "Research access is not available.");
    tokio::time::timeout(Duration::from_secs(10), async {
        let _permit = READS.try_acquire().map_err(|_| refused())?;
        let staff = research_admission(s, headers).await.map_err(|_| refused())?;
        let arguments = json!({"package": search.package, "revision": search.revision, "action": search.action, "values": search.values});
        let access = SharedResearch { state: s, headers, plugins, staff, search, arguments: arguments.clone(), result: std::sync::Mutex::new(None) };
        let client = Client::new(&access, &access, &access, Limits { pages: 1, tools: 1, bytes: MAX_REPLY }).map_err(|_| refused())?;
        let tools = client.discover(SERVER).await.map_err(|_| refused())?;
        let tool = tools.first().ok_or_else(refused)?;
        client.call(tool, arguments).await.map_err(|_| refused())?;
        access.result.into_inner().map_err(|_| refused())?.ok_or_else(refused)?
    })
    .await
    .map_err(|_| super::super::plugin_pages::Notice::problem(Code::SERVICE_UNAVAILABLE, "Research timed out."))?
}
