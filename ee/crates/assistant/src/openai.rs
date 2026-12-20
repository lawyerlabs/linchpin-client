//! Local-only OpenAI-compatible provider client.
//!
//! The constructor refuses any endpoint that is not loopback, before any
//! I/O. Requests are streamed over SSE; error bodies are never read into
//! errors, and the total response is capped.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

use craft_ai_core::endpoint::Endpoint;
use serde_json::{Value, json};

use crate::provider::{ChatProvider, ProviderError, ProviderErrorKind, ProviderMessage, ProviderReply, ToolCall, ToolDefinition};

/// Default cap on total response bytes.
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 4 << 20;

/// Why a client could not be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointError {
    /// The endpoint string is not a parseable http(s) endpoint.
    Invalid,
    /// The endpoint is not loopback. This client never talks off-machine.
    NotLoopback,
}

impl std::fmt::Display for EndpointError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EndpointError::Invalid => write!(f, "invalid provider endpoint"),
            EndpointError::NotLoopback => write!(f, "provider endpoint is not loopback"),
        }
    }
}

impl std::error::Error for EndpointError {}

pub struct LocalOpenAiClient {
    base_url: String,
    model: String,
    agent: ureq::Agent,
    max_response_bytes: usize,
}

impl LocalOpenAiClient {
    pub fn new(base_url: &str, model: impl Into<String>) -> Result<Self, EndpointError> {
        let endpoint = Endpoint::parse(base_url).map_err(|_| EndpointError::Invalid)?;
        if !endpoint.is_loopback() {
            return Err(EndpointError::NotLoopback);
        }
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Ok(Self { base_url: normalize_base(base_url), model: model.into(), agent, max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES })
    }

    pub fn with_max_response_bytes(mut self, max: usize) -> Self {
        self.max_response_bytes = max;
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }
}

impl ChatProvider for LocalOpenAiClient {
    fn complete(&self, messages: &[ProviderMessage], tools: &[ToolDefinition], sink: &mut dyn FnMut(&str)) -> Result<ProviderReply, ProviderError> {
        let mut body = json!({
            "model": self.model,
            "messages": messages.iter().map(wire_message).collect::<Vec<_>>(),
            "stream": true,
        });
        if !tools.is_empty() {
            body["tools"] = Value::Array(
                tools
                    .iter()
                    .map(|tool| {
                        json!({
                            "type": "function",
                            "function": {
                                "name": tool.name,
                                "description": tool.description,
                                "parameters": tool.parameters,
                            }
                        })
                    })
                    .collect(),
            );
            body["tool_choice"] = Value::String("auto".to_owned());
        }

        let payload = serde_json::to_string(&body).map_err(|_| ProviderError::new(ProviderErrorKind::BadResponse))?;
        let response = self
            .agent
            .post(format!("{}/v1/chat/completions", self.base_url))
            .header("Accept", "text/event-stream")
            .send(payload)
            .map_err(map_ureq_error)?;
        if response.status().is_client_error() || response.status().is_server_error() {
            // Never read the error body into an error.
            return Err(ProviderError::new(ProviderErrorKind::Unavailable));
        }
        let is_sse =
            response.headers().get("content-type").and_then(|value| value.to_str().ok()).is_some_and(|value| value.starts_with("text/event-stream"));
        let mut reader = BufReader::new(response.into_body().into_with_config().reader());
        if is_sse { read_stream(&mut reader, self.max_response_bytes, sink) } else { read_plain_json(&mut reader, self.max_response_bytes, sink) }
    }
}

fn normalize_base(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    trimmed.strip_suffix("/v1").map(str::to_owned).unwrap_or_else(|| trimmed.to_owned())
}

fn wire_message(message: &ProviderMessage) -> Value {
    match message {
        ProviderMessage::System(text) => json!({ "role": "system", "content": text }),
        ProviderMessage::User(text) => json!({ "role": "user", "content": text }),
        ProviderMessage::Assistant { text, tool_calls } => {
            let mut value = json!({ "role": "assistant", "content": text });
            if !tool_calls.is_empty() {
                value["tool_calls"] = Value::Array(
                    tool_calls
                        .iter()
                        .map(|call| {
                            json!({
                                "id": call.id,
                                "type": "function",
                                "function": { "name": call.name, "arguments": call.arguments },
                            })
                        })
                        .collect(),
                );
            }
            value
        }
        ProviderMessage::Tool { call_id, text } => {
            json!({ "role": "tool", "tool_call_id": call_id, "content": text })
        }
    }
}

fn map_ureq_error(err: ureq::Error) -> ProviderError {
    match err {
        ureq::Error::Timeout(_) => ProviderError::new(ProviderErrorKind::Timeout),
        ureq::Error::StatusCode(_) => ProviderError::new(ProviderErrorKind::Unavailable),
        _ => ProviderError::new(ProviderErrorKind::Unavailable),
    }
}

/// Read one line, counting it against the response cap.
fn read_capped_line<R: Read>(reader: &mut BufReader<R>, seen: &mut usize, max: usize, line: &mut String) -> Result<bool, ProviderError> {
    line.clear();
    // Read at most one byte past the remaining budget, so a line without
    // a newline cannot buffer unboundedly before the cap is checked.
    let budget = max.saturating_sub(*seen);
    let read = reader.by_ref().take(budget.saturating_add(1) as u64).read_line(line).map_err(map_read_error)?;
    if read == 0 {
        return Ok(false);
    }
    let total = seen.saturating_add(read);
    if total > max {
        return Err(ProviderError::new(ProviderErrorKind::TooLarge));
    }
    *seen = total;
    Ok(true)
}

fn map_read_error(err: std::io::Error) -> ProviderError {
    if err.kind() == std::io::ErrorKind::TimedOut || err.kind() == std::io::ErrorKind::Interrupted {
        ProviderError::new(ProviderErrorKind::Timeout)
    } else {
        ProviderError::new(ProviderErrorKind::BadResponse)
    }
}

fn read_stream<R: Read>(reader: &mut BufReader<R>, max: usize, sink: &mut dyn FnMut(&str)) -> Result<ProviderReply, ProviderError> {
    let mut text = String::new();
    let mut calls: BTreeMap<usize, ToolCall> = BTreeMap::new();
    let mut finished = false;
    let mut seen = 0usize;
    let mut line = String::new();
    loop {
        if !read_capped_line(reader, &mut seen, max, &mut line)? {
            break;
        }
        let Some(data) = line.strip_prefix("data:") else { continue };
        let data = data.trim();
        if data.is_empty() {
            continue;
        }
        if data == "[DONE]" {
            finished = true;
            break;
        }
        let chunk: Value = serde_json::from_str(data).map_err(|_| ProviderError::new(ProviderErrorKind::BadResponse))?;
        if chunk.get("error").is_some() {
            return Err(ProviderError::new(ProviderErrorKind::BadResponse));
        }
        let Some(choices) = chunk.get("choices").and_then(Value::as_array) else {
            return Err(ProviderError::new(ProviderErrorKind::BadResponse));
        };
        for choice in choices {
            if let Some(content) = choice.pointer("/delta/content").and_then(Value::as_str)
                && !content.is_empty()
            {
                text.push_str(content);
                sink(content);
            }
            if let Some(fragments) = choice.pointer("/delta/tool_calls").and_then(Value::as_array) {
                for fragment in fragments {
                    let index = fragment.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let entry = calls.entry(index).or_insert_with(|| ToolCall::new("", "", ""));
                    if let Some(id) = fragment.get("id").and_then(Value::as_str)
                        && !id.is_empty()
                    {
                        entry.id = id.to_owned();
                    }
                    if let Some(name) = fragment.pointer("/function/name").and_then(Value::as_str)
                        && !name.is_empty()
                        && entry.name.is_empty()
                    {
                        entry.name = name.to_owned();
                    }
                    if let Some(arguments) = fragment.pointer("/function/arguments").and_then(Value::as_str) {
                        entry.arguments.push_str(arguments);
                    }
                }
            }
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str)
                && !reason.is_empty()
            {
                finished = true;
            }
        }
    }
    if !finished {
        return Err(ProviderError::new(ProviderErrorKind::BadResponse));
    }
    Ok(ProviderReply { text, tool_calls: calls.into_values().collect() })
}

/// A gateway that ignores `stream: true` and answers with plain JSON.
fn read_plain_json<R: Read>(reader: &mut BufReader<R>, max: usize, sink: &mut dyn FnMut(&str)) -> Result<ProviderReply, ProviderError> {
    let mut body = String::new();
    let mut seen = 0usize;
    let mut line = String::new();
    loop {
        if !read_capped_line(reader, &mut seen, max, &mut line)? {
            break;
        }
        body.push_str(&line);
    }
    let parsed: Value = serde_json::from_str(&body).map_err(|_| ProviderError::new(ProviderErrorKind::BadResponse))?;
    let message = parsed.pointer("/choices/0/message").ok_or_else(|| ProviderError::new(ProviderErrorKind::BadResponse))?;
    let text = message.get("content").and_then(Value::as_str).unwrap_or("");
    let tool_calls: Vec<ToolCall> = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|calls| {
            calls
                .iter()
                .filter_map(|call| {
                    Some(ToolCall::new(
                        call.get("id").and_then(Value::as_str)?,
                        call.pointer("/function/name").and_then(Value::as_str)?,
                        call.pointer("/function/arguments").and_then(Value::as_str)?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    if !text.is_empty() && tool_calls.is_empty() {
        sink(text);
    }
    Ok(ProviderReply { text: text.to_owned(), tool_calls })
}
