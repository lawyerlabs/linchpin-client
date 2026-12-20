//! The agent loop: validate, guard every provider call, run bounded
//! tool rounds, then answer in text.
//!
//! The guard pipeline is caller-supplied policy; this crate defines no
//! stages. Every call — first, each tool follow-up, and the final
//! tool-less call — passes through it, and a stage that changes the
//! message count or any role fails closed.

use linchpin_guard::{BlockCode, Decision, GuardRequest, Message as GuardMessage, Pipeline, Role};

use crate::provider::{ChatProvider, ProviderError, ProviderMessage, ToolDefinition};
use crate::request::{ChatRequest, TurnRole, ValidationError};
use crate::tools::{RegistryCallError, ToolRegistry};

/// Maximum tool-calling rounds per turn.
pub const MAX_TOOL_ROUNDS: usize = 4;
/// Maximum tool calls executed per round; excess calls get a fixed
/// error result and are not executed.
pub const MAX_TOOL_CALLS_PER_ROUND: usize = 8;

const TOOL_LIMIT_PROMPT: &str =
    "The tool limit for this turn has been reached. Do not request more tools. Summarize what you found so far and say what is still left to do.";
const TOOL_LIMIT_NOTE: &str = "(This request needed more steps than I can take in one turn, so the answer may be incomplete. Try a narrower request or continue in a follow-up message.)";
const TOO_MANY_CALLS_RESULT: &str = "error: too many tool calls in this round";
const UNKNOWN_TOOL_RESULT: &str = "error: tool unavailable";
const TOOL_ERROR_RESULT: &str = "error: tool failed";

/// The reply to one chat turn. `text` is the provider's final reply,
/// authoritative over streamed deltas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantError {
    Invalid(ValidationError),
    Blocked(BlockCode),
    Provider(ProviderError),
}

impl std::fmt::Display for AssistantError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssistantError::Invalid(err) => write!(f, "{err}"),
            AssistantError::Blocked(code) => write!(f, "request blocked ({})", code.0),
            AssistantError::Provider(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for AssistantError {}

pub struct Assistant {
    provider: Box<dyn ChatProvider>,
    pipeline: Pipeline,
    tools: ToolRegistry,
    system_prompt: String,
}

impl Assistant {
    pub fn new(provider: Box<dyn ChatProvider>, pipeline: Pipeline, tools: ToolRegistry, system_prompt: impl Into<String>) -> Self {
        Self { provider, pipeline, tools, system_prompt: system_prompt.into() }
    }

    pub fn chat(&self, request_id: &str, request: &ChatRequest, sink: &mut dyn FnMut(&str)) -> Result<Reply, AssistantError> {
        request.validate().map_err(AssistantError::Invalid)?;

        let mut messages = vec![ProviderMessage::System(self.system_prompt.clone())];
        for turn in &request.history {
            match turn.role {
                TurnRole::User => messages.push(ProviderMessage::User(turn.text.clone())),
                TurnRole::Assistant => messages.push(ProviderMessage::Assistant { text: turn.text.clone(), tool_calls: Vec::new() }),
            }
        }
        messages.push(ProviderMessage::User(request.message.clone()));

        let tools = self.tools.definitions();
        for _ in 0..MAX_TOOL_ROUNDS {
            let reply = self.call_guarded(request_id, &messages, &tools, sink)?;
            if reply.tool_calls.is_empty() {
                return Ok(Reply { text: reply.text });
            }
            messages.push(ProviderMessage::Assistant { text: reply.text, tool_calls: reply.tool_calls.clone() });
            for (index, call) in reply.tool_calls.iter().enumerate() {
                let result = if index >= MAX_TOOL_CALLS_PER_ROUND {
                    TOO_MANY_CALLS_RESULT.to_owned()
                } else {
                    match self.tools.call(&call.name, &call.arguments) {
                        Ok(result) => result,
                        Err(RegistryCallError::UnknownTool) => UNKNOWN_TOOL_RESULT.to_owned(),
                        Err(RegistryCallError::Failed(_)) => TOOL_ERROR_RESULT.to_owned(),
                    }
                };
                messages.push(ProviderMessage::Tool { call_id: call.id.clone(), text: result });
            }
        }

        // Round limit reached: one final call without tools forces a text
        // answer, and the reply carries an honesty note.
        messages.push(ProviderMessage::System(TOOL_LIMIT_PROMPT.to_owned()));
        let reply = self.call_guarded(request_id, &messages, &[], sink)?;
        let text = reply.text.trim().to_owned();
        let suffix = if text.is_empty() { TOOL_LIMIT_NOTE.to_owned() } else { format!("\n\n{TOOL_LIMIT_NOTE}") };
        sink(&suffix);
        Ok(Reply { text: format!("{text}{suffix}") })
    }

    /// Run the guard over `messages`, then call the provider with the
    /// (possibly rewritten) text. A block or a shape change fails closed
    /// with zero provider calls for this round.
    fn call_guarded(
        &self,
        request_id: &str,
        messages: &[ProviderMessage],
        tools: &[ToolDefinition],
        sink: &mut dyn FnMut(&str),
    ) -> Result<crate::provider::ProviderReply, AssistantError> {
        let guard_messages: Vec<GuardMessage> = messages.iter().map(to_guard_message).collect();
        let (decision, rewritten) = self.pipeline.run(GuardRequest::new(request_id, guard_messages));
        let rewritten = match decision {
            Decision::Allow => rewritten,
            Decision::Block(code) => return Err(AssistantError::Blocked(code)),
        };
        if rewritten.messages.len() != messages.len()
            || rewritten.messages.iter().zip(messages.iter()).any(|(guarded, original)| guarded.role != role_of(original))
        {
            return Err(AssistantError::Blocked(BlockCode::STAGE_ERROR));
        }
        let mut guarded_messages = Vec::with_capacity(messages.len());
        for (rewritten_msg, original) in rewritten.messages.iter().zip(messages.iter()) {
            // An assistant message carrying tool calls is inspected as
            // joined text, but its tool-call arguments cannot be rewritten
            // through the guard: a changed guard text here would mean the
            // rewrite is silently dropped, so fail closed instead.
            if let ProviderMessage::Assistant { tool_calls, .. } = original
                && !tool_calls.is_empty()
                && rewritten_msg.text != to_guard_message(original).text
            {
                return Err(AssistantError::Blocked(BlockCode::STAGE_ERROR));
            }
            guarded_messages.push(with_text(original, &rewritten_msg.text));
        }
        self.provider.complete(&guarded_messages, tools, sink).map_err(AssistantError::Provider)
    }
}

/// Tool results are untrusted data: they enter the guard as `Role::Tool`,
/// never as user or assistant text.
fn to_guard_message(message: &ProviderMessage) -> GuardMessage {
    let text = match message {
        ProviderMessage::Assistant { text, tool_calls } if !tool_calls.is_empty() => {
            let mut parts = Vec::new();
            if !text.is_empty() {
                parts.push(text.clone());
            }
            for call in tool_calls {
                parts.push(format!("{}({})", call.name, call.arguments));
            }
            parts.join("\n")
        }
        _ => message.text().to_owned(),
    };
    GuardMessage::new(role_of(message), text)
}

fn role_of(message: &ProviderMessage) -> Role {
    match message {
        ProviderMessage::System(_) => Role::System,
        ProviderMessage::User(_) => Role::User,
        ProviderMessage::Assistant { .. } => Role::Assistant,
        ProviderMessage::Tool { .. } => Role::Tool,
    }
}

/// Replace a message's text with the guard-rewritten text, keeping its
/// shape (tool-call structure, call ids) intact.
fn with_text(original: &ProviderMessage, text: &str) -> ProviderMessage {
    match original {
        ProviderMessage::System(_) => ProviderMessage::System(text.to_owned()),
        ProviderMessage::User(_) => ProviderMessage::User(text.to_owned()),
        // Tool-call messages keep their original text: `text` here is the
        // joined guard view (text plus call names/arguments), which must
        // never be written back as the assistant text.
        ProviderMessage::Assistant { tool_calls, .. } if !tool_calls.is_empty() => original.clone(),
        ProviderMessage::Assistant { tool_calls, .. } => ProviderMessage::Assistant { text: text.to_owned(), tool_calls: tool_calls.clone() },
        ProviderMessage::Tool { call_id, .. } => ProviderMessage::Tool { call_id: call_id.clone(), text: text.to_owned() },
    }
}
