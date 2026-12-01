//! Commands for tests, the eval and troubleshooting from a source checkout. Not installed:
//! people use kishi through its popup only.
//!
//!   kishi-dev daemon                 run the app (like the login service does)
//!   kishi-dev toggle | show | hide | quit
//!   kishi-dev dev [TEXT]             open one popup with TEXT as the selection
//!   kishi-dev ask [--selection T] [--root DIR | --recent DIR] [--model P/M] [--effort E] [--script F] QUESTION
//!   kishi-dev models [PROVIDER]
//!   kishi-dev autostart [on|off]
//!   kishi-dev uninstall

use kishi::{cli, ipc, platform::autostart};

fn fail(e: impl std::fmt::Display) -> ! {
    eprintln!("kishi-dev: {e:#}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("");
    let rest = args.get(1..).unwrap_or_default();
    match command {
        "daemon" => kishi::run_daemon(),
        "dev" => kishi::run_dev(rest.first().cloned()),
        "ask" => cli::ask(rest).unwrap_or_else(|e| fail(format!("{e:#}"))),
        "models" => cli::models(rest).unwrap_or_else(|e| fail(format!("{e:#}"))),
        "toggle" | "show" => ipc::send_starting(command).unwrap_or_else(|e| fail(format!("{e:#}"))),
        "hide" | "quit" => ipc::send(command).unwrap_or_else(|e| fail(format!("{e:#}"))),
        "autostart" => {
            match rest.first().map(String::as_str) {
                Some("on") => autostart::enable().unwrap_or_else(|e| fail(format!("{e:#}"))),
                Some("off") => autostart::disable().unwrap_or_else(|e| fail(format!("{e:#}"))),
                _ => {}
            }
            let session = if autostart::session_target_active() { "" } else { " (graphical-session.target isn't active)" };
            println!("start at login: {}{session}", if autostart::is_enabled() { "on" } else { "off" });
        }
        "uninstall" => {
            let _ = ipc::send("quit");
            autostart::uninstall().unwrap_or_else(|e| fail(format!("{e:#}"))).iter().for_each(|l| println!("{l}"));
        }
        _ => {
            eprintln!(
                "usage: kishi-dev daemon | toggle | show | hide | quit | dev [TEXT] | ask … | models [PROVIDER] | autostart [on|off] | uninstall"
            );
            std::process::exit(2);
        }
    }
}
