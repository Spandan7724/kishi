//! How the shortcut (`kishi`) reaches the running app: a local socket, which is a Unix
//! socket file on Linux and macOS and a per-user named pipe on Windows.

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context as _, Result, bail};

use futures::channel::mpsc::UnboundedSender;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};

use crate::platform::{self, Capture};

#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// True while a popup is on screen. Lets `toggle` close without capturing anything.
pub static POPUP_OPEN: AtomicBool = AtomicBool::new(false);

pub enum Event {
    Show { capture: Box<Capture>, received: Instant },
    Hide,
    Quit,
}

/// Linux: in `XDG_RUNTIME_DIR`. macOS: in the per-user temporary folder.
#[cfg(unix)]
fn socket_path() -> std::path::PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("kishi.sock")
}

fn name() -> std::io::Result<Name<'static>> {
    #[cfg(unix)]
    return socket_path().to_fs_name::<interprocess::local_socket::GenericFilePath>().map(Name::into_owned);
    #[cfg(windows)]
    return format!("kishi-{}", std::env::var("USERNAME").unwrap_or_default())
        .to_ns_name::<interprocess::local_socket::GenericNamespaced>()
        .map(Name::into_owned);
}

fn connect() -> std::io::Result<Stream> {
    Stream::connect(name()?)
}

/// Remove the socket file when the app quits (named pipes go away by themselves).
pub fn cleanup() {
    #[cfg(unix)]
    let _ = std::fs::remove_file(socket_path());
}

/// Client side: send one command to the running app.
pub fn send(command: &str) -> Result<()> {
    let mut stream = connect().context("kishi isn't running")?;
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
    let via_service = platform::session().start_app();
    if !via_service {
        let mut daemon = std::process::Command::new(std::env::current_exe()?);
        daemon.arg("daemon").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // Detached, so it outlives the shortcut's process.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut daemon, 0);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut daemon, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        daemon.spawn().context("starting kishi")?;
    }
    while start.elapsed() < std::time::Duration::from_secs(5) {
        if connect().is_ok() {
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
    if connect().is_ok() {
        bail!("another kishi instance is already running");
    }
    // A socket file left by an app that didn't exit cleanly.
    cleanup();
    let listener = ListenerOptions::new().name(name()?).create_sync().context("opening kishi's local socket")?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let received = Instant::now();
            let mut line = String::new();
            if BufReader::new(stream).read_line(&mut line).is_err() {
                continue;
            }
            let event = match line.trim() {
                "toggle" if POPUP_OPEN.load(Ordering::SeqCst) => Event::Hide,
                "toggle" | "show" => Event::Show { capture: Box::new(platform::desktop().capture()), received },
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
