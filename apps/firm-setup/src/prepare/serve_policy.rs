//! Pure acceptance rules for the synthetic staff stack's `serve status --json`.
//!
//! The Windows pilot reads Tailscale Serve/Funnel state as JSON and refuses to
//! continue on anything it does not recognise. Keeping those rules here, free of
//! process execution, lets Linux unit tests pin them with synthetic JSON.
//!
//! Fail-closed by design: any non-empty `AllowFunnel` object is rejected, even
//! when its entries are `false`, because we do not model Funnel allow rules and
//! must not enable or accept one we do not understand.

use serde_json::Value;

const ROOT_TARGET: &str = "http://127.0.0.1:8083";
const APP_TARGET: &str = "http://127.0.0.1:7000/app/";

fn route(status: &Value, host: &str, path: &str, target: &str) -> bool {
    status["Web"][host]["Handlers"][path]["Proxy"] == target
}

/// Whether a `serve status --json` result is safe to build on before changes:
/// null or an object, funnel off, no foreign site, and every present handler one
/// of ours with its expected proxy. Missing routes are fine; the caller adds them.
pub(crate) fn current_status_acceptable(status: &Value, host: &str) -> bool {
    if !status.is_null() && !status.is_object() {
        return false;
    }
    if status.get("AllowFunnel").is_some_and(|funnel| !funnel.as_object().is_some_and(|rules| rules.is_empty())) {
        return false;
    }
    if status.get("Web").is_some_and(|web| !web.as_object().is_some_and(|sites| sites.keys().all(|key| key == host))) {
        return false;
    }
    !status["Web"][host]["Handlers"].as_object().is_some_and(|handlers| {
        handlers.keys().any(|path| !matches!(path.as_str(), "/" | "/app/"))
            || handlers.contains_key("/") && !route(status, host, "/", ROOT_TARGET)
            || handlers.contains_key("/app/") && !route(status, host, "/app/", APP_TARGET)
    })
}

/// Whether the stack is fully configured after changes: funnel off and both
/// exact routes present with their expected proxies.
pub(crate) fn configured_status_acceptable(status: &Value, host: &str) -> bool {
    !status.get("AllowFunnel").is_some_and(|funnel| !funnel.as_object().is_some_and(|rules| rules.is_empty()))
        && route(status, host, "/", ROOT_TARGET)
        && route(status, host, "/app/", APP_TARGET)
}

#[cfg(test)]
mod tests {
    use super::{configured_status_acceptable, current_status_acceptable};
    use serde_json::{Value, json};

    const HOST: &str = "node.example.invalid:443";
    const FOREIGN: &str = "other.example.invalid:443";

    fn exact() -> Value {
        json!({ "Web": { HOST: { "Handlers": {
            "/": { "Proxy": "http://127.0.0.1:8083" },
            "/app/": { "Proxy": "http://127.0.0.1:7000/app/" },
        } } } })
    }

    #[test]
    fn current_accepts_absent_empty_and_exact() {
        assert!(current_status_acceptable(&Value::Null, HOST));
        assert!(current_status_acceptable(&json!({}), HOST));
        assert!(current_status_acceptable(&json!({ "AllowFunnel": {} }), HOST));
        assert!(current_status_acceptable(&json!({ "Web": { HOST: {} } }), HOST));
        assert!(current_status_acceptable(&json!({ "Web": { HOST: { "Handlers": {} } } }), HOST));
        assert!(current_status_acceptable(&exact(), HOST));
        // Partially configured is still acceptable; the caller adds the rest.
        assert!(current_status_acceptable(&json!({ "Web": { HOST: { "Handlers": { "/": { "Proxy": "http://127.0.0.1:8083" } } } } }), HOST));
        assert!(current_status_acceptable(&json!({ "Web": { HOST: { "Handlers": { "/app/": { "Proxy": "http://127.0.0.1:7000/app/" } } } } }), HOST));
    }

    #[test]
    fn current_rejects_non_object_status() {
        for status in [json!([]), json!("serving"), json!(7), json!(true)] {
            assert!(!current_status_acceptable(&status, HOST), "accepted {status}");
        }
    }

    #[test]
    fn current_rejects_any_nonempty_allow_funnel() {
        // A false-valued entry is still rejected: unchanged fail-closed behavior.
        for funnel in [json!({ HOST: false }), json!({ HOST: true }), json!(false), json!("off")] {
            let status = json!({ "AllowFunnel": funnel });
            assert!(!current_status_acceptable(&status, HOST), "accepted funnel {funnel}");
        }
    }

    #[test]
    fn current_rejects_foreign_web_site_or_non_object_web() {
        for web in [json!({ HOST: {}, FOREIGN: {} }), json!({ FOREIGN: {} }), json!("web")] {
            let status = json!({ "Web": web });
            assert!(!current_status_acceptable(&status, HOST), "accepted web {web}");
        }
    }

    #[test]
    fn current_rejects_unexpected_handler_path() {
        let unexpected = json!({ "Web": { HOST: { "Handlers": { "/other": { "Proxy": "http://127.0.0.1:8083" } } } } });
        assert!(!current_status_acceptable(&unexpected, HOST));
        let extra = json!({ "Web": { HOST: { "Handlers": {
            "/": { "Proxy": "http://127.0.0.1:8083" },
            "/other": {},
        } } } });
        assert!(!current_status_acceptable(&extra, HOST));
    }

    #[test]
    fn current_rejects_wrong_proxy_on_present_route() {
        let wrong_root = json!({ "Web": { HOST: { "Handlers": { "/": { "Proxy": "http://127.0.0.1:9999" } } } } });
        assert!(!current_status_acceptable(&wrong_root, HOST));
        let wrong_app = json!({ "Web": { HOST: { "Handlers": { "/app/": { "Proxy": "http://127.0.0.1:8083" } } } } });
        assert!(!current_status_acceptable(&wrong_app, HOST));
        let absent_proxy = json!({ "Web": { HOST: { "Handlers": { "/": {} } } } });
        assert!(!current_status_acceptable(&absent_proxy, HOST));
    }

    #[test]
    fn configured_accepts_exact_routes_without_funnel() {
        assert!(configured_status_acceptable(&exact(), HOST));
        let mut empty_funnel = exact();
        empty_funnel["AllowFunnel"] = json!({});
        assert!(configured_status_acceptable(&empty_funnel, HOST));
    }

    #[test]
    fn configured_rejects_missing_or_wrong_routes() {
        let missing_root = json!({ "Web": { HOST: { "Handlers": { "/app/": { "Proxy": "http://127.0.0.1:7000/app/" } } } } });
        assert!(!configured_status_acceptable(&missing_root, HOST));
        let missing_app = json!({ "Web": { HOST: { "Handlers": { "/": { "Proxy": "http://127.0.0.1:8083" } } } } });
        assert!(!configured_status_acceptable(&missing_app, HOST));
        let wrong_root = json!({ "Web": { HOST: { "Handlers": {
            "/": { "Proxy": "http://127.0.0.1:8081" },
            "/app/": { "Proxy": "http://127.0.0.1:7000/app/" },
        } } } });
        assert!(!configured_status_acceptable(&wrong_root, HOST));
        let wrong_app = json!({ "Web": { HOST: { "Handlers": {
            "/": { "Proxy": "http://127.0.0.1:8083" },
            "/app/": { "Proxy": "http://127.0.0.1:8083" },
        } } } });
        assert!(!configured_status_acceptable(&wrong_app, HOST));
        assert!(!configured_status_acceptable(&json!({}), HOST));
        let funnel = json!({ "AllowFunnel": { HOST: false }, "Web": { HOST: { "Handlers": {
            "/": { "Proxy": "http://127.0.0.1:8083" },
            "/app/": { "Proxy": "http://127.0.0.1:7000/app/" },
        } } } });
        assert!(!configured_status_acceptable(&funnel, HOST));
    }
}
