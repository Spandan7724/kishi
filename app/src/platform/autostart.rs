//! Start at login through a systemd user service, and the app-launcher entry.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use super::Session;

const SERVICE: &str = "kishi.service";

/// A systemd user service for start at login, and a freedesktop entry for app launchers.
pub struct Systemd;

impl Session for Systemd {
    fn start_at_login_available(&self) -> bool {
        session_target_active()
    }

    fn start_at_login(&self) -> bool {
        is_enabled()
    }

    fn set_start_at_login(&self, on: bool) -> Result<()> {
        if on { enable() } else { disable() }
    }

    fn start_app(&self) -> bool {
        service_path().exists() && Command::new("systemctl").args(["--user", "start", SERVICE]).status().is_ok_and(|s| s.success())
    }

    fn write_launcher(&self) -> Result<()> {
        write(&desktop_path(), &desktop_text(&exe()))
    }

    fn remove(&self) -> Result<Vec<String>> {
        let mut done = Vec::new();
        if service_path().exists() {
            let _ = systemctl(&["disable", SERVICE]);
            std::fs::remove_file(service_path())?;
            let _ = systemctl(&["daemon-reload"]);
            done.push(format!("removed {}", service_path().display()));
        }
        if desktop_path().exists() {
            std::fs::remove_file(desktop_path())?;
            done.push(format!("removed {}", desktop_path().display()));
        }
        Ok(done)
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback))
}

fn service_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("systemd/user").join(SERVICE)
}

fn desktop_path() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("applications/kishi.desktop")
}

/// The installed binary, or this one when running from a build folder.
fn exe() -> PathBuf {
    let installed = home().join(".local/bin/kishi");
    match std::env::current_exe() {
        Ok(p) if p.exists() => p,
        _ => installed,
    }
}

/// `ExecStart` path: `%h/...` when the binary lives in the home folder.
fn exec_path(exe: &Path) -> String {
    match exe.strip_prefix(home()) {
        Ok(rel) if !home().as_os_str().is_empty() => format!("%h/{}", rel.display()),
        _ => exe.display().to_string(),
    }
}

/// Quote a path for a systemd `ExecStart=` or a desktop-entry `Exec=` line when needed.
fn quoted(s: &str) -> String {
    if s.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\') {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

fn service_text(exe: &Path) -> String {
    format!(
        "[Unit]\n\
         Description=kishi popup\n\
         PartOf=graphical-session.target\n\
         After=graphical-session.target\n\
         \n\
         [Service]\n\
         ExecStart={} daemon\n\
         Restart=on-failure\n\
         RestartSec=2\n\
         \n\
         [Install]\n\
         WantedBy=graphical-session.target\n",
        quoted(&exec_path(exe))
    )
}

fn desktop_text(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=kishi\n\
         Comment=Ask about selected text\n\
         Exec={}\n\
         Terminal=false\n\
         NoDisplay=false\n\
         Categories=Development;Education;\n",
        quoted(&exe.display().to_string())
    )
}

fn systemctl(args: &[&str]) -> Result<String> {
    let out = Command::new("systemctl").arg("--user").args(args).output().context("systemctl")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() && !(args.first() == Some(&"is-enabled") || args.first() == Some(&"is-active")) {
        bail!("systemctl --user {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(text)
}

/// Is `graphical-session.target` active (Hyprland started through uwsm or similar)?
fn session_target_active() -> bool {
    systemctl(&["is-active", "graphical-session.target"]).is_ok_and(|s| s == "active")
}

fn is_enabled() -> bool {
    systemctl(&["is-enabled", SERVICE]).is_ok_and(|s| s == "enabled")
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::read_to_string(path).ok().as_deref() != Some(text) {
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// Write the service and enable it for the next login (it isn't started now; the daemon
/// that called this is already running).
fn enable() -> Result<()> {
    if !session_target_active() {
        bail!("Start at login needs a session with graphical-session.target (e.g. Hyprland through uwsm)");
    }
    write(&service_path(), &service_text(&exe()))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", SERVICE])?;
    Ok(())
}

fn disable() -> Result<()> {
    if service_path().exists() {
        systemctl(&["disable", SERVICE])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_file() {
        let home = home();
        let t = service_text(&home.join(".local/bin/kishi"));
        assert!(t.contains("ExecStart=%h/.local/bin/kishi daemon\n"));
        assert!(t.contains("WantedBy=graphical-session.target"));
        assert!(t.contains("PartOf=graphical-session.target"));
        assert!(t.contains("Restart=on-failure"));
        let t = service_text(Path::new("/opt/my apps/kishi"));
        assert!(t.contains("ExecStart=\"/opt/my apps/kishi\" daemon"));
    }

    #[test]
    fn desktop_file() {
        let t = desktop_text(Path::new("/home/u/.local/bin/kishi"));
        assert!(t.starts_with("[Desktop Entry]\nType=Application\nName=kishi\n"));
        assert!(t.contains("Exec=/home/u/.local/bin/kishi\n"));
        assert!(t.contains("NoDisplay=false"));
        assert!(!t.contains("Icon="), "no icon");
    }
}
