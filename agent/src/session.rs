//! The session loop: one popup's conversation, at most 8 model turns per
//! question, read-only tools run in parallel, `propose_replacement` becomes a
//! `Replacement` event.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::message::{AssistantTurn, Item, Stop, ToolResult};
use crate::providers::{Provider, TurnRequest};
use crate::tools::{self, PROPOSE_REPLACEMENT, Sandbox};
use crate::{AgentEvent, AskRequest, DoneReason, ModelRef, Registry, SessionId, prompt};

pub const MAX_TURNS: usize = 8;

pub struct Session {
    id: SessionId,
    registry: Arc<Registry>,
    history: Vec<Item>,
    /// A stable id for this conversation (OpenCode Go's `x-opencode-session`).
    key: String,
    /// The scripted provider keeps its position across follow-ups.
    scripted: Option<Arc<dyn Provider>>,
    asked: bool,
}

impl Session {
    pub fn new(id: SessionId, registry: Arc<Registry>) -> Self {
        let key = format!("kishi-{}", crate::auth::chatgpt::random_b64(12));
        Self { id, registry, history: Vec::new(), key, scripted: None, asked: false }
    }

    pub fn history(&self) -> &[Item] {
        &self.history
    }

    fn provider(&mut self, model: &ModelRef) -> crate::Result<Arc<dyn Provider>> {
        if self.registry.script().is_some() {
            if self.scripted.is_none() {
                self.scripted = Some(self.registry.provider(&model.provider)?);
            }
            return Ok(self.scripted.clone().unwrap());
        }
        self.registry.provider(&model.provider)
    }

    /// Run one question to completion, emitting events. `Error` is terminal (no `Done`
    /// follows it).
    pub fn ask(&mut self, req: AskRequest, cancel: &AtomicBool, emit: &dyn Fn(AgentEvent)) {
        let id = self.id;
        let provider = match self.provider(&req.model) {
            Ok(p) => p,
            Err(e) => return emit(AgentEvent::Error { session: id, message: e.0 }),
        };
        let has_selection = req.selection.as_ref().is_some_and(|s| !s.text.trim().is_empty());
        let sandbox = req.project.as_ref().and_then(|p| Sandbox::new(&p.root).ok());
        let tools = tools::specs(sandbox.is_some(), has_selection);
        let message = if self.asked {
            prompt::follow_up(&req.question)
        } else {
            let project = if sandbox.is_some() { req.project.as_ref() } else { None };
            prompt::user_message(req.selection.as_ref(), project, &req.question)
        };
        let rollback = self.history.len();
        self.history.push(Item::User(message));
        crate::debug!("session {id}: ask model={} effort={:?} tools={}", req.model, req.effort, tools.len());

        let mut replaced = false;
        for _ in 0..MAX_TURNS {
            let mut streamed = String::new();
            let result = {
                let turn = TurnRequest {
                    model: &req.model.model,
                    effort: req.effort.as_deref(),
                    system: prompt::SYSTEM,
                    history: &self.history,
                    tools: &tools,
                    session_key: &self.key,
                };
                provider.turn(
                    &turn,
                    &mut |t: &str| {
                        streamed.push_str(t);
                        emit(AgentEvent::Delta { session: id, text: t.to_string() });
                    },
                    cancel,
                )
            };
            let out = match result {
                Ok(Some(out)) => out,
                Ok(None) => {
                    // Aborted: keep what was shown, so a follow-up still makes sense.
                    let text = if streamed.trim().is_empty() { "(stopped)".to_string() } else { streamed };
                    self.history.push(Item::Assistant(AssistantTurn { text, tool_calls: Vec::new(), native: None }));
                    self.asked = true;
                    crate::debug!("session {id}: Aborted");
                    return emit(AgentEvent::Done { session: id, reason: DoneReason::Aborted });
                }
                Err(e) => {
                    // The exchange didn't happen; drop it so the history stays valid.
                    self.history.truncate(rollback);
                    crate::debug!("session {id}: error: {e}");
                    return emit(AgentEvent::Error { session: id, message: e.0 });
                }
            };
            self.asked = true;
            let calls = out.turn.tool_calls.clone();
            let had_text = !out.turn.text.trim().is_empty();
            for c in calls.iter().filter(|c| c.name == PROPOSE_REPLACEMENT) {
                if replaced {
                    continue;
                }
                if let Some(text) = c.args().ok().and_then(|a| a["text"].as_str().map(str::to_string)) {
                    replaced = true;
                    emit(AgentEvent::Replacement { session: id, text });
                }
            }
            self.history.push(Item::Assistant(out.turn));
            let reason = match out.stop {
                Stop::ToolUse if !calls.is_empty() => None,
                Stop::Refusal(_) => Some(DoneReason::Refused),
                Stop::MaxTokens => Some(DoneReason::Truncated),
                _ => Some(DoneReason::Completed),
            };
            if let Some(reason) = reason {
                return emit(AgentEvent::Done { session: id, reason });
            }
            // Run the tools: read-only ones in parallel; all results in one message.
            let results: Vec<ToolResult> = std::thread::scope(|s| {
                let handles: Vec<_> = calls
                    .iter()
                    .map(|c| {
                        let sb = sandbox.as_ref();
                        s.spawn(move || {
                            if c.name == PROPOSE_REPLACEMENT {
                                return ToolResult {
                                    call_id: c.id.clone(),
                                    content: "The replacement was offered to the learner; they can apply it with Ctrl+Enter.".into(),
                                    is_error: false,
                                };
                            }
                            match tools::run(sb, c) {
                                Ok(content) => ToolResult { call_id: c.id.clone(), content, is_error: false },
                                Err(e) => ToolResult { call_id: c.id.clone(), content: e, is_error: true },
                            }
                        })
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().expect("tool thread")).collect()
            });
            crate::debug!("session {id}: ran {} tool call(s): {}", calls.len(), calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "));
            self.history.push(Item::ToolResults(results));
            if cancel.load(Ordering::SeqCst) {
                return emit(AgentEvent::Done { session: id, reason: DoneReason::Aborted });
            }
            // Only a replacement, after a written answer: the answer is complete.
            if had_text && calls.iter().all(|c| c.name == PROPOSE_REPLACEMENT) {
                return emit(AgentEvent::Done { session: id, reason: DoneReason::Completed });
            }
        }
        emit(AgentEvent::Done { session: id, reason: DoneReason::MaxTurns })
    }
}
