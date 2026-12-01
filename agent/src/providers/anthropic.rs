//! Anthropic Messages.

use serde_json::{Value, json};

use super::{Flow, ModelInfo, StreamParser, TurnRequest};
use crate::message::{AssistantTurn, Format, Item, Native, Stop, ToolCall, TurnOutput};
use crate::sse::Event;
use crate::{Error, Result};

pub const API_VERSION: &str = "2026-10-21";
pub const MAX_TOKENS: u32 = 16000;
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

pub fn headers(key: &str) -> Vec<(String, String)> {
    vec![("x-api-key".into(), key.into()), ("anthropic-version".into(), API_VERSION.into())]
}

fn assistant_blocks(turn: &AssistantTurn) -> Value {
    if let Some(items) = turn.native_for(Format::Anthropic) {
        // Replayed exactly as received (thinking blocks and signatures included).
        let raw = format!("[{}]", items.iter().map(|i| i.get()).collect::<Vec<_>>().join(","));
        return serde_json::from_str(&raw).expect("native items are JSON");
    }
    let mut blocks = Vec::new();
    if !turn.text.is_empty() {
        blocks.push(json!({"type": "text", "text": turn.text}));
    }
    for c in &turn.tool_calls {
        blocks.push(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": c.args().unwrap_or(json!({}))}));
    }
    if blocks.is_empty() {
        blocks.push(json!({"type": "text", "text": "(no answer)"}));
    }
    Value::Array(blocks)
}

pub fn messages(history: &[Item]) -> Vec<Value> {
    history
        .iter()
        .map(|item| match item {
            Item::User(text) => json!({"role": "user", "content": [{"type": "text", "text": text}]}),
            Item::Assistant(turn) => json!({"role": "assistant", "content": assistant_blocks(turn)}),
            Item::ToolResults(results) => json!({
                "role": "user",
                "content": results.iter().map(|r| {
                    let mut b = json!({"type": "tool_result", "tool_use_id": r.call_id, "content": r.content});
                    if r.is_error { b["is_error"] = json!(true); }
                    b
                }).collect::<Vec<_>>()
            }),
        })
        .collect()
}

/// The request body. No `thinking`, no sampling parameters, tool choice left at `auto`.
pub fn body(req: &TurnRequest) -> Value {
    let mut b = json!({
        "model": req.model,
        "max_tokens": MAX_TOKENS,
        "stream": true,
        "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
        "messages": messages(req.history),
    });
    if !req.tools.is_empty() {
        b["tools"] = req
            .tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.schema, "strict": true}))
            .collect();
    }
    if let Some(e) = req.effort {
        b["output_config"] = json!({"effort": e});
    }
    b
}

enum Block {
    Text(String),
    ToolUse { id: String, name: String, json: String },
    Thinking { thinking: String, signature: String },
    /// Any other block (e.g. `redacted_thinking`), kept as it started.
    Opaque(Value),
}

#[derive(Default)]
pub struct Parser {
    blocks: Vec<(usize, Block)>,
    stop_reason: Option<String>,
    stop_details: Option<Value>,
    finished: bool,
}

impl Parser {
    fn block(&mut self, index: usize) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|(i, _)| *i == index).map(|(_, b)| b)
    }
}

impl StreamParser for Parser {
    fn on_event(&mut self, ev: &Event, on_text: &mut dyn FnMut(&str)) -> Result<Flow> {
        let v: Value = match serde_json::from_str(&ev.data) {
            Ok(v) => v,
            Err(_) => return Ok(Flow::Continue),
        };
        let kind = if ev.event.is_empty() { v["type"].as_str().unwrap_or("") } else { ev.event.as_str() };
        match kind {
            "content_block_start" => {
                let index = v["index"].as_u64().unwrap_or(0) as usize;
                let cb = &v["content_block"];
                let block = match cb["type"].as_str() {
                    Some("text") => Block::Text(cb["text"].as_str().unwrap_or("").to_string()),
                    Some("tool_use") => Block::ToolUse {
                        id: cb["id"].as_str().unwrap_or("").into(),
                        name: cb["name"].as_str().unwrap_or("").into(),
                        json: String::new(),
                    },
                    Some("thinking") => Block::Thinking {
                        thinking: cb["thinking"].as_str().unwrap_or("").into(),
                        signature: cb["signature"].as_str().unwrap_or("").into(),
                    },
                    _ => Block::Opaque(cb.clone()),
                };
                if let Block::Text(t) = &block
                    && !t.is_empty()
                {
                    on_text(t);
                }
                self.blocks.push((index, block));
            }
            "content_block_delta" => {
                let index = v["index"].as_u64().unwrap_or(0) as usize;
                let d = &v["delta"];
                let text = d["text"].as_str().map(str::to_string);
                match (self.block(index), d["type"].as_str()) {
                    (Some(Block::Text(t)), Some("text_delta")) => {
                        if let Some(s) = text {
                            t.push_str(&s);
                            on_text(&s);
                        }
                    }
                    (Some(Block::ToolUse { json, .. }), Some("input_json_delta")) => {
                        json.push_str(d["partial_json"].as_str().unwrap_or(""));
                    }
                    (Some(Block::Thinking { thinking, .. }), Some("thinking_delta")) => {
                        thinking.push_str(d["thinking"].as_str().unwrap_or(""));
                    }
                    (Some(Block::Thinking { signature, .. }), Some("signature_delta")) => {
                        signature.push_str(d["signature"].as_str().unwrap_or(""));
                    }
                    _ => {} // citations and other deltas aren't used
                }
            }
            "message_delta" => {
                if let Some(r) = v["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(r.to_string());
                }
                if !v["delta"]["stop_details"].is_null() {
                    self.stop_details = Some(v["delta"]["stop_details"].clone());
                }
            }
            "message_stop" => {
                self.finished = true;
                return Ok(Flow::Stop);
            }
            "error" => {
                let e = &v["error"];
                let msg = e["message"].as_str().unwrap_or("unknown error");
                return Err(Error::new(match e["type"].as_str() {
                    Some("overloaded_error") => "Anthropic is overloaded right now. Try again in a moment.".to_string(),
                    _ => format!("Anthropic: {}", crate::http::one_line(msg, 200)),
                }));
            }
            _ => {} // message_start, content_block_stop, ping
        }
        Ok(Flow::Continue)
    }

    fn finish(self: Box<Self>) -> Result<TurnOutput> {
        if !self.finished && self.stop_reason.is_none() {
            return Err(Error::new("Anthropic: the answer was cut off (the connection closed)"));
        }
        let mut text = String::new();
        let mut calls = Vec::new();
        let mut native = Vec::new();
        let mut blocks = self.blocks;
        blocks.sort_by_key(|(i, _)| *i);
        for (_, b) in blocks {
            match b {
                Block::Text(t) => {
                    native.push(json!({"type": "text", "text": t}));
                    text.push_str(&t);
                }
                Block::ToolUse { id, name, json } => {
                    let input: Value = if json.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&json).unwrap_or(json!({}))
                    };
                    native.push(json!({"type": "tool_use", "id": id, "name": name, "input": input}));
                    calls.push(ToolCall { id, name, arguments: if json.trim().is_empty() { "{}".into() } else { json } });
                }
                Block::Thinking { thinking, signature } => {
                    native.push(json!({"type": "thinking", "thinking": thinking, "signature": signature}));
                }
                Block::Opaque(v) => native.push(v),
            }
        }
        let stop = match self.stop_reason.as_deref() {
            Some("tool_use") => Stop::ToolUse,
            Some("max_tokens") | Some("model_context_window_exceeded") => Stop::MaxTokens,
            Some("refusal") => Stop::Refusal(
                self.stop_details
                    .as_ref()
                    .and_then(|d| d["category"].as_str().or(d["explanation"].as_str()))
                    .unwrap_or("")
                    .to_string(),
            ),
            _ if !calls.is_empty() => Stop::ToolUse,
            _ => Stop::EndTurn,
        };
        Ok(TurnOutput {
            turn: AssistantTurn { text, tool_calls: calls, native: Some(Native::from_values(Format::Anthropic, &native)) },
            stop,
        })
    }
}

/// `GET /v1/models` pages (`has_more`, `last_id` → `after_id`).
pub fn parse_models_page(provider: &str, v: &Value) -> (Vec<ModelInfo>, Option<String>) {
    let models = v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    Some(ModelInfo {
                        provider: provider.into(),
                        id: m["id"].as_str()?.into(),
                        name: m["display_name"].as_str().map(str::to_string),
                        efforts: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let next = (v["has_more"].as_bool() == Some(true)).then(|| v["last_id"].as_str().map(str::to_string)).flatten();
    (models, next)
}
