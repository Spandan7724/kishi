//! kishi's shortcut, independent of any desktop: modifiers plus one key, written as
//! `CTRL + Space` in config. Keys use XKB keysym names (`Space`, `Return`, `F5`, `K`), which
//! Wayland compositors understand directly; other platforms map them.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The logo key: Super on Linux, Cmd on macOS, Win on Windows.
    pub super_: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub mods: Mods,
    pub key: String,
}

impl Shortcut {
    /// Parse `CTRL + Space`, `super+shift+k`, `CONTROL + ALT + F12`: any number of
    /// modifiers and exactly one key.
    pub fn parse(text: &str) -> Option<Self> {
        let mut mods = Mods::default();
        let mut key = None;
        for part in text.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_uppercase().as_str() {
                "CTRL" | "CONTROL" => mods.ctrl = true,
                "ALT" => mods.alt = true,
                "SHIFT" => mods.shift = true,
                "SUPER" | "WIN" | "META" | "MOD4" | "LOGO" | "CMD" => mods.super_ = true,
                _ if key.is_none() => key = Some(part.to_string()),
                _ => return None,
            }
        }
        Some(Shortcut { mods, key: key? })
    }

    /// From a key press in kishi's own window. `None` for a lone modifier or a key a
    /// shortcut can't use.
    pub fn from_keystroke(ks: &gpui::Keystroke) -> Option<Self> {
        let m = ks.modifiers;
        Some(Shortcut { mods: Mods { ctrl: m.control, alt: m.alt, shift: m.shift, super_: m.platform }, key: keysym(&ks.key)? })
    }

    /// The canonical form written to config: modifiers in a fixed order, the key capitalized.
    pub fn text(&self) -> String {
        let m = self.mods;
        let mut parts: Vec<String> = [("SUPER", m.super_), ("CTRL", m.ctrl), ("ALT", m.alt), ("SHIFT", m.shift)]
            .iter()
            .filter(|(_, on)| *on)
            .map(|(n, _)| n.to_string())
            .collect();
        let mut k = self.key.clone();
        if k.chars().count() == 1 {
            k = k.to_uppercase();
        } else if let Some(first) = k.get(..1) {
            k = format!("{}{}", first.to_uppercase(), &k[1..]);
        }
        parts.push(k);
        parts.join(" + ")
    }

    /// Without a modifier, only function keys make sense as a global shortcut.
    pub fn is_usable(&self) -> bool {
        self.mods != Mods::default() || self.key.starts_with('F')
    }
}

/// GPUI's key name as an XKB keysym name.
fn keysym(gpui_key: &str) -> Option<String> {
    let k = match gpui_key {
        "space" => "Space",
        "enter" => "Return",
        "tab" => "Tab",
        "backspace" => "BackSpace",
        "delete" => "Delete",
        "home" => "Home",
        "end" => "End",
        "pageup" => "Prior",
        "pagedown" => "Next",
        "insert" => "Insert",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "control" | "shift" | "alt" | "platform" | "function" | "capslock" | "escape" => return None,
        k if k.chars().count() == 1 => return Some(k.to_uppercase()),
        k if k.starts_with('f') && k[1..].parse::<u8>().is_ok() => return Some(k.to_uppercase()),
        _ => return None,
    };
    Some(k.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(ctrl: bool, alt: bool, shift: bool, super_: bool, key: &str) -> Shortcut {
        Shortcut { mods: Mods { ctrl, alt, shift, super_ }, key: key.into() }
    }

    #[test]
    fn parse_and_text() {
        assert_eq!(Shortcut::parse("CTRL + Space"), Some(s(true, false, false, false, "Space")));
        assert_eq!(Shortcut::parse("super+shift+k"), Some(s(false, false, true, true, "k")));
        assert_eq!(Shortcut::parse("CONTROL + ALT + F12"), Some(s(true, true, false, false, "F12")));
        assert_eq!(Shortcut::parse("CTRL + A + B"), None);
        assert_eq!(Shortcut::parse("CTRL"), None);
        assert_eq!(s(true, false, false, false, "space").text(), "CTRL + Space");
        assert_eq!(Shortcut::parse("shift+super+k").unwrap().text(), "SUPER + SHIFT + K");
    }

    #[test]
    fn keys_from_gpui() {
        assert_eq!(keysym("space").as_deref(), Some("Space"));
        assert_eq!(keysym("k").as_deref(), Some("K"));
        assert_eq!(keysym("f5").as_deref(), Some("F5"));
        assert_eq!(keysym("shift"), None);
        assert!(!s(false, false, false, false, "K").is_usable());
        assert!(s(false, false, false, false, "F5").is_usable());
    }
}
