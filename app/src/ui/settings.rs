//! Settings and the first-run setup card: the rows, filtering, selection and effort.
//! Rendering and side effects live in the popup; this is the state.

use kishi_agent::auth::keys::KeySource;
use kishi_agent::models::{self, ProviderModels};
use kishi_agent::providers::{Auth, ProviderDef};

use crate::config::Config;

/// What a provider looks like to settings.
#[derive(Clone, Debug)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub credentialed: bool,
    pub key_source: Option<KeySource>,
    pub chatgpt: bool,
    pub custom: bool,
    /// A local server (no key needed); hidden unless it answers.
    pub local: bool,
    pub efforts: Vec<String>,
    pub env_var: Option<String>,
}

impl ProviderInfo {
    pub fn from_def(def: &ProviderDef, credentialed: bool, key_source: Option<KeySource>) -> Self {
        let (local, env_var) = match &def.auth {
            Auth::ApiKey { optional, env } => (*optional && !def.custom, env.clone()),
            Auth::ChatGpt => (false, None),
        };
        Self {
            id: def.id.clone(),
            name: def.name.clone(),
            credentialed,
            key_source,
            chatgpt: matches!(def.auth, Auth::ChatGpt),
            custom: def.custom,
            local,
            efforts: def.efforts.clone(),
            env_var,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    RemoveKey(String),
    SignOut,
    EditCustom(String),
    RemoveCustom(String),
    ConfirmRemoveAll,
    Back,
}

impl Action {
    pub fn label(&self, providers: &[ProviderInfo]) -> String {
        let name = |id: &str| providers.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| id.to_string());
        match self {
            Action::RemoveKey(p) => format!("Remove the {} key", name(p)),
            Action::SignOut => "Sign out of ChatGPT".into(),
            Action::EditCustom(p) => format!("Edit {}", name(p)),
            Action::RemoveCustom(p) => format!("Remove {}", name(p)),
            Action::ConfirmRemoveAll => "Remove".into(),
            Action::Back => "Cancel".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// A provider's name above its models; selectable when it has actions.
    Group {
        provider: String,
        name: String,
        right: String,
        actionable: bool,
    },
    Model {
        provider: String,
        id: String,
        label: String,
    },
    /// A muted line (a provider that couldn't be listed, or "Loading…").
    Note(String),
    AddKey {
        provider: String,
        name: String,
    },
    SignIn,
    AddEndpoint,
    Shortcut,
    StartAtLogin,
    RemoveAll,
    /// The setup card's model line.
    SetupModel,
    Action(Action),
}

impl Row {
    pub fn selectable(&self) -> bool {
        match self {
            Row::Note(_) => false,
            Row::Group { actionable, .. } => *actionable,
            _ => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointStep {
    Name,
    BaseUrl,
    Key,
    ModelId,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointDraft {
    /// Set when editing an existing custom provider.
    pub id: Option<String>,
    pub name: String,
    pub base_url: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    List,
    Menu {
        title: String,
        actions: Vec<Action>,
    },
    KeyEntry {
        provider: String,
        name: String,
    },
    Endpoint {
        step: EndpointStep,
        draft: EndpointDraft,
    },
    Shortcut,
    /// Waiting for something running in the background; the status line says what.
    Busy,
}

pub struct Settings {
    /// The first-run setup card (no model chosen yet).
    pub setup: bool,
    /// In the setup card, the model list is open.
    pub picking: bool,
    pub stage: Stage,
    pub providers: Vec<ProviderInfo>,
    pub lists: Vec<ProviderModels>,
    /// Providers being listed right now.
    pub loading: Vec<String>,
    pub status: Option<String>,
    pub selected: usize,
    pub filter: String,
    pub config: Config,
    pub autostart_on: bool,
    pub session_target: bool,
    pub keyring_note: Option<String>,
}

fn matches(filter: &str, hay: &[&str]) -> bool {
    let hay = hay.join(" ").to_lowercase();
    filter.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

/// The labels for a shortcut as shown in settings: `CTRL + Space` → `ctrl space`.
/// Whether highlighted text is probably an API key: one token of 20+ printable ASCII
/// characters with letters and digits, and not a URL.
pub fn looks_like_key(text: &str) -> bool {
    let t = text.trim();
    (20..=512).contains(&t.len())
        && t.chars().all(|c| c.is_ascii_graphic())
        && t.chars().any(|c| c.is_ascii_digit())
        && t.chars().any(|c| c.is_ascii_alphabetic())
        && !t.contains("://")
}

pub fn shortcut_label(s: &str) -> String {
    s.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

impl Settings {
    pub fn new(setup: bool, providers: Vec<ProviderInfo>, lists: Vec<ProviderModels>, config: Config) -> Self {
        let mut s = Self {
            setup,
            picking: false,
            stage: Stage::List,
            providers,
            lists,
            loading: Vec::new(),
            status: None,
            selected: 0,
            filter: String::new(),
            config,
            autostart_on: false,
            session_target: true,
            keyring_note: None,
        };
        s.select_first();
        s
    }

    pub fn provider(&self, id: &str) -> Option<&ProviderInfo> {
        self.providers.iter().find(|p| p.id == id)
    }

    /// Show the full list (settings, or the setup card's model picker).
    pub fn listing(&self) -> bool {
        !self.setup || self.picking
    }

    fn list_for(&self, id: &str) -> Option<&ProviderModels> {
        self.lists.iter().find(|l| l.provider == id)
    }

    pub fn rows(&self) -> Vec<Row> {
        match &self.stage {
            Stage::Menu { actions, .. } => return actions.iter().cloned().map(Row::Action).collect(),
            Stage::List => {}
            _ => return Vec::new(),
        }
        if !self.listing() {
            return vec![Row::Shortcut, Row::SetupModel, Row::StartAtLogin];
        }
        let filter = self.filter.trim();
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        let mut providers: Vec<&ProviderInfo> = self.providers.iter().collect();
        providers.sort_by_key(|p| p.name.to_lowercase());
        for p in providers {
            let list = self.list_for(&p.id);
            if p.local && list.is_none_or(|l| l.error.is_some() || l.models.is_empty()) {
                continue; // a local server that isn't running
            }
            if !p.credentialed {
                if filter.is_empty() || matches(filter, &[&p.name, &p.id]) {
                    missing.push(if p.chatgpt { Row::SignIn } else { Row::AddKey { provider: p.id.clone(), name: p.name.clone() } });
                }
                continue;
            }
            let models: Vec<Row> = list
                .map(|l| {
                    l.models
                        .iter()
                        .filter(|m| filter.is_empty() || matches(filter, &[&m.id, m.name.as_deref().unwrap_or(""), &p.name]))
                        .map(|m| Row::Model { provider: p.id.clone(), id: m.id.clone(), label: m.name.clone().unwrap_or_else(|| m.id.clone()) })
                        .collect()
                })
                .unwrap_or_default();
            if !filter.is_empty() && models.is_empty() {
                continue;
            }
            let (right, actionable) = if p.custom {
                ("edit · remove".to_string(), true)
            } else if p.chatgpt {
                ("sign out".to_string(), true)
            } else if p.key_source == Some(KeySource::Keyring) {
                ("remove key".to_string(), true)
            } else if p.key_source == Some(KeySource::Env) {
                (p.env_var.clone().map(|v| format!("from {v}")).unwrap_or_default(), false)
            } else {
                (String::new(), false)
            };
            rows.push(Row::Group { provider: p.id.clone(), name: p.name.clone(), right, actionable });
            if self.loading.contains(&p.id) && list.is_none() {
                rows.push(Row::Note("Loading…".into()));
            } else if let Some(e) = list.and_then(|l| l.error.clone()).filter(|_| models.is_empty()) {
                rows.push(Row::Note(e));
            }
            rows.extend(models);
        }
        rows.extend(missing);
        if filter.is_empty() {
            rows.push(Row::AddEndpoint);
            if !self.setup {
                rows.extend([Row::Shortcut, Row::StartAtLogin, Row::RemoveAll]);
            }
        }
        rows
    }

    pub fn select_first(&mut self) {
        let rows = self.rows();
        // Start on the current model when it's visible.
        let current = self.config.model.clone().unwrap_or_default();
        self.selected = rows
            .iter()
            .position(|r| matches!(r, Row::Model { provider, id, .. } if format!("{provider}/{id}") == current))
            .or_else(|| {
                if self.filter.trim().is_empty() {
                    None
                } else {
                    rows.iter().position(|r| matches!(r, Row::Model { .. } | Row::AddKey { .. } | Row::SignIn))
                }
            })
            .or_else(|| rows.iter().position(Row::selectable))
            .unwrap_or(0);
    }

    pub fn move_selection(&mut self, down: bool) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let mut i = self.selected.min(rows.len() - 1);
        for _ in 0..rows.len() {
            i = if down { (i + 1).min(rows.len() - 1) } else { i.saturating_sub(1) };
            if rows[i].selectable() {
                self.selected = i;
                return;
            }
            if (down && i == rows.len() - 1) || (!down && i == 0) {
                return;
            }
        }
    }

    pub fn selected_row(&self) -> Option<Row> {
        self.rows().into_iter().nth(self.selected).filter(Row::selectable)
    }

    pub fn set_filter(&mut self, text: &str) {
        self.filter = text.to_string();
        self.select_first();
    }

    /// `default` plus the levels the current model accepts: its own list when the provider
    /// gives one per model, otherwise the provider's.
    pub fn effort_choices(&self) -> Vec<String> {
        let mut v = vec!["default".to_string()];
        let Some((provider, id)) = self.config.model.as_deref().and_then(|m| m.split_once('/')) else { return v };
        if let Some(levels) = models::model_efforts(&self.lists, provider, id) {
            v.extend(levels.iter().cloned());
        } else if let Some(p) = self.provider(provider) {
            v.extend(p.efforts.iter().cloned());
        }
        v
    }

    pub fn effort(&self) -> String {
        self.config.effort.clone().unwrap_or_else(|| "default".into())
    }

    /// ←/→: step the effort for the current model. Returns whether it changed.
    pub fn step_effort(&mut self, right: bool) -> bool {
        let choices = self.effort_choices();
        if choices.len() < 2 || self.config.model.is_none() {
            return false;
        }
        let i = choices.iter().position(|c| *c == self.effort()).unwrap_or(0);
        let j = if right { (i + 1).min(choices.len() - 1) } else { i.saturating_sub(1) };
        if i == j {
            return false;
        }
        self.config.effort = (j > 0).then(|| choices[j].clone());
        true
    }

    /// Choose a model; the effort resets when the new provider doesn't accept it.
    pub fn choose(&mut self, provider: &str, id: &str) {
        self.config.model = Some(format!("{provider}/{id}"));
        if !self.effort_choices().contains(&self.effort()) {
            self.config.effort = None;
        }
    }

    /// A removed provider takes the chosen model (and its level) with it.
    pub fn forget_model_of(&mut self, provider: &str) {
        if self.config.model.as_deref().and_then(|m| m.split_once('/')).is_some_and(|(p, _)| p == provider) {
            self.config.model = None;
            self.config.effort = None;
        }
    }

    pub fn menu_for(&self, provider: &str) -> Option<Stage> {
        let p = self.provider(provider)?;
        let actions = if p.custom {
            vec![Action::EditCustom(p.id.clone()), Action::RemoveCustom(p.id.clone()), Action::Back]
        } else if p.chatgpt {
            vec![Action::SignOut, Action::Back]
        } else if p.key_source == Some(KeySource::Keyring) {
            vec![Action::RemoveKey(p.id.clone()), Action::Back]
        } else {
            return None;
        };
        Some(Stage::Menu { title: p.name.clone(), actions })
    }
}

/// Hyprland's name for a key GPUI reports (`space` → `Space`, `enter` → `Return`).
pub fn hypr_key(gpui_key: &str) -> Option<String> {
    let k = match gpui_key {
        "space" => "Space",
        "enter" => "Return",
        "tab" => "Tab",
        "backspace" => "BackSpace",
        "delete" => "Delete",
        "home" => "Home",
        "end" => "End",
        "pageup" => "Prior",
        "pagedown" => "Next",
        "insert" => "Insert",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "control" | "shift" | "alt" | "platform" | "function" | "capslock" | "escape" => return None,
        k if k.chars().count() == 1 => return Some(k.to_uppercase()),
        k if k.starts_with('f') && k[1..].parse::<u8>().is_ok() => return Some(k.to_uppercase()),
        _ => return None,
    };
    Some(k.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kishi_agent::providers::ModelInfo;

    fn p(id: &str, name: &str, cred: bool, efforts: &[&str]) -> ProviderInfo {
        ProviderInfo {
            id: id.into(),
            name: name.into(),
            credentialed: cred,
            key_source: cred.then_some(KeySource::Keyring),
            chatgpt: id == "chatgpt",
            custom: false,
            local: id == "ollama",
            efforts: efforts.iter().map(|s| s.to_string()).collect(),
            env_var: None,
        }
    }

    fn list(id: &str, name: &str, models: &[&str]) -> ProviderModels {
        ProviderModels {
            provider: id.into(),
            name: name.into(),
            models: models.iter().map(|m| ModelInfo { provider: id.into(), id: m.to_string(), name: None, efforts: None }).collect(),
            error: None,
        }
    }

    fn settings() -> Settings {
        Settings::new(
            false,
            vec![
                p("inception", "Inception", true, &["instant", "low", "medium", "high"]),
                p("anthropic", "Anthropic", false, &["low", "medium", "high", "xhigh", "max"]),
                p("chatgpt", "ChatGPT plan", true, &["none", "low", "high"]),
                p("ollama", "Ollama", true, &[]),
            ],
            vec![list("inception", "Inception", &["mercury-2", "mercury-3"]), list("chatgpt", "ChatGPT plan", &["gpt-6.1-sol"])],
            Config::default(),
        )
    }

    #[test]
    fn rows_group_models_then_missing_then_lines() {
        let s = settings();
        let rows = s.rows();
        assert!(matches!(&rows[0], Row::Group { name, right, .. } if name == "ChatGPT plan" && right == "sign out"));
        assert!(matches!(&rows[1], Row::Model { id, .. } if id == "gpt-6.1-sol"));
        assert!(matches!(&rows[2], Row::Group { name, .. } if name == "Inception"));
        assert!(rows.contains(&Row::AddKey { provider: "anthropic".into(), name: "Anthropic".into() }));
        assert!(
            !rows.iter().any(|r| matches!(r, Row::Group { provider, .. } if provider == "ollama")),
            "a local server that isn't running is hidden"
        );
        assert_eq!(&rows[rows.len() - 4..], &[Row::AddEndpoint, Row::Shortcut, Row::StartAtLogin, Row::RemoveAll]);
    }

    #[test]
    fn filter_and_selection() {
        let mut s = settings();
        s.set_filter("merc 3");
        let rows = s.rows();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(matches!(&rows[s.selected], Row::Model { id, .. } if id == "mercury-3"));
        s.set_filter("");
        s.selected = 0;
        s.move_selection(true);
        assert!(matches!(s.selected_row(), Some(Row::Model { .. })));
        s.move_selection(false);
        assert!(matches!(s.selected_row(), Some(Row::Group { .. })), "actionable group headers are selectable");
    }

    #[test]
    fn effort_levels_follow_the_model() {
        let mut s = settings();
        assert!(!s.step_effort(true), "no model, no effort");
        s.choose("inception", "mercury-3");
        assert_eq!(s.effort_choices(), vec!["default", "instant", "low", "medium", "high"]);
        assert!(s.step_effort(true));
        assert_eq!(s.config.effort.as_deref(), Some("instant"));
        s.step_effort(false);
        assert_eq!(s.config.effort, None, "default sends nothing");
        s.config.effort = Some("instant".into());
        s.choose("chatgpt", "gpt-6.1-sol");
        assert_eq!(s.config.effort, None, "instant isn't a ChatGPT level");

        s.lists[1].models[0].efforts = Some(vec!["low".into(), "max".into()]);
        assert_eq!(s.effort_choices(), vec!["default", "low", "max"], "the model's own levels win");
        s.config.effort = Some("none".into());
        s.choose("chatgpt", "gpt-6.1-sol");
        assert_eq!(s.config.effort, None, "none is a ChatGPT level but not this model's");
    }

    #[test]
    fn removing_a_provider_forgets_its_model() {
        let mut s = settings();
        s.choose("inception", "mercury-3");
        s.forget_model_of("chatgpt");
        assert_eq!(s.config.model.as_deref(), Some("inception/mercury-3"));
        s.config.effort = Some("high".into());
        s.forget_model_of("inception");
        assert_eq!((s.config.model, s.config.effort), (None, None));
    }

    #[test]
    fn setup_card_has_three_lines() {
        let mut s = settings();
        s.setup = true;
        assert_eq!(s.rows(), vec![Row::Shortcut, Row::SetupModel, Row::StartAtLogin]);
        s.picking = true;
        assert!(s.rows().iter().any(|r| matches!(r, Row::Model { .. })));
        assert!(!s.rows().contains(&Row::RemoveAll));
    }

    #[test]
    fn keys_and_labels() {
        assert_eq!(hypr_key("space").as_deref(), Some("Space"));
        assert_eq!(hypr_key("k").as_deref(), Some("K"));
        assert_eq!(hypr_key("f5").as_deref(), Some("F5"));
        assert_eq!(hypr_key("shift"), None);
        assert_eq!(shortcut_label("CTRL + Space"), "ctrl space");
    }

    #[test]
    fn key_like_selections() {
        assert!(looks_like_key("sk_8f2a9c0d4e1b7a6f3c2d9e8b7a6f5c4d"));
        assert!(looks_like_key("  sk-ant-api03-AbCdEf0123456789xyz\n"));
        assert!(!looks_like_key("let task = args[2];"));
        assert!(!looks_like_key("short_k3y"));
        assert!(!looks_like_key("https://api.inceptionlabs.ai/v1"));
        assert!(!looks_like_key("some_long_identifier_without_digits"));
    }
}
