//! Providers: three native wire formats plus a scripted provider for offline tests.

pub mod anthropic;
pub mod openai_chat;
pub mod openai_responses;
pub mod registry;
pub mod scripted;

use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::http::{self, Failure, Request};
use crate::message::{Format, Item, ToolSpec, TurnOutput};
use crate::sse::{self, Event};
use crate::{Error, Result};

pub struct TurnRequest<'a> {
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub system: &'a str,
    pub history: &'a [Item],
    pub tools: &'a [ToolSpec],
    /// A stable id for this popup's conversation (OpenCode Go's `x-opencode-session`).
    pub session_key: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub provider: String,
    pub id: String,
    /// A display name, when the provider gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Reasoning levels this model accepts, when the provider lists them per model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
}

pub enum Flow {
    Continue,
    Stop,
}

/// A per-turn stream parser for one wire format.
pub trait StreamParser {
    fn on_event(&mut self, ev: &Event, on_text: &mut dyn FnMut(&str)) -> Result<Flow>;
    fn finish(self: Box<Self>) -> Result<TurnOutput>;
}

/// How a provider authenticates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Auth {
    /// An API key (keyring → `api_key_cmd` → env var). `optional` providers (local
    /// servers, custom endpoints) work without one and then send no auth header.
    ApiKey {
        env: Option<String>,
        optional: bool,
    },
    ChatGpt,
}

/// Which models a `/models` listing keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelFilter {
    All,
    /// OpenAI API: drop embeddings, audio, image and moderation models.
    OpenAiText,
    /// ChatGPT plan: `models[]` with `visibility == "list"`.
    ChatGptList,
    /// OpenCode Go: `type == "chat"`.
    TypeChat,
    /// Inception: `supported_endpoints` contains `chat.completions`.
    ChatEndpoint,
    /// Gemini: ids come as `models/<id>`; strip the prefix.
    StripModelsPrefix,
}

/// Per-provider differences within a wire format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quirks {
    /// Send `strict: true` on function tools.
    pub strict: bool,
    /// Send `stream_options: {include_usage: true}` (Chat Completions).
    pub include_usage: bool,
    /// Send the effort as `reasoning: {effort}` instead of `reasoning_effort` (OpenRouter).
    pub nested_reasoning: bool,
    /// Send `x-opencode-session` (OpenCode Go).
    pub session_header: bool,
    /// ChatGPT plan mode for Responses (`store:false`, no rejected parameters).
    pub chatgpt: bool,
    pub model_filter: ModelFilter,
}

impl Default for Quirks {
    fn default() -> Self {
        Self { strict: true, include_usage: true, nested_reasoning: false, session_header: false, chatgpt: false, model_filter: ModelFilter::All }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderDef {
    pub id: String,
    pub name: String,
    pub format: Format,
    pub base_url: String,
    pub auth: Auth,
    pub quirks: Quirks,
    /// Reasoning levels offered in settings (besides `default`, which sends nothing).
    pub efforts: Vec<String>,
    pub api_key_cmd: Option<String>,
    /// Models to offer when `/models` isn't available (custom providers).
    pub models: Vec<String>,
    pub custom: bool,
}

impl ProviderDef {
    pub fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base_url.trim_end_matches('/'), path.trim_start_matches('/'))
    }
}

#[derive(Clone, Debug)]
pub enum Credential {
    Bearer(String),
    None,
}

pub trait Provider: Send + Sync {
    /// Stream one turn. `Ok(None)` means it was aborted.
    fn turn(&self, req: &TurnRequest, on_text: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Result<Option<TurnOutput>>;
    fn list_models(&self) -> Result<Vec<ModelInfo>>;
}

/// A provider over HTTP: a definition plus its resolved credential.
pub struct HttpProvider {
    pub def: ProviderDef,
    pub credential: Credential,
}

impl HttpProvider {
    fn auth_headers(&self) -> Vec<(String, String)> {
        match (&self.credential, self.def.format) {
            (Credential::Bearer(k), Format::Anthropic) => anthropic::headers(k),
            (Credential::Bearer(k), _) => vec![("authorization".into(), format!("Bearer {k}"))],
            (Credential::None, Format::Anthropic) => vec![("anthropic-version".into(), anthropic::API_VERSION.into())],
            (Credential::None, _) => Vec::new(),
        }
    }

    /// The request for one turn, also used by the request-body snapshot tests.
    pub fn turn_request(&self, req: &TurnRequest) -> Request {
        let (path, body) = match self.def.format {
            Format::Anthropic => ("messages", anthropic::body(req)),
            Format::OpenAiResponses => ("responses", openai_responses::body(req, &self.def.quirks)),
            Format::OpenAiChat | Format::Scripted => ("chat/completions", openai_chat::body(req, &self.def.quirks)),
        };
        let mut r = Request::post_json(self.def.url(path), &body).header("accept", "text/event-stream");
        for (k, v) in self.auth_headers() {
            r = r.header(&k, v);
        }
        if self.def.quirks.session_header {
            r = r.header("x-opencode-session", req.session_key);
        }
        r
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        match self.def.format {
            Format::Anthropic => Box::<anthropic::Parser>::default(),
            Format::OpenAiResponses => Box::new(openai_responses::Parser::new(self.def.quirks.chatgpt)),
            Format::OpenAiChat | Format::Scripted => Box::new(openai_chat::Parser::new(&self.def.name)),
        }
    }

    /// Map a failed request to the one line the user sees.
    pub fn error_line(&self, model: Option<&str>, f: &Failure) -> String {
        let name = &self.def.name;
        let code = f.error_code().unwrap_or_default();
        if self.def.quirks.chatgpt {
            if let Some(line) = openai_responses::chatgpt_error(&code) {
                return line.to_string();
            }
            if f.status == Some(401) {
                return "ChatGPT sign-in expired. Sign in again in settings.".into();
            }
        }
        if self.def.quirks.session_header {
            match f.status {
                Some(401) => return "OpenCode Go: the API key is missing or invalid (401)".into(),
                Some(403) => return "OpenCode Go: this key isn't covered by an OpenCode Go plan (403)".into(),
                _ => {}
            }
        }
        if self.def.id == "inception" && f.status == Some(402) {
            return "Inception: the account is inactive (402); check billing".into();
        }
        if f.status == Some(400)
            && let Some(m) = f.server_message()
            && m.to_lowercase().contains("effort")
        {
            let m = m.trim_end_matches('.');
            return format!("{name}: {m}. Pick another reasoning level in settings.");
        }
        if self.def.custom && f.status.is_none() {
            return format!("{name} ({}): {}", self.def.base_url, f.message);
        }
        http::error_line(name, model, f)
    }
}

impl Provider for HttpProvider {
    fn turn(&self, req: &TurnRequest, on_text: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Result<Option<TurnOutput>> {
        let request = self.turn_request(req);
        crate::debug!("POST {} model={} effort={:?}", request.url, req.model, req.effort);
        let resp = match http::send(&request, Some(cancel)) {
            Ok(r) => r,
            Err(f) if f.status.is_none() && f.message == "aborted" => return Ok(None),
            Err(f) => return Err(Error::new(self.error_line(Some(req.model), &f))),
        };
        run_stream(resp.reader(), self.parser(), on_text, cancel)
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let models = match self.def.format {
            Format::Anthropic => {
                let mut all = Vec::new();
                let mut after: Option<String> = None;
                loop {
                    let mut url = self.def.url("models?limit=1000");
                    if let Some(a) = &after {
                        url.push_str(&format!("&after_id={}", http::form_encode(a)));
                    }
                    let mut r = Request::get(url);
                    for (k, v) in self.auth_headers() {
                        r = r.header(&k, v);
                    }
                    let v = http::get_json(r).map_err(|f| Error::new(self.error_line(None, &f)))?;
                    let (page, next) = anthropic::parse_models_page(&self.def.id, &v);
                    all.extend(page);
                    match next {
                        Some(n) if all.len() < 5000 => after = Some(n),
                        _ => break,
                    }
                }
                all
            }
            _ => {
                let mut r = Request::get(self.def.url("models"));
                for (k, v) in self.auth_headers() {
                    r = r.header(&k, v);
                }
                let v = http::get_json(r).map_err(|f| Error::new(self.error_line(None, &f)))?;
                parse_models(&self.def.id, self.def.quirks.model_filter, &v)
            }
        };
        Ok(models)
    }
}

/// Drive a parser over an SSE body. `Ok(None)` = aborted.
pub fn run_stream(
    reader: impl std::io::Read,
    mut parser: Box<dyn StreamParser>,
    on_text: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> Result<Option<TurnOutput>> {
    let mut stopped = false;
    let finished = sse::read_events(reader, cancel, |ev| match parser.on_event(&ev, on_text)? {
        Flow::Continue => Ok(true),
        Flow::Stop => {
            stopped = true;
            Ok(false)
        }
    })?;
    if !finished && !stopped {
        return Ok(None);
    }
    parser.finish().map(Some)
}

/// `supported_reasoning_levels`, keeping only levels the Responses API takes (not Codex's `ultra`).
fn chatgpt_efforts(m: &serde_json::Value) -> Option<Vec<String>> {
    let levels = m["supported_reasoning_levels"].as_array()?;
    Some(levels.iter().filter_map(|l| l["effort"].as_str()).filter(|e| openai_responses::EFFORTS.contains(e)).map(str::to_string).collect())
}

/// Parse an OpenAI-style model list (`data[]`, or ChatGPT's `models[]`).
pub fn parse_models(provider: &str, filter: ModelFilter, v: &serde_json::Value) -> Vec<ModelInfo> {
    let mk = |id: &str, name: Option<&str>| ModelInfo { provider: provider.into(), id: id.into(), name: name.map(str::to_string), efforts: None };
    if filter == ModelFilter::ChatGptList {
        return v["models"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|m| m["visibility"].as_str() == Some("list"))
                    .filter_map(|m| Some(ModelInfo { efforts: chatgpt_efforts(m), ..mk(m["slug"].as_str()?, m["display_name"].as_str()) }))
                    .collect()
            })
            .unwrap_or_default();
    }
    let list = v["data"].as_array().or_else(|| v.as_array());
    let Some(list) = list else { return Vec::new() };
    list.iter()
        .filter(|m| match filter {
            ModelFilter::TypeChat => m["type"].as_str().is_none_or(|t| t == "chat"),
            ModelFilter::ChatEndpoint => m["supported_endpoints"].as_array().is_none_or(|e| e.iter().any(|x| x.as_str() == Some("chat.completions"))),
            ModelFilter::OpenAiText => {
                let id = m["id"].as_str().unwrap_or("");
                ![
                    "embedding",
                    "tts",
                    "whisper",
                    "dall-e",
                    "image",
                    "audio",
                    "realtime",
                    "moderation",
                    "transcribe",
                    "search",
                    "sora",
                    "davinci",
                    "babbage",
                ]
                .iter()
                .any(|k| id.contains(k))
            }
            _ => true,
        })
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            let id = if filter == ModelFilter::StripModelsPrefix { id.strip_prefix("models/").unwrap_or(id) } else { id };
            let name = m["name"].as_str().or(m["display_name"].as_str()).filter(|n| *n != id);
            Some(mk(id, name))
        })
        .collect()
}

#[cfg(test)]
mod tests;
