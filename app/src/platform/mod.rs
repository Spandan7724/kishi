//! Everything OS- or compositor-specific lives behind this module.
//! Only Hyprland is implemented for now.

pub mod autostart;
pub mod hyprland;
pub mod project;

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
