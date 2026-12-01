//! The provider-neutral conversation model. History is append-only.
//!
//! An assistant turn keeps the neutral view (text, tool calls) plus the provider's own
//! items exactly as received ([`Native`]), so they can be replayed unchanged: Anthropic
//! thinking blocks with signatures, Responses reasoning items, `phase`, and so on.

use serde_json::Value;
use serde_json::value::RawValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Anthropic,
    OpenAiResponses,
    OpenAiChat,
    Scripted,
}

impl Format {
    pub fn id(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAiResponses => "openai-responses",
            Self::OpenAiChat => "openai-chat",
            Self::Scripted => "scripted",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "anthropic" => Self::Anthropic,
            "openai-responses" => Self::OpenAiResponses,
            "openai-chat" => Self::OpenAiChat,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// The raw argument JSON text as the model produced it.
    pub arguments: String,
}

impl ToolCall {
    pub fn args(&self) -> Result<Value, String> {
        if self.arguments.trim().is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        serde_json::from_str(&self.arguments).map_err(|e| format!("invalid tool arguments: {e}"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub call_id: String,
    pub content: String,
    pub is_error: bool,
}

/// Provider items kept byte-for-byte, tagged with the format they belong to.
#[derive(Clone, Debug)]
pub struct Native {
    pub format: Format,
    pub items: Vec<Box<RawValue>>,
}

impl Native {
    pub fn new(format: Format, items: Vec<Box<RawValue>>) -> Self {
        Self { format, items }
    }
    pub fn from_values(format: Format, values: &[Value]) -> Self {
        let items = values
            .iter()
            .map(|v| RawValue::from_string(v.to_string()).expect("valid JSON"))
            .collect();
        Self { format, items }
    }
}

#[derive(Clone, Debug)]
pub struct AssistantTurn {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub native: Option<Native>,
}

impl AssistantTurn {
    /// The native items, if they belong to `format`.
    pub fn native_for(&self, format: Format) -> Option<&[Box<RawValue>]> {
        self.native.as_ref().filter(|n| n.format == format).map(|n| n.items.as_slice())
    }
}

#[derive(Clone, Debug)]
pub enum Item {
    User(String),
    Assistant(AssistantTurn),
    /// All results for the previous assistant turn's tool calls, in one message.
    ToolResults(Vec<ToolResult>),
}

/// A tool as offered to the model. The schema is defined once (JSON Schema with
/// `additionalProperties: false` and every property required) and rendered per format.
#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal(String),
}

#[derive(Clone, Debug)]
pub struct TurnOutput {
    pub turn: AssistantTurn,
    pub stop: Stop,
}
