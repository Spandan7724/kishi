//! The provider registry: built-ins validated against official docs, plus custom providers from
//! config, editable at runtime (settings adds, edits and removes them).

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use super::{Auth, Credential, HttpProvider, ModelFilter, Provider, ProviderDef, Quirks, anthropic, openai_chat, openai_responses};
use crate::auth::chatgpt::ChatGpt;
use crate::auth::keys::{self, KeySource, SecretStore, SystemStore};
use crate::message::Format;
use crate::providers::scripted::Scripted;
use crate::{Error, Result};

/// A provider added by the user (`[[providers]]` in config). Never holds a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomProvider {
    pub id: String,
    pub name: String,
    #[serde(default = "default_format")]
    pub format: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

fn default_format() -> String {
    "openai-chat".into()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn key(env: &str) -> Auth {
    Auth::ApiKey { env: Some(env.into()), optional: false }
}

fn local() -> Auth {
    Auth::ApiKey { env: None, optional: true }
}

#[allow(clippy::too_many_arguments)]
fn def(id: &str, name: &str, format: Format, base: &str, auth: Auth, quirks: Quirks, efforts: &[&str]) -> ProviderDef {
    ProviderDef {
        id: id.into(),
        name: name.into(),
        format,
        base_url: base.into(),
        auth,
        quirks,
        efforts: strs(efforts),
        api_key_cmd: None,
        models: Vec::new(),
        custom: false,
    }
}

/// The built-in providers. Each one's base URL, auth and quirks match its official docs.
pub fn builtins() -> Vec<ProviderDef> {
    use Format::*;
    let q = Quirks::default;
    let chat = openai_chat::EFFORTS;
    vec![
        def("anthropic", "Anthropic", Anthropic, "https://api.anthropic.com/v1", key("ANTHROPIC_API_KEY"), q(), anthropic::EFFORTS),
        def(
            "openai",
            "OpenAI",
            OpenAiResponses,
            "https://api.openai.com/v1",
            key("OPENAI_API_KEY"),
            Quirks { model_filter: ModelFilter::OpenAiText, ..q() },
            openai_responses::EFFORTS,
        ),
        def(
            "chatgpt",
            "ChatGPT plan",
            OpenAiResponses,
            "https://api.openai.com/v1",
            Auth::ChatGpt,
            Quirks { chatgpt: true, model_filter: ModelFilter::ChatGptList, ..q() },
            openai_responses::EFFORTS,
        ),
        def(
            "opencode-go",
            "OpenCode Go",
            OpenAiChat,
            "https://opencode.ai/inference/go/v1",
            key("OPENCODE_API_KEY"),
            Quirks { session_header: true, model_filter: ModelFilter::TypeChat, ..q() },
            chat,
        ),
        def(
            "google",
            "Gemini",
            OpenAiChat,
            "https://generativelanguage.googleapis.com/v1beta/openai",
            key("GEMINI_API_KEY"),
            Quirks { strict: false, model_filter: ModelFilter::StripModelsPrefix, ..q() },
            openai_chat::GEMINI_EFFORTS,
        ),
        def(
            "inception",
            "Inception",
            OpenAiChat,
            "https://api.inceptionlabs.ai/v1",
            key("INCEPTION_API_KEY"),
            Quirks { model_filter: ModelFilter::ChatEndpoint, ..q() },
            openai_chat::INCEPTION_EFFORTS,
        ),
        def(
            "openrouter",
            "OpenRouter",
            OpenAiChat,
            "https://openrouter.ai/api/v1",
            key("OPENROUTER_API_KEY"),
            Quirks { nested_reasoning: true, include_usage: false, ..q() },
            chat,
        ),
        def(
            "groq",
            "Groq",
            OpenAiChat,
            "https://api.groq.com/openai/v1",
            key("GROQ_API_KEY"),
            Quirks { include_usage: false, ..q() },
            &["none", "low", "medium", "high"],
        ),
        def(
            "deepseek",
            "DeepSeek",
            OpenAiChat,
            "https://api.deepseek.com",
            key("DEEPSEEK_API_KEY"),
            Quirks { strict: false, ..q() },
            &["none", "low", "high", "max"],
        ),
        def("mistral", "Mistral", OpenAiChat, "https://api.mistral.ai/v1", key("MISTRAL_API_KEY"), Quirks { include_usage: false, ..q() }, chat),
        def(
            "cerebras",
            "Cerebras",
            OpenAiChat,
            "https://api.cerebras.ai/v1",
            key("CEREBRAS_API_KEY"),
            Quirks { include_usage: false, ..q() },
            &["none", "low", "medium", "high", "max"],
        ),
        def(
            "moonshot",
            "Moonshot AI",
            OpenAiChat,
            "https://api.moonshot.ai/v1",
            key("MOONSHOT_API_KEY"),
            Quirks { strict: false, ..q() },
            &["low", "high", "max"],
        ),
        def("ollama", "Ollama", OpenAiChat, "http://127.0.0.1:11434/v1", local(), Quirks { strict: false, ..q() }, &["low", "medium", "high"]),
        def("lmstudio", "LM Studio", OpenAiChat, "http://127.0.0.1:1234/v1", local(), Quirks { strict: false, include_usage: false, ..q() }, &[]),
    ]
}

pub fn custom_def(c: &CustomProvider) -> ProviderDef {
    let format = Format::parse(&c.format).unwrap_or(Format::OpenAiChat);
    let efforts = match format {
        Format::Anthropic => anthropic::EFFORTS,
        Format::OpenAiResponses => openai_responses::EFFORTS,
        _ => openai_chat::EFFORTS,
    };
    ProviderDef {
        id: c.id.clone(),
        name: c.name.clone(),
        format,
        base_url: c.base_url.trim().trim_end_matches('/').to_string(),
        auth: Auth::ApiKey { env: None, optional: true },
        quirks: Quirks::default(),
        efforts: strs(efforts),
        api_key_cmd: c.api_key_cmd.clone().filter(|s| !s.trim().is_empty()),
        models: c.models.clone(),
        custom: true,
    }
}

/// A provider id from a display name: lowercase letters, digits and dashes.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "custom".into() } else { s }
}

type EnvFn = dyn Fn(&str) -> Option<String> + Send + Sync;

pub struct Registry {
    defs: RwLock<Vec<ProviderDef>>,
    store: Arc<dyn SecretStore>,
    chatgpt: ChatGpt,
    script: RwLock<Option<PathBuf>>,
    env: Box<EnvFn>,
}

impl Registry {
    pub fn new(store: Arc<dyn SecretStore>, custom: &[CustomProvider], env: Box<EnvFn>) -> Self {
        let mut defs = builtins();
        for c in custom {
            if defs.iter().all(|d| d.id != c.id) {
                defs.push(custom_def(c));
            }
        }
        let chatgpt = ChatGpt::new(store.clone());
        Self { defs: RwLock::new(defs), store, chatgpt, script: RwLock::new(None), env }
    }

    /// Uses the system keyring and the process environment.
    pub fn system(custom: &[CustomProvider]) -> Self {
        Self::new(Arc::new(SystemStore::default()), custom, Box::new(keys::process_env))
    }

    pub fn store(&self) -> &Arc<dyn SecretStore> {
        &self.store
    }

    pub fn chatgpt(&self) -> &ChatGpt {
        &self.chatgpt
    }

    /// Replay a script instead of calling any provider (offline tests).
    pub fn set_script(&self, path: Option<PathBuf>) {
        *self.script.write().unwrap() = path;
    }
    pub fn script(&self) -> Option<PathBuf> {
        self.script.read().unwrap().clone()
    }

    pub fn providers(&self) -> Vec<ProviderDef> {
        self.defs.read().unwrap().clone()
    }

    pub fn get(&self, id: &str) -> Option<ProviderDef> {
        self.defs.read().unwrap().iter().find(|d| d.id == id).cloned()
    }

    pub fn custom_providers(&self) -> Vec<CustomProvider> {
        self.defs
            .read()
            .unwrap()
            .iter()
            .filter(|d| d.custom)
            .map(|d| CustomProvider {
                id: d.id.clone(),
                name: d.name.clone(),
                format: d.format.id().into(),
                base_url: d.base_url.clone(),
                api_key_cmd: d.api_key_cmd.clone(),
                models: d.models.clone(),
            })
            .collect()
    }

    /// A free id for a new custom provider named `name`.
    pub fn new_custom_id(&self, name: &str) -> String {
        let base = slug(name);
        let defs = self.defs.read().unwrap();
        let mut id = base.clone();
        let mut n = 2;
        while defs.iter().any(|d| d.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// Add or replace a custom provider. Built-in ids can't be replaced.
    pub fn set_custom(&self, c: CustomProvider) -> Result<()> {
        if c.base_url.trim().is_empty() || !(c.base_url.starts_with("http://") || c.base_url.starts_with("https://")) {
            return Err(Error::new("The base URL must start with http:// or https://"));
        }
        let mut defs = self.defs.write().unwrap();
        if defs.iter().any(|d| d.id == c.id && !d.custom) {
            return Err(Error::new(format!("{} is a built-in provider", c.id)));
        }
        let d = custom_def(&c);
        match defs.iter_mut().find(|x| x.id == c.id) {
            Some(slot) => *slot = d,
            None => defs.push(d),
        }
        Ok(())
    }

    /// Make the custom providers match `custom` (the config, which a person may have
    /// edited by hand). Saved keys are kept.
    pub fn sync_custom(&self, custom: &[CustomProvider]) {
        let mut defs = self.defs.write().unwrap();
        defs.retain(|d| !d.custom);
        for c in custom {
            if defs.iter().all(|d| d.id != c.id) {
                defs.push(custom_def(c));
            }
        }
    }

    /// Remove a custom provider and its saved key.
    pub fn remove_custom(&self, id: &str) -> Result<()> {
        let mut defs = self.defs.write().unwrap();
        let before = defs.len();
        defs.retain(|d| !(d.custom && d.id == id));
        if defs.len() == before {
            return Err(Error::new(format!("no custom provider {id}")));
        }
        drop(defs);
        self.store.delete(&keys::store_key(id))
    }

    pub fn save_key(&self, provider_id: &str, key: &str) -> Result<()> {
        self.store.set(&keys::store_key(provider_id), key.trim())
    }

    pub fn delete_key(&self, provider_id: &str) -> Result<()> {
        self.store.delete(&keys::store_key(provider_id))
    }

    /// Where the provider's key comes from, if anywhere.
    pub fn key_source(&self, def: &ProviderDef) -> Option<KeySource> {
        match &def.auth {
            Auth::ApiKey { env, .. } => keys::resolve(&*self.store, &def.id, def.api_key_cmd.as_deref(), env.as_deref(), &*self.env).map(|(_, s)| s),
            Auth::ChatGpt => None,
        }
    }

    /// Does the provider have what it needs to be used (a key, a sign-in, or nothing
    /// needed)?
    pub fn has_credentials(&self, def: &ProviderDef) -> bool {
        match &def.auth {
            Auth::ApiKey { optional: true, .. } => true,
            Auth::ApiKey { .. } => self.key_source(def).is_some(),
            Auth::ChatGpt => self.chatgpt.account().is_some(),
        }
    }

    /// Resolve credentials now (refreshing a ChatGPT token if needed).
    pub fn credential(&self, def: &ProviderDef) -> Result<Credential> {
        match &def.auth {
            Auth::ApiKey { env, optional } => match keys::resolve(&*self.store, &def.id, def.api_key_cmd.as_deref(), env.as_deref(), &*self.env) {
                Some((k, _)) => Ok(Credential::Bearer(k)),
                None if *optional => Ok(Credential::None),
                None => Err(Error::new(format!("No key for {}. Add one in settings (ctrl ,).", def.name))),
            },
            Auth::ChatGpt => self.chatgpt.access_token().map(Credential::Bearer),
        }
    }

    /// A provider ready for requests. With a script set, the scripted provider.
    pub fn provider(&self, provider_id: &str) -> Result<Arc<dyn Provider>> {
        if let Some(path) = self.script() {
            return Ok(Arc::new(Scripted::load(&path)?));
        }
        let def = self.get(provider_id).ok_or_else(|| Error::new(format!("Unknown provider {provider_id}. Pick a model in settings (ctrl ,).")))?;
        let credential = self.credential(&def)?;
        Ok(Arc::new(HttpProvider { def, credential }))
    }

    /// A provider for listing models: public lists (OpenCode Go) work without a key.
    pub fn lister(&self, def: &ProviderDef) -> Result<HttpProvider> {
        let credential = match self.credential(def) {
            Ok(c) => c,
            Err(_) if def.id == "opencode-go" => Credential::None,
            Err(e) => return Err(e),
        };
        Ok(HttpProvider { def: def.clone(), credential })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::keys::MemoryStore;

    fn reg(env: &'static [(&'static str, &'static str)]) -> Registry {
        Registry::new(Arc::new(MemoryStore::default()), &[], Box::new(move |k: &str| env.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())))
    }

    #[test]
    fn builtins_present_and_unique() {
        let ids: Vec<_> = builtins().iter().map(|d| d.id.clone()).collect();
        for want in ["anthropic", "openai", "chatgpt", "opencode-go", "google", "inception"] {
            assert!(ids.contains(&want.to_string()), "{want}");
        }
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        // unvalidated candidates stay custom-only
        for not in ["xai", "zai", "llama-cpp"] {
            assert!(!ids.contains(&not.to_string()));
        }
        let inc = builtins().into_iter().find(|d| d.id == "inception").unwrap();
        assert_eq!(inc.efforts, vec!["instant", "low", "medium", "high"]);
        assert_eq!(inc.base_url, "https://api.inceptionlabs.ai/v1");
        let oc = builtins().into_iter().find(|d| d.id == "opencode-go").unwrap();
        assert_eq!(oc.url("chat/completions"), "https://opencode.ai/inference/go/v1/chat/completions");
    }

    #[test]
    fn credentials_and_custom_crud() {
        let r = reg(&[("INCEPTION_API_KEY", "k-env")]);
        let inc = r.get("inception").unwrap();
        assert!(r.has_credentials(&inc));
        assert!(!r.has_credentials(&r.get("anthropic").unwrap()));
        assert!(r.credential(&r.get("anthropic").unwrap()).unwrap_err().0.contains("Add one in settings"));
        assert!(r.has_credentials(&r.get("ollama").unwrap()), "local servers need no key");

        let id = r.new_custom_id("My Groq!");
        assert_eq!(id, "my-groq");
        r.set_custom(CustomProvider {
            id: id.clone(),
            name: "My Groq".into(),
            format: "openai-chat".into(),
            base_url: "https://api.groq.com/openai/v1/".into(),
            api_key_cmd: None,
            models: vec![],
        })
        .unwrap();
        let d = r.get(&id).unwrap();
        assert!(d.custom && d.base_url == "https://api.groq.com/openai/v1");
        assert!(matches!(r.credential(&d).unwrap(), Credential::None), "an empty key sends no auth header");
        r.save_key(&id, " sk-1 ").unwrap();
        assert!(matches!(r.credential(&d).unwrap(), Credential::Bearer(k) if k == "sk-1"));
        assert_eq!(r.custom_providers().len(), 1);
        assert_eq!(r.new_custom_id("My Groq"), "my-groq-2");
        assert!(
            r.set_custom(CustomProvider {
                id: "openai".into(),
                name: "x".into(),
                format: "openai-chat".into(),
                base_url: "https://x".into(),
                api_key_cmd: None,
                models: vec![]
            })
            .is_err()
        );
        assert!(
            r.set_custom(CustomProvider {
                id: "bad".into(),
                name: "x".into(),
                format: "openai-chat".into(),
                base_url: "ftp://x".into(),
                api_key_cmd: None,
                models: vec![]
            })
            .is_err()
        );
        r.remove_custom(&id).unwrap();
        assert!(r.get(&id).is_none());
        assert!(r.store().get(&keys::store_key(&id)).is_none(), "its key is removed too");
    }
}
