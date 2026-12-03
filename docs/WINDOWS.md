# Windows: what's built, what to check, what to fix

> Part of the kishi docs ([HANDOFF.md](HANDOFF.md) is the overall state; this file is the
> Windows port in full). Paths are relative to the repository root. Written 2026-12-03.
>
> **`docs/` is gitignored.** On a Windows PC, copy this folder over with the clone, or the
> session there won't have it.

## 1. Where it stands

The Windows backend is **built and works in a Windows 11 VM** (QEMU/KVM on the Linux
machine, `vm/`). It has **not yet run on real Windows hardware**. Everything in §4 marked
"VM ✅" passed in the VM; everything else is unchecked.

| Piece | Status |
|---|---|
| The popup draws, clipped to the card, opaque card | VM ✅ |
| `Ctrl+Space` hotkey, popup at the pointer, takes focus, Esc returns focus | VM ✅ |
| Selection: UI Automation, Ctrl+C fallback with the clipboard restored | VM ✅ (Notepad, Edge, Windows Terminal) |
| Replace (paste into the source window) | VM ✅ (Notepad) |
| Start at login, Start menu shortcut, Remove from this computer | VM ✅ |
| `install.ps1` | VM ✅ except the build step (no Rust in the VM) |
| `api_key_cmd` through `cmd` | VM ✅ (unit and CLI tests, live in the app) |
| 150% scaling, flipped placement | VM ✅ |
| Speed | ❌ ~190–235 ms per open in the VM (Linux: 28–32 ms); needs real hardware to judge |
| Native release build, real GPU, physical keys, IME, multiple monitors, blur | not checked |

### Commits (all on `main`, not pushed as of writing)

| Commit | What |
|---|---|
| `877fd64` | `static_vcruntime` (bundles `VCRUNTIME140.dll`); `windows_subsystem = "windows"` on `kishi` |
| `b14437e` | popup clipped to the card with `SetWindowRgn`; opaque card outside Linux |
| `7d10699` | `RegisterHotKey`; capture (foreground window, pointer, monitor); focus on open |
| `1372f6f` | selection (UI Automation + guarded Ctrl+C); Replace |
| `ae8461a` | `Session`: `Run` key, Start menu shortcut, removal; `app_exe()` on Windows |
| `5bae02f` | `api_key_cmd` through `cmd /d /s /c`; the CLI mock checks the key |
| `b3ee4f2` | `install.ps1`; README Windows section |

## 2. How the Windows code works

### Files
| File | What |
|---|---|
| `app/src/platform/windows/mod.rs` | `Desktop`: the hotkey thread, capture, Replace, `bring_to_front` |
| `app/src/platform/windows/selection.rs` | Reading the selection (UI Automation, then the guarded Ctrl+C) |
| `app/src/platform/windows/clipboard.rs` | Clipboard save/restore/set, `SendInput` Ctrl+letter, the copy fallback |
| `app/src/platform/windows/session.rs` | `Session`: `Run` registry value, Start menu `.lnk`, removal |
| `app/src/platform/mod.rs` | picks the Windows `Desktop`/`Session`; `app_exe()` prefers `%LOCALAPPDATA%\Programs\kishi\kishi.exe` |
| `app/src/ui/popup.rs` | `hwnd()`, `clip_to_card()` (window region), the call to `bring_to_front` after open, close on deactivation |
| `app/src/ui/theme.rs` | `card_bg()`: opaque outside Linux |
| `app/src/main.rs` | `windows_subsystem = "windows"` |
| `app/build.rs` | `static_vcruntime::metabuild()` |
| `agent/src/auth/keys.rs` | `shell()`: `sh -c` on Unix, `cmd /d /s /c` on Windows |
| `install.ps1` | build, copy to `%LOCALAPPDATA%\Programs\kishi`, Start menu shortcut, restart if start-at-login is on |

Dependencies (Windows only): `windows-sys 0.61` (Win32 calls), `windows 0.62` (COM: UI
Automation, `IShellLinkW`; the version GPUI already uses), `raw-window-handle 0.6`;
build dependency `static_vcruntime` (no-op elsewhere).

### The flow
1. **Hotkey.** `RegisterHotKey` on a dedicated thread with a message loop
   (`GetMessageW`). Register/unregister requests reach it through a channel plus a
   `WM_APP+1` thread message. `WM_HOTKEY` → `ipc::send("toggle")` to kishi's own socket
   (named pipe `kishi-<USERNAME>`), the same path as running `kishi`.
2. **Capture** (on the socket thread, before the popup exists):
   - foreground window: `GetForegroundWindow`, title, PID; "class" = the exe's file stem
     lowercased (`notepad`, `msedge`, `windowsterminal`), which decides the quote font
     (`ui/quote.rs::is_prose_app`)
   - pointer and the monitor's **work area** in GPUI logical pixels (physical ÷ the
     monitor's DPI scale from `GetDpiForMonitor`); `KISHI_POINTER=x,y` overrides
   - selection (below)
3. **Selection.** On its own thread with a **300 ms** limit:
   - UI Automation: focused element → password field? skip → `TextPattern` →
     `GetSelection` → text of each range
   - no text pattern (or no answer in time) → **Ctrl+C fallback only if** the app isn't a
     terminal (`NO_COPY_KEY` list), no Shift/Alt/Win is held (`GetAsyncKeyState`), and
     the whole clipboard can be saved (every format is plain memory, GDI formats are
     skipped since Windows makes them from the others). Then: save the clipboard, send
     Ctrl+C, wait up to 250 ms for `GetClipboardSequenceNumber` to change, read the text,
     restore the clipboard.
   - Linux's selection rules (only fresh selections, only from the focused window) aren't
     used: UI Automation reports the current selection, never a stale one.
4. **Popup.** A `WindowKind::PopUp` window (GPUI: `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`) at
   the full max height, never resized. After each layout change, `clip_to_card()` sets a
   **window region** = the card's rect (in device pixels, offset by the client area's
   inset in the window rect). That makes the rest of the window both invisible and
   click-through. Then `bring_to_front(hwnd)`.
5. **Focus.** Windows only lets the process that got the last input event take the
   foreground; a hotkey doesn't count. `bring_to_front` sends `SendInput` of a **zero
   mouse move** (counts as kishi's input, no app reacts), then `SetForegroundWindow`.
6. **Closing.** On deactivation (`observe_window_activation`) the popup closes: a click
   anywhere else closes it **and reaches that app** (unlike Linux's click catcher).
7. **Replace.** After the popup closes: `clipboard::set_text` (stays on the clipboard),
   wait ≤ 300 ms for the source window to be in front, else `bring_to_front(source)` and
   wait again, else fail with "the text is on the clipboard". Then Ctrl+V via `SendInput`.
8. **Session.** Start at login = `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
   value `kishi` = `"<app_exe>" daemon`. Start menu `%APPDATA%\Microsoft\Windows\Start
   Menu\Programs\kishi.lnk` → `app_exe()`, rewritten at every start. `start_app()` is
   false, so `kishi` (no args) starts the daemon itself (`DETACHED_PROCESS`).
9. **Keys.** `keyring` 4 uses **Windows Credential Manager**; fallback file
   `%LOCALAPPDATA%\kishi\auth.json`. `api_key_cmd` runs as `%ComSpec% /d /s /c "<cmd>"`
   (`raw_arg`, `CREATE_NO_WINDOW`).

### Data on Windows
| What | Where |
|---|---|
| Config | `%APPDATA%\kishi\config.toml` |
| Key fallback file, ChatGPT host id | `%LOCALAPPDATA%\kishi\` |
| Model cache | `%LOCALAPPDATA%\kishi\cache\models.json` |
| Binary (installed) | `%LOCALAPPDATA%\Programs\kishi\kishi.exe` |
| Start at login | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` → `kishi` |
| Start menu entry | `%APPDATA%\Microsoft\Windows\Start Menu\Programs\kishi.lnk` |
| Socket | named pipe `\\.\pipe\kishi-<USERNAME>` |

## 3. Setting up on a real Windows PC

1. **Install:** Git, `rustup` (default MSVC toolchain), and **Visual Studio Build Tools
   2022** with "Desktop development with C++" (that includes the Windows SDK, which has
   `fxc.exe`: GPUI's release build precompiles its shaders with it). The repo pins Rust
   1.100.0; rustup fetches it on the first build.
2. **Clone** and copy `docs/` in from the Linux machine.
3. **Install:** `powershell -ExecutionPolicy Bypass -File install.ps1`. Then open
   **kishi** from the Start menu → setup card.
4. **Logs for anything that misbehaves:** quit kishi (Task Manager, or
   `Get-Process kishi | Stop-Process`), then in **cmd** (PowerShell 5 doesn't stream a GUI
   program's stderr to a file):
   ```
   set KISHI_DEBUG=1
   %LOCALAPPDATA%\Programs\kishi\kishi.exe daemon 2> %TEMP%\kishi.log
   ```
   The log shows: `hotkey … registered`, `hotkey pressed`, `selection via UI Automation:
   …` / `selection via Ctrl+C: …`, `card height`, `brought 0x… to front: true`,
   `popup active: true/false`, `command → first frame N ms`, `replace: pasted …`.
5. **Scripted answers** (no model needed): `set KISHI_SCRIPT=<repo>\tests\fixtures\flow.json`
   before starting the daemon: Enter explains, any question gets a fix with a
   replacement (for Replace tests).
6. **Reset:** settings → Remove from this computer; delete `%APPDATA%\kishi` and
   `%LOCALAPPDATA%\kishi` for a true first run.
7. **Tests on Windows:** `cargo test --workspace` (the UI tests and CLI tests run there too).

## 4. The checklist

Each item: **how** to check it, what's **expected**, and **if it fails**, where to look.
Tick with `[x]` and a dated note.

### 4.1 Build and install
- [ ] **Native release build.** `install.ps1` (`cargo build --release -p kishi`).
  Expected: builds; GPUI's `build.rs` runs `fxc.exe`. If it fails with "Failed to find
  fxc.exe": the Windows SDK is missing; `GPUI_FXC_PATH` can point at it. (Cross-compiled
  release builds from Linux can't do this; see §6.)
- [ ] **Runs on a clean user account** (no Visual C++ Redistributable). Expected: starts.
  If `VCRUNTIME140.dll was not found`: `static_vcruntime` didn't apply (`app/build.rs`).
- [ ] **`cargo install --git <repo> kishi --bin kishi`** (with `cargo +1.100.0`). Expected:
  installs to `~\.cargo\bin\kishi.exe` and runs. Note `app_exe()` prefers
  `%LOCALAPPDATA%\Programs\kishi\kishi.exe` if both exist.
- [ ] **Reinstall over a running kishi.** Expected: `install.ps1` stops it, replaces the exe,
  restarts it if start at login is on.
- [ ] **SmartScreen / Defender.** An unsigned exe built locally normally isn't flagged;
  note if Defender quarantines it or slows its start.

### 4.2 First run and settings
- [ ] Start menu → kishi → **setup card** (VM ✅). Choose a model; Start at login.
- [ ] **Shortcut change** in settings (press a new combination). Expected: applied at once
  (`apply_shortcut` → re-register). If it says "already used by another app": a real
  conflict (e.g. `Ctrl+Alt+…` used by a driver tool). Test a combination with Win
  (`Win+Shift+K`) too; Windows reserves many `Win+` keys.
- [ ] **Shortcut while kishi isn't running yet** after a fresh login with start at login
  off: nothing should happen (expected; no service).
- [ ] **API key pasted in settings** lands in **Credential Manager** (Control Panel →
  Credential Manager → Windows Credentials → entries for kishi). If not, it went to
  `%LOCALAPPDATA%\kishi\auth.json` (log: `keyring write failed`).
- [ ] **ChatGPT sign-in from settings.** The browser opens (`rundll32 url.dll,…`), the
  loopback listener on `127.0.0.1:1455` completes it. Watch for a **Windows Firewall
  prompt** (loopback shouldn't need one). **Likely problem:** the tokens are saved as
  one JSON entry (ID + access + refresh token) and Credential Manager caps a secret at
  **2,560 bytes**; the write probably fails and falls back to `auth.json` (log:
  `keyring write failed`). Fix: split the tokens into several entries, or encrypt the
  fallback file with DPAPI (`CryptProtectData`), which is the Windows norm.
- [ ] **ChatGPT sign-out** (never tested live anywhere).
- [ ] **`api_key_cmd`** with a real tool (e.g. 1Password `op read op://…`, `bw get
  password …`, or `type C:\path\key.txt`). Expected: no console flash, key used. (VM ✅
  with `echo`/`ping`.) A tool that prompts for a password can't (stdin is closed).
- [ ] **Remove from this computer** (VM ✅).

### 4.3 Hotkey and focus
- [ ] **Physical `Ctrl+Space`** over several apps (VM ✅ with QEMU keys, which Windows
  treats as hardware). Expected: popup at the pointer, typing goes to it.
- [ ] **Focus.** If typing goes to the app behind: check the log for `brought … to front:
  false` or `popup active: true` then `false`. Tried and rejected (VM): GPUI's
  `activate_window` (taps Alt: the app behind shows its keyboard hints) and
  `AttachThreadInput` (activation then an immediate deactivation, which closes the popup).
  Next ideas if the zero-move trick fails on real hardware: `AllowSetForegroundWindow`
  from the hotkey thread, or calling `SetForegroundWindow` from the hotkey thread itself.
- [ ] **Esc** returns focus to the app with its selection intact (VM ✅ in Notepad).
- [ ] **Toggle:** `Ctrl+Space` again closes it (VM ✅).
- [ ] **Click outside** closes it and the click reaches the app (VM ✅).
- [ ] **Over a fullscreen app / game, the lock screen, UAC prompts:** popup shouldn't
  appear over UAC/lock (it can't); over a fullscreen video it should.
- [ ] **Elevated (Run as administrator) windows.** UIPI blocks a normal process from
  reading their UI Automation selection and from `SendInput` into them. Expected: no
  quote; Replace fails with "the text is on the clipboard". Decide whether to say so in
  the popup.

### 4.4 Reading the selection
Check each app: select text, `Ctrl+Space`; the quote should match. Log says which path.

| App | Expected path | Status |
|---|---|---|
| Notepad | UI Automation | VM ✅ |
| Windows Terminal (PowerShell, cmd, WSL) | UI Automation; **never Ctrl+C** | VM ✅ |
| Edge | Ctrl+C fallback, clipboard restored | VM ✅ |
| Chrome, Firefox, Brave | ? (Chromium may answer UI Automation on its own after the first query) | |
| VS Code, Zed for Windows, other Electron apps | ? (Electron often has no text pattern until a screen reader is detected → fallback) | |
| JetBrains IDEs (Java) | ? (Java Access Bridge; likely fallback) | |
| Word, Outlook, OneNote | UI Automation expected | |
| Acrobat / Edge PDF / SumatraPDF | ? | |
| Old conhost window (`conhost.exe` directly) | UI Automation or nothing; never Ctrl+C | |
| Neovim/Vim in a terminal | the terminal's selection (UI Automation) | |
| Password field (a browser login, Windows Hello prompt) | **nothing** | |

Also check:
- [ ] **Clipboard restored** after the fallback, with rich content on it (copy formatted
  text from Word, or an image from Paint, before selecting in Edge). Expected: pasting
  afterwards gives the original. With an image, the fallback may skip (a format it
  can't save) — expected: no quote rather than a lost image.
- [ ] **Clipboard history (Win+V)** gets an extra entry from the fallback's copy (known).
  Possible fix: mark the restore with the `ExcludeClipboardContentFromMonitorProcessing`
  or `CanIncludeInClipboardHistory = 0` format; the app's own copy can't be hidden.
- [ ] **Clipboard managers / cloud clipboard** (Ditto, Windows "sync across devices") see
  the temporary copy (known; same limit).
- [ ] **Shortcut with Shift/Alt/Win** (if the user picks one) + an app without UI
  Automation: no quote (the fallback refuses while those keys are held). If that matters,
  wait for the shortcut keys to be released before copying (costs time before the popup).
- [ ] **A hung app:** UI Automation gives up after 300 ms; the popup opens without a quote.
- [ ] **Very long selections** are cut to 20,000 characters.
- [ ] **Text with Windows line endings** (`\r\n`) shows as normal lines in the quote.

### 4.5 Replace
- [ ] Notepad (VM ✅), VS Code, a browser textarea, Word: the selection is replaced,
  `Ctrl+Z` undoes it.
- [ ] **Read-only text** (a web page): nothing happens, the text is on the clipboard.
- [ ] **Terminals:** Windows Terminal pastes on `Ctrl+V` (unlike Linux terminals). Decide
  whether that's fine (it types the fix at the prompt, not over a selection).
- [ ] **Source window closed** before Replace: fails cleanly, text on the clipboard.
- [ ] **Selection survives the popup** in each app (some apps clear it on focus loss; then
  the paste lands at the cursor — same as a manual paste).

### 4.6 The popup on screen
- [ ] **Placement** near each screen edge and corner; below vs flipped above (VM ✅ flip).
  GPUI moves a window to a default spot if its bounds don't fit the display
  (`check_given_bounds`): watch for the popup jumping to the centre near edges.
- [ ] **Taskbar on the left, top or auto-hidden:** the work area changes; the popup should
  stay off the taskbar.
- [ ] **Scaling 100 / 125 / 150 / 175 / 200%** (VM ✅ 150%): card size, text sharpness,
  the region (no cut edges, no clickable strip outside the card), placement at the
  pointer.
- [ ] **Two monitors**, especially **different scales**. Known gap: `display_id` isn't set
  outside Linux, so GPUI converts the popup's position with the **primary** display's
  scale. Expected bug: wrong position/size on a secondary monitor with another scale.
  Fix: set `WindowOptions.display_id` to the monitor under the pointer (map the
  `HMONITOR` to GPUI's display), and/or position the window with `SetWindowPos` in
  physical pixels after creation.
- [ ] **Light and dark mode, high contrast:** the card is always dark; check it stays
  readable and the hairline border shows.
- [ ] **Blur.** The card is opaque because GPUI's `Blurred` background turned the whole
  window black in the VM and ignored the window region. Retry on a real GPU
  (`WindowBackgroundAppearance::Blurred` in `popup.rs::options` on Windows, card back to
  90% in `theme.rs`); if it works, check it's clipped to the card.
- [ ] **Corners:** the region is a plain rectangle (a rounded region has no antialiasing);
  the corner pixels are transparent but clickable. Fine unless it's visible.
- [ ] **Max height and scrolling** with a long answer; the card shouldn't pass the work
  area.
- [ ] **Settings and setup card** with long names (the headless UI tests cover layout; this
  is a visual check).

### 4.7 Speed and resources
- [ ] **Open time** with a native release build: `command → first frame` in the log, 10
  opens. VM: 190–235 ms every open (an optimized build with runtime shader compiles and
  software rendering). Target: < 50 ms. If it's slow on real hardware:
  1. find where (log timestamps: `hotkey pressed` → `selection via` → `card height`)
  2. likely window + renderer creation per open; fix by **keeping one hidden popup
     window** and moving/showing it (`SetWindowPos` with the HWND) instead of creating one
     each time, or by a warm-up like Linux's (`popup::warm_up` is a no-op outside Linux)
- [ ] **Idle CPU 0%** (Task Manager details: kishi at 0 with nothing open; the hotkey thread
  sleeps in `GetMessageW`).
- [ ] **Memory** idle and while answering (Linux: ~25 MB own memory idle).
- [ ] **UI Automation time** per app (log); some apps are slow to answer.

### 4.8 Lifecycle
- [ ] **Start at login** after a real reboot (VM ✅), and after sign-out/sign-in.
- [ ] **Sleep/resume, lock/unlock:** the hotkey still works.
- [ ] **Two users on one PC** (fast user switching): each has their own kishi (per-user
  pipe name).
- [ ] **kishi crashes:** no service restarts it (unlike systemd's `Restart=on-failure`);
  the next `kishi` launch starts it. Decide whether that's enough.

### 4.9 Input
- [ ] **IME** (Japanese, Chinese, Korean) in the popup's input: composition shows, commits.
- [ ] **Keyboard layouts** (AZERTY, German): the shortcut is a virtual-key code (layout
  independent for Space and letters A–Z as VK codes); check `Ctrl+,` and typing.
- [ ] **Middle click** paste (Linux primary selection): not a Windows concept; check it
  does nothing harmful.

### 4.10 Project detection
- [ ] Windows has no `/proc`, so detection is title → file search → content search →
  recent. Default `search_roots = ["~/code"]` (expands to `%USERPROFILE%\code`). Check
  with VS Code (title has the file name) and a terminal in a project.

## 5. Known gaps and the fixes in mind

| Gap | Fix to try |
|---|---|
| Speed (§4.7) | reuse one hidden window; or a warm-up |
| Multi-monitor with mixed scales (§4.6) | set `display_id`; or `SetWindowPos` in physical pixels |
| ChatGPT tokens vs Credential Manager's 2,560-byte limit (§4.2) | split entries, or DPAPI-encrypt `auth.json` |
| `auth.json` fallback isn't restricted on Windows (0600 is Unix-only) | DPAPI, or set an ACL for the user only |
| Clipboard history records the fallback's copy (§4.4) | exclusion formats on restore |
| Fallback refuses with Shift/Alt/Win held (§4.4) | wait for key release first |
| No blur (§4.6) | retry `Blurred` on real hardware |
| Elevated windows (§4.3) | say so in the popup |
| No restart after a crash (§4.8) | maybe nothing; or a tiny watchdog |
| No code signing; SmartScreen on downloaded builds | only matters for distribution (decided: no installer) |

## 6. Working from the Linux machine (the VM)

Everything above "VM ✅" was checked this way; use it to iterate before a hardware pass.

- **Start:** `vm/start.sh` (headless; VNC `127.0.0.1:5930` to watch). Reinstall Windows
  from scratch: delete `vm/win11.qcow2`, recreate it (`qemu-img create -f qcow2 … 80G`),
  copy a fresh `OVMF_VARS`, `vm/start.sh install`, then tap Enter at "press any key".
  `vm/make-unattend.py` writes the answer file (local admin `kishi`, password in
  `vm/password.txt`, auto-logon, OpenSSH with `vm/ssh_key`).
- **Commands:** `vm/ssh.sh '<powershell>'`. **Programs on the desktop:** `vm/gui.sh 'C:\…\x.exe' args`
  (a one-off scheduled task; SSH sessions can't show windows). **Screen and input:**
  `vm/qmp.py shot FILE.png | key ctrl-spc | type 'text' | click X Y` (type slowly; QEMU
  keys are hardware keys to Windows, so the hotkey fires).
- **Build:** `XWIN_ACCEPT_LICENSE=1 cargo xwin build --target x86_64-pc-windows-msvc -p kishi`
  (debug only: a cross-compiled release build fails because GPUI's `build.rs` only runs
  `fxc.exe` on Windows; `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true … --release` gives an
  optimized build that compiles shaders at runtime). Debug builds read GPUI's shaders
  from `CARGO_MANIFEST_DIR`, a Linux path that Windows reads as `C:\home\spandan\…`; the
  VM has `shaders.hlsl` and `alpha_correction.hlsl` copied there.
- **Run kishi there:** copy to `C:\kishi\`; `vm/gui.sh powershell.exe -WindowStyle Hidden
  -ExecutionPolicy Bypass -File C:\kishi\daemon.ps1` (debug log at `C:\kishi\daemon.log`,
  scripted `flow.json`); `C:\kishi\dev.ps1 TEXT` opens a `kishi-dev dev` popup.
- **Tests there:** `vm/cli-tests.sh` (CLI tests with this machine's paths mirrored under
  `C:\home\…`). Unit tests: `cargo xwin test … --no-run`, copy the exe, run with a filter;
  the agent's test exe needs `RUSTFLAGS="-C target-feature=+crt-static"` (only `app` has
  `static_vcruntime`).
- **Gotchas:** Windows' OpenSSH firewall rule is Private-only (the answer file now opens
  it); a scheduled task won't start while its last run is still going (hence one task per
  launch); the VM drops fast keystrokes; it has no GPU (acrylic is black, rendering is
  software).
- **Current VM state:** kishi at `C:\kishi\kishi.exe` (an optimized runtime-shader build),
  config with `model = "inception/mercury-3"` (no key there), start at login off, display
  scaling set back to 100% from the next sign-in.

## 7. Rules while working on this

- **Linux must keep working.** After any change to popup or platform code: `tests/check.sh`
  and the desktop set (`focus`, `replace`, `flow`, `lifecycle`, `sizing`) on Hyprland,
  with nothing else running (a build in parallel made `focus.sh` fail once). New text in
  the popup gets a headless UI test (`app/src/ui/popup/tests.rs`).
- **Windows checks:** `cargo xwin clippy --target x86_64-pc-windows-msvc -p kishi --all-targets -- -D warnings`
  before committing; CI also runs clippy and tests on Windows.
- **Stop at the first failure** in check-and-commit sequences (`set -e`); two commits
  once went in broken because a chain carried on past a clippy error.
- **Commit, don't push**, logical one-line commits in the repo's style.
- **Decided:** no Windows installer (`install.ps1`, `cargo install` or a package manager);
  cross-compiling with `cargo-xwin` from Linux (Microsoft's CRT/SDK license accepted);
  `static_vcruntime` over `.cargo/config.toml` `+crt-static` (it also covers `cargo install`).
