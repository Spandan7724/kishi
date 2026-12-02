//! The selected text in the focused app. UI Automation reports what's selected right now,
//! so unlike Linux's primary selection there's nothing stale to filter out. Apps without a
//! text pattern get a Ctrl+C, but only when that's safe.

use std::sync::mpsc;
use std::time::Duration;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};

use super::clipboard;

/// What UI Automation said about the focused element.
#[derive(Debug, PartialEq)]
enum Uia {
    /// It has a text pattern: this is the selection (`None` when nothing is selected).
    Text(Option<String>),
    /// A password field: never read.
    Password,
    /// No text pattern, or UI Automation didn't answer.
    Unknown,
}

/// UI Automation calls go to the focused app; one that hangs mustn't hold up the popup.
const UIA_TIMEOUT: Duration = Duration::from_millis(300);

/// Programs where Ctrl+C isn't copy (in a terminal it can stop the running program).
const NO_COPY_KEY: [&str; 12] =
    ["windowsterminal", "openconsole", "conhost", "cmd", "powershell", "pwsh", "wezterm-gui", "alacritty", "mintty", "putty", "kitty", "wsl"];

/// The selection in the focused window of program `class`.
pub fn read(class: &str) -> Option<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(from_uia());
    });
    let uia = rx.recv_timeout(UIA_TIMEOUT).unwrap_or(Uia::Unknown);
    crate::debug!(
        "selection via UI Automation: {}",
        match &uia {
            Uia::Text(Some(t)) => format!("{} chars", t.chars().count()),
            Uia::Text(None) => "nothing selected".into(),
            Uia::Password => "password field, skipped".into(),
            Uia::Unknown => "no text pattern".into(),
        }
    );
    match uia {
        Uia::Text(text) => text,
        Uia::Password => None,
        Uia::Unknown if copy_is_safe(class) => {
            let text = clipboard::copy_selection();
            crate::debug!("selection via Ctrl+C: {}", text.as_ref().map_or("nothing copied".into(), |t| format!("{} chars", t.chars().count())));
            text
        }
        Uia::Unknown => None,
    }
}

fn from_uia() -> Uia {
    // SAFETY: COM is initialized on this thread before use; every call returns a Result.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(automation) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return Uia::Unknown };
        let Ok(element) = automation.GetFocusedElement() else { return Uia::Unknown };
        if element.CurrentIsPassword().is_ok_and(|p| p.as_bool()) {
            return Uia::Password;
        }
        let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) else { return Uia::Unknown };
        let Ok(ranges) = pattern.GetSelection() else { return Uia::Unknown };
        let mut text = String::new();
        for i in 0..ranges.Length().unwrap_or(0) {
            if let Ok(range) = ranges.GetElement(i)
                && let Ok(t) = range.GetText(-1)
            {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&t.to_string());
            }
        }
        Uia::Text(Some(text).filter(|t| !t.trim().is_empty()))
    }
}

/// Ctrl+C only outside terminals, and only while no other modifier is held: the user may
/// still be holding the shortcut, and Shift+Ctrl+C or Alt+Ctrl+C is a different command.
fn copy_is_safe(class: &str) -> bool {
    if NO_COPY_KEY.contains(&class) {
        return false;
    }
    // SAFETY: plain queries.
    let held = |vk| unsafe { GetAsyncKeyState(vk as i32) } < 0;
    ![VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(held)
}
