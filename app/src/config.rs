//! `~/.config/kishi/config.toml`: the chosen model, effort, shortcut, start-at-login and
//! custom providers. Never holds secrets (keys live in the keyring).

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use kishi_agent::providers::registry::CustomProvider;
use serde::{Deserialize, Serialize};

pub const DEFAULT_SHORTCUT: &str = "CTRL + Space";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Projects {
    #[serde(default = "default_roots")]
    pub search_roots: Vec<String>,
}

fn default_roots() -> Vec<String> {
    vec!["~/code".into()]
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// `provider/model`. There is no default: without one, the popup opens the setup card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Omitted = the provider's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The shortcut in text form, e.g. `CTRL + Space` (see `platform::shortcut`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_at_login: Option<bool>,
    #[serde(default = "Projects::with_defaults")]
    pub projects: Projects,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<CustomProvider>,
}

impl Projects {
    fn with_defaults() -> Self {
        Self { search_roots: default_roots() }
    }
}

pub fn path() -> PathBuf {
    kishi_agent::paths::config_dir().join("config.toml")
}

impl Config {
    pub fn shortcut(&self) -> &str {
        self.shortcut.as_deref().unwrap_or(DEFAULT_SHORTCUT)
    }

    /// The search roots with `~` expanded.
    pub fn search_roots(&self) -> Vec<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        self.projects
            .search_roots
            .iter()
            .map(|r| match r.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None if r == "~" => home.clone(),
                None => PathBuf::from(r),
            })
            .collect()
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut c: Config = toml::from_str(text)?;
        if c.projects.search_roots.is_empty() {
            c.projects = Projects::with_defaults();
        }
        Ok(c)
    }

    /// Load the config. A missing file is an empty config; an invalid one is reported and
    /// treated as empty, so the popup still opens (as the setup card).
    pub fn load() -> Self {
        Self::load_from(&path())
    }

    pub fn load_from(path: &std::path::Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|e| {
                eprintln!("kishi: ignoring invalid {}: {e}", path.display());
                Self { projects: Projects::with_defaults(), ..Default::default() }
            }),
            Err(_) => Self { projects: Projects::with_defaults(), ..Default::default() },
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&path())
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("kishi-config-{}", std::process::id()));
        let p = dir.join("config.toml");
        let c = Config {
            model: Some("inception/mercury-3".into()),
            effort: Some("low".into()),
            shortcut: Some("SUPER + K".into()),
            start_at_login: Some(true),
            projects: Projects { search_roots: vec!["~/code".into(), "/srv/src".into()] },
            providers: vec![CustomProvider {
                id: "groq".into(),
                name: "Groq".into(),
                format: "openai-chat".into(),
                base_url: "https://api.groq.com/openai/v1".into(),
                api_key_cmd: Some("pass show groq".into()),
                models: vec!["llama-4".into()],
            }],
        };
        c.save_to(&p).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("[[providers]]") && text.contains("model = \"inception/mercury-3\""));
        assert!(!text.to_lowercase().contains("api_key ="), "no secrets");
        assert_eq!(Config::load_from(&p), c);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn empty_missing_and_invalid() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.model, None, "no default model");
        assert_eq!(c.shortcut(), "CTRL + Space");
        assert_eq!(c.projects.search_roots, vec!["~/code"]);
        let missing = Config::load_from(std::path::Path::new("/nonexistent/kishi.toml"));
        assert_eq!(missing.model, None);
        let dir = std::env::temp_dir().join(format!("kishi-config-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("c.toml"), "model = [unclosed").unwrap();
        assert_eq!(Config::load_from(&dir.join("c.toml")).model, None);
        assert!(Config::parse("[[providers]]\nid = 1").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tilde_expansion() {
        let c = Config::parse("[projects]\nsearch_roots = [\"~/code\", \"/abs\"]").unwrap();
        let roots = c.search_roots();
        assert!(roots[0].ends_with("code") && roots[0].is_absolute());
        assert_eq!(roots[1], PathBuf::from("/abs"));
    }
}
