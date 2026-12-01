//! A scripted provider that replays turns from a JSON file, for offline end-to-end tests
//! (`KISHI_SCRIPT=<file>` or `--script <file>`).
//!
//! ```json
//! { "turns": [
//!     { "text": "`args[2]` tries to move…", "delay_ms": 15, "chunk": 4 },
//!     { "text": "Clone it…", "tool_calls": [{ "name": "propose_replacement", "arguments": { "text": "args[2].clone()" } }] },
//!     { "error": "Rate limited" }
//! ] }
//! ```
//! Each model turn takes the next entry; after the last one, the last entry repeats.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::{ModelInfo, Provider, TurnRequest};
use crate::message::{AssistantTurn, Stop, ToolCall, TurnOutput};
use crate::{Error, Result};

#[derive(Clone, Debug, Deserialize)]
pub struct ScriptCall {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ScriptTurn {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ScriptCall>,
    /// Delay between streamed chunks.
    #[serde(default)]
    pub delay_ms: u64,
    /// Characters per streamed chunk (default 3).
    #[serde(default)]
    pub chunk: usize,
    /// Fail the turn with this one-line error.
    #[serde(default)]
    pub error: Option<String>,
    /// `end_turn` (default), `refusal`, `max_tokens`.
    #[serde(default)]
    pub stop: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Script {
    pub turns: Vec<ScriptTurn>,
}

pub struct Scripted {
    script: Script,
    next: Mutex<usize>,
}

impl Scripted {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::new(format!("script {}: {e}", path.display())))?;
        let script: Script = serde_json::from_str(&text).map_err(|e| Error::new(format!("script {}: {e}", path.display())))?;
        if script.turns.is_empty() {
            return Err(Error::new("the script has no turns"));
        }
        Ok(Self::new(script))
    }

    pub fn new(script: Script) -> Self {
        Self { script, next: Mutex::new(0) }
    }
}

impl Provider for Scripted {
    fn turn(&self, _req: &TurnRequest, on_text: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Result<Option<TurnOutput>> {
        let turn = {
            let mut n = self.next.lock().unwrap();
            let t = self.script.turns[(*n).min(self.script.turns.len() - 1)].clone();
            *n += 1;
            t
        };
        if let Some(e) = turn.error {
            return Err(Error::new(e));
        }
        let chunk = if turn.chunk == 0 { 3 } else { turn.chunk };
        let chars: Vec<char> = turn.text.chars().collect();
        for piece in chars.chunks(chunk) {
            if cancel.load(Ordering::SeqCst) {
                return Ok(None);
            }
            on_text(&piece.iter().collect::<String>());
            if turn.delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(turn.delay_ms));
            }
        }
        if cancel.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let tool_calls: Vec<ToolCall> = turn
            .tool_calls
            .iter()
            .enumerate()
            .map(|(i, c)| ToolCall { id: format!("script_{i}"), name: c.name.clone(), arguments: c.arguments.to_string() })
            .collect();
        let stop = match turn.stop.as_deref() {
            Some("refusal") => Stop::Refusal("scripted".into()),
            Some("max_tokens") => Stop::MaxTokens,
            _ if !tool_calls.is_empty() => Stop::ToolUse,
            _ => Stop::EndTurn,
        };
        Ok(Some(TurnOutput { turn: AssistantTurn { text: turn.text, tool_calls, native: None }, stop }))
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(vec![ModelInfo { provider: "scripted".into(), id: "script".into(), name: Some("Scripted".into()), efforts: None }])
    }
}
