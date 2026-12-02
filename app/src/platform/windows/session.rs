//! Windows: start at login through the `Run` registry key, and a Start menu shortcut as the
//! launcher entry.

use std::path::PathBuf;

use anyhow::{Context as _, Result, bail};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface as _};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};

use crate::platform::Session;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "kishi";

/// The `Run` registry key and a Start menu shortcut.
pub struct Startup;

impl Session for Startup {
    fn start_at_login_available(&self) -> bool {
        true
    }

    fn start_at_login(&self) -> bool {
        run_value().is_some()
    }

    fn set_start_at_login(&self, on: bool) -> Result<()> {
        if on { set_run_value(&run_command()) } else { delete_run_value() }
    }

    /// No service manager: the caller starts the app itself.
    fn start_app(&self) -> bool {
        false
    }

    fn write_launcher(&self) -> Result<()> {
        write_shortcut(&shortcut_path()?, &super::super::app_exe())
    }

    fn remove(&self) -> Result<Vec<String>> {
        let mut done = Vec::new();
        if run_value().is_some() {
            delete_run_value()?;
            done.push("kishi no longer starts at login".into());
        }
        let link = shortcut_path()?;
        if link.exists() {
            std::fs::remove_file(&link)?;
            done.push(format!("removed {}", link.display()));
        }
        Ok(done)
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// `"C:\...\kishi.exe" daemon`, as the `Run` key runs it at login.
fn run_command() -> String {
    format!("\"{}\" daemon", super::super::app_exe().display())
}

/// Open the `Run` key with `access`; closed when dropped.
struct RunKey(HKEY);

impl RunKey {
    fn open(access: u32) -> Option<Self> {
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: a valid null-terminated key name and an out-parameter.
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, access, &mut key) };
        (r == ERROR_SUCCESS).then_some(Self(key))
    }
}

impl Drop for RunKey {
    fn drop(&mut self) {
        // SAFETY: opened by `RunKey::open`.
        unsafe { RegCloseKey(self.0) };
    }
}

/// The command kishi's `Run` value holds, if it has one.
fn run_value() -> Option<String> {
    let key = RunKey::open(KEY_QUERY_VALUE)?;
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its byte length match.
    let r = unsafe { RegQueryValueExW(key.0, wide(VALUE).as_ptr(), std::ptr::null(), std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2)]).trim_end_matches('\0').to_string())
}

fn set_run_value(command: &str) -> Result<()> {
    let key = RunKey::open(KEY_SET_VALUE).context("couldn't open the Run registry key")?;
    let data = wide(command);
    // SAFETY: `data` is a null-terminated UTF-16 string of the given byte length.
    let r = unsafe { RegSetValueExW(key.0, wide(VALUE).as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) };
    if r != ERROR_SUCCESS {
        bail!("couldn't turn on start at login (error {r})");
    }
    Ok(())
}

fn delete_run_value() -> Result<()> {
    let Some(key) = RunKey::open(KEY_SET_VALUE) else { return Ok(()) };
    // SAFETY: a valid null-terminated value name.
    unsafe { RegDeleteValueW(key.0, wide(VALUE).as_ptr()) };
    Ok(())
}

/// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\kishi.lnk`.
fn shortcut_path() -> Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").context("APPDATA isn't set")?;
    Ok(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\kishi.lnk"))
}

/// A shortcut at `link` that runs `exe` with no arguments (which opens the popup).
fn write_shortcut(link: &std::path::Path, exe: &std::path::Path) -> Result<()> {
    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // SAFETY: COM is initialized on this thread first; every call returns a Result.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).context("creating a shortcut")?;
        shell_link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        shell_link.SetDescription(&HSTRING::from("Ask about selected text"))?;
        if let Some(dir) = exe.parent() {
            shell_link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        shell_link.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)?;
    }
    Ok(())
}
