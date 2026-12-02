//! Placeholder for what kishi doesn't support yet (macOS, and starting at login on
//! Windows): the app builds and runs, but nothing is captured, pasted or started at login.

use anyhow::{Result, bail};

use super::{Capture, Desktop, Session, WindowInfo};

const NOT_YET: &str = "kishi doesn't support this system yet";

pub struct Unsupported;

impl Desktop for Unsupported {
    fn capture(&self) -> Capture {
        Capture::default()
    }

    fn paste_into(&self, _: Option<&WindowInfo>, _: &str) -> Result<()> {
        bail!("{NOT_YET}; the text is on the clipboard")
    }

    fn apply_shortcut(&self, _: &str) -> Result<()> {
        bail!("{NOT_YET}")
    }

    fn keep_applied(&self, _: Box<dyn Fn() -> String + Send>) {}

    fn remove(&self) -> Vec<String> {
        Vec::new()
    }
}

impl Session for Unsupported {
    fn start_at_login_available(&self) -> bool {
        false
    }

    fn start_at_login(&self) -> bool {
        false
    }

    fn set_start_at_login(&self, _: bool) -> Result<()> {
        bail!("{NOT_YET}")
    }

    fn start_app(&self) -> bool {
        false
    }

    fn write_launcher(&self) -> Result<()> {
        Ok(())
    }

    fn remove(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
}
