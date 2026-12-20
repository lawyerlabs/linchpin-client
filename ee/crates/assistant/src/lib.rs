//! Linchpin assistant core: a guarded, bounded agent loop over a
//! local-only OpenAI-compatible provider.
//!
//! The guard pipeline is supplied by the caller; this crate defines no
//! stages. The provider client refuses non-loopback endpoints. Product
//! tools, history storage and entry points are later milestones.

pub mod agent;
pub mod openai;
pub mod provider;
pub mod request;
pub mod tools;

pub use agent::{Assistant, AssistantError, MAX_TOOL_CALLS_PER_ROUND, MAX_TOOL_ROUNDS, Reply};
pub use openai::{EndpointError, LocalOpenAiClient};
pub use provider::{ChatProvider, ProviderError, ProviderErrorKind, ProviderMessage, ProviderReply, ToolCall, ToolDefinition};
pub use request::{ChatRequest, MAX_HISTORY_TURNS, MAX_MESSAGE_CHARS, MAX_REQUEST_BYTES, Turn, TurnRole, ValidationError};
pub use tools::{RegistryCallError, Tool, ToolError, ToolRegistry};
