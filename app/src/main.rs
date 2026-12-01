//! kishi: a popup for asking about selected text.
//!
//! Usage:
//!   kishi daemon              run the app (started at login by the systemd user service)
//!   kishi toggle              open the popup, or close it if open (what the shortcut runs)
//!   kishi show | hide | quit  open / close the popup, stop the app
//!   kishi dev [TEXT]          open a popup directly, with TEXT as the selection
//!   kishi ask [--selection T] [--root DIR | --recent DIR] [--model P/M] [--effort E] [--script F] QUESTION
//!   kishi models [PROVIDER]
//!   kishi login chatgpt | logout chatgpt
//!   kishi autostart [on|off]  start at login (the systemd user service)
//!   kishi uninstall           remove the service, launcher entry and shortcut

macro_rules! debug {
    ($($t:tt)*) => {
        if std::env::var_os("KISHI_DEBUG").is_some() { eprintln!("kishi: [{}] {}", kishi_agent::debug_stamp(), format!($($t)*)); }
    };
}
pub(crate) use debug;

mod agent_bridge;
mod cli;
mod config;
mod ipc;
mod platform;
mod ui;

use std::borrow::Cow;

use futures::StreamExt;
use gpui::App;
use gpui_platform::application;

use ipc::Event;
use ui::popup;

fn load_fonts(cx: &mut App) {
    let fonts = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf").as_slice()),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("kishi: couldn't load bundled fonts: {e:#}");
    }
}

fn setup(cx: &mut App) -> config::Config {
    load_fonts(cx);
    ui::input::bind_keys(cx);
    popup::bind_keys(cx);
    if kishi_agent::debug_enabled() {
        // Shortcuts only (never typed text): which key arrived and the action it matched.
        cx.observe_keystrokes(|e, _, _| {
            let m = &e.keystroke.modifiers;
            if m.control || m.alt || m.platform {
                let action = e.action.as_ref().map(|a| a.name()).unwrap_or("none");
                let contexts: Vec<String> = e.context_stack.iter().map(|c| format!("{c:?}")).collect();
                debug!("keystroke {:?} → {action} in {contexts:?}", e.keystroke);
            }
        })
        .detach();
    }
    let config = config::Config::load();
    agent_bridge::start(cx, &config);
    config
}

/// Apply the shortcut and blur to the running Hyprland session, keep them across config
/// reloads, and keep the launcher entry in place. Runs off the UI thread.
fn desktop_integration(config: &config::Config) {
    let shortcut = config.shortcut().to_string();
    std::thread::spawn(move || {
        if let Err(e) = platform::hyprland::apply(&shortcut, false) {
            platform::hyprland::note_failure("shortcut", &format!("{e:#}"));
        }
        if let Err(e) = platform::autostart::write_launcher() {
            debug!("launcher entry: {e:#}");
        }
    });
    platform::hyprland::watch_reloads(|| {
        let shortcut = config::Config::load().shortcut().to_string();
        if let Err(e) = platform::hyprland::apply(&shortcut, true) {
            eprintln!("kishi: {e:#}");
        }
    });
}

fn run_daemon() {
    application().with_quit_mode(gpui::QuitMode::Explicit).run(|cx: &mut App| {
        let config = setup(cx);
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        if let Err(e) = ipc::serve(tx) {
            eprintln!("kishi: {e:#}");
            cx.quit();
            return;
        }
        popup::warm_up(cx);
        desktop_integration(&config);

        cx.spawn(async move |cx| {
            while let Some(event) = rx.next().await {
                let quit = cx.update(|cx| {
                    if let Some(handle) = cx.global::<agent_bridge::AppState>().popup {
                        popup::close(cx, handle);
                    }
                    match event {
                        Event::Show { capture, received } => {
                            popup::open(cx, *capture, Some(received));
                            false
                        }
                        Event::Hide => false,
                        Event::Quit => true,
                    }
                });
                if quit {
                    let _ = std::fs::remove_file(ipc::socket_path());
                    cx.update(|cx| cx.quit());
                    break;
                }
            }
        })
        .detach();
    });
}

fn run_dev(selection: Option<String>) {
    application().with_quit_mode(gpui::QuitMode::Explicit).run(move |cx: &mut App| {
        setup(cx);
        let mut capture = platform::hyprland::capture();
        if let Some(text) = selection {
            capture.selection = Some(text).filter(|t| !t.trim().is_empty());
        }
        popup::open(cx, capture, None);
        // In dev mode the app ends when the popup closes (after a Replace has had time to run).
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                if !ipc::POPUP_OPEN.load(std::sync::atomic::Ordering::SeqCst) {
                    cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                    cx.update(|cx| cx.quit());
                    break;
                }
            }
        })
        .detach();
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("daemon");
    match command {
        "daemon" => run_daemon(),
        "dev" => run_dev(args.get(1).cloned()),
        "ask" | "models" | "login" | "logout" => {
            let rest = &args[1..];
            let result = match command {
                "ask" => cli::ask(rest),
                "models" => cli::models(rest),
                "login" => cli::login(rest),
                _ => cli::logout(rest),
            };
            if let Err(e) = result {
                eprintln!("kishi: {e:#}");
                std::process::exit(1);
            }
        }
        "autostart" => {
            let result = match args.get(1).map(String::as_str) {
                Some("on") => platform::autostart::enable().map(|_| "start at login: on".to_string()),
                Some("off") => platform::autostart::disable().map(|_| "start at login: off".to_string()),
                _ => Ok(format!(
                    "start at login: {}{}",
                    if platform::autostart::is_enabled() { "on" } else { "off" },
                    if platform::autostart::session_target_active() { "" } else { " (graphical-session.target isn't active)" }
                )),
            };
            match result {
                Ok(line) => println!("{line}"),
                Err(e) => {
                    eprintln!("kishi: {e:#}");
                    std::process::exit(1);
                }
            }
        }
        "uninstall" => {
            let _ = ipc::send("quit");
            match platform::autostart::uninstall() {
                Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
                Err(e) => {
                    eprintln!("kishi: {e:#}");
                    std::process::exit(1);
                }
            }
        }
        "toggle" | "show" => {
            if let Err(e) = ipc::send_starting(command) {
                eprintln!("kishi: {e:#}");
                std::process::exit(1);
            }
        }
        "hide" | "quit" => {
            if let Err(e) = ipc::send(command) {
                eprintln!("kishi: {e:#}");
                std::process::exit(1);
            }
        }
        other => {
            eprintln!(
                "kishi: unknown command {other:?} (daemon | toggle | show | hide | quit | dev | ask | models | login | logout | autostart | uninstall)"
            );
            std::process::exit(2);
        }
    }
}
