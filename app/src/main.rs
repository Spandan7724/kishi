//! kishi has no command line: the shortcut and the app launcher run `kishi`, which opens
//! the popup (starting the app first if needed). `kishi daemon` is how the login service
//! and that first start run the app itself.

// Windows: a GUI program, so the shortcut, the Start menu and login don't open a console.
// Its messages still reach a terminal or file when stderr is redirected.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {
            if let Err(e) = kishi::ipc::send_starting("toggle") {
                eprintln!("kishi: {e:#}");
                std::process::exit(1);
            }
        }
        Some("daemon") => kishi::run_daemon(),
        Some(_) => {
            eprintln!("kishi has no command line. Open it with your shortcut (Ctrl+Space by default) or from the app launcher.");
            std::process::exit(2);
        }
    }
}
