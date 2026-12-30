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
