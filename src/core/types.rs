use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A structured, renderable item emitted by any plugin for the launcher UI
/// (and also summarized for LLM context when needed).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherItem {
    /// Unique identifier within the plugin (e.g. "niri:win:42", "app:firefox.desktop")
    pub id: String,
    /// Short category label for UI grouping/filtering (e.g. "window", "workspace", "app", "audio", "theme")
    pub category: String,
    /// Primary display title
    pub title: String,
    /// Secondary subtitle (e.g. app_id, workspace, current value)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    /// Optional status badges (e.g. ["focused", "ws 2"], ["muted"])
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<String>,
    /// Extra searchable keywords not shown directly in title
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// Actions the user can execute on this item (first action is the default Enter action)
    pub actions: Vec<ItemAction>,
}

/// A direct action attached to a `LauncherItem`, backed by a registered `Tool`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemAction {
    /// Human-readable label shown in the launcher (e.g. "Focus", "Close", "Launch")
    pub label: String,
    /// Registered tool name to invoke (e.g. "niri_focus_window")
    pub tool: String,
    /// Arguments passed directly to the tool (no LLM round-trip required)
    #[serde(default = "default_empty_obj")]
    pub arguments: Value,
}

fn default_empty_obj() -> Value {
    serde_json::json!({})
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    /// JSON Schema object describing the tool's parameters.
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn assistant(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
            tool_calls,
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        result: &Value,
    ) -> Self {
        Self {
            role: Role::Tool,
            content: serde_json::to_string(result).unwrap_or_else(|_| "{}".to_string()),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
            tool_name: Some(tool_name.into()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlmResponse {
    pub text: Option<String>,
    pub tool_calls: Vec<ToolCall>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextSnapshot {
    pub name: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutedAction {
    pub tool: String,
    pub arguments: Value,
    pub result: Value,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentResponse {
    pub transcript: Option<String>,
    pub reply: String,
    pub actions: Vec<ExecutedAction>,
}
