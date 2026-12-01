//! kishi: a popup for asking about selected text. The `kishi` binary ships; `kishi-dev`
//! holds the commands tests and the eval use.

macro_rules! debug {
    ($($t:tt)*) => {
        if std::env::var_os("KISHI_DEBUG").is_some() { eprintln!("kishi: [{}] {}", kishi_agent::debug_stamp(), format!($($t)*)); }
    };
}
pub(crate) use debug;

mod agent_bridge;
pub mod cli;
mod config;
pub mod ipc;
pub mod platform;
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

/// The app: serves the socket, keeps the shortcut and blur applied, shows the popup.
pub fn run_daemon() {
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

/// One popup with `selection` as the selected text, without a daemon; the process ends
/// when the popup closes.
pub fn run_dev(selection: Option<String>) {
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
