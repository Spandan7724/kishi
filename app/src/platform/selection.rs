//! Which highlighted text counts as "the selection" when the popup opens.
//!
//! The primary selection keeps the last highlighted text from any app until something
//! else is highlighted; deselecting doesn't clear it. So, while the app runs and can watch
//! selection changes, a selection is offered only when
//! - it was made in the window that's focused now, and
//! - it hasn't been asked about yet (highlighting again, even the same text, makes it new).
//!
//! Without watching (no data-control protocol, or a one-off dev popup), the current
//! selection is offered as is.

use std::sync::Mutex;

#[derive(Debug, Default)]
struct Tracker {
    watching: bool,
    /// Bumped on every selection change.
    generation: u64,
    /// The window focused when the current selection was made; `None` when unknown.
    made_in: Option<String>,
    /// The generation last shown in a popup, and the last one asked about.
    offered: u64,
    used: u64,
}

impl Tracker {
    fn allows(&self, window: Option<&str>) -> bool {
        !self.watching || (self.generation != self.used && self.made_in.is_some() && self.made_in.as_deref() == window)
    }
}

static TRACKER: Mutex<Tracker> = Mutex::new(Tracker { watching: false, generation: 0, made_in: None, offered: 0, used: 0 });

/// Start trusting change events. Call before the first [`changed`].
pub fn watching() {
    TRACKER.lock().unwrap().watching = true;
}

/// The selection changed while `window` was focused (`None` when unknown).
pub fn changed(window: Option<String>) {
    let mut t = TRACKER.lock().unwrap();
    t.generation += 1;
    t.made_in = window;
}

/// The selection to show for a popup opened over `window`.
pub fn filter(selection: Option<String>, window: Option<&str>) -> Option<String> {
    let mut t = TRACKER.lock().unwrap();
    if selection.is_none() || !t.allows(window) {
        if t.watching && selection.is_some() {
            crate::debug!("selection skipped: made in {:?}, focused {window:?}, asked about already: {}", t.made_in, t.generation == t.used);
        }
        return None;
    }
    t.offered = t.generation;
    selection
}

/// The selection last shown was asked about; don't offer it again.
pub fn used() {
    let mut t = TRACKER.lock().unwrap();
    t.used = t.offered;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker() -> Tracker {
        Tracker { watching: true, ..Tracker::default() }
    }

    #[test]
    fn only_new_selections_from_the_focused_window() {
        let mut t = tracker();
        assert!(!t.allows(Some("0xa")), "unknown origin (before any change)");
        t.generation = 1;
        t.made_in = Some("0xa".into());
        assert!(t.allows(Some("0xa")));
        assert!(!t.allows(Some("0xb")), "highlighted in another window");
        t.used = 1;
        assert!(!t.allows(Some("0xa")), "already asked about");
        t.generation = 2;
        assert!(t.allows(Some("0xa")), "highlighted again");
        assert!(Tracker::default().allows(None), "not watching: everything passes");
    }
}
