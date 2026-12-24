//! Finance: the connection to the Finance service.
//!
//! The Finance service draws its own pages, keeps the books and makes every decision about access.
//! This process sends each request on with a delegated token. It keeps no Finance data and no token.

use crate::{
    draft::{DraftExchange, Menu},
    share::{ForwardError, send_error},
};
use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
};
use std::{sync::Arc, time::Duration};

pub const AUDIENCE: &str = "linchpin:finance:staff";
/// The largest request that the Finance service accepts: a file of 20 MB, with its form.
pub const MAX_REQUEST: usize = 22 * 1024 * 1024;
/// The largest answer. An exported ledger is the largest one.
const MAX_REPLY: u64 = 64 * 1024 * 1024;
/// The headers of the browser that Finance needs. The session cookie is never one of them.
const TO_FINANCE: [HeaderName; 2] = [header::ORIGIN, header::CONTENT_TYPE];
/// The headers of Finance that the browser needs. A cookie is never one of them.
const TO_BROWSER: [HeaderName; 7] = [
    header::CONTENT_TYPE,
    header::CONTENT_DISPOSITION,
    header::CONTENT_SECURITY_POLICY,
    header::CACHE_CONTROL,
    header::LOCATION,
    header::REFERRER_POLICY,
    header::X_CONTENT_TYPE_OPTIONS,
];

/// Finance wiring.
pub struct FinanceState {
    /// Session exchange for [`AUDIENCE`].
    pub exchange: Arc<dyn DraftExchange>,
    /// Which sessions show Finance in the menu.
    pub menu: Menu,
    agent: ureq::Agent,
    origin: String,
}

/// One request of the browser, for the Finance service.
pub struct Ask {
    /// True for a POST, false for a GET.
    pub change: bool,
    /// The path and the query.
    pub address: String,
    /// `None` only for the style and the script, which are the same for everybody.
    pub token: Option<String>,
    pub headers: HeaderMap,
    pub body: Bytes,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl FinanceState {
    /// `origin`: the loopback address of the Finance service.
    pub fn new(exchange: Arc<dyn DraftExchange>, origin: &str) -> Self {
        let config = ureq::Agent::config_builder()
            // Loopback only: ignore HTTP_PROXY/ALL_PROXY from the environment.
            .proxy(None)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build();
        Self { exchange, menu: Menu::default(), agent: config.into(), origin: origin.trim_end_matches('/').to_owned() }
    }

    pub fn ask(&self, ask: Ask) -> Result<Answer, ForwardError> {
        let address = format!("{}{}", self.origin, ask.address);
        let mut headers: Vec<_> = TO_FINANCE.iter().filter_map(|name| Some((name, ask.headers.get(name)?.clone()))).collect();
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
