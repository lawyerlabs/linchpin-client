//! The connection to the service of an app plugin that draws its own pages, such as Finance.
//!
//! The service keeps the data of the app and makes every decision about access. This process sends each
//! request on with a delegated token. It keeps no data of the app and no token.

use crate::{
    draft::{DraftExchange, Menu},
    share::{ForwardError, send_error},
};
use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
};
use std::{sync::Arc, time::Duration};

/// What the pages of an app can show in their rail: the name of the firm, and the other apps of this
/// person. It is one form-encoded line. It gives no access. The browser cannot set it.
pub const SHELL: HeaderName = HeaderName::from_static("x-linchpin-shell");

/// What is different for each app.
pub struct ServedApp {
    pub label: &'static str,
    /// The first page. Every address of the app starts with it.
    pub home: &'static str,
    /// The audience of the delegated tokens.
    pub audience: &'static str,
    /// The style and the script. They are the same for everybody, so they need no token.
    pub theme: &'static [&'static str],
    /// The largest request that the service accepts, in bytes.
    pub max_request: usize,
    /// Where a person finds the result of a change whose answer was lost.
    pub result: &'static str,
}

pub static FINANCE: ServedApp = ServedApp {
    label: "Finance",
    home: "/app/finance",
    audience: "linchpin:finance:staff",
    theme: &["/app/finance/finance.css", "/app/finance/finance.js"],
    // A file of 20 MB, with its form.
    max_request: 22 * 1024 * 1024,
    result: "the books",
};

pub static TIME: ServedApp = ServedApp {
    label: "Time",
    home: "/app/time",
    audience: "linchpin:time:staff",
    theme: &["/app/time/time.css"],
    max_request: 64 * 1024,
    result: "your timesheet",
};

/// The largest answer. An exported ledger is the largest one.
const MAX_REPLY: u64 = 64 * 1024 * 1024;
/// The headers of the browser that an app needs. The session cookie is never one of them.
const TO_APP: [HeaderName; 2] = [header::ORIGIN, header::CONTENT_TYPE];
/// The headers of an app that the browser needs. A cookie is never one of them.
const TO_BROWSER: [HeaderName; 7] = [
    header::CONTENT_TYPE,
    header::CONTENT_DISPOSITION,
    header::CONTENT_SECURITY_POLICY,
    header::CACHE_CONTROL,
    header::LOCATION,
    header::REFERRER_POLICY,
    header::X_CONTENT_TYPE_OPTIONS,
];

/// The wiring of one app.
pub struct AppService {
    pub app: &'static ServedApp,
    /// Session exchange for the audience of the app.
    pub exchange: Arc<dyn DraftExchange>,
    /// Which sessions show the app in the menu.
    pub menu: Menu,
    agent: ureq::Agent,
    origin: String,
}

/// One request of the browser, for the service.
pub struct Ask {
    /// True for a POST, false for a GET.
    pub change: bool,
    /// The path and the query.
    pub address: String,
    /// `None` only for the style and the script.
    pub token: Option<String>,
    /// The value of [`SHELL`], for a page.
    pub shell: Option<HeaderValue>,
    pub headers: HeaderMap,
    pub body: Bytes,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl AppService {
    /// `origin`: the loopback address of the service.
    pub fn new(app: &'static ServedApp, exchange: Arc<dyn DraftExchange>, origin: &str) -> Self {
        let config = ureq::Agent::config_builder()
            // Loopback only: ignore HTTP_PROXY/ALL_PROXY from the environment.
            .proxy(None)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build();
        Self { app, exchange, menu: Menu::default(), agent: config.into(), origin: origin.trim_end_matches('/').to_owned() }
    }

    pub fn ask(&self, ask: Ask) -> Result<Answer, ForwardError> {
        let address = format!("{}{}", self.origin, ask.address);
        let mut headers: Vec<_> = TO_APP.iter().filter_map(|name| Some((name, ask.headers.get(name)?.clone()))).collect();
        let shell = SHELL;
        headers.extend(ask.shell.map(|value| (&shell, value)));
        if let Some(token) = ask.token {
            let mut value = HeaderValue::try_from(format!("Bearer {token}")).map_err(|_| ForwardError::NotSent)?;
            value.set_sensitive(true);
            headers.push((&header::AUTHORIZATION, value));
        }
        let sent = if ask.change {
            let request = headers.into_iter().fold(self.agent.post(&address), |request, (name, value)| request.header(name, value));
            request.send(&ask.body[..])
        } else {
            headers.into_iter().fold(self.agent.get(&address), |request, (name, value)| request.header(name, value)).call()
        };
        let mut reply = sent.map_err(send_error)?;
        let body = reply.body_mut().with_config().limit(MAX_REPLY).read_to_vec().map_err(|e| match e {
            ureq::Error::BodyExceedsLimit(_) => ForwardError::TooLarge,
            _ => ForwardError::Unknown,
        })?;
        let headers = TO_BROWSER.into_iter().filter_map(|name| Some((name.clone(), reply.headers().get(&name)?.clone()))).collect();
        Ok(Answer { status: reply.status(), headers, body })
    }
}
