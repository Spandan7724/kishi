//! The conversation shown in one popup, updated from agent events.

use kishi_agent::{AgentEvent, DoneReason, SessionId};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exchange {
    /// Empty for a plain explain (no question line is shown).
    pub question: String,
    pub answer: String,
    pub streaming: bool,
    /// One muted line: an error, a refusal or a cut-off answer.
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Thread {
    pub session: SessionId,
    pub exchanges: Vec<Exchange>,
    /// The drop-in replacement proposed by the latest answer, if any.
    pub replacement: Option<String>,
}

impl Thread {
    pub fn new(session: SessionId) -> Self {
        Self { session, ..Default::default() }
    }

    pub fn busy(&self) -> bool {
        self.exchanges.last().is_some_and(|e| e.streaming)
    }

    pub fn answered(&self) -> bool {
        !self.exchanges.is_empty()
    }

    /// A new question; the previous answer's replacement no longer applies.
    pub fn start(&mut self, question: &str) {
        self.replacement = None;
        self.exchanges.push(Exchange { question: question.trim().to_string(), streaming: true, ..Default::default() });
    }

    /// Apply an event; returns whether anything changed. Events for other sessions are
    /// ignored.
    pub fn apply(&mut self, event: &AgentEvent) -> bool {
        if event.session() != self.session {
            return false;
        }
        let Some(ex) = self.exchanges.last_mut() else { return false };
        match event {
            AgentEvent::Delta { text, .. } => ex.answer.push_str(text),
            AgentEvent::Replacement { text, .. } => self.replacement = Some(text.clone()),
            AgentEvent::Done { reason, .. } => {
                ex.streaming = false;
                ex.note = match reason {
                    DoneReason::Completed | DoneReason::Aborted => None,
                    DoneReason::Refused => Some("The model declined to answer this.".into()),
                    DoneReason::Truncated => Some("The answer was cut off.".into()),
                    DoneReason::MaxTurns => Some("Stopped after too many steps.".into()),
                };
                if ex.answer.trim().is_empty() && ex.note.is_none() && *reason == DoneReason::Completed {
                    ex.note = Some("No answer came back.".into());
                }
            }
            AgentEvent::Error { message, .. } => {
                ex.streaming = false;
                ex.note = Some(message.clone());
                self.replacement = None;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(s: &str) -> AgentEvent {
        AgentEvent::Delta { session: 1, text: s.into() }
    }

    #[test]
    fn stream_then_done() {
        let mut t = Thread::new(1);
        t.start("");
        assert!(t.busy());
        assert!(t.apply(&delta("`args[2]` ")));
        t.apply(&delta("moves it."));
        t.apply(&AgentEvent::Done { session: 1, reason: DoneReason::Completed });
        assert!(!t.busy() && t.answered());
        assert_eq!(t.exchanges[0].answer, "`args[2]` moves it.");
        assert_eq!(t.exchanges[0].note, None);
    }

    #[test]
    fn replacement_belongs_to_the_latest_answer() {
        let mut t = Thread::new(1);
        t.start("how do I fix this?");
        t.apply(&AgentEvent::Replacement { session: 1, text: "args[2].clone()".into() });
        t.apply(&AgentEvent::Done { session: 1, reason: DoneReason::Completed });
        assert_eq!(t.replacement.as_deref(), Some("args[2].clone()"));
        t.start("why?");
        assert_eq!(t.replacement, None, "a follow-up clears the footer");
        assert_eq!(t.exchanges[1].question, "why?");
    }

    #[test]
    fn errors_and_refusals_are_one_muted_line() {
        let mut t = Thread::new(1);
        t.start("");
        t.apply(&AgentEvent::Error { session: 1, message: "Rate limited by Inception. Try again in a moment.".into() });
        assert!(!t.busy());
        assert_eq!(t.exchanges[0].note.as_deref(), Some("Rate limited by Inception. Try again in a moment."));
        t.start("");
        t.apply(&AgentEvent::Done { session: 1, reason: DoneReason::Refused });
        assert_eq!(t.exchanges[1].note.as_deref(), Some("The model declined to answer this."));
    }

    #[test]
    fn other_sessions_are_ignored() {
        let mut t = Thread::new(1);
        t.start("");
        assert!(!t.apply(&AgentEvent::Delta { session: 2, text: "x".into() }));
        assert_eq!(t.exchanges[0].answer, "");
    }
}
