use super::*;
use linchpin_app::assistant::AssistantState;

async fn read(state: AppState, search: bool) -> (StatusCode, String) {
    let request = Request::builder().header(header::HOST, HOST).header(header::COOKIE, format!("__Host-auth-session={SESSION}"));
    let request = if search {
        request
            .method("POST")
            .uri("/app/search")
            .header(header::ORIGIN, format!("https://{HOST}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("q=AI"))
    } else {
        request.uri("/app/admin/ai").body(Body::empty())
    };
    let response = routes(state).oneshot(request.unwrap()).await.unwrap();
    (response.status(), String::from_utf8(axum::body::to_bytes(response.into_body(), 65536).await.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn local_configuration_is_read_only() {
    for (assistant, grant, expected) in [
        (None, None, "No AI model is configured"),
        (Some(AssistantState::disabled()), None, "No AI model is configured"),
        (Some(AssistantState::mock()), None, "Answers are samples"),
        (AssistantState::loopback("http://127.0.0.1:1", "sample:7b"), None, "cannot check your plan"),
        (AssistantState::loopback("http://127.0.0.1:1", "sample:7b"), Some(false), "does not include"),
        (AssistantState::loopback("http://127.0.0.1:1", "sample:7b"), Some(true), "sample:7b"),
        (AssistantState::loopback("http://127.0.0.1:1", "/private/<marker>?token=hidden-value"), Some(true), "Name hidden"),
    ] {
        let mut state = make_state(true);
        state.assistant = assistant;
        state.plan = grant.map(assistant::plan_stub_with_chat);
        let (status, html) = read(state, false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains(expected), "{expected}");
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert_eq!(html.contains("Not tested on this page"), grant == Some(true));
        for forbidden in ["127.0.0.1", "/private", "marker", "hidden-value", "<form"] {
            assert!(!html.contains(forbidden), "{forbidden}");
        }
    }
}

#[tokio::test]
async fn only_admins_find_ai() {
    for (state, visible) in [(make_state(true), true), (make_staff_state(), false)] {
        let (status, html) = read(state, true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(html.contains("/app/admin/ai"), visible);
    }
}

#[tokio::test]
async fn auth_outage_hides_configuration() {
    struct Offline;
    impl Exchange for Offline {
        fn exchange(&self, _: Secret) -> AuthResult<()> {
            Err(AuthError::Unavailable)
        }
        fn exchange_identity(&self, _: Secret) -> AuthResult<(String, bool)> {
            Err(AuthError::Unavailable)
        }
    }
    let mut state = make_state(true);
    state.bridge = Arc::new(Offline);
    let (status, html) = read(state, false).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!html.contains("No AI model"));
}
