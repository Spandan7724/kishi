//! Connects the agent to GPUI: agent events arrive on a worker thread, cross into the UI
//! through a futures channel and are routed to the open popup.

use std::sync::Arc;

use futures::StreamExt;
use gpui::{App, Global, WindowHandle};
use kishi_agent::{Agent, AgentCommand, AgentEvent, Registry, SessionId};

use crate::config::Config;
use crate::ui::popup::Popup;

pub struct AppState {
    pub agent: Arc<Agent>,
    pub registry: Arc<Registry>,
    pub popup: Option<WindowHandle<Popup>>,
    next_session: SessionId,
}

impl Global for AppState {}

impl AppState {
    pub fn next_session(&mut self) -> SessionId {
        self.next_session += 1;
        self.next_session
    }
}

/// Create the agent and start routing its events into the UI.
pub fn start(cx: &mut App, config: &Config) {
    let registry = crate::cli::registry(config, None);
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<AgentEvent>();
    let agent = Arc::new(Agent::new(
        registry.clone(),
        Arc::new(move |e| {
            let _ = tx.unbounded_send(e);
        }),
    ));
    cx.set_global(AppState { agent, registry, popup: None, next_session: 0 });
    cx.spawn(async move |cx| {
        while let Some(event) = rx.next().await {
            cx.update(|cx| route(cx, event));
        }
    })
    .detach();
}

fn route(cx: &mut App, event: AgentEvent) {
    crate::debug!("event {}", describe(&event));
    let Some(handle) = cx.global::<AppState>().popup else { return };
    let _ = handle.update(cx, |popup, window, cx| popup.on_agent_event(event, window, cx));
}

fn describe(e: &AgentEvent) -> String {
    match e {
        AgentEvent::Delta { session, text } => format!("session {session}: delta {} chars", text.chars().count()),
        AgentEvent::Replacement { session, .. } => format!("session {session}: replacement"),
        AgentEvent::Done { session, reason } => format!("session {session}: done {}", crate::cli::done_label(*reason)),
        AgentEvent::Error { session, message } => format!("session {session}: error {message}"),
    }
}

pub fn send(cx: &App, command: AgentCommand) {
    cx.global::<AppState>().agent.send(command);
}
