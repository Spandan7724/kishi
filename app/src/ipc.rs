//! A Unix socket so the Hyprland keybind (`kishi toggle`) can reach the running app.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context as _, Result, bail};

use futures::channel::mpsc::UnboundedSender;

use crate::platform::{Capture, hyprland};

/// True while a popup is on screen. Lets `toggle` close without capturing anything.
pub static POPUP_OPEN: AtomicBool = AtomicBool::new(false);

pub enum Event {
    Show { capture: Box<Capture>, received: Instant },
    Hide,
    Quit,
}

pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("kishi.sock")
}

/// Client side: send one command to the running app.
pub fn send(command: &str) -> Result<()> {
    let mut stream = UnixStream::connect(socket_path()).context("kishi isn't running")?;
    writeln!(stream, "{command}")?;
    Ok(())
}

/// `toggle`/`show` with no daemon running: start it (through the user service when it
/// is installed, so it's supervised), wait for its socket, then show the popup.
pub fn send_starting(command: &str) -> Result<()> {
    if send(command).is_ok() {
        return Ok(());
    }
    let start = Instant::now();
    let via_service = crate::platform::autostart::is_installed()
        && std::process::Command::new("systemctl").args(["--user", "start", "kishi.service"]).status().is_ok_and(|s| s.success());
    if !via_service {
        use std::os::unix::process::CommandExt;
        std::process::Command::new(std::env::current_exe()?)
            .arg("daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .context("starting kishi")?;
    }
    while start.elapsed() < std::time::Duration::from_secs(5) {
        if UnixStream::connect(socket_path()).is_ok() {
            crate::debug!("daemon started ({}) in {:?}", if via_service { "service" } else { "detached" }, start.elapsed());
            // A freshly started daemon has nothing open, so toggle means show.
            return send("show");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    bail!("kishi didn't start in time")
}

/// Server side: bind the socket and forward commands as events. Runs on its own thread;
/// the capture for `show` happens here, off the UI thread.
pub fn serve(tx: UnboundedSender<Event>) -> Result<()> {
    let path = socket_path();
    if UnixStream::connect(&path).is_ok() {
        bail!("another kishi instance is already running ({})", path.display());
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("binding {}", path.display()))?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let received = Instant::now();
            let mut line = String::new();
            if BufReader::new(stream).read_line(&mut line).is_err() {
                continue;
            }
            let event = match line.trim() {
                "toggle" if POPUP_OPEN.load(Ordering::SeqCst) => Event::Hide,
                "toggle" | "show" => Event::Show { capture: Box::new(hyprland::capture()), received },
                "hide" => Event::Hide,
                "quit" => Event::Quit,
                other => {
                    eprintln!("kishi: unknown command {other:?}");
                    continue;
                }
            };
            if tx.unbounded_send(event).is_err() {
                break;
            }
        }
    });
    Ok(())
}
