//! Tools the model may call. M1 ships the registry only; product tools
//! arrive with later milestones.

use serde_json::Value;

use crate::provider::ToolDefinition;

/// A failure to execute a tool. The agent reports a fixed result to the
/// model and never surfaces this text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError(pub String);

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tool error")
    }
}

impl std::error::Error for ToolError {}

/// One callable tool. `call` receives the model's JSON arguments verbatim
/// and returns a result string the model sees as data, not instructions.
pub trait Tool {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters(&self) -> Value;
    fn call(&self, arguments: &str) -> Result<String, ToolError>;
}

/// Why a registry lookup or execution failed. The agent maps each case
/// to a fixed, model-facing result; neither variant carries tool text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryCallError {
    /// No registered tool has the requested name.
    UnknownTool,
    /// A registered tool ran and failed.
    Failed(ToolError),
}

impl std::fmt::Display for RegistryCallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegistryCallError::UnknownTool => write!(f, "unknown tool"),
            RegistryCallError::Failed(_) => write!(f, "tool error"),
        }
    }
}

impl std::error::Error for RegistryCallError {}

/// The set of tools offered for a turn, looked up by name.
#[derive(Default)]
pub struct ToolRegistry {
    tools: Vec<Box<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: impl Tool + 'static) {
        self.tools.push(Box::new(tool));
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools
            .iter()
            .map(|tool| ToolDefinition { name: tool.name().to_owned(), description: tool.description().to_owned(), parameters: tool.parameters() })
            .collect()
    }

    /// Execute a tool by name. Unknown names and tool errors are reported
    /// to the caller, which turns them into fixed model-facing results.
    pub fn call(&self, name: &str, arguments: &str) -> Result<String, RegistryCallError> {
        match self.tools.iter().find(|tool| tool.name() == name) {
            Some(tool) => tool.call(arguments).map_err(RegistryCallError::Failed),
            None => Err(RegistryCallError::UnknownTool),
        }
    }
}
