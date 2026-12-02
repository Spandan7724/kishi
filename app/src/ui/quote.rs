//! The selection as shown at the top of the popup, and where the popup goes.

use super::theme::*;
use crate::platform::Capture;

/// The quoted selection: dedented, at most a few lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub text: String,
    /// Prose (browsers, readers) uses the UI font and wraps; code keeps its lines.
    pub prose: bool,
}

/// Apps whose selections are usually prose. Editors, terminals and everything unknown
/// get the monospace quote, which keeps code readable.
pub fn is_prose_app(class: &str) -> bool {
    let c = class.to_lowercase();
    [
        "chrome",
        "msedge",
        "chromium",
        "firefox",
        "zen",
        "brave",
        "vivaldi",
        "librewolf",
        "epiphany",
        "qutebrowser",
        "evince",
        "okular",
        "zathura",
        "sioyek",
        "papers",
        "obsidian",
        "logseq",
        "thunderbird",
        "libreoffice",
        "discord",
        "slack",
        "telegram",
        "signal",
    ]
    .iter()
    .any(|k| c.contains(k))
}

impl Quote {
    pub fn new(selection: &str, app_class: &str) -> Self {
        let prose = is_prose_app(app_class);
        let raw: Vec<&str> = selection.trim_matches('\n').lines().collect();
        if prose {
            let joined = raw.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
            return Self { text: joined, prose };
        }
        let indent =
            raw.iter().filter(|l| !l.trim().is_empty()).map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').count()).min().unwrap_or(0);
        let mut lines: Vec<String> = raw.iter().map(|l| l.chars().skip(indent).collect::<String>().trim_end().replace('\t', "    ")).collect();
        if lines.len() > QUOTE_MAX_LINES {
            lines.truncate(QUOTE_MAX_LINES);
            if let Some(last) = lines.last_mut() {
                last.push_str(" …");
            }
        }
        Self { text: lines.join("\n"), prose }
    }
}

/// Where the card goes on the monitor (logical pixels, relative to the monitor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub left: f32,
    /// Below the pointer: the card's top. Above: the card's bottom, measured from the
    /// monitor's bottom edge (the surface is anchored there so it grows upward).
    pub edge: f32,
    pub above: bool,
    /// The tallest the card may grow in this position.
    pub max_height: f32,
}

/// Just below the pointer, or above it when there isn't room below (demo rule: less
/// than 300 px), always inside the monitor.
pub fn place(capture: &Capture) -> Placement {
    let m = capture.monitor;
    let (px, py) = (capture.pointer.0 - m.x, capture.pointer.1 - m.y);
    let max_left = (m.width - CARD_WIDTH - EDGE_GAP).max(EDGE_GAP);
    let left = (px - PAD_X).clamp(EDGE_GAP, max_left);
    let cap = (m.height * MAX_HEIGHT_FRACTION).min(MAX_HEIGHT);
    let room_below = m.height - (py + POINTER_GAP) - EDGE_GAP;
    let room_above = py - POINTER_GAP - EDGE_GAP;
    if room_below >= FLIP_BELOW || room_below >= room_above {
        Placement { left, edge: (py + POINTER_GAP).max(EDGE_GAP), above: false, max_height: cap.min(room_below.max(MIN_CARD)) }
    } else {
        Placement { left, edge: m.height - (py - POINTER_GAP), above: true, max_height: cap.min(room_above.max(MIN_CARD)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Monitor;

    #[test]
    fn dedent_and_truncate_code() {
        let q = Quote::new("        let a = 1;\n            let b = 2;\n        c();\n        d();\n", "dev.zed.Zed");
        assert!(!q.prose);
        assert_eq!(q.text, "let a = 1;\n    let b = 2;\nc(); …");
    }

    #[test]
    fn prose_is_one_paragraph() {
        let q = Quote::new("Ownership is the set\nof rules Rust uses.", "zen");
        assert!(q.prose);
        assert_eq!(q.text, "Ownership is the set of rules Rust uses.");
        assert!(!Quote::new("x", "com.mitchellh.ghostty").prose, "terminals are code");
    }

    fn cap(x: f32, y: f32) -> Capture {
        Capture { pointer: (x, y), monitor: Monitor { x: 0., y: 0., width: 1600., height: 1000. }, ..Default::default() }
    }

    #[test]
    fn below_the_pointer() {
        let p = place(&cap(400., 300.));
        assert!(!p.above);
        assert_eq!(p.edge, 314.);
        assert_eq!(p.left, 384.);
        assert_eq!(p.max_height, 460.);
    }

    #[test]
    fn flipped_above_near_the_bottom() {
        let p = place(&cap(400., 900.));
        assert!(p.above);
        assert_eq!(p.edge, 1000. - 886.);
        assert_eq!(p.max_height, 460.);
    }

    #[test]
    fn clamped_to_the_monitor() {
        let p = place(&cap(1590., 5.));
        assert_eq!(p.left, 1600. - 440. - 12.);
        assert_eq!(place(&cap(0., 300.)).left, 12.);
        // on a second monitor to the right, coordinates are relative to it
        let mut c = cap(1700., 300.);
        c.monitor.x = 1600.;
        assert_eq!(place(&c).left, 84.);
    }
}
