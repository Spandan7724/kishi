//! kishi-agent: kishi's own agent, written from scratch. No UI dependency.
//!
//! The UI (or the `kishi ask` CLI) talks to it through [`Agent`]: it sends
//! [`AgentCommand`]s and receives [`AgentEvent`]s through a callback. Each session runs on
//! its own worker thread with blocking HTTP.

pub mod auth;
pub mod http;
pub mod message;
pub mod models;
pub mod prompt;
pub mod providers;
pub mod session;
pub mod sse;
pub mod tools;

#[cfg(test)]
pub(crate) mod testutil;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

pub use providers::registry::Registry;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One error type for the crate: a single line meant for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self(format!("invalid JSON: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub type SessionId = u64;

/// A provider id plus a model id, written `provider/model` (the model id may contain `/`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelRef {
    pub provider: String,
    pub model: String,
}

impl ModelRef {
    pub fn parse(s: &str) -> Option<Self> {
        let (provider, model) = s.split_once('/')?;
        (!provider.is_empty() && !model.is_empty()).then(|| Self { provider: provider.into(), model: model.into() })
    }
}

impl std::fmt::Display for ModelRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.provider, self.model)
    }
}

/// The highlighted text and where it came from.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    pub text: String,
    pub app_class: String,
    pub window_title: String,
}

/// How the project was found; recent projects are offered to the model as optional.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectHow {
    Process,
    TitleFile,
    Content,
    Recent,
    Explicit,
}

impl ProjectHow {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Process => "process",
            Self::TitleFile => "title-file",
            Self::Content => "content",
            Self::Recent => "recent",
            Self::Explicit => "explicit",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProjectContext {
    pub root: PathBuf,
    pub file: Option<PathBuf>,
    pub line: Option<usize>,
    pub how: ProjectHow,
}

#[derive(Clone, Debug)]
pub struct AskRequest {
    pub model: ModelRef,
    /// `None` = the provider's default (nothing is sent).
    pub effort: Option<String>,
    pub selection: Option<Selection>,
    pub project: Option<ProjectContext>,
    /// Empty = explain.
    pub question: String,
}

pub enum AgentCommand {
    Ask { session: SessionId, request: Box<AskRequest> },
    Abort { session: SessionId },
    Close { session: SessionId },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoneReason {
    Completed,
    Aborted,
    MaxTurns,
    Refused,
    Truncated,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentEvent {
    Delta { session: SessionId, text: String },
    Replacement { session: SessionId, text: String },
    Done { session: SessionId, reason: DoneReason },
    Error { session: SessionId, message: String },
}

impl AgentEvent {
    pub fn session(&self) -> SessionId {
        match self {
            Self::Delta { session, .. } | Self::Replacement { session, .. } | Self::Done { session, .. } | Self::Error { session, .. } => *session,
        }
    }
}

pub type EventSink = Arc<dyn Fn(AgentEvent) + Send + Sync>;

struct Worker {
    tx: Sender<(AskRequest, Arc<AtomicBool>)>,
    /// The cancel flag of the run in progress (a fresh one per `Ask`).
    cancel: Arc<AtomicBool>,
}

/// The agent front: one worker thread per session, created on the first `Ask`.
pub struct Agent {
    registry: Arc<Registry>,
    sink: EventSink,
    workers: Mutex<HashMap<SessionId, Worker>>,
}

impl Agent {
    pub fn new(registry: Arc<Registry>, sink: EventSink) -> Self {
        Self { registry, sink, workers: Mutex::new(HashMap::new()) }
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    pub fn send(&self, command: AgentCommand) {
        let mut workers = self.workers.lock().unwrap();
        match command {
            AgentCommand::Ask { session, request } => {
                let worker = workers.entry(session).or_insert_with(|| self.spawn(session));
                let cancel = Arc::new(AtomicBool::new(false));
                worker.cancel = cancel.clone();
                if worker.tx.send((*request, cancel)).is_err() {
                    (self.sink)(AgentEvent::Error { session, message: "the session ended".into() });
                }
            }
            AgentCommand::Abort { session } => {
                if let Some(w) = workers.get(&session) {
                    w.cancel.store(true, Ordering::SeqCst);
                }
            }
            AgentCommand::Close { session } => {
                if let Some(w) = workers.remove(&session) {
                    // Dropping the sender ends the worker once its current run stops.
                    w.cancel.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    fn spawn(&self, id: SessionId) -> Worker {
        let (tx, rx) = channel::<(AskRequest, Arc<AtomicBool>)>();
        let registry = self.registry.clone();
        let sink = self.sink.clone();
        std::thread::Builder::new()
            .name(format!("kishi-session-{id}"))
            .spawn(move || {
                let mut session = session::Session::new(id, registry);
                while let Ok((request, cancel)) = rx.recv() {
                    session.ask(request, &cancel, &|e| sink(e));
                }
            })
            .expect("spawn session thread");
        Worker { tx, cancel: Arc::new(AtomicBool::new(false)) }
    }
}

/// kishi's data folders. `KISHI_HOME` overrides all three (used by tests).
pub mod paths {
    use std::path::PathBuf;

    fn home() -> PathBuf {
        std::env::home_dir().unwrap_or_else(std::env::temp_dir)
    }

    /// `KISHI_HOME/sub` when set, else the platform's folder for this kind of file.
    fn dir(sub: &str, platform: impl FnOnce() -> PathBuf) -> PathBuf {
        match std::env::var_os("KISHI_HOME") {
            Some(h) => PathBuf::from(h).join(sub),
            None => platform(),
        }
    }

    /// An absolute path from `var`, or `fallback` under the home folder.
    #[cfg(not(any(target_os = "macos", windows)))]
    fn xdg(var: &str, fallback: &str) -> PathBuf {
        std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback)).join("kishi")
    }

    #[cfg(windows)]
    fn known(var: &str, fallback: &str) -> PathBuf {
        std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback)).join("kishi")
    }

    /// Linux and BSD: `~/.config/kishi`. macOS: `~/Library/Application Support/kishi`.
    /// Windows: `%APPDATA%\kishi`.
    pub fn config_dir() -> PathBuf {
        dir("config", || {
            #[cfg(target_os = "macos")]
            return home().join("Library/Application Support/kishi");
            #[cfg(windows)]
            return known("APPDATA", "AppData\\Roaming");
            #[cfg(not(any(target_os = "macos", windows)))]
            return xdg("XDG_CONFIG_HOME", ".config");
        })
    }

    /// Linux and BSD: `~/.local/share/kishi`. macOS: `~/Library/Application Support/kishi`.
    /// Windows: `%LOCALAPPDATA%\kishi`.
    pub fn data_dir() -> PathBuf {
        dir("data", || {
            #[cfg(target_os = "macos")]
            return home().join("Library/Application Support/kishi");
            #[cfg(windows)]
            return known("LOCALAPPDATA", "AppData\\Local");
            #[cfg(not(any(target_os = "macos", windows)))]
            return xdg("XDG_DATA_HOME", ".local/share");
        })
    }

    /// Linux and BSD: `~/.cache/kishi`. macOS: `~/Library/Caches/kishi`.
    /// Windows: `%LOCALAPPDATA%\kishi\cache`.
    pub fn cache_dir() -> PathBuf {
        dir("cache", || {
            #[cfg(target_os = "macos")]
            return home().join("Library/Caches/kishi");
            #[cfg(windows)]
            return known("LOCALAPPDATA", "AppData\\Local").join("cache");
            #[cfg(not(any(target_os = "macos", windows)))]
            return xdg("XDG_CACHE_HOME", ".cache");
        })
    }
}

#[doc(hidden)]
pub fn debug_enabled() -> bool {
    std::env::var_os("KISHI_DEBUG").is_some()
}

/// Seconds within the current minute, to the microsecond: debug lines from the app and
/// the agent share this clock, so time between them can be read off the log.
#[doc(hidden)]
pub fn debug_stamp() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:09.6}", (t.as_secs() % 60) as f64 + f64::from(t.subsec_micros()) / 1e6)
}

#[macro_export]
macro_rules! debug {
    ($($t:tt)*) => {
        if $crate::debug_enabled() { eprintln!("kishi: [{}] {}", $crate::debug_stamp(), format!($($t)*)); }
    };
}
