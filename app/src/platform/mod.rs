//! Everything OS- or compositor-specific lives behind this module, as two interfaces:
//! [`Desktop`] (the compositor: selection, windows, the global shortcut) and [`Session`]
//! (how kishi gets started: at login, from the app launcher). They vary independently, so
//! each is chosen on its own. Implemented: Hyprland, and systemd with a freedesktop
//! launcher entry; Windows (hotkey, UI Automation, the `Run` key, a Start menu shortcut).
//! macOS gets a placeholder until its backend exists.

#[cfg(target_os = "linux")]
pub mod autostart;
#[cfg(target_os = "linux")]
pub mod hyprland;
pub mod project;
pub mod selection;
pub mod shortcut;
#[cfg(not(any(target_os = "linux", windows)))]
mod unsupported;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
pub mod windows;

use anyhow::Result;

/// The compositor or window system.
pub trait Desktop: Send + Sync {
    /// The selection, focused window, pointer and monitor at the moment the shortcut
    /// fired, before the popup takes focus.
    fn capture(&self) -> Capture;
    /// Put `text` on the clipboard and paste it into `source` once it has focus again.
    /// The text stays on the clipboard when pasting isn't possible.
    fn paste_into(&self, source: Option<&WindowInfo>, text: &str) -> Result<()>;
    /// Make `shortcut` (kishi's text form, e.g. `CTRL + Space`) open kishi, replacing a
    /// shortcut set before. Fails with one line when it's taken or can't be set.
    fn apply_shortcut(&self, shortcut: &str) -> Result<()>;
    /// Keep the shortcut applied for the life of the app, e.g. after the compositor reloads
    /// its config. `shortcut` returns the current one.
    fn keep_applied(&self, shortcut: Box<dyn Fn() -> String + Send>);
    /// Undo what [`Desktop::apply_shortcut`] set up. One line per thing removed.
    fn remove(&self) -> Vec<String>;
}

/// How kishi is started.
pub trait Session: Send + Sync {
    /// Whether start at login can work here.
    fn start_at_login_available(&self) -> bool;
    fn start_at_login(&self) -> bool;
    fn set_start_at_login(&self, on: bool) -> Result<()>;
    /// Start the app in the background through the login service, when it's installed.
    /// `false` means the caller starts it itself.
    fn start_app(&self) -> bool;
    /// Keep the app-launcher entry in place and pointing at this binary.
    fn write_launcher(&self) -> Result<()>;
    /// Remove the login service and launcher entry. One line per thing removed.
    fn remove(&self) -> Result<Vec<String>>;
}

/// The binary the shortcut, launcher entry and login service run: the installed one when
/// there is one, so test and build-folder copies never re-point them; otherwise the `kishi`
/// next to the running binary (never `kishi-dev`).
pub fn app_exe() -> std::path::PathBuf {
    let current = std::env::current_exe().map(|p| p.with_file_name(if cfg!(windows) { "kishi.exe" } else { "kishi" }));
    #[cfg(target_os = "linux")]
    {
        let installed = std::env::home_dir().unwrap_or_default().join(".local/bin/kishi");
        if installed.is_file() {
            return installed;
        }
        current.unwrap_or(installed)
    }
    // Windows: where install.ps1 puts it.
    #[cfg(windows)]
    {
        let installed = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join(r"Programs\kishi\kishi.exe"));
        if let Some(installed) = installed.filter(|p| p.is_file()) {
            return installed;
        }
    }
    #[cfg(not(target_os = "linux"))]
    current.unwrap_or_default()
}

#[cfg(target_os = "linux")]
pub fn desktop() -> &'static dyn Desktop {
    &hyprland::Hyprland
}

#[cfg(target_os = "linux")]
pub fn session() -> &'static dyn Session {
    &autostart::Systemd
}

#[cfg(windows)]
pub fn desktop() -> &'static dyn Desktop {
    &windows::Windows
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn desktop() -> &'static dyn Desktop {
    &unsupported::Unsupported
}

#[cfg(windows)]
pub fn session() -> &'static dyn Session {
    &windows::Startup
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn session() -> &'static dyn Session {
    &unsupported::Unsupported
}

/// Undo everything kishi set up on this computer. Config and keys stay.
pub fn uninstall() -> Result<Vec<String>> {
    let mut done = session().remove()?;
    done.extend(desktop().remove());
    Ok(done)
}

/// The window that had focus when the popup was summoned.
#[derive(Clone, Debug, Default)]
pub struct WindowInfo {
    pub class: String,
    pub title: String,
    pub pid: i64,
    pub address: String,
}

/// A monitor in global logical coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for Monitor {
    fn default() -> Self {
        Self { x: 0., y: 0., width: 1920., height: 1080. }
    }
}

/// What we capture at the moment the keybind is pressed, before the popup takes focus.
#[derive(Clone, Debug, Default)]
pub struct Capture {
    pub selection: Option<String>,
    pub window: Option<WindowInfo>,
    /// Pointer position in global logical coordinates.
    pub pointer: (f32, f32),
    /// The monitor under the pointer.
    pub monitor: Monitor,
    /// The coding project the selection belongs to, when one is found.
    pub project: Option<kishi_agent::ProjectContext>,
}
