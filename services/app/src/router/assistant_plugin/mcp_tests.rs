use super::*;
use crate::{
    assistant::AssistantState,
    plan::{PlanBridgeError, PlanExchange},
    router::Exchange,
    share::{ForwardError, Method, Reply, ShareExchange, ShareForward, Upstream},
};
use axum::{
    Json,
    body::{Body, to_bytes},
    http::Request,
    routing::post,
};
use linchpin_auth_client::{
    Error as AuthError,
    entitlement::{ModuleRow, ModuleState},
    plan::{PlanKind, PlanSnapshot},
};
use std::{
    io::Write,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tower::ServiceExt;

const HOST: &str = "research.example.test";
const SESSION: &str = "ab1234";
const ACTOR: &str = "synthetic-actor";
const PACKAGE: &str = "firm.research-sample";
const OPERATION: &str = "sample.search";
const DESTINATION: &str = "https://research.example.invalid/approved";
const MCP_TOKEN: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const PLUGIN_TOKEN: &str = "synthetic-plugin-token";

#[derive(Default)]
struct Grants {
    session: AtomicBool,
    gateway: AtomicBool,
    plugin: AtomicBool,
    revoke_on_call: AtomicBool,
    changed_schema: AtomicBool,
    calls: Mutex<Vec<Value>>,
}

impl Exchange for Grants {
    fn exchange(&self, token: Secret) -> linchpin_auth_client::Result<()> {
        self.exchange_identity(token).map(|_| ())
    }
    fn exchange_identity(&self, token: Secret) -> linchpin_auth_client::Result<(String, bool)> {
        if self.session.load(Ordering::SeqCst) && token.expose() == SESSION { Ok((ACTOR.into(), false)) } else { Err(AuthError::Rejected) }
    }
}

impl ShareExchange for Grants {
    fn delegate(&self, token: Secret) -> linchpin_auth_client::Result<Secret> {
        Exchange::exchange(self, token)?;
        Ok(Secret::from_string(PLUGIN_TOKEN.into()))
    }
}

impl PlanExchange for Grants {
    fn read(&self, product: PlanProduct, token: Secret) -> Result<PlanSnapshot, PlanBridgeError> {
        assert!(matches!(product, PlanProduct::Share));
        Exchange::exchange(self, token).map_err(|_| PlanBridgeError::SessionExpired)?;
        let modules = [ModuleId::Chat, ModuleId::McpGateway]
            .into_iter()
            .filter(|module| *module == ModuleId::Chat || self.gateway.load(Ordering::SeqCst))
            .map(|module| ModuleRow {
                module,
                state: ModuleState::Included,
                expires_at: Some(9_999_999_999),
                used: None,
                limit: None,
                remaining: None,
                resets_at: None,
            })
            .collect();
        Ok(PlanSnapshot {
            plan: PlanKind::Free,
            used: 0,
            limit: Some(5),
            remaining: Some(5),
            resets_at: 9_999_999_999,
            observed_at: 1_000_000,
            entitlement_expires_at: None,
            modules: Some(modules),
        })
    }
    fn activate(&self, _: PlanProduct, _: Secret, _: &str) -> Result<PlanSnapshot, PlanBridgeError> {
        Err(PlanBridgeError::Unavailable)
    }
    fn admit_activation(&self, _: PlanProduct, _: Secret) -> Result<(), PlanBridgeError> {
        Err(PlanBridgeError::Unavailable)
    }
}

impl ShareForward for Grants {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        assert_eq!(request.bearer, PLUGIN_TOKEN);
        assert_eq!(request.method, Method::Get);
        if request.path == super::super::ACCESS {
            return Ok(Reply { status: 204, body: vec![] });
        }
        assert_eq!(request.path, format!("/staff/v1/plugins/{PACKAGE}"));
        assert!(request.body.is_empty());
        let data = if self.plugin.load(Ordering::SeqCst) {
            (
                200,
                json!({
                    "manifest": {
                        "schema": 2, "id": PACKAGE, "version": "1.0.0", "label": "Synthetic Research",
                        "apps": ["plugins"], "service": "synthetic-research",
                        "pane": [
                            {"type":"text","id":"query","label":"Query"},
                            {"type":"button","label":"Search","action":"search"},
                            {"type":"status","label":"Result","action":"search"}
                        ],
                        "actions": [{"id":"search","operation":OPERATION,"inputs":["query"],"effect":"read","result":"card/v1"}],
                        "backend":{"type":"existing","secrets":[]},"link_hosts":[]
                    },
                    "destination":DESTINATION, "setup_required":false, "revision":"a".repeat(64)
                }),
            )
        } else {
            (403, json!({"version":2,"error":{"code":"not_authorized"}}))
        };
        Ok(Reply { status: data.0, body: serde_json::to_vec(&data.1).unwrap() })
    }
}

fn state(grants: &Arc<Grants>) -> AppState {
    AppState {
        bridge: grants.clone(),
        expected_hostname: Arc::from(HOST),
        plan: Some(grants.clone()),
        share: None,
        sign: None,
        licence: None,
        firm_settings: None,
        mail: None,
        firm_reviews: Arc::default(),
        credential_checks: Default::default(),
        deployment_id: Some("synthetic-firm".into()),
        auth_installation_id: format!("lpa_{}", "a".repeat(32)),
        sign_installation_id: None,
        members: None,
        share_management: None,
        // A chat grant requires a configured runtime. The test never contacts it.
        assistant: AssistantState::loopback("http://127.0.0.1:1", "sample"),
        capture: None,
        plugins: Some(Arc::new(crate::router::PluginState {
            catalogue: None,
            not_activated: Default::default(),
            exchange: grants.clone(),
            staff: Some(grants.clone()),
            forward: grants.clone(),
        })),
        draft: None,
        finance: None,
        time: None,
        convert: None,
    }
}

async fn request(app: &Router, origin: &str, cookie: &str, body: &str) -> (Code, String) {
    let response = app
        .clone()
        .oneshot(
            Request::post(SEARCH)
                .header("host", HOST)
                .header("origin", origin)
                .header("cookie", cookie)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (status, String::from_utf8(to_bytes(response.into_body(), 32 * 1024).await.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn explicit_research_search_requires_session_and_current_grants_at_the_http_boundary() {
    let grants = Arc::new(Grants::default());
    grants.session.store(true, Ordering::SeqCst);
    let module_state = grants.clone();
    let server = Router::new().route("/mcp", post(move |headers: HeaderMap, Json(rpc): Json<Value>| {
        let state = module_state.clone();
        async move {
            assert_eq!(headers["authorization"], format!("Bearer {MCP_TOKEN}"));
            assert!(!headers.contains_key("cookie"));
            let method = rpc["method"].as_str().unwrap();
            state.calls.lock().unwrap().push(rpc.clone());
            if method != "initialize" {
                assert_eq!(headers["mcp-session-id"], "synthetic-module-session");
                assert_eq!(headers["mcp-protocol-version"], "2025-03-26");
            }
            let result = match method {
                "initialize" => json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}}}),
                "notifications/initialized" => return Code::ACCEPTED.into_response(),
                "tools/list" => {
                    let mut schema = schema();
                    if state.changed_schema.load(Ordering::SeqCst) {
                        schema["additionalProperties"] = json!(true);
                    }
                    json!({"tools":[{"name":TOOL,"inputSchema":schema},{"name":"write_result","inputSchema":{"type":"object"}}]})
                }
                "tools/call" => {
                    assert_eq!(rpc["params"], json!({"name":TOOL,"arguments":{"query":"Sample Case"}}));
                    if state.revoke_on_call.load(Ordering::SeqCst) {
                        state.plugin.store(false, Ordering::SeqCst);
                    }
                    json!({"structuredContent":{"results":[{"title":"Example <script>","citation":"2099 Example 1","excerpt":"Written notice."}]},"isError":false})
                }
                _ => panic!("Unexpected MCP method"),
            };
            let mut response = Json(json!({"jsonrpc":"2.0","id":rpc["id"],"result":result})).into_response();
            if method == "initialize" {
                response.headers_mut().insert("mcp-session-id", "synthetic-module-session".parse().unwrap());
            }
            response
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/mcp", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let mut key_file = tempfile::NamedTempFile::new().unwrap();
    writeln!(key_file, "{MCP_TOKEN}").unwrap();
    let module = Arc::new(
        Module::new(Config {
            endpoint,
            package: PACKAGE.into(),
            operation: OPERATION.into(),
            approved_destination: DESTINATION.into(),
            credential_file: key_file.path().into(),
        })
        .unwrap(),
    );
    let app = routes(Some(module)).with_state(state(&grants));
    let origin = format!("https://{HOST}");
    let session = format!("__Host-auth-session={SESSION}");
    let query = "query=Sample+Case";
    assert_eq!(request(&app, &origin, "", query).await.0, Code::FORBIDDEN);
    grants.plugin.store(true, Ordering::SeqCst);
    assert_eq!(request(&app, &origin, &session, query).await.0, Code::FORBIDDEN);
    grants.gateway.store(true, Ordering::SeqCst);
    assert_eq!(request(&app, "https://example.invalid", &session, query).await.0, Code::FORBIDDEN);
    assert_eq!(request(&app, &origin, &session, "query=Sample+Case&endpoint=other").await.0, Code::UNPROCESSABLE_ENTITY);
    grants.plugin.store(false, Ordering::SeqCst);
    assert_eq!(request(&app, &origin, &session, query).await.0, Code::FORBIDDEN);
    assert!(grants.calls.lock().unwrap().is_empty());

    grants.plugin.store(true, Ordering::SeqCst);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        key_file.as_file().set_permissions(std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(request(&app, &origin, &session, query).await.0, Code::BAD_GATEWAY);
        assert!(grants.calls.lock().unwrap().is_empty());
        key_file.as_file().set_permissions(std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    grants.changed_schema.store(true, Ordering::SeqCst);
    assert_eq!(request(&app, &origin, &session, query).await.0, Code::BAD_GATEWAY);
    assert_eq!(grants.calls.lock().unwrap().iter().filter(|rpc| rpc["method"] == "tools/call").count(), 0);

    grants.changed_schema.store(false, Ordering::SeqCst);
    let (status, page) = request(&app, &origin, &session, query).await;
    assert_eq!(status, Code::OK);
    assert!(page.contains("Example &lt;script&gt;") && !page.contains(MCP_TOKEN) && !page.contains(SESSION));
    assert!(page.contains("Provider summaries may contain errors") && !page.contains("<blockquote>"));
    grants.revoke_on_call.store(true, Ordering::SeqCst);
    let (status, page) = request(&app, &origin, &session, query).await;
    assert_eq!(status, Code::FORBIDDEN);
    assert!(!page.contains("Written notice."));
    assert_eq!(grants.calls.lock().unwrap().iter().filter(|rpc| rpc["method"] == "tools/call").count(), 2);
    task.abort();
}

#[tokio::test]
async fn shared_research_requires_an_active_session_and_gateway_grant() {
    let grants = Arc::new(Grants::default());
    let state = state(&grants);
    let mut headers = HeaderMap::new();
    headers.insert("host", HOST.parse().unwrap());
    headers.insert("cookie", format!("__Host-auth-session={SESSION}").parse().unwrap());
    assert!(!permitted(&state, &headers).await);
    grants.session.store(true, Ordering::SeqCst);
    assert!(!permitted(&state, &headers).await);
    grants.gateway.store(true, Ordering::SeqCst);
    assert!(permitted(&state, &headers).await);
    grants.gateway.store(false, Ordering::SeqCst);
    assert!(!permitted(&state, &headers).await);
}

struct SharedBackend(Arc<Grants>);
impl ShareForward for SharedBackend {
    fn forward(&self, request: Upstream) -> Result<Reply, ForwardError> {
        assert_eq!(request.bearer, PLUGIN_TOKEN);
        if request.path == super::super::ACCESS {
            return Ok(Reply { status: 204, body: vec![] });
        }
        let path = "/staff/v1/plugins/firm.legalx";
        if request.path == path {
            let data = if self.0.plugin.load(Ordering::SeqCst) {
                (
                    200,
                    json!({"manifest": {"schema":2,"id":"firm.legalx","version":"0.1.2","label":"LegalX",
                    "apps":["plugins","draft"],"service":"firm-legalx",
                    "pane":[{"type":"text","id":"act","label":"Act"},{"type":"text","id":"provision","label":"Provision"},
                        {"type":"button","label":"Read","action":"read_provision"},{"type":"status","label":"Result","action":"read_provision"}],
                    "actions":[{"id":"read_provision","operation":"legalx.read_provision","inputs":["act","provision"],"effect":"read","result":"card/v1"}],
                    "backend":{"type":"existing","secrets":[]},"link_hosts":["example.org"]},
                    "destination":DESTINATION,"setup_required":false,"revision":"a".repeat(64),
                    "digest":"4fc91c7e0239729f910cfc6c94c2b2d8a948484ac9c9985944caafb445a66312"}),
                )
            } else {
                (403, json!({"version":2,"error":{"code":"not_authorized"}}))
            };
            return Ok(Reply { status: data.0, body: serde_json::to_vec(&data.1).unwrap() });
        }
        assert_eq!(request.path, format!("{path}/actions/read_provision"));
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        self.0.calls.lock().unwrap().push(body);
        if self.0.revoke_on_call.load(Ordering::SeqCst) {
            self.0.gateway.store(false, Ordering::SeqCst);
        }
        Ok(Reply {
            status: 200,
            body: serde_json::to_vec(&json!({"version":2,"result":{"type":"card/v1","title":"Synthetic Act",
            "fields":[],"sections":[{"label":"Text","truncated":false,"items":[{"text":"Synthetic provision.","url":"https://example.org/act"}]}],
            "source":{"name":"Synthetic","operation":"legalx.read_provision","fetched_at":"2026-12-23T10:00:00Z"}}}))
            .unwrap(),
        })
    }
}

#[tokio::test]
async fn shared_assisted_http_dispatches_only_approved_fields_and_discards_revoked_results() {
    let grants = Arc::new(Grants::default());
    grants.session.store(true, Ordering::SeqCst);
    grants.gateway.store(true, Ordering::SeqCst);
    grants.plugin.store(true, Ordering::SeqCst);
    let mut state = state(&grants);
    let plugins = Arc::get_mut(state.plugins.as_mut().unwrap()).unwrap();
    plugins.forward = Arc::new(SharedBackend(grants.clone()));
    let app = crate::router::research::assisted_routes().with_state(state);
    let body =
        json!({"package":"firm.legalx","revision":"a".repeat(64),"action":"read_provision", "values":{"f:act":"synthetic-act","f:provision":"s. 1"}});
    let send = async |body: Value| {
        let request = Request::post("/app/research/assisted")
            .header("host", HOST)
            .header("origin", format!("https://{HOST}"))
            .header("cookie", format!("__Host-auth-session={SESSION}"))
            .header("x-linchpin-session-tag", crate::router::session_tag(SESSION))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), Code::OK);
        serde_json::from_slice::<Value>(&to_bytes(response.into_body(), 32768).await.unwrap()).unwrap()
    };
    let success = send(body.clone()).await;
    assert!(success["html"].as_str().unwrap().contains("Synthetic provision."), "{success}");
    assert_eq!(grants.calls.lock().unwrap()[0]["inputs"], json!({"act":"synthetic-act","provision":"s. 1"}));
    let mut url = body.clone();
    url["values"]["f:act"] = json!("https://example.invalid");
    assert!(!send(url).await["html"].as_str().unwrap().contains("Synthetic provision."));
    let mut hidden = body.clone();
    hidden["values"]["f:hidden"] = json!("not approved");
    assert!(!send(hidden).await["html"].as_str().unwrap().contains("Synthetic provision."));
    assert_eq!(grants.calls.lock().unwrap().len(), 1);
    grants.revoke_on_call.store(true, Ordering::SeqCst);
    assert!(!send(body).await["html"].as_str().unwrap().contains("Synthetic provision."));
    assert_eq!(grants.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn research_synthesis_binds_preview_to_the_ordered_sources_and_rechecks_grants() {
    let grants = Arc::new(Grants::default());
    grants.session.store(true, Ordering::SeqCst);
    grants.plugin.store(true, Ordering::SeqCst);
    let mut state = state(&grants);
    Arc::get_mut(state.plugins.as_mut().unwrap()).unwrap().forward = Arc::new(SharedBackend(grants.clone()));
    let mut key = tempfile::NamedTempFile::new().unwrap();
    key.write_all(MCP_TOKEN.as_bytes()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen = calls.clone();
    let runtime = Router::new().route(
        "/v1/research",
        post(move |Json(body): Json<Value>| async move {
            seen.lock().unwrap().push(body.clone());
            if body["mode"] == "preview" { Json(json!({"model":"local","deployment":"v1"})) } else { Json(json!({"answer":"Synthetic [1]"})) }
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, runtime).await.unwrap() });
    let gateway = super::super::AssistantGateway::configured(
        serde_json::from_value(json!({"origin":origin,"credential_file":key.path(),"saved_copies":false})).unwrap(),
    )
    .unwrap();
    let app = crate::router::research::routes(Some(gateway.clone())).merge(super::super::routes(gateway)).with_state(state);
    let send = async |path: &str, body: Value| {
        let request = Request::post(path)
            .header("host", HOST)
            .header("origin", format!("https://{HOST}"))
            .header("cookie", format!("__Host-auth-session={SESSION}"))
            .header("x-linchpin-session-tag", crate::router::session_tag(SESSION))
            .header("x-linchpin-research-sources", "1")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        (response.status(), serde_json::from_slice::<Value>(&to_bytes(response.into_body(), 32768).await.unwrap()).unwrap_or_default())
    };
    let (_, reply) = send(
        "/app/research",
        json!({"package":"firm.legalx","revision":"a".repeat(64),"action":"read_provision","values":{"f:act":"private-query","f:provision":"s. 2"}}),
    )
    .await;
    let html = reply["html"].as_str().unwrap();
    let id = html.split_once("data-research-select=\"").unwrap_or_else(|| panic!("{html}")).1.split('"').next().unwrap();
    let path = "/app/research/synthesis";
    let preview = json!({"mode":"preview","sources":[id]});
    let memo = json!({"mode":"memo","sources":[id],"deployment":"v1"});
    assert_eq!(send(path, memo.clone()).await.0, Code::CONFLICT);
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(send(path, preview.clone()).await.1["model"], "local");
    assert!(calls.lock().unwrap()[0].get("excerpts").is_none());
    assert_eq!(send(path, json!({"mode":"memo","sources":[id],"deployment":"v2"})).await.0, Code::CONFLICT);
    assert_eq!(send(path, preview.clone()).await.0, Code::OK);
    assert_eq!(send(path, memo.clone()).await.1["answer"], "Synthetic [1]");
    assert_eq!(send(path, memo.clone()).await.0, Code::CONFLICT);
    let sent = calls.lock().unwrap()[2].clone();
    assert_eq!(sent["excerpts"], json!(["Synthetic — Synthetic Act\nText: Synthetic provision."]));
    assert!(!sent.to_string().contains("private-query"));
    assert_eq!(send(path, preview).await.0, Code::OK);
    grants.plugin.store(false, Ordering::SeqCst);
    assert_eq!(send(path, memo).await.0, Code::FORBIDDEN);
    assert_eq!(calls.lock().unwrap().len(), 4);
    task.abort();
}
