//! Headless commands for scripting, tests and troubleshooting: `ask`, `models`,
//! `login chatgpt`, `logout chatgpt`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use kishi_agent::{Agent, AgentCommand, AgentEvent, AskRequest, DoneReason, ModelRef, ProjectContext, ProjectHow, Registry, Selection, models};

use crate::config::Config;

/// The registry with the user's custom providers, and the scripted provider when
/// `KISHI_SCRIPT` (or `--script`) is set.
pub fn registry(config: &Config, script: Option<PathBuf>) -> Arc<Registry> {
    let reg = Registry::system(&config.providers);
    let script = script.or_else(|| std::env::var_os("KISHI_SCRIPT").map(PathBuf::from));
    reg.set_script(script);
    Arc::new(reg)
}

pub fn done_label(r: DoneReason) -> &'static str {
    match r {
        DoneReason::Completed => "completed",
        DoneReason::Aborted => "aborted",
        DoneReason::MaxTurns => "max-turns",
        DoneReason::Refused => "refused",
        DoneReason::Truncated => "truncated",
    }
}

struct AskArgs {
    selection: Option<String>,
    root: Option<PathBuf>,
    recent: bool,
    model: Option<String>,
    effort: Option<String>,
    script: Option<PathBuf>,
    question: String,
}

const ASK_USAGE: &str =
    "usage: kishi ask [--selection TEXT] [--root DIR | --recent DIR] [--model PROVIDER/MODEL] [--effort LEVEL] [--script FILE] [QUESTION]";

fn parse_ask(args: &[String]) -> Result<AskArgs> {
    let mut a = AskArgs { selection: None, root: None, recent: false, model: None, effort: None, script: None, question: String::new() };
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| anyhow::anyhow!("{name} needs a value"));
        match arg.as_str() {
            "--selection" => a.selection = Some(value("--selection")?),
            "--root" => a.root = Some(PathBuf::from(value("--root")?)),
            "--recent" => {
                a.root = Some(PathBuf::from(value("--recent")?));
                a.recent = true;
            }
            "--model" => a.model = Some(value("--model")?),
            "--effort" => a.effort = Some(value("--effort")?),
            "--script" => a.script = Some(PathBuf::from(value("--script")?)),
            "--" => rest.extend(it.by_ref().cloned()),
            "-h" | "--help" => bail!("{ASK_USAGE}"),
            flag if flag.starts_with("--") => bail!("unknown option {flag}\n{ASK_USAGE}"),
            _ => rest.push(arg.clone()),
        }
    }
    a.question = rest.join(" ");
    Ok(a)
}

/// `kishi ask [--selection T] [--root DIR | --recent DIR] [--model P/M] [--effort E] [--script F] QUESTION`
///
/// `--recent` attaches the folder as a project the learner worked in a few minutes ago.
///
/// Prints the answer as it streams, then `[replacement] …` and `[done <reason>]` lines.
/// An empty question means "explain".
pub fn ask(args: &[String]) -> Result<()> {
    let a = parse_ask(args)?;
    let config = Config::load();
    let script = a.script.clone();
    let reg = registry(&config, script);
    let model_str = a.model.clone().or(config.model.clone()).or_else(|| reg.script().map(|_| "scripted/script".into()));
    let Some(model_str) = model_str else {
        bail!("no model chosen: pick one in settings (ctrl ,) or pass --model provider/model");
    };
    let model = ModelRef::parse(&model_str).ok_or_else(|| anyhow::anyhow!("--model must look like provider/model"))?;
    let saved = if a.model.is_some() { None } else { config.effort.clone() }
        .filter(|e| models::model_efforts(&models::load_cache(), &model.provider, &model.model).is_none_or(|levels| levels.contains(e)));
    let effort = a.effort.clone().or(saved).filter(|e| e != "default");
    let project = match &a.root {
        Some(r) => Some(ProjectContext {
            root: r.canonicalize()?,
            file: None,
            line: None,
            how: if a.recent { ProjectHow::Recent } else { ProjectHow::Explicit },
        }),
        None => None,
    };
    let selection = a.selection.map(|text| Selection { text, app_class: String::new(), window_title: String::new() });
    crate::debug!("ask: model={model} effort={effort:?}");

    let (tx, rx) = std::sync::mpsc::channel::<AgentEvent>();
    let tx = Mutex::new(tx);
    let agent = Agent::new(
        reg,
        Arc::new(move |e| {
            let _ = tx.lock().unwrap().send(e);
        }),
    );
    agent.send(AgentCommand::Ask { session: 1, request: Box::new(AskRequest { model, effort, selection, project, question: a.question }) });
    let mut out = std::io::stdout();
    let mut ended_with_newline = true;
    let mut replacement = None;
    for event in rx {
        match event {
            AgentEvent::Delta { text, .. } => {
                ended_with_newline = text.ends_with('\n');
                print!("{text}");
                out.flush()?;
            }
            AgentEvent::Replacement { text, .. } => replacement = Some(text),
            AgentEvent::Done { reason, .. } => {
                if !ended_with_newline {
                    println!();
                }
                if let Some(r) = replacement.take() {
                    println!("[replacement] {r}");
                }
                println!("[done {}]", done_label(reason));
                agent.send(AgentCommand::Close { session: 1 });
                return Ok(());
            }
            AgentEvent::Error { message, .. } => {
                if !ended_with_newline {
                    println!();
                }
                agent.send(AgentCommand::Close { session: 1 });
                bail!("{message}");
            }
        }
    }
    Ok(())
}

/// `kishi models [PROVIDER]`
pub fn models(args: &[String]) -> Result<()> {
    let config = Config::load();
    let reg = registry(&config, None);
    reg.set_script(None);
    let only = args.first().map(String::as_str);
    if let Some(id) = only
        && reg.get(id).is_none()
    {
        bail!("unknown provider {id}");
    }
    let lists = models::list_all(&reg, only);
    if lists.is_empty() {
        println!("No provider has credentials yet. Add a key or sign in from settings (ctrl ,).");
    }
    for p in lists {
        match &p.error {
            Some(e) if !p.models.is_empty() => println!("# {} ({}): {e}; showing the cached list", p.name, p.provider),
            Some(e) => println!("# {} ({}): {e}", p.name, p.provider),
            None => println!("# {} ({}): {} models", p.name, p.provider, p.models.len()),
        }
        for m in &p.models {
            match &m.name {
                Some(n) => println!("{}/{}  {n}", m.provider, m.id),
                None => println!("{}/{}", m.provider, m.id),
            }
        }
    }
    Ok(())
}

pub fn open_url(url: &str) -> kishi_agent::Result<()> {
    std::process::Command::new("xdg-open")
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| kishi_agent::Error::new(format!("couldn't open the browser: {e}")))
}

/// `kishi login chatgpt`
pub fn login(args: &[String]) -> Result<()> {
    if args.first().map(String::as_str) != Some("chatgpt") {
        bail!("usage: kishi login chatgpt");
    }
    let reg = registry(&Config::load(), None);
    let open = |url: &str| {
        println!("If the browser doesn't open, visit:\n{url}");
        open_url(url)
    };
    let account = reg.chatgpt().login(&open, &|line| println!("{line}"), &AtomicBool::new(false))?;
    println!("Signed in to ChatGPT{}.", account.email.map(|e| format!(" as {e}")).unwrap_or_default());
    Ok(())
}

/// `kishi logout chatgpt`
pub fn logout(args: &[String]) -> Result<()> {
    if args.first().map(String::as_str) != Some("chatgpt") {
        bail!("usage: kishi logout chatgpt");
    }
    let reg = registry(&Config::load(), None);
    match reg.chatgpt().logout()? {
        Some(note) => println!("{note}"),
        None => println!("Signed out of ChatGPT."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_arguments() {
        let args: Vec<String> =
            ["--selection", "args[2]", "--model", "inception/mercury-3", "how", "do", "I", "fix", "this?"].iter().map(|s| s.to_string()).collect();
        let a = parse_ask(&args).unwrap();
        assert_eq!(a.selection.as_deref(), Some("args[2]"));
        assert_eq!(a.model.as_deref(), Some("inception/mercury-3"));
        assert_eq!(a.question, "how do I fix this?");
        let a = parse_ask(&["--selection".into(), "x".into(), "".into()]).unwrap();
        assert_eq!(a.question, "", "an empty question means explain");
        assert!(parse_ask(&["--model".into()]).is_err());
    }
}
