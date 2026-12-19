//! Pure acceptance rules for a recipient node's `tailscale serve status --json`.
//!
//! Recipients reach Share through Tailscale Funnel on a separate recipient node,
//! so unlike the staff node (`serve_policy`) this module accepts Funnel, but only
//! on the three public ports below and only for the expected proxy target. Keeping
//! the rules free of process execution lets Linux unit tests pin them with
//! synthetic JSON.

use serde_json::{Map, Value};

/// Funnel ports Tailscale allows.
const FUNNEL_PORTS: [u16; 3] = [443, 8443, 10000];

/// `value` as an object whose keys are all in `allowed`. `None` for a non-object
/// or an object carrying any other key, so a present unexpected key is refused.
fn only_keys<'a>(value: &'a Value, allowed: &[&str]) -> Option<&'a Map<String, Value>> {
    value.as_object().filter(|object| object.keys().all(|key| allowed.contains(&key.as_str())))
}

/// The sole entry of a one-key object when that key is `key`.
fn sole<'a>(object: &'a Value, key: &str) -> Option<&'a Value> {
    object.as_object().filter(|map| map.len() == 1).and_then(|map| map.get(key))
}

/// Whether `value` is exactly `{"HTTPS": true}`.
fn is_https_true(value: &Value) -> bool {
    value.as_object().is_some_and(|object| object.len() == 1 && object.get("HTTPS") == Some(&Value::Bool(true)))
}

/// A present, non-empty `Services`/`Foreground` is unmodelled state we must not
/// accept; absent, `null` or `{}` is fine.
fn unmodelled_present(status: &Value) -> bool {
    ["Services", "Foreground"]
        .iter()
        .any(|key| status.get(key).is_some_and(|value| !(value.is_null() || value.as_object().is_some_and(Map::is_empty))))
}

/// Whether a `serve status --json` result is safe to build on before changes:
/// null or an object, Funnel allowed only on our site, and every present piece is
/// ours with its expected value. Missing pieces are fine; the caller adds them.
pub(crate) fn current_recipient_status_acceptable(status: &Value, host: &str, port: u16, target: &str) -> bool {
    if !FUNNEL_PORTS.contains(&port) || unmodelled_present(status) {
        return false;
    }
    if !status.is_null() && !status.is_object() {
        return false;
    }
    let port = port.to_string();
    let site = format!("{host}:{port}");
    let tcp_ok = status
        .get("TCP")
        .is_none_or(|tcp| tcp.is_null() || only_keys(tcp, &[&port]).is_some_and(|entries| entries.get(&port).is_none_or(is_https_true)));
    let web_ok = status.get("Web").is_none_or(|web| {
        web.is_null()
            || only_keys(web, &[&site]).is_some_and(|sites| {
                sites.get(&site).is_none_or(|entry| {
                    only_keys(entry, &["Handlers"]).is_some_and(|fields| {
                        fields.get("Handlers").is_none_or(|handlers| {
                            only_keys(handlers, &["/"]).is_some_and(|paths| {
                                paths.get("/").is_none_or(|root| {
                                    only_keys(root, &["Proxy"])
                                        .is_some_and(|fields| fields.get("Proxy").is_none_or(|proxy| proxy.as_str() == Some(target)))
                                })
                            })
                        })
                    })
                })
            })
    });
    let funnel_ok = status.get("AllowFunnel").is_none_or(|funnel| {
        funnel.is_null() || only_keys(funnel, &[&site]).is_some_and(|rules| rules.get(&site).is_none_or(|value| value == &Value::Bool(true)))
    });
    tcp_ok && web_ok && funnel_ok
}

/// Whether the recipient node is fully configured after changes: exactly the one
/// Funnel port, the one site route to `target`, and Funnel allowed for that site.
pub(crate) fn configured_recipient_status_acceptable(status: &Value, host: &str, port: u16, target: &str) -> bool {
    if !FUNNEL_PORTS.contains(&port) || unmodelled_present(status) {
        return false;
    }
    let port = port.to_string();
    let site = format!("{host}:{port}");
    status.get("TCP").is_some_and(|tcp| sole(tcp, &port).is_some_and(is_https_true))
        && status.get("Web").is_some_and(|web| {
            sole(web, &site).is_some_and(|entry| {
                sole(entry, "Handlers").is_some_and(|handlers| {
                    sole(handlers, "/").is_some_and(|root| sole(root, "Proxy").is_some_and(|proxy| proxy.as_str() == Some(target)))
                })
            })
        })
        && status.get("AllowFunnel").is_some_and(|funnel| sole(funnel, &site) == Some(&Value::Bool(true)))
}

#[cfg(test)]
mod tests {
    use super::{configured_recipient_status_acceptable, current_recipient_status_acceptable};
    use serde_json::{Value, json};

    const HOST: &str = "recipient.example.invalid";
    const PORT: u16 = 443;
    const TARGET: &str = "http://100.64.0.1:8082";
    const FOREIGN: &str = "other.example.invalid";

    fn site(host: &str, port: u16) -> String {
        format!("{host}:{port}")
    }

    fn current(status: &Value) -> bool {
        current_recipient_status_acceptable(status, HOST, PORT, TARGET)
    }

    fn configured(status: &Value) -> bool {
        configured_recipient_status_acceptable(status, HOST, PORT, TARGET)
    }

    fn exact(host: &str, port: u16) -> Value {
        let site = site(host, port);
        json!({
            "TCP": { (port.to_string()): { "HTTPS": true } },
            "Web": { (site.clone()): { "Handlers": { "/": { "Proxy": TARGET } } } },
            "AllowFunnel": { (site): true },
        })
    }

    #[test]
    fn current_accepts_null_empty_and_exact_funnel_ports() {
        assert!(current(&Value::Null));
        assert!(current(&json!({})));
        assert!(current(&json!({ "TCP": {}, "Web": {}, "AllowFunnel": {} })));
        // Empty intermediate entries are missing pieces, not foreign ones.
        assert!(current(&json!({ "Web": { (site(HOST, PORT)): {} } })));
        assert!(current(&json!({ "Web": { (site(HOST, PORT)): { "Handlers": {} } } })));
        // The `current`/`configured` helpers pin PORT=443, so check any other
        // approved port through the functions directly.
        for port in [443, 8443, 10000] {
            assert!(current_recipient_status_acceptable(&exact(HOST, port), HOST, port, TARGET), "refused port {port}");
            assert!(configured_recipient_status_acceptable(&exact(HOST, port), HOST, port, TARGET), "refused configured port {port}");
        }
    }

    #[test]
    fn refuses_ports_outside_the_funnel_set() {
        for port in [80, 444, 8080] {
            // Pass `port` through so the Funnel-port guard itself is exercised
            // (the `current`/`configured` helpers pin PORT=443).
            assert!(!current_recipient_status_acceptable(&exact(HOST, port), HOST, port, TARGET), "accepted port {port}");
            assert!(!configured_recipient_status_acceptable(&exact(HOST, port), HOST, port, TARGET), "accepted configured port {port}");
            // Even when the shape is otherwise acceptable for that port.
            let status = json!({ "TCP": { (port.to_string()): { "HTTPS": true } } });
            assert!(!current_recipient_status_acceptable(&status, HOST, port, TARGET), "accepted TCP-only port {port}");
        }
    }

    #[test]
    fn current_rejects_non_object_status() {
        for status in [json!([]), json!("serving"), json!(7), json!(true)] {
            assert!(!current(&status), "accepted {status}");
        }
    }

    #[test]
    fn current_rejects_funnel_or_site_we_do_not_own() {
        // A foreign site in Web or AllowFunnel, a false allow rule, and any
        // non-boolean value.
        let foreign_web = json!({ "Web": { (site(HOST, PORT)): {}, (site(FOREIGN, PORT)): {} } });
        assert!(!current(&foreign_web));
        let foreign_site_web = json!({ "Web": { (site(FOREIGN, PORT)): {} } });
        assert!(!current(&foreign_site_web));
        let foreign_funnel = json!({ "AllowFunnel": { (site(FOREIGN, PORT)): true } });
        assert!(!current(&foreign_funnel));
        for value in [json!(false), json!("on"), json!(1)] {
            let status = json!({ "AllowFunnel": { (site(HOST, PORT)): value } });
            assert!(!current(&status), "accepted allow value {value}");
        }
    }

    #[test]
    fn current_rejects_unexpected_tcp_entries() {
        let extra_port = json!({ "TCP": { (PORT.to_string()): { "HTTPS": true }, "80": { "HTTP": true } } });
        assert!(!current(&extra_port));
        let http_instead = json!({ "TCP": { (PORT.to_string()): { "HTTP": true } } });
        assert!(!current(&http_instead));
        let not_https_true = json!({ "TCP": { (PORT.to_string()): { "HTTPS": false } } });
        assert!(!current(&not_https_true));
    }

    #[test]
    fn current_rejects_the_staff_route_and_wrong_target() {
        let staff_route = json!({ "Web": { (site(HOST, PORT)): { "Handlers": { "/app/": { "Proxy": TARGET } } } } });
        assert!(!current(&staff_route));
        let both_paths = json!({ "Web": { (site(HOST, PORT)): { "Handlers": {
            "/": { "Proxy": TARGET },
            "/app/": { "Proxy": TARGET },
        } } } });
        assert!(!current(&both_paths));
        let wrong_target = json!({ "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": "http://100.64.0.1:9999" } } } } });
        assert!(!current(&wrong_target));
    }

    #[test]
    fn current_rejects_extra_keys_and_non_objects() {
        // The tightening: an extra key on the site entry, an extra key beside
        // Proxy, and a non-object "/" value are all refused.
        let extra_on_site = json!({ "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET } }, "Extra": 1 } } });
        assert!(!current(&extra_on_site));
        let extra_beside_proxy = json!({ "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET, "Extra": 1 } } } } });
        assert!(!current(&extra_beside_proxy));
        for root in [json!("http://100.64.0.1:8082"), json!(7), json!(true)] {
            let status = json!({ "Web": { (site(HOST, PORT)): { "Handlers": { "/": root } } } });
            assert!(!current(&status), "accepted root {root}");
        }
    }

    #[test]
    fn current_rejects_unmodelled_state_but_accepts_empty() {
        for key in ["Services", "Foreground"] {
            for value in [json!({ "x": 1 }), json!("on"), json!(7)] {
                let status = json!({ (key): value });
                assert!(!current(&status), "accepted {key}={value}");
                assert!(!configured(&status), "accepted configured {key}={value}");
            }
            let empty = json!({ (key): {} });
            assert!(current(&empty), "refused empty {key}");
            let null = json!({ (key): null });
            assert!(current(&null), "refused null {key}");
        }
    }

    #[test]
    fn configured_accepts_only_the_exact_shape() {
        assert!(configured(&exact(HOST, PORT)));
        // Missing, null and empty pieces are refused: AFTER changes it is exact.
        assert!(!configured(&Value::Null));
        assert!(!configured(&json!({})));
        let missing_web = json!({ "TCP": { (PORT.to_string()): { "HTTPS": true } }, "AllowFunnel": { (site(HOST, PORT)): true } });
        assert!(!configured(&missing_web));
        let missing_tcp =
            json!({ "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET } } } }, "AllowFunnel": { (site(HOST, PORT)): true } });
        assert!(!configured(&missing_tcp));
        let missing_funnel =
            json!({ "TCP": { (PORT.to_string()): { "HTTPS": true } }, "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET } } } } });
        assert!(!configured(&missing_funnel));
    }

    #[test]
    fn configured_rejects_extra_and_wrong_pieces() {
        let extra_tcp = json!({ "TCP": { (PORT.to_string()): { "HTTPS": true }, "80": {} }, "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET } } } }, "AllowFunnel": { (site(HOST, PORT)): true } });
        assert!(!configured(&extra_tcp));
        let foreign_web = json!({ "TCP": { (PORT.to_string()): { "HTTPS": true } }, "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET } } }, (site(FOREIGN, PORT)): {} }, "AllowFunnel": { (site(HOST, PORT)): true } });
        assert!(!configured(&foreign_web));
        let wrong_target = json!({ "TCP": { (PORT.to_string()): { "HTTPS": true } }, "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": "http://100.64.0.1:9999" } } } }, "AllowFunnel": { (site(HOST, PORT)): true } });
        assert!(!configured(&wrong_target));
        let false_funnel = json!({ "TCP": { (PORT.to_string()): { "HTTPS": true } }, "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET } } } }, "AllowFunnel": { (site(HOST, PORT)): false } });
        assert!(!configured(&false_funnel));
        let extra_on_root = json!({ "TCP": { (PORT.to_string()): { "HTTPS": true } }, "Web": { (site(HOST, PORT)): { "Handlers": { "/": { "Proxy": TARGET, "Extra": 1 } } } }, "AllowFunnel": { (site(HOST, PORT)): true } });
        assert!(!configured(&extra_on_root));
    }
}
