//! Synthetic host authorization proof for one read-only MCP operation.
use super::samples::Sample;
use linchpin_mcp_client::{
    Admission,
    tools::{AdvertisedTool, Client, Limits, SchemaValidator, ToolDispatch, ToolError, ToolGate, ToolPage, ToolResponse},
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const SERVER: &str = "synthetic-research";
const READ: &str = "read_selected_decisions";
const SAMPLE: &str = "research-v1-s1";

fn read_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"sample": {"enum": [SAMPLE]}},
        "required": ["sample"],
        "additionalProperties": false,
    })
}

#[derive(Default)]
struct RecordingHost {
    calls: AtomicUsize,
    revoke_on_dispatch: AtomicBool,
    revoked: AtomicBool,
}

impl ToolGate for &RecordingHost {
    fn check(&self, server: &str, tool: Option<&str>) -> Admission {
        if server == SERVER && tool.is_none_or(|name| name == READ) && !self.revoked.load(Ordering::SeqCst) {
            Admission::Allowed
        } else {
            Admission::Denied
        }
    }
}

impl SchemaValidator for &RecordingHost {
    fn validate(&self, schema: &Value, arguments: &Value) -> bool {
        schema == &read_schema() && arguments == &json!({"sample": SAMPLE})
    }
}

impl ToolDispatch for &RecordingHost {
    async fn list_page(&self, server: &str, cursor: Option<&str>) -> Result<ToolPage, ToolError> {
        assert_eq!(server, SERVER);
        assert!(cursor.is_none());
        Ok(ToolPage {
            tools: [READ, "write_decision"]
                .into_iter()
                .map(|name| AdvertisedTool { name: name.to_owned(), description: None, input_schema: read_schema() })
                .collect(),
            next_cursor: None,
        })
    }

    async fn call(&self, server: &str, name: &str, arguments: Value) -> Result<ToolResponse, ToolError> {
        assert_eq!((server, name), (SERVER, READ));
        assert_eq!(arguments, json!({"sample": SAMPLE}));
        self.calls.fetch_add(1, Ordering::SeqCst);
        let sample = Sample::resolve(SAMPLE).expect("synthetic sample");
        let (_, excerpt) = sample.passages[0];
        if self.revoke_on_dispatch.load(Ordering::SeqCst) {
            self.revoked.store(true, Ordering::SeqCst);
        }
        Ok(ToolResponse { content: json!({"excerpt": excerpt}), is_error: false })
    }
}

#[tokio::test]
async fn synthetic_module_read_is_allowlisted_and_revocation_suppresses_the_result() {
    let host = RecordingHost::default();
    let client = Client::new(&host, &host, &host, Limits { pages: 1, tools: 2, bytes: 1024 }).unwrap();
    assert!(matches!(client.discover("other-server").await, Err(ToolError::Denied)));

    let tools = client.discover(SERVER).await.unwrap();
    assert_eq!(tools.iter().map(|tool| tool.name()).collect::<Vec<_>>(), [READ]);
    let read = &tools[0];
    for arguments in [json!({"sample": "research-live-s1"}), json!({"sample": SAMPLE, "write": true})] {
        assert_eq!(client.call(read, arguments).await, Err(ToolError::InvalidArguments));
    }
    assert_eq!(host.calls.load(Ordering::SeqCst), 0);

    let allowed = client.call(read, json!({"sample": SAMPLE})).await.unwrap();
    assert!(allowed["excerpt"].as_str().unwrap().contains("notice"));

    host.revoke_on_dispatch.store(true, Ordering::SeqCst);
    assert_eq!(client.call(read, json!({"sample": SAMPLE})).await, Err(ToolError::Denied));
    assert_eq!(client.call(read, json!({"sample": SAMPLE})).await, Err(ToolError::Denied));
    assert_eq!(host.calls.load(Ordering::SeqCst), 2);
}
