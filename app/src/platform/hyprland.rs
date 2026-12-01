use std::io::Write;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};

use serde_json::Value;

use super::shortcut::{Mods, Shortcut};
use super::{Capture, Desktop, Monitor, WindowInfo, selection};

/// The focused window, kept current from the event socket while the app runs.
static ACTIVE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Hyprland, driven through `hyprctl`, `wl-clipboard` and `wtype`.
pub struct Hyprland;

impl Desktop for Hyprland {
    fn capture(&self) -> Capture {
        capture()
    }

    fn paste_into(&self, source: Option<&WindowInfo>, text: &str) -> anyhow::Result<()> {
        paste_into(source, text)
    }

    fn apply_shortcut(&self, shortcut: &str) -> anyhow::Result<()> {
        apply(shortcut, false)
    }

    fn keep_applied(&self, shortcut: Box<dyn Fn() -> String + Send>) {
        *ACTIVE.lock().unwrap() = active_address();
        watch_events(move || {
            if let Err(e) = apply(&shortcut(), true) {
                eprintln!("kishi: {e:#}");
            }
        });
        // The first event reports the selection that already existed: its window is unknown.
        let mut first = true;
        let watching = super::wayland::watch_primary(move || {
            let window = if first { None } else { ACTIVE.lock().unwrap().clone() };
            first = false;
            selection::changed(window);
        });
        if watching {
            selection::watching();
        }
    }

    fn remove(&self) -> Vec<String> {
        unbind_all(&binds());
        let _ = eval(lua_disable_blur());
        vec!["removed the shortcut and blur rule from this Hyprland session".into()]
    }
}

/// Longest selection kept; anything longer is cut.
const MAX_SELECTION_CHARS: usize = 20_000;

/// Log a failing helper tool once per process (with `KISHI_DEBUG`), so a missing
/// `wl-paste` or `hyprctl` doesn't flood the log; the popup works without them.
fn note_failure(cmd: &str, why: &str) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap();
    if !seen.iter().any(|c| c == cmd) {
        seen.push(cmd.to_string());
        crate::debug!("{cmd}: {why}");
    }
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = match Command::new(cmd).args(args).output() {
        Ok(o) => o,
        Err(e) => {
            note_failure(cmd, &e.to_string());
            return None;
        }
    };
    if !out.status.success() {
        // wl-paste exits non-zero when nothing is selected; that isn't a failure.
        if cmd != "wl-paste" {
            note_failure(cmd, &format!("exited with {}", out.status));
        }
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn json(cmd: &str, args: &[&str]) -> Option<Value> {
    serde_json::from_str(&run(cmd, args)?).ok()
}

fn num(v: &Value, key: &str) -> f32 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.) as f32
}

/// Capture selection, focused window, pointer and monitor. The four queries run in
/// parallel so the whole capture costs about as much as the slowest one.
fn capture() -> Capture {
    let selection = thread::spawn(|| {
        run("wl-paste", &["--primary", "--no-newline", "--type", "text"])
            .map(|s| s.chars().take(MAX_SELECTION_CHARS).collect::<String>())
            .filter(|s| !s.trim().is_empty())
    });
    let window = thread::spawn(|| json("hyprctl", &["activewindow", "-j"]));
    let monitors = thread::spawn(|| json("hyprctl", &["monitors", "-j"]));
    let cursor = json("hyprctl", &["cursorpos", "-j"]);

    // KISHI_POINTER=x,y places the popup as if the pointer were there (tests).
    let forced = std::env::var("KISHI_POINTER").ok().and_then(|v| {
        let (x, y) = v.split_once(',')?;
        Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
    });
    let pointer = forced.or_else(|| cursor.as_ref().map(|c| (num(c, "x"), num(c, "y")))).unwrap_or((200., 200.));

    let window = window.join().ok().flatten().and_then(|w| {
        let address = w.get("address")?.as_str()?.to_string();
        Some(WindowInfo {
            class: w.get("class").and_then(Value::as_str).unwrap_or_default().into(),
            title: w.get("title").and_then(Value::as_str).unwrap_or_default().into(),
            pid: w.get("pid").and_then(Value::as_i64).unwrap_or(0),
            address,
        })
    });

    let monitor = monitors
        .join()
        .ok()
        .flatten()
        .and_then(|list| {
            let list = list.as_array()?.clone();
            let logical = |m: &Value| {
                let scale = num(m, "scale").max(1.);
                Monitor { x: num(m, "x"), y: num(m, "y"), width: num(m, "width") / scale, height: num(m, "height") / scale }
            };
            let (px, py) = pointer;
            list.iter()
                .map(logical)
                .find(|m| px >= m.x && px < m.x + m.width && py >= m.y && py < m.y + m.height)
                .or_else(|| list.iter().find(|m| m.get("focused").and_then(Value::as_bool) == Some(true)).map(logical))
        })
        .unwrap_or_default();

    let selection = selection::filter(selection.join().ok().flatten(), window.as_ref().map(|w| w.address.as_str()));
    crate::debug!("capture: selection {:?} chars in {:?}", selection.as_ref().map(|s| s.chars().count()), window.as_ref().map(|w| &w.address));
    Capture { selection, window, pointer, monitor, project: None }
}

fn active_address() -> Option<String> {
    json("hyprctl", &["activewindow", "-j"])?.get("address")?.as_str().map(str::to_string)
}

/// Is a kishi surface still mapped? Keys must not be sent while it holds the keyboard.
fn kishi_layer_up() -> bool {
    let Some(layers) = json("hyprctl", &["layers", "-j"]) else { return false };
    layers.as_object().is_some_and(|monitors| {
        monitors.values().any(|m| {
            m["levels"]
                .as_object()
                .is_some_and(|levels| levels.values().any(|l| l.as_array().is_some_and(|a| a.iter().any(|s| s["namespace"] == "kishi"))))
        })
    })
}

fn wait_until(limit: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if ok() {
            return true;
        }
        if start.elapsed() >= limit {
            return false;
        }
        thread::sleep(Duration::from_millis(15));
    }
}

/// Put `text` on the clipboard (where it stays), then paste it into the source window
/// with a virtual Ctrl+V, exactly like a manual paste. Keys are only sent once the popup
/// is gone and the source window is active again.
fn paste_into(source: Option<&WindowInfo>, text: &str) -> anyhow::Result<()> {
    let mut child =
        Command::new("wl-copy").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().context("wl-copy isn't available")?;
    child.stdin.take().context("wl-copy stdin")?.write_all(text.as_bytes())?;
    child.wait()?;
    let Some(source) = source else { bail!("no source window was captured; the text is on the clipboard") };
    if !wait_until(Duration::from_millis(300), || !kishi_layer_up()) {
        bail!("the popup didn't close in time; not sending keys");
    }
    if !wait_until(Duration::from_millis(300), || active_address().as_deref() == Some(source.address.as_str())) {
        let lua = format!("hl.dispatch(hl.dsp.focus({{ window = \"address:{}\" }}))", source.address);
        let _ = Command::new("hyprctl").args(["eval", &lua]).output();
        if !wait_until(Duration::from_millis(300), || active_address().as_deref() == Some(source.address.as_str())) {
            bail!("the source window isn't active; the text is on the clipboard");
        }
    }
    // Give the compositor a moment to hand keyboard focus back to the window.
    thread::sleep(Duration::from_millis(40));
    let status =
        Command::new("wtype").args(["-M", "ctrl", "v", "-m", "ctrl"]).status().context("wtype isn't available; the text is on the clipboard")?;
    if !status.success() {
        bail!("wtype failed ({status})");
    }
    crate::debug!("replace: pasted {} chars into {}", text.chars().count(), source.address);
    Ok(())
}

// ---------------------------------------------------------------- desktop integration
//
// kishi's shortcut and blur rule are applied to the running Hyprland session with
// `hyprctl eval`, never written to the user's config. A reload drops them, so a reader on
// Hyprland's event socket re-applies them on `configreloaded`.

/// Marks kishi's own bind, so it can be found again in `hyprctl binds -j`.
const BIND_DESCRIPTION: &str = "kishi";

const MODS: [(&str, u32); 4] = [("SHIFT", 1), ("CTRL", 4), ("ALT", 8), ("SUPER", 64)];

/// A Lua string literal.
fn lua_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\{}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A shell word (for `exec_cmd`, which Hyprland runs through `sh -c`).
fn shell_word(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Hyprland's modmask bits.
fn modmask(m: Mods) -> u32 {
    MODS.iter()
        .filter(|(name, _)| match *name {
            "SHIFT" => m.shift,
            "CTRL" => m.ctrl,
            "ALT" => m.alt,
            _ => m.super_,
        })
        .map(|(_, bit)| bit)
        .sum()
}

fn mods_of(mask: u32) -> Mods {
    Mods { shift: mask & 1 != 0, ctrl: mask & 4 != 0, alt: mask & 8 != 0, super_: mask & 64 != 0 }
}

/// The bind calls the global Lua function `kishi_toggle`, which runs `kishi`. Tests
/// call the same function with `hyprctl eval`, because Hyprland ignores binds for
/// virtual-keyboard input, so a key press can't be simulated.
fn lua_bind(shortcut: &str, exe: &str) -> String {
    format!(
        "kishi_toggle = function() hl.dispatch(hl.dsp.exec_cmd({})) end; hl.bind({}, kishi_toggle, {{ description = {} }})",
        lua_str(&shell_word(exe)),
        lua_str(shortcut),
        lua_str(BIND_DESCRIPTION)
    )
}

fn lua_unbind(shortcut: &str) -> String {
    format!("hl.unbind({})", lua_str(shortcut))
}

/// The blur rule for the popup's namespace. `force` creates it even if this Lua state
/// already made one (after a config reload, which drops rules).
fn lua_blur_rule(force: bool) -> String {
    let rule = "hl.layer_rule({ match = { namespace = \"^kishi$\" }, blur = true, ignore_alpha = 0.5, no_anim = true })";
    let outside = "hl.layer_rule({ match = { namespace = \"^kishi-outside$\" }, no_anim = true })";
    if force {
        format!("kishi_blur = {rule}; kishi_outside = {outside}")
    } else {
        format!("if kishi_blur == nil then kishi_blur = {rule}; kishi_outside = {outside} else kishi_blur:set_enabled(true) end")
    }
}

fn lua_disable_blur() -> &'static str {
    "if kishi_blur ~= nil then kishi_blur:set_enabled(false) end"
}

/// Run Lua in the live Hyprland session.
fn eval(lua: &str) -> anyhow::Result<()> {
    let out = match Command::new("hyprctl").args(["eval", lua]).output() {
        Ok(o) => o,
        Err(e) => {
            note_failure("hyprctl", &e.to_string());
            bail!("hyprctl isn't available");
        }
    };
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || text.starts_with("error") {
        bail!("hyprctl eval: {}", if text.is_empty() { String::from_utf8_lossy(&out.stderr).trim().to_string() } else { text });
    }
    Ok(())
}

#[derive(Clone, Debug)]
struct Bind {
    mask: u32,
    key: String,
    description: String,
    dispatcher: String,
}

fn binds() -> Vec<Bind> {
    json("hyprctl", &["binds", "-j"])
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|b| Bind {
            mask: b["modmask"].as_u64().unwrap_or(0) as u32,
            key: b["key"].as_str().unwrap_or("").to_string(),
            description: b["description"].as_str().unwrap_or("").to_string(),
            dispatcher: b["dispatcher"].as_str().unwrap_or("").to_string(),
        })
        .collect()
}

/// Who already owns this combination (not counting kishi's own bind).
fn conflict(shortcut: &str, binds: &[Bind]) -> Option<String> {
    let s = Shortcut::parse(shortcut)?;
    let mask = modmask(s.mods);
    binds
        .iter()
        .find(|b| b.mask == mask && b.key.eq_ignore_ascii_case(&s.key) && b.description != BIND_DESCRIPTION)
        .map(|b| if b.description.is_empty() { b.dispatcher.clone() } else { b.description.clone() })
}

/// Remove every runtime bind kishi made (found by its description).
fn unbind_all(binds: &[Bind]) {
    for b in binds.iter().filter(|b| b.description == BIND_DESCRIPTION) {
        let _ = eval(&lua_unbind(&Shortcut { mods: mods_of(b.mask), key: b.key.clone() }.text()));
    }
}

/// Apply the shortcut and blur to the running session. Returns `Err` with one line when
/// the shortcut is taken or Hyprland can't be reached.
fn apply(shortcut: &str, force_rule: bool) -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("finding kishi's own path")?;
    let exe = exe.to_string_lossy().replace(" (deleted)", "");
    if Shortcut::parse(shortcut).is_none() {
        bail!("{shortcut} isn't a shortcut Hyprland understands");
    }
    let current = binds();
    if let Some(owner) = conflict(shortcut, &current) {
        bail!("{shortcut} is already used by {owner}");
    }
    unbind_all(&current);
    eval(&lua_bind(shortcut, &exe))?;
    eval(&lua_blur_rule(force_rule))?;
    crate::debug!("applied shortcut {shortcut} and blur rule");
    Ok(())
}

fn event_socket() -> Option<std::path::PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(std::path::Path::new(&runtime).join("hypr").join(sig).join(".socket2.sock"))
}

/// Block on Hyprland's event socket: track the focused window, and call `on_reload` after
/// each config reload. The thread sleeps in `read`, so it costs nothing while idle.
fn watch_events(on_reload: impl Fn() + Send + 'static) {
    let Some(path) = event_socket() else {
        crate::debug!("no Hyprland event socket; reloads won't re-apply the shortcut");
        return;
    };
    thread::spawn(move || {
        use std::io::BufRead;
        loop {
            match std::os::unix::net::UnixStream::connect(&path) {
                Ok(stream) => {
                    for line in std::io::BufReader::new(stream).lines() {
                        let Ok(line) = line else { break };
                        if let Some(addr) = line.strip_prefix("activewindowv2>>") {
                            *ACTIVE.lock().unwrap() = (!addr.is_empty() && addr != ",").then(|| format!("0x{addr}"));
                        } else if line.starts_with("configreloaded>>") {
                            crate::debug!("Hyprland config reloaded; re-applying shortcut and blur");
                            on_reload();
                        }
                    }
                }
                Err(e) => crate::debug!("event socket: {e}"),
            }
            // The compositor went away or restarted; try again later.
            thread::sleep(Duration::from_secs(5));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modmasks() {
        let mask = |t: &str| modmask(Shortcut::parse(t).unwrap().mods);
        assert_eq!(mask("CTRL + Space"), 4);
        assert_eq!(mask("super+shift+k"), 65);
        assert_eq!(mask("CONTROL + ALT + F12"), 12);
        for m in [0, 1, 4, 8, 64, 77] {
            assert_eq!(modmask(mods_of(m)), m);
        }
    }

    #[test]
    fn lua_strings_are_escaped() {
        assert_eq!(lua_str(r#"a"b\c"#), r#""a\"b\\c""#);
        let l = lua_bind("CTRL + Space", "/home/u/it's here/kishi");
        assert_eq!(
            l,
            r#"kishi_toggle = function() hl.dispatch(hl.dsp.exec_cmd("'/home/u/it'\\''s here/kishi'")) end; hl.bind("CTRL + Space", kishi_toggle, { description = "kishi" })"#
        );
        assert_eq!(lua_unbind("CTRL + Space"), r#"hl.unbind("CTRL + Space")"#);
        assert!(lua_blur_rule(false).starts_with("if kishi_blur == nil"));
        assert!(lua_blur_rule(true).contains("blur = true, ignore_alpha = 0.5, no_anim = true"));
    }

    #[test]
    fn conflicts() {
        let b = |mask, key: &str, d: &str| Bind { mask, key: key.into(), description: d.into(), dispatcher: "exec".into() };
        let binds = vec![b(64, "Space", "launcher"), b(4, "Space", "kishi"), b(8, "space", "")];
        assert_eq!(conflict("SUPER + Space", &binds).as_deref(), Some("launcher"));
        assert_eq!(conflict("CTRL + Space", &binds), None, "kishi's own bind isn't a conflict");
        assert_eq!(conflict("ALT + Space", &binds).as_deref(), Some("exec"));
        assert_eq!(conflict("CTRL + SHIFT + Space", &binds), None);
    }
}
