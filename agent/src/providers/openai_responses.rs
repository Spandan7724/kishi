//! OpenAI Responses: the OpenAI API with a key, and the ChatGPT plan.

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use super::{Flow, Quirks, StreamParser, TurnRequest};
use crate::message::{AssistantTurn, Format, Item, Native, Stop, ToolCall, TurnOutput};
use crate::sse::Event;
use crate::{Error, Result};

pub const EFFORTS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

pub fn input(history: &[Item]) -> Vec<Value> {
    let mut out = Vec::new();
    for item in history {
        match item {
            Item::User(text) => out.push(json!({
                "type": "message", "role": "user",
                "content": [{"type": "input_text", "text": text}]
            })),
            Item::Assistant(turn) => {
                if let Some(items) = turn.native_for(Format::OpenAiResponses) {
                    // Output items exactly as received: reasoning items, `phase`, call ids.
                    for raw in items {
                        out.push(serde_json::from_str(raw.get()).expect("native items are JSON"));
                    }
                    continue;
                }
                if !turn.text.is_empty() {
                    out.push(json!({
                        "type": "message", "role": "assistant",
                        "content": [{"type": "output_text", "text": turn.text}]
                    }));
                }
                for c in &turn.tool_calls {
                    out.push(json!({"type": "function_call", "call_id": c.id, "name": c.name, "arguments": c.arguments}));
                }
            }
            Item::ToolResults(results) => {
                for r in results {
                    out.push(json!({"type": "function_call_output", "call_id": r.call_id, "output": r.content}));
                }
            }
        }
    }
    out
}

/// The request body. Both modes use `store:false` (kishi keeps nothing server-side) and
/// ask for encrypted reasoning so reasoning items can be replayed statelessly. ChatGPT
/// mode sends none of the parameters the plan rejects.
pub fn body(req: &TurnRequest, quirks: &Quirks) -> Value {
    let mut b = json!({
        "model": req.model,
        "instructions": req.system,
        "input": input(req.history),
        "stream": true,
        "store": false,
        "include": ["reasoning.encrypted_content"],
    });
    if !req.tools.is_empty() {
        b["tools"] = req
            .tools
            .iter()
            .map(|t| json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.schema, "strict": quirks.strict}))
            .collect();
    }
    if let Some(e) = req.effort {
        b["reasoning"] = json!({"effort": e});
    }
    b
}

/// Plan-limit errors from the ChatGPT plan (they arrive as `response.failed`).
pub fn chatgpt_error(code: &str) -> Option<&'static str> {
    match code {
        "subscription_sharing_usage_limit_exceeded" => {
            Some("ChatGPT plan limit reached. It resets later; you can pick another model in settings.")
        }
        "subscription_sharing_usage_unavailable" => {
            Some("ChatGPT plan usage isn't available for this account right now.")
        }
        _ => None,
    }
}

#[derive(Deserialize)]
struct ItemEvent<'a> {
    #[serde(borrow)]
    item: &'a RawValue,
}

pub struct Parser {
    chatgpt: bool,
    items: Vec<Box<RawValue>>,
    text: String,
    calls: Vec<ToolCall>,
    refusal: String,
    end: Option<Stop>,
}

impl Parser {
    pub fn new(chatgpt: bool) -> Self {
        Self { chatgpt, items: Vec::new(), text: String::new(), calls: Vec::new(), refusal: String::new(), end: None }
    }

    fn failure(&self, error: &Value) -> Error {
        let code = error["code"].as_str().unwrap_or("");
        if self.chatgpt
            && let Some(line) = chatgpt_error(code)
        {
            return Error::new(line);
        }
        let msg = error["message"].as_str().unwrap_or("the request failed");
        let who = if self.chatgpt { "ChatGPT" } else { "OpenAI" };
        Error::new(format!("{who}: {}", crate::http::one_line(msg, 200)))
    }
}

impl StreamParser for Parser {
    fn on_event(&mut self, ev: &Event, on_text: &mut dyn FnMut(&str)) -> Result<Flow> {
        let v: Value = match serde_json::from_str(&ev.data) {
            Ok(v) => v,
            Err(_) => return Ok(Flow::Continue),
        };
        let kind = v["type"].as_str().unwrap_or(ev.event.as_str()).to_string();
        match kind.as_str() {
            "response.output_text.delta" => {
                if let Some(d) = v["delta"].as_str() {
                    self.text.push_str(d);
                    on_text(d);
                }
            }
            "response.refusal.delta" => self.refusal.push_str(v["delta"].as_str().unwrap_or("")),
            "response.output_item.done" => {
                let raw: ItemEvent = serde_json::from_str(&ev.data)?;
                let item: Value = serde_json::from_str(raw.item.get())?;
                if item["type"] == "function_call" {
                    self.calls.push(ToolCall {
                        id: item["call_id"].as_str().unwrap_or("").into(),
                        name: item["name"].as_str().unwrap_or("").into(),
                        arguments: item["arguments"].as_str().unwrap_or("").into(),
                    });
                }
                if item["type"] == "message"
                    && let Some(parts) = item["content"].as_array()
                {
                    for p in parts {
                        if p["type"] == "refusal" && self.refusal.is_empty() {
                            self.refusal = p["refusal"].as_str().unwrap_or("").into();
                        }
                    }
                }
                self.items.push(raw.item.to_owned());
            }
            "response.completed" => {
                self.end = Some(Stop::EndTurn);
                return Ok(Flow::Stop);
            }
            "response.incomplete" => {
                let reason = v["response"]["incomplete_details"]["reason"].as_str().unwrap_or("");
                self.end = Some(if reason == "content_filter" { Stop::Refusal(reason.into()) } else { Stop::MaxTokens });
                return Ok(Flow::Stop);
            }
            "response.failed" => return Err(self.failure(&v["response"]["error"])),
            "error" => return Err(self.failure(v.get("error").unwrap_or(&v))),
            _ => {} // created, in_progress, item added, argument deltas (the done item has them all)
        }
        Ok(Flow::Continue)
    }

    fn finish(self: Box<Self>) -> Result<TurnOutput> {
        let Some(mut stop) = self.end else {
            return Err(Error::new("the answer was cut off (the stream ended early)"));
        };
        if stop == Stop::EndTurn {
            if !self.refusal.is_empty() {
                stop = Stop::Refusal(self.refusal.clone());
            } else if !self.calls.is_empty() {
                stop = Stop::ToolUse;
            }
        }
        Ok(TurnOutput {
            turn: AssistantTurn { text: self.text, tool_calls: self.calls, native: Some(Native::new(Format::OpenAiResponses, self.items)) },
            stop,
        })
    }
}
