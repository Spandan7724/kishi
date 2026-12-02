//! API keys: resolved per request in the order keyring → `api_key_cmd` → environment
//! variable. Saved keys go to the system keyring (Secret Service), with a 0600 file
//! fallback at `~/.local/share/kishi/auth.json`.

use std::collections::BTreeMap;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use crate::{Error, Result};

const SERVICE: &str = "kishi";

/// Where secrets live. The system implementation uses the keyring; tests use memory.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
    /// A one-line note when secrets can't go to the keyring (shown in settings).
    fn note(&self) -> Option<String> {
        None
    }
}

/// The keyring, falling back to a 0600 file when no Secret Service is available.
pub struct SystemStore {
    file: PathBuf,
    lock: Mutex<()>,
}

impl Default for SystemStore {
    fn default() -> Self {
        Self { file: crate::paths::data_dir().join("auth.json"), lock: Mutex::new(()) }
    }
}

impl SystemStore {
    fn entry(key: &str) -> Option<keyring::Entry> {
        if std::env::var_os("KISHI_NO_KEYRING").is_some() {
            return None;
        }
        keyring::Entry::new(SERVICE, key).ok()
    }

    fn read_file(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(&self.file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn write_file(&self, map: &BTreeMap<String, String>) -> Result<()> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if map.is_empty() {
            let _ = std::fs::remove_file(&self.file);
            return Ok(());
        }
        let tmp = self.file.with_extension("json.tmp");
        // Owner-only on Unix; on Windows the user's profile folder is already private.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut f = options.open(&tmp)?;
        f.write_all(serde_json::to_string_pretty(map)?.as_bytes())?;
        f.sync_all()?;
        #[cfg(unix)]
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&tmp, &self.file)?;
        Ok(())
    }
}

impl SecretStore for SystemStore {
    fn get(&self, key: &str) -> Option<String> {
        if let Some(e) = Self::entry(key) {
            match e.get_password() {
                Ok(v) => return Some(v),
                Err(keyring::Error::NoEntry) => {}
                Err(err) => crate::debug!("keyring unavailable ({err}); using the file fallback"),
            }
        }
        let _g = self.lock.lock().unwrap();
        self.read_file().remove(key)
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        if let Some(e) = Self::entry(key) {
            match e.set_password(value) {
                Ok(()) => {
                    // Drop any older copy in the fallback file.
                    let _g = self.lock.lock().unwrap();
                    let mut map = self.read_file();
                    if map.remove(key).is_some() {
                        self.write_file(&map)?;
                    }
                    return Ok(());
                }
                Err(err) => crate::debug!("keyring write failed ({err}); using the file fallback"),
            }
        }
        let _g = self.lock.lock().unwrap();
        let mut map = self.read_file();
        map.insert(key.to_string(), value.to_string());
        self.write_file(&map)
    }

    fn delete(&self, key: &str) -> Result<()> {
        if let Some(e) = Self::entry(key) {
            match e.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(err) => crate::debug!("keyring delete failed ({err})"),
            }
        }
        let _g = self.lock.lock().unwrap();
        let mut map = self.read_file();
        if map.remove(key).is_some() {
            self.write_file(&map)?;
        }
        Ok(())
    }

    fn note(&self) -> Option<String> {
        if Self::entry("probe").is_some_and(|e| matches!(e.get_password(), Ok(_) | Err(keyring::Error::NoEntry))) {
            None
        } else {
            Some(format!("No keyring found; keys are saved in {} (readable only by you)", self.file.display()))
        }
    }
}

#[derive(Default)]
pub struct MemoryStore(Mutex<BTreeMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    Keyring,
    Command,
    Env,
}

pub fn store_key(provider_id: &str) -> String {
    format!("key:{provider_id}")
}

/// `api_key_cmd` as the system shell runs it: `sh -c` on Unix, `cmd /c` on Windows.
#[cfg(not(windows))]
fn shell(cmd: &str) -> Command {
    let mut c = Command::new("sh");
    c.arg("-c").arg(cmd);
    c
}

/// `cmd.exe /d /s /c "<cmd>"`: `/d` skips the user's AutoRun commands (their output would
/// become part of the key), `/s` keeps the command's own quotes. The line is passed as is:
/// Rust's argument escaping is for programs that parse arguments like C, which cmd doesn't.
/// No console window: kishi is a GUI program, so cmd would otherwise open one.
#[cfg(windows)]
fn shell(cmd: &str) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut c = Command::new(std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into()));
    c.raw_arg(format!("/d /s /c \"{cmd}\"")).creation_flags(CREATE_NO_WINDOW);
    c
}

/// Run `api_key_cmd` through the system shell; the trimmed stdout is the key.
pub fn run_key_cmd(cmd: &str) -> Result<String> {
    let out = shell(cmd).output().map_err(|e| Error::new(format!("api_key_cmd: {e}")))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).lines().map(str::trim).find(|l| !l.is_empty()).map(|l| format!(": {l}")).unwrap_or_default();
        return Err(Error::new(format!("api_key_cmd failed ({}){why}", out.status)));
    }
    let key = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if key.is_empty() { Err(Error::new("api_key_cmd printed nothing")) } else { Ok(key) }
}

/// Resolve a provider's key: keyring → `api_key_cmd` → environment variable.
pub fn resolve(
    store: &dyn SecretStore,
    provider_id: &str,
    api_key_cmd: Option<&str>,
    env_var: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<(String, KeySource)> {
    if let Some(k) = store.get(&store_key(provider_id)).filter(|k| !k.trim().is_empty()) {
        return Some((k.trim().to_string(), KeySource::Keyring));
    }
    if let Some(cmd) = api_key_cmd.filter(|c| !c.trim().is_empty()) {
        match run_key_cmd(cmd) {
            Ok(k) => return Some((k, KeySource::Command)),
            Err(e) => crate::debug!("{provider_id}: {e}"),
        }
    }
    let var = env_var?;
    env(var).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).map(|v| (v, KeySource::Env))
}

pub fn process_env(var: &str) -> Option<String> {
    std::env::var(var).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_order() {
        let store = MemoryStore::default();
        let env = |v: &str| (v == "X_API_KEY").then(|| "from-env".to_string());
        assert_eq!(resolve(&store, "x", None, Some("X_API_KEY"), &env), Some(("from-env".into(), KeySource::Env)));
        assert_eq!(resolve(&store, "x", Some("echo from-cmd"), Some("X_API_KEY"), &env), Some(("from-cmd".into(), KeySource::Command)));
        assert_eq!(resolve(&store, "x", Some("false"), Some("X_API_KEY"), &env).unwrap().1, KeySource::Env);
        store.set(&store_key("x"), "from-keyring").unwrap();
        assert_eq!(resolve(&store, "x", Some("echo from-cmd"), Some("X_API_KEY"), &env), Some(("from-keyring".into(), KeySource::Keyring)));
        assert_eq!(resolve(&store, "y", None, Some("Y_API_KEY"), &env), None);
    }

    #[test]
    fn key_command_runs_in_the_system_shell() {
        assert_eq!(run_key_cmd("echo sk-plain").unwrap(), "sk-plain");
        let failed = run_key_cmd("exit 3").unwrap_err().to_string();
        assert!(failed.contains("api_key_cmd failed") && failed.contains('3'), "{failed}");
        // Each shell's own syntax works: variables, chaining, quotes passed through as written.
        #[cfg(not(windows))]
        {
            assert_eq!(run_key_cmd("K=sk-var; echo \"$K\"").unwrap(), "sk-var");
            assert_eq!(run_key_cmd("echo 'a b'").unwrap(), "a b");
            assert!(run_key_cmd("true").unwrap_err().to_string().contains("printed nothing"));
        }
        #[cfg(windows)]
        {
            assert_eq!(run_key_cmd("echo %ComSpec%").unwrap(), std::env::var("ComSpec").unwrap());
            assert_eq!(run_key_cmd("echo first>nul & echo sk-second").unwrap(), "sk-second");
            assert_eq!(run_key_cmd("echo \"a b\"").unwrap(), "\"a b\"");
            assert!(run_key_cmd("type nul").unwrap_err().to_string().contains("printed nothing"));
        }
    }

    #[test]
    fn file_fallback_is_private() {
        let dir = crate::tools::tempdir::Dir::new("keys");
        let s = SystemStore { file: dir.path().join("auth.json"), lock: Mutex::new(()) };
        // Force the file path (no keyring in this test).
        unsafe { std::env::set_var("KISHI_NO_KEYRING", "1") };
        s.set("key:t", "secret").unwrap();
        #[cfg(unix)]
        assert_eq!(std::fs::metadata(dir.path().join("auth.json")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(s.get("key:t").as_deref(), Some("secret"));
        s.delete("key:t").unwrap();
        assert_eq!(s.get("key:t"), None);
        assert!(!dir.path().join("auth.json").exists());
    }
}
