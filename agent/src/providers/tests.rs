//! Wire-format tests: recorded fixture streams, request-body snapshots, replay, model
//! lists, and the session loop against a local mock HTTP server.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::registry::{CustomProvider, Registry, builtins};
use super::*;
use crate::auth::keys::MemoryStore;
use crate::message::{AssistantTurn, Item, Stop, ToolResult};
use crate::testutil::{MockServer, Reply};
use crate::{AgentEvent, AskRequest, DoneReason, ModelRef, Selection};

/// A reader that hands out at most `n` bytes per read, to split events mid-token.
struct Trickle<'a>(&'a [u8], usize);
impl Read for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.len().min(self.1).min(buf.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

fn fixture(path: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn parser_for(format: Format) -> Box<dyn StreamParser> {
    match format {
        Format::Anthropic => Box::<anthropic::Parser>::default(),
        Format::OpenAiResponses => Box::new(openai_responses::Parser::new(true)),
        _ => Box::new(openai_chat::Parser::new("Test")),
    }
}

/// Parse a fixture with 7-byte reads; returns (streamed text, result).
fn parse(format: Format, path: &str) -> (String, crate::Result<TurnOutput>) {
    let data = fixture(path);
    let mut text = String::new();
    let r = run_stream(Trickle(data.as_bytes(), 7), parser_for(format), &mut |t| text.push_str(t), &AtomicBool::new(false));
    (text, r.map(|o| o.expect("not aborted")))
}

fn calls(o: &TurnOutput) -> Vec<(String, String, Value)> {
    o.turn.tool_calls.iter().map(|c| (c.id.clone(), c.name.clone(), c.args().unwrap())).collect()
}

// ---------------------------------------------------------------- fixtures

#[test]
fn text_only_every_format() {
    for (f, p, want) in [
        (Format::Anthropic, "anthropic/text.sse", "`args[2]` moves the String out."),
        (Format::OpenAiResponses, "responses/text.sse", "`args[2]` moves it."),
        (Format::OpenAiChat, "chat/text.sse", "`args[2]` moves it."),
    ] {
        let (text, out) = parse(f, p);
        let out = out.unwrap();
        assert_eq!(text, want, "{p}");
        assert_eq!(out.turn.text, want);
        assert_eq!(out.stop, Stop::EndTurn, "{p}");
        assert!(out.turn.tool_calls.is_empty());
    }
}

#[test]
fn one_tool_call_every_format() {
    for (f, p) in [
        (Format::Anthropic, "anthropic/tool_call.sse"),
        (Format::OpenAiResponses, "responses/tool_call.sse"),
        (Format::OpenAiChat, "chat/tool_call.sse"),
    ] {
        let out = parse(f, p).1.unwrap();
        assert_eq!(out.stop, Stop::ToolUse, "{p}");
        let c = calls(&out);
        assert_eq!(c.len(), 1, "{p}");
        assert_eq!(c[0].1, "read_file");
        assert_eq!(c[0].2, json!({"path": "src/main.rs", "offset": null, "limit": null}), "{p}");
    }
}

#[test]
fn two_parallel_tool_calls_every_format() {
    for (f, p) in [
        (Format::Anthropic, "anthropic/parallel_tools.sse"),
        (Format::OpenAiResponses, "responses/parallel_tools.sse"),
        (Format::OpenAiChat, "chat/parallel_tools.sse"),
    ] {
        let out = parse(f, p).1.unwrap();
        let c = calls(&out);
        assert_eq!(c.len(), 2, "{p}");
        assert_ne!(c[0].0, c[1].0, "distinct ids");
        assert_eq!(c[0].1, "read_file");
        assert_eq!(c[0].2["path"], "a.rs");
    }
}

#[test]
fn argument_deltas_split_mid_token() {
    for (f, p) in [
        (Format::Anthropic, "anthropic/split_args.sse"),
        (Format::OpenAiResponses, "responses/split_args.sse"),
        (Format::OpenAiChat, "chat/split_args.sse"),
    ] {
        let (text, out) = parse(f, p);
        let out = out.unwrap();
        assert_eq!(text, "Clone it.");
        let c = calls(&out);
        assert_eq!(c[0].1, "propose_replacement", "{p}");
        assert_eq!(c[0].2, json!({"text": "args[2].clone()"}), "{p}");
    }
}

#[test]
fn refusal_truncation_failure_and_errors() {
    let out = parse(Format::Anthropic, "anthropic/refusal.sse").1.unwrap();
    assert_eq!(out.stop, Stop::Refusal("cyber".into()));
    assert_eq!(parse(Format::Anthropic, "anthropic/max_tokens.sse").1.unwrap().stop, Stop::MaxTokens);
    assert!(parse(Format::Anthropic, "anthropic/error.sse").1.unwrap_err().0.contains("overloaded"));

    let e = parse(Format::OpenAiResponses, "responses/failed.sse").1.unwrap_err();
    assert_eq!(e.0, "ChatGPT plan limit reached. It resets later; you can pick another model in settings.");
    assert_eq!(parse(Format::OpenAiResponses, "responses/incomplete.sse").1.unwrap().stop, Stop::MaxTokens);
    assert!(matches!(parse(Format::OpenAiResponses, "responses/refusal.sse").1.unwrap().stop, Stop::Refusal(_)));
    assert!(parse(Format::OpenAiResponses, "responses/error.sse").1.unwrap_err().0.contains("The server had an error"));
    assert!(parse(Format::OpenAiResponses, "responses/cut.sse").1.unwrap_err().0.contains("cut off"), "success only on response.completed");

    assert!(matches!(parse(Format::OpenAiChat, "chat/refusal.sse").1.unwrap().stop, Stop::Refusal(_)));
    assert_eq!(parse(Format::OpenAiChat, "chat/length.sse").1.unwrap().stop, Stop::MaxTokens);
    assert!(matches!(parse(Format::OpenAiChat, "chat/content_filter.sse").1.unwrap().stop, Stop::Refusal(_)));
    assert_eq!(parse(Format::OpenAiChat, "chat/error.sse").1.unwrap_err().0, "Test: Engine overloaded");
    assert!(parse(Format::OpenAiChat, "chat/cut.sse").1.unwrap_err().0.contains("cut off"));
}

#[test]
fn recorded_live_inception_stream() {
    // Recorded from mercury-3: two parallel calls, continuation chunks carry `null` id and name.
    let out = parse(Format::OpenAiChat, "chat/inception_live_tool.sse").1.unwrap();
    assert_eq!(out.stop, Stop::ToolUse);
    let calls = &out.turn.tool_calls;
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].id.as_str(), calls[0].name.as_str()), ("call_bc2453d55859cfae", "read_file"));
    assert_eq!(calls[0].args().unwrap()["path"], "src/main.rs");
    assert_eq!(calls[1].args().unwrap()["path"], "src/lib.rs");
}

// ---------------------------------------------------------------- request bodies

fn tools() -> Vec<crate::message::ToolSpec> {
    crate::tools::specs(true, true)
}

fn req<'a>(history: &'a [Item], tools: &'a [crate::message::ToolSpec], effort: Option<&'a str>) -> TurnRequest<'a> {
    TurnRequest { model: "m-1", effort, system: crate::prompt::SYSTEM, history, tools, session_key: "kishi-sess" }
}

fn provider(id: &str) -> HttpProvider {
    let def = builtins().into_iter().find(|d| d.id == id).unwrap();
    HttpProvider { def, credential: Credential::Bearer("k".into()) }
}

fn body_of(p: &HttpProvider, r: &TurnRequest) -> (crate::http::Request, Value) {
    let h = p.turn_request(r);
    let v: Value = serde_json::from_slice(h.body.as_ref().unwrap()).unwrap();
    (h, v)
}

fn header<'a>(r: &'a crate::http::Request, name: &str) -> Option<&'a str> {
    r.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

#[test]
fn anthropic_body() {
    let hist = vec![Item::User("hi".into())];
    let t = tools();
    let (h, b) = body_of(&provider("anthropic"), &req(&hist, &t, Some("high")));
    assert_eq!(h.url, "https://api.anthropic.com/v1/messages");
    assert_eq!(header(&h, "anthropic-version"), Some("2026-10-21"));
    assert_eq!(header(&h, "x-api-key"), Some("k"));
    assert!(header(&h, "authorization").is_none());
    for forbidden in ["thinking", "temperature", "top_p", "top_k", "tool_choice"] {
        assert!(b.get(forbidden).is_none(), "{forbidden}");
    }
    assert_eq!(b["system"][0]["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(b["system"][0]["text"], crate::prompt::SYSTEM);
    assert_eq!(b["output_config"], json!({"effort": "high"}));
    assert_eq!(b["stream"], true);
    assert!(b["tools"].as_array().unwrap().iter().all(|t| t["strict"] == true && t["input_schema"]["additionalProperties"] == false));
    let (_, b) = body_of(&provider("anthropic"), &req(&hist, &t, None));
    assert!(b.get("output_config").is_none(), "default effort sends nothing");
}

#[test]
fn chatgpt_and_openai_bodies() {
    let hist = vec![Item::User("hi".into())];
    let t = tools();
    let (h, b) = body_of(&provider("chatgpt"), &req(&hist, &t, Some("low")));
    assert_eq!(h.url, "https://api.openai.com/v1/responses");
    assert!(!h.url.contains("chatgpt.com"));
    assert_eq!(header(&h, "authorization"), Some("Bearer k"));
    assert_eq!(b["store"], false);
    assert_eq!(b["stream"], true);
    assert_eq!(b["instructions"], crate::prompt::SYSTEM);
    for rejected in [
        "background",
        "conversation",
        "max_output_tokens",
        "max_tool_calls",
        "metadata",
        "moderation",
        "multi_agent",
        "prompt",
        "prompt_cache_retention",
        "safety_identifier",
        "temperature",
        "top_logprobs",
        "top_p",
        "truncation",
        "user",
        "previous_response_id",
    ] {
        assert!(b.get(rejected).is_none(), "{rejected}");
    }
    assert!(b["input"].as_array().unwrap().iter().all(|i| i["role"] != "system"), "no system message items");
    assert_eq!(b["reasoning"], json!({"effort": "low"}));
    assert!(b["tools"].as_array().unwrap().iter().all(|t| t["type"] == "function" && t["strict"] == true));
    let (h, _) = body_of(&provider("openai"), &req(&hist, &t, None));
    assert_eq!(h.url, "https://api.openai.com/v1/responses");
}

#[test]
fn chat_bodies_and_quirks() {
    let hist = vec![Item::User("hi".into())];
    let t = tools();
    // OpenCode Go: session header, documented base
    let (h, b) = body_of(&provider("opencode-go"), &req(&hist, &t, None));
    assert_eq!(h.url, "https://opencode.ai/inference/go/v1/chat/completions");
    assert_eq!(header(&h, "x-opencode-session"), Some("kishi-sess"));
    assert_eq!(b["stream_options"], json!({"include_usage": true}));
    assert_eq!(b["messages"][0]["role"], "system");
    // Inception: its own efforts, never diffusing, no parallel_tool_calls
    let (h, b) = body_of(&provider("inception"), &req(&hist, &t, Some("instant")));
    assert_eq!(h.url, "https://api.inceptionlabs.ai/v1/chat/completions");
    assert!(header(&h, "x-opencode-session").is_none());
    assert_eq!(b["reasoning_effort"], "instant");
    for forbidden in ["diffusing", "parallel_tool_calls", "temperature", "top_p", "max_tokens", "max_completion_tokens", "seed"] {
        assert!(b.get(forbidden).is_none(), "{forbidden}");
    }
    assert!(b["tools"].as_array().unwrap().iter().all(|t| t["function"]["strict"] == true));
    // Gemini: documented base, no strict
    let (h, b) = body_of(&provider("google"), &req(&hist, &t, Some("low")));
    assert_eq!(h.url, "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions");
    assert!(b["tools"][0]["function"].get("strict").is_none());
    // OpenRouter: nested reasoning
    let (_, b) = body_of(&provider("openrouter"), &req(&hist, &t, Some("high")));
    assert_eq!(b["reasoning"], json!({"effort": "high"}));
    assert!(b.get("reasoning_effort").is_none());
    // DeepSeek: no strict
    let (_, b) = body_of(&provider("deepseek"), &req(&hist, &t, None));
    assert!(b["tools"][0]["function"].get("strict").is_none());
    // A custom endpoint with no key: no auth header
    let def = registry::custom_def(&CustomProvider {
        id: "local".into(),
        name: "Local".into(),
        format: "openai-chat".into(),
        base_url: "http://127.0.0.1:9/v1".into(),
        api_key_cmd: None,
        models: vec![],
    });
    let p = HttpProvider { def, credential: Credential::None };
    let (h, _) = body_of(&p, &req(&hist, &t, None));
    assert!(header(&h, "authorization").is_none());
    assert_eq!(h.url, "http://127.0.0.1:9/v1/chat/completions");
}

// ---------------------------------------------------------------- replay

#[test]
fn anthropic_thinking_replayed_unchanged() {
    let out = parse(Format::Anthropic, "anthropic/tool_call.sse").1.unwrap();
    let hist = vec![
        Item::User("explain".into()),
        Item::Assistant(out.turn),
        Item::ToolResults(vec![ToolResult { call_id: "toolu_1".into(), content: "1  fn main".into(), is_error: false }]),
    ];
    let t = tools();
    let (_, b) = body_of(&provider("anthropic"), &req(&hist, &t, None));
    let blocks = &b["messages"][1]["content"];
    assert_eq!(blocks[0]["type"], "thinking");
    assert_eq!(blocks[0]["thinking"], "The learner moved out of a Vec \u{2014} \"quotes\" & unicode \u{e9}.");
    assert_eq!(blocks[0]["signature"], "EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiMOYds+/abc==");
    assert_eq!(blocks[1], json!({"type": "text", "text": "Let me look."}));
    assert_eq!(blocks[2]["type"], "tool_use");
    assert_eq!(blocks[2]["input"]["path"], "src/main.rs");
    // all tool results in one user message
    assert_eq!(b["messages"][2]["role"], "user");
    assert_eq!(b["messages"][2]["content"][0]["type"], "tool_result");
    assert_eq!(b["messages"][2]["content"][0]["tool_use_id"], "toolu_1");
}

#[test]
fn responses_items_replayed_byte_for_byte() {
    let data = fixture("responses/tool_call.sse");
    let out = parse(Format::OpenAiResponses, "responses/tool_call.sse").1.unwrap();
    let hist = vec![
        Item::User("explain".into()),
        Item::Assistant(out.turn),
        Item::ToolResults(vec![ToolResult { call_id: "call_1".into(), content: "x".into(), is_error: false }]),
    ];
    let t = tools();
    let h = provider("chatgpt").turn_request(&req(&hist, &t, None));
    let body = String::from_utf8(h.body.unwrap()).unwrap();
    // Every output item as received appears in the next request unchanged.
    for line in data.lines().filter(|l| l.starts_with("data:") && l.contains("response.output_item.done")) {
        let v: Value = serde_json::from_str(line.trim_start_matches("data: ")).unwrap();
        let raw = v["item"].to_string();
        assert!(body.contains(&raw), "missing {raw}");
    }
    assert!(body.contains(r#""encrypted_content":"gAAAAABo-ENCRYPTED+/==""#));
    assert!(body.contains(r#""phase":"commentary""#), "phase preserved");
    let b: Value = serde_json::from_str(&body).unwrap();
    let last = b["input"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last, json!({"type": "function_call_output", "call_id": "call_1", "output": "x"}));
}

// ---------------------------------------------------------------- model lists

#[test]
fn model_list_filters() {
    let oc = json!({"object": "list", "data": [{"id": "glm-5.3", "type": "chat"}, {"id": "embed-1", "type": "embedding"}, {"id": "d", "type": "decision"}]});
    assert_eq!(parse_models("opencode-go", ModelFilter::TypeChat, &oc).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["glm-5.3"]);
    let inc = json!({"data": [{"id": "mercury-3", "name": "Inception: Mercury 3", "supported_endpoints": ["chat.completions"]},
        {"id": "mercury-edit-2", "supported_endpoints": ["fim.completions", "edit.completions"]}]});
    let m = parse_models("inception", ModelFilter::ChatEndpoint, &inc);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].name.as_deref(), Some("Inception: Mercury 3"));
    let gpt =
        json!({"models": [{"slug": "gpt-6.1-sol", "display_name": "GPT-6.1 Sol", "visibility": "list"}, {"slug": "hidden", "visibility": "hide"}]});
    let m = parse_models("chatgpt", ModelFilter::ChatGptList, &gpt);
    assert_eq!((m.len(), m[0].id.as_str(), m[0].name.as_deref()), (1, "gpt-6.1-sol", Some("GPT-6.1 Sol")));
    assert_eq!(m[0].efforts, None);
    let levels = json!({"models": [{"slug": "gpt-6-luna", "visibility": "list", "supported_reasoning_levels":
        [{"effort": "low"}, {"effort": "max"}, {"effort": "ultra", "description": "Maximum reasoning with automatic task delegation"}]}]});
    let m = parse_models("chatgpt", ModelFilter::ChatGptList, &levels);
    assert_eq!(m[0].efforts.as_deref(), Some(&["low".to_string(), "max".to_string()][..]), "ultra is Codex's, not an API level");
    let g = json!({"data": [{"id": "models/gemini-4-argon"}]});
    assert_eq!(parse_models("google", ModelFilter::StripModelsPrefix, &g)[0].id, "gemini-4-argon");
    let oa = json!({"data": [{"id": "gpt-6"}, {"id": "text-embedding-3-small"}, {"id": "tts-1"}]});
    assert_eq!(parse_models("openai", ModelFilter::OpenAiText, &oa).len(), 1);
}

#[test]
fn anthropic_models_paginate() {
    let server = MockServer::start(|r, _| {
        assert_eq!(r.header("x-api-key"), Some("k"));
        if r.path.contains("after_id=m2") {
            Reply::json(200, r#"{"data":[{"id":"m3","display_name":"M3"}],"has_more":false,"last_id":"m3"}"#)
        } else {
            Reply::json(200, r#"{"data":[{"id":"m1"},{"id":"m2"}],"has_more":true,"last_id":"m2"}"#)
        }
    });
    let mut def = builtins().into_iter().find(|d| d.id == "anthropic").unwrap();
    def.base_url = format!("{}/v1", server.base);
    let p = HttpProvider { def, credential: Credential::Bearer("k".into()) };
    let ids: Vec<_> = p.list_models().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, vec!["m1", "m2", "m3"]);
}

// ---------------------------------------------------------------- session loop over HTTP

fn chat_sse(text: &str, tool: Option<(&str, &str)>) -> String {
    let mut s = String::new();
    for piece in text.as_bytes().chunks(5) {
        let t = String::from_utf8_lossy(piece);
        s.push_str(&format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": {"content": t}, "finish_reason": null}]})));
    }
    if let Some((name, args)) = tool {
        s.push_str(&format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "id": "c1", "type": "function", "function": {"name": name, "arguments": args}}]}, "finish_reason": null}]})));
        s.push_str(&format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]})));
    } else {
        s.push_str(&format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})));
    }
    s.push_str("data: [DONE]\n\n");
    s
}

fn setup(server: &MockServer) -> Arc<Registry> {
    unsafe { std::env::set_var("KISHI_HTTP_BACKOFF_MS", "5") };
    let reg = Registry::new(Arc::new(MemoryStore::default()), &[], Box::new(|_| None));
    reg.set_custom(CustomProvider {
        id: "mock".into(),
        name: "Mock".into(),
        format: "openai-chat".into(),
        base_url: format!("{}/v1", server.base),
        api_key_cmd: None,
        models: vec![],
    })
    .unwrap();
    reg.save_key("mock", "sk-test").unwrap();
    Arc::new(reg)
}

fn ask(question: &str) -> AskRequest {
    AskRequest {
        model: ModelRef::parse("mock/m1").unwrap(),
        effort: None,
        selection: Some(Selection { text: "let task = args[2];".into(), app_class: "dev.zed.Zed".into(), window_title: "todo — main.rs".into() }),
        project: None,
        question: question.into(),
    }
}

fn run(session: &mut crate::session::Session, r: AskRequest, cancel: &AtomicBool) -> Vec<AgentEvent> {
    let events = Mutex::new(Vec::new());
    session.ask(r, cancel, &|e| events.lock().unwrap().push(e));
    events.into_inner().unwrap()
}

fn text_of(ev: &[AgentEvent]) -> String {
    ev.iter().filter_map(|e| if let AgentEvent::Delta { text, .. } = e { Some(text.as_str()) } else { None }).collect()
}

#[test]
fn session_explain_then_fix_with_follow_up() {
    let server = MockServer::start(|r, n| {
        assert_eq!(r.header("authorization"), Some("Bearer sk-test"));
        assert_eq!(r.header("user-agent"), Some(&*crate::http::user_agent()));
        match n {
            0 => Reply::sse(&chat_sse("`args[2]` moves the String out of the Vec.", None)),
            _ => Reply::sse(&chat_sse("Clone it.", Some(("propose_replacement", r#"{"text":"let task = args[2].clone();"}"#)))),
        }
    });
    let reg = setup(&server);
    let mut s = crate::session::Session::new(1, reg);
    let ev = run(&mut s, ask(""), &AtomicBool::new(false));
    assert_eq!(text_of(&ev), "`args[2]` moves the String out of the Vec.");
    assert_eq!(ev.last(), Some(&AgentEvent::Done { session: 1, reason: DoneReason::Completed }));
    assert!(!ev.iter().any(|e| matches!(e, AgentEvent::Replacement { .. })));
    assert_eq!(server.requests()[0].method, "POST");
    assert_eq!(server.requests()[0].path, "/v1/chat/completions");
    let first = server.requests()[0].json();
    assert!(first["messages"][1]["content"].as_str().unwrap().ends_with("Explain this."));
    assert!(first["tools"].as_array().unwrap().iter().all(|t| t["function"]["name"] == "propose_replacement"), "no project → no file tools");

    let ev = run(&mut s, ask("how do I fix this?"), &AtomicBool::new(false));
    assert!(ev.contains(&AgentEvent::Replacement { session: 1, text: "let task = args[2].clone();".into() }));
    assert_eq!(ev.last(), Some(&AgentEvent::Done { session: 1, reason: DoneReason::Completed }));
    assert_eq!(server.requests().len(), 2, "a replacement after text needs no extra turn");
    let second = server.requests()[1].json();
    let msgs = second["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 4, "system, first question, first answer, follow-up");
    assert_eq!(msgs[3]["content"], "how do I fix this?");
}

#[test]
fn session_tool_loop_reads_the_project() {
    let dir = crate::tools::tempdir::Dir::new("session");
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/main.rs"), "fn main() {\n    let task = args[2];\n}\n").unwrap();
    let server = MockServer::start(|_, n| match n {
        0 => Reply::sse(&chat_sse("", Some(("read_file", r#"{"path":"src/main.rs","offset":null,"limit":null}"#)))),
        _ => Reply::sse(&chat_sse("On src/main.rs:2 you move it.", None)),
    });
    let reg = setup(&server);
    let mut s = crate::session::Session::new(2, reg);
    let mut r = ask("");
    r.project = Some(crate::ProjectContext { root: dir.path().into(), file: None, line: None, how: crate::ProjectHow::Process });
    let ev = run(&mut s, r, &AtomicBool::new(false));
    assert_eq!(ev.last(), Some(&AgentEvent::Done { session: 2, reason: DoneReason::Completed }));
    let second = server.requests()[1].json();
    let tool_msg = second["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap().clone();
    assert!(tool_msg["content"].as_str().unwrap().contains("    2      let task = args[2];"));
    assert_eq!(server.requests()[0].json()["tools"].as_array().unwrap().len(), 4);
}

#[test]
fn session_abort_mid_stream() {
    let chunks: Vec<String> = (0..40)
        .map(|i| format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": {"content": format!("w{i} ")}, "finish_reason": null}]})))
        .collect();
    let server = MockServer::start(move |_, _| Reply::sse_slow(chunks.clone(), Duration::from_millis(30)));
    let reg = setup(&server);
    let mut s = crate::session::Session::new(3, reg);
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let events = Mutex::new(Vec::new());
    s.ask(ask(""), &cancel, &|e| {
        if matches!(e, AgentEvent::Delta { .. }) && events.lock().unwrap().len() == 3 {
            c2.store(true, Ordering::SeqCst);
        }
        events.lock().unwrap().push(e);
    });
    let ev = events.into_inner().unwrap();
    assert_eq!(ev.last(), Some(&AgentEvent::Done { session: 3, reason: DoneReason::Aborted }));
    assert!(ev.len() < 10, "stopped early: {} events", ev.len());
    assert!(matches!(s.history().last(), Some(Item::Assistant(AssistantTurn { .. }))), "the partial answer stays in history");
}

#[test]
fn session_retries_429_then_succeeds() {
    let server = MockServer::start(|_, n| match n {
        0 => Reply::json(429, r#"{"error":{"message":"slow down"}}"#).header("retry-after", "0"),
        _ => Reply::sse(&chat_sse("ok", None)),
    });
    let reg = setup(&server);
    let mut s = crate::session::Session::new(4, reg);
    let ev = run(&mut s, ask(""), &AtomicBool::new(false));
    assert_eq!(text_of(&ev), "ok");
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn session_400_is_one_error_line_and_history_stays_valid() {
    let server = MockServer::start(|_, n| match n {
        0 => Reply::json(400, r#"{"error":{"message":"Invalid model m1","type":"invalid_request_error"}}"#),
        _ => Reply::sse(&chat_sse("fine", None)),
    });
    let reg = setup(&server);
    let mut s = crate::session::Session::new(5, reg);
    let ev = run(&mut s, ask(""), &AtomicBool::new(false));
    assert_eq!(ev, vec![AgentEvent::Error { session: 5, message: "Mock: Invalid model m1 (400)".into() }]);
    assert!(s.history().is_empty(), "the failed exchange is dropped");
    let ev = run(&mut s, ask(""), &AtomicBool::new(false));
    assert_eq!(text_of(&ev), "fine");
}

#[test]
fn agent_front_runs_sessions_on_threads() {
    let server = MockServer::start(|_, _| Reply::sse(&chat_sse("hello", None)));
    let reg = setup(&server);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let agent = crate::Agent::new(reg, Arc::new(move |e| tx.lock().unwrap().send(e).unwrap()));
    agent.send(crate::AgentCommand::Ask { session: 9, request: Box::new(ask("")) });
    let mut got = Vec::new();
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(5)) {
        let done = matches!(e, AgentEvent::Done { .. });
        got.push(e);
        if done {
            break;
        }
    }
    assert_eq!(text_of(&got), "hello");
    agent.send(crate::AgentCommand::Close { session: 9 });
}

#[test]
fn scripted_provider_replays_turns() {
    let dir = crate::tools::tempdir::Dir::new("script");
    let path = dir.path().join("s.json");
    std::fs::write(
        &path,
        r#"{"turns":[{"text":"explained"},{"text":"fixed","tool_calls":[{"name":"propose_replacement","arguments":{"text":"x.clone()"}}]}]}"#,
    )
    .unwrap();
    let reg = Registry::new(Arc::new(MemoryStore::default()), &[], Box::new(|_| None));
    reg.set_script(Some(path));
    let mut s = crate::session::Session::new(6, Arc::new(reg));
    let ev = run(&mut s, ask(""), &AtomicBool::new(false));
    assert_eq!(text_of(&ev), "explained");
    let ev = run(&mut s, ask("fix?"), &AtomicBool::new(false));
    assert_eq!(text_of(&ev), "fixed");
    assert!(ev.contains(&AgentEvent::Replacement { session: 6, text: "x.clone()".into() }));
}
