//! Windows: the shortcut as a system-wide hotkey, what the popup needs from the desktop
//! (the selection, the foreground window, the pointer, the monitor), and Replace as a
//! paste into the window the popup came from.

mod clipboard;
mod selection;
mod session;

pub use session::Startup;

use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_MOUSE, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, MOUSEEVENTF_MOVE, MOUSEINPUT,
    RegisterHotKey, SendInput, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowTextW, GetWindowThreadProcessId, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    SetForegroundWindow, WM_APP, WM_HOTKEY, WM_USER,
};

use super::shortcut::{Mods, Shortcut};
use super::{Capture, Desktop, Monitor, WindowInfo};

/// `RegisterHotKey` fails with this when another app holds the combination.
const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
/// The hotkey thread's "check the request queue" message.
const WM_KISHI_REQUEST: u32 = WM_APP + 1;
const HOTKEY_ID: i32 = 1;

pub struct Windows;

impl Desktop for Windows {
    fn capture(&self) -> Capture {
        capture()
    }

    fn paste_into(&self, source: Option<&WindowInfo>, text: &str) -> Result<()> {
        paste_into(source, text)
    }

    fn apply_shortcut(&self, shortcut: &str) -> Result<()> {
        let s = Shortcut::parse(shortcut).ok_or_else(|| anyhow!("{shortcut} isn't a shortcut"))?;
        let (mods, vk) = hotkey(&s).ok_or_else(|| anyhow!("{shortcut} can't be used as a Windows shortcut"))?;
        request(Request::Register { mods, vk }).map_err(|e| {
            if e == ERROR_HOTKEY_ALREADY_REGISTERED {
                anyhow!("{shortcut} is already used by another app")
            } else {
                anyhow!("couldn't set {shortcut} (error {e})")
            }
        })?;
        crate::debug!("hotkey {shortcut} registered");
        Ok(())
    }

    /// Windows keeps a hotkey for the life of the process; there's nothing to re-apply.
    fn keep_applied(&self, _: Box<dyn Fn() -> String + Send>) {}

    fn remove(&self) -> Vec<String> {
        match request(Request::Unregister) {
            Ok(()) => vec!["removed the shortcut".into()],
            Err(_) => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------- capture

/// Longest selection kept; anything longer is cut.
const MAX_SELECTION_CHARS: usize = 20_000;

fn capture() -> Capture {
    let (pointer, monitor) = pointer_and_monitor();
    let window = foreground_window();
    let class = window.as_ref().map(|w| w.class.as_str()).unwrap_or_default();
    let selection = selection::read(class).map(|s| s.chars().take(MAX_SELECTION_CHARS).collect());
    Capture { selection, window, pointer, monitor, project: None }
}

// ---------------------------------------------------------------- Replace

fn hwnd_of(w: &WindowInfo) -> Option<HWND> {
    usize::from_str_radix(w.address.trim_start_matches("0x"), 16).ok().filter(|&a| a != 0).map(|a| a as HWND)
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    done()
}

/// Put `text` on the clipboard (where it stays), then paste it into the source window with
/// Ctrl+V, exactly like a manual paste. Keys are only sent once the source window is in
/// front again (it usually is as soon as the popup closes).
fn paste_into(source: Option<&WindowInfo>, text: &str) -> Result<()> {
    clipboard::set_text(text)?;
    let Some(hwnd) = source.and_then(hwnd_of) else { bail!("no source window was captured; the text is on the clipboard") };
    // SAFETY: plain queries and a focus request; a closed window just fails them.
    let in_front = || unsafe { GetForegroundWindow() } == hwnd;
    if !wait_until(Duration::from_millis(300), in_front) {
        unsafe { bring_to_front(hwnd) };
        if !wait_until(Duration::from_millis(300), in_front) {
            bail!("the source window didn't come back; the text is on the clipboard");
        }
    }
    clipboard::send_ctrl(b'v');
    crate::debug!("replace: pasted {} chars into {:#x}", text.chars().count(), hwnd as usize);
    Ok(())
}

/// The pointer and the work area of the monitor under it (without the taskbar), in GPUI's
/// logical pixels: physical pixels divided by that monitor's scale.
fn pointer_and_monitor() -> ((f32, f32), Monitor) {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: plain out-parameters; the monitor handle needs no cleanup.
    unsafe {
        GetCursorPos(&mut p);
        let hmon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let (mut dpi_x, mut dpi_y) = (96, 96);
        GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = dpi_x.max(1) as f32 / 96.;
        let pointer = (p.x as f32 / scale, p.y as f32 / scale);
        if GetMonitorInfoW(hmon, &mut info) == 0 {
            return (pointer, Monitor::default());
        }
        let w = info.rcWork;
        let monitor = Monitor {
            x: w.left as f32 / scale,
            y: w.top as f32 / scale,
            width: (w.right - w.left) as f32 / scale,
            height: (w.bottom - w.top) as f32 / scale,
        };
        // KISHI_POINTER=x,y places the popup as if the pointer were there (tests).
        let forced = std::env::var("KISHI_POINTER").ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        });
        (forced.unwrap_or(pointer), monitor)
    }
}

/// The window that had focus when the shortcut fired. Its "class" is the program's file
/// name (`chrome`, `code`, `windowsterminal`), which decides the quote's font.
fn foreground_window() -> Option<WindowInfo> {
    // SAFETY: plain calls with valid buffers; the process handle is closed below.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut title = [0u16; 512];
        let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32).max(0) as usize;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let mut class = String::new();
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !process.is_null() {
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len) != 0 {
                let path = String::from_utf16_lossy(&path[..len as usize]);
                class = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            }
            CloseHandle(process);
        }
        Some(WindowInfo { class, title: String::from_utf16_lossy(&title[..n]), pid: pid as i64, address: format!("{:#x}", hwnd as usize) })
    }
}

/// Give `hwnd` keyboard focus. Windows only lets the app that received the last input take
/// the foreground, and the hotkey doesn't count, so the popup would open without focus.
/// Input kishi sends itself does count: a mouse move of zero, which no app reacts to
/// (GPUI's own activation taps Alt, which shows keyboard hints in the app behind).
///
/// # Safety
/// `hwnd` must be a window handle (a closed window just makes the call fail).
pub unsafe fn bring_to_front(hwnd: HWND) {
    let nudge = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 } },
    };
    // SAFETY: one well-formed input record; a plain call on a live window.
    unsafe {
        SendInput(1, &nudge, size_of::<INPUT>() as i32);
        let ok = SetForegroundWindow(hwnd) != 0;
        crate::debug!("brought {:#x} to front: {ok}", hwnd as usize);
    }
}

// ---------------------------------------------------------------- the hotkey

/// `RegisterHotKey` ties a hotkey to the calling thread's message queue, so one thread
/// owns it: it registers, unregisters and receives `WM_HOTKEY`, and sleeps in
/// `GetMessageW` the rest of the time.
enum Request {
    Register { mods: HOT_KEY_MODIFIERS, vk: u32 },
    Unregister,
}

struct HotkeyThread {
    id: u32,
    requests: mpsc::Sender<(Request, mpsc::Sender<Result<(), u32>>)>,
}

static THREAD: Mutex<Option<HotkeyThread>> = Mutex::new(None);

/// Run `req` on the hotkey thread (starting it the first time) and wait for its answer.
fn request(req: Request) -> Result<(), u32> {
    let mut guard = THREAD.lock().unwrap();
    if guard.is_none() {
        *guard = Some(start_thread());
    }
    let t = guard.as_ref().unwrap();
    let (reply, answer) = mpsc::channel();
    t.requests.send((req, reply)).map_err(|_| 0u32)?;
    // SAFETY: posting to a thread that has a message queue (made before its id was sent).
    if unsafe { PostThreadMessageW(t.id, WM_KISHI_REQUEST, 0, 0) } == 0 {
        return Err(unsafe { GetLastError() });
    }
    answer.recv().map_err(|_| 0u32)?
}

fn start_thread() -> HotkeyThread {
    let (tx, rx) = mpsc::channel::<(Request, mpsc::Sender<Result<(), u32>>)>();
    let (id_tx, id_rx) = mpsc::channel();
    std::thread::spawn(move || {
        // SAFETY: a standard message loop on this thread's own queue.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Create the queue before anyone posts to it.
            PeekMessageW(&mut msg, std::ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
            let _ = id_tx.send(GetCurrentThreadId());
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                match msg.message {
                    WM_HOTKEY => {
                        crate::debug!("hotkey pressed");
                        // The same path as running `kishi`: capture, then show or hide. Off this
                        // thread, so the queue keeps draining.
                        std::thread::spawn(|| {
                            if let Err(e) = crate::ipc::send("toggle") {
                                eprintln!("kishi: {e:#}");
                            }
                        });
                    }
                    WM_KISHI_REQUEST => {
                        while let Ok((req, reply)) = rx.try_recv() {
                            UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
                            let result = match req {
                                Request::Register { mods, vk } => {
                                    if RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, mods | MOD_NOREPEAT, vk) != 0 {
                                        Ok(())
                                    } else {
                                        Err(GetLastError())
                                    }
                                }
                                Request::Unregister => Ok(()),
                            };
                            let _ = reply.send(result);
                        }
                    }
                    _ => {}
                }
            }
        }
    });
    HotkeyThread { id: id_rx.recv().unwrap_or(0), requests: tx }
}

/// The hotkey's modifiers and virtual-key code. `None` for a key Windows can't bind.
fn hotkey(s: &Shortcut) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let Mods { ctrl, alt, shift, super_ } = s.mods;
    let mods =
        [(ctrl, MOD_CONTROL), (alt, MOD_ALT), (shift, MOD_SHIFT), (super_, MOD_WIN)].iter().filter(|(on, _)| *on).fold(0, |m, (_, bit)| m | bit);
    Some((mods, virtual_key(&s.key)?))
}

/// An XKB keysym name (`Space`, `K`, `F5`) as a Windows virtual-key code.
fn virtual_key(key: &str) -> Option<u32> {
    let k = key.to_uppercase();
    let vk = match k.as_str() {
        "SPACE" => 0x20,
        "RETURN" => 0x0D,
        "TAB" => 0x09,
        "BACKSPACE" => 0x08,
        "DELETE" => 0x2E,
        "INSERT" => 0x2D,
        "HOME" => 0x24,
        "END" => 0x23,
        "PRIOR" => 0x21,
        "NEXT" => 0x22,
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        _ => {
            let mut chars = k.chars();
            match (chars.next(), chars.next()) {
                (Some(c @ ('A'..='Z' | '0'..='9')), None) => c as u32,
                (Some('F'), Some(_)) => match k[1..].parse::<u32>() {
                    Ok(n @ 1..=24) => 0x70 + n - 1,
                    _ => return None,
                },
                _ => return None,
            }
        }
    };
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_to_virtual_keys() {
        assert_eq!(virtual_key("Space"), Some(0x20));
        assert_eq!(virtual_key("K"), Some(0x4B));
        assert_eq!(virtual_key("k"), Some(0x4B));
        assert_eq!(virtual_key("7"), Some(0x37));
        assert_eq!(virtual_key("F1"), Some(0x70));
        assert_eq!(virtual_key("F24"), Some(0x87));
        assert_eq!(virtual_key("F25"), None);
        assert_eq!(virtual_key("Prior"), Some(0x21));
        assert_eq!(virtual_key("grave"), None);
        let s = Shortcut::parse("CTRL + Space").unwrap();
        assert_eq!(hotkey(&s), Some((MOD_CONTROL, 0x20)));
        let s = Shortcut::parse("SUPER + SHIFT + K").unwrap();
        assert_eq!(hotkey(&s), Some((MOD_WIN | MOD_SHIFT, 0x4B)));
    }
}
