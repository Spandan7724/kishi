//! OpenAI Chat Completions, used by OpenCode Go, Gemini, Inception, the
//! validated OpenAI-compatible built-ins and custom endpoints.

use serde_json::{Value, json};

use super::{Flow, Quirks, StreamParser, TurnRequest};
use crate::message::{AssistantTurn, Item, Stop, ToolCall, TurnOutput};
use crate::sse::Event;
use crate::{Error, Result};

pub const EFFORTS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
pub const INCEPTION_EFFORTS: &[&str] = &["instant", "low", "medium", "high"];
pub const GEMINI_EFFORTS: &[&str] = &["minimal", "low", "medium", "high"];

pub fn messages(system: &str, history: &[Item]) -> Vec<Value> {
    let mut out = vec![json!({"role": "system", "content": system})];
    for item in history {
        match item {
            Item::User(text) => out.push(json!({"role": "user", "content": text})),
            Item::Assistant(turn) => {
                let mut m = json!({"role": "assistant", "content": if turn.text.is_empty() { Value::Null } else { json!(turn.text) }});
                if !turn.tool_calls.is_empty() {
                    m["tool_calls"] = turn
                        .tool_calls
                        .iter()
                        .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.arguments}}))
                        .collect();
                } else if turn.text.is_empty() {
                    m["content"] = json!("(no answer)");
                }
                out.push(m);
            }
            Item::ToolResults(results) => {
                for r in results {
                    out.push(json!({"role": "tool", "tool_call_id": r.call_id, "content": r.content}));
                }
            }
        }
    }
    out
}

/// The request body. Never sends `diffusing` (Inception), `parallel_tool_calls`, sampling
/// parameters or `max_completion_tokens`.
pub fn body(req: &TurnRequest, quirks: &Quirks) -> Value {
    let mut b = json!({
        "model": req.model,
        "messages": messages(req.system, req.history),
        "stream": true,
    });
    if quirks.include_usage {
        b["stream_options"] = json!({"include_usage": true});
    }
    if !req.tools.is_empty() {
        b["tools"] = req
            .tools
            .iter()
            .map(|t| {
                let mut f = json!({"name": t.name, "description": t.description, "parameters": t.schema});
                if quirks.strict {
                    f["strict"] = json!(true);
                }
                json!({"type": "function", "function": f})
            })
            .collect();
    }
    if let Some(e) = req.effort {
        if quirks.nested_reasoning {
            b["reasoning"] = json!({"effort": e});
        } else {
            b["reasoning_effort"] = json!(e);
        }
    }
    b
}

#[derive(Default)]
struct PartialCall {
    index: u64,
    id: String,
    name: String,
    arguments: String,
}

pub struct Parser {
    provider: String,
    text: String,
    calls: Vec<PartialCall>,
    refusal: String,
    finish: Option<String>,
    done: bool,
}

impl Parser {
    pub fn new(provider: &str) -> Self {
        Self { provider: provider.into(), text: String::new(), calls: Vec::new(), refusal: String::new(), finish: None, done: false }
    }
}

impl StreamParser for Parser {
    fn on_event(&mut self, ev: &Event, on_text: &mut dyn FnMut(&str)) -> Result<Flow> {
        if ev.is_done() {
            self.done = true;
            return Ok(Flow::Stop);
        }
        let v: Value = match serde_json::from_str(&ev.data) {
            Ok(v) => v,
            Err(_) => return Ok(Flow::Continue),
        };
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            let msg = e["message"].as_str().or(e.as_str()).unwrap_or("the request failed");
            return Err(Error::new(format!("{}: {}", self.provider, crate::http::one_line(msg, 200))));
        }
        let Some(choices) = v["choices"].as_array() else { return Ok(Flow::Continue) };
        for choice in choices {
            let d = &choice["delta"];
            if let Some(t) = d["content"].as_str()
                && !t.is_empty()
            {
                self.text.push_str(t);
                on_text(t);
            }
            if let Some(r) = d["refusal"].as_str() {
                self.refusal.push_str(r);
            }
            if let Some(tcs) = d["tool_calls"].as_array() {
                for tc in tcs {
                    let index = tc["index"].as_u64().unwrap_or(self.calls.len() as u64);
                    let pos = match self.calls.iter().position(|c| c.index == index) {
                        Some(p) => p,
                        None => {
                            self.calls.push(PartialCall { index, ..Default::default() });
                            self.calls.len() - 1
                        }
                    };
                    let call = &mut self.calls[pos];
                    if let Some(id) = tc["id"].as_str().filter(|s| !s.is_empty()) {
                        call.id = id.into();
                    }
                    if let Some(n) = tc["function"]["name"].as_str().filter(|s| !s.is_empty()) {
                        call.name.push_str(if call.name == n { "" } else { n });
                    }
                    // `null` argument deltas (Inception) count as empty.
                    if let Some(a) = tc["function"]["arguments"].as_str() {
                        call.arguments.push_str(a);
                    }
                }
            }
            if let Some(f) = choice["finish_reason"].as_str() {
                self.finish = Some(f.to_string());
            }
        }
        Ok(Flow::Continue)
    }

    fn finish(self: Box<Self>) -> Result<TurnOutput> {
        if !self.done && self.finish.is_none() {
            return Err(Error::new(format!("{}: the answer was cut off (the stream ended early)", self.provider)));
        }
        let mut calls = self.calls;
        calls.sort_by_key(|c| c.index);
        let tool_calls: Vec<ToolCall> = calls
            .into_iter()
            .filter(|c| !c.name.is_empty())
            .enumerate()
            .map(|(i, c)| ToolCall { id: if c.id.is_empty() { format!("call_{i}") } else { c.id }, name: c.name, arguments: c.arguments })
            .collect();
        let stop = match self.finish.as_deref() {
            Some("length") => Stop::MaxTokens,
            Some("content_filter") => Stop::Refusal("content_filter".into()),
            _ if !self.refusal.is_empty() => Stop::Refusal(self.refusal.clone()),
            _ if !tool_calls.is_empty() => Stop::ToolUse,
            _ => Stop::EndTurn,
        };
        Ok(TurnOutput { turn: AssistantTurn { text: self.text, tool_calls, native: None }, stop })
    }
}
