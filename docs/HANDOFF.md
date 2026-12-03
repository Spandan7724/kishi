# Handoff: kishi (2026-12-02, after session 4)

> Part of the kishi docs ([PROJECT.md](PROJECT.md), [PLAN.md](PLAN.md), [WINDOWS.md](WINDOWS.md),
> [PROVIDERS.md](PROVIDERS.md), [TODO.md](TODO.md)). This file is the current state of
> kishi: what exists, what was decided, how it was verified, and what's left. Read it
> first. Paths are relative to the repository root (`~/code/kishi`).

## 1. Where things stand

- **v1 is done on Linux with Hyprland.** All 79 boxes in TODO.md (M0–M6) are checked.
- **Session 4 (2026-12-02):**
  - fixed four UI overflow and sizing bugs
  - replaced screenshot checks with real tests: headless UI tests that run in CI on all
    three systems, plus `sizing.sh` for what only Hyprland shows (§4)
- **macOS and Windows: groundwork only.** The whole workspace builds and passes its tests
  on both in CI, including the UI tests. Their desktop backends are still placeholders:
  the app runs, but captures nothing, pastes nothing and sets no shortcut (§6.1).
- **Windows backend: working in the VM** (hotkey, selection, Replace, start at login,
  `install.ps1`); left: speed and a pass on real hardware (§6.1).
- **Installed on this machine:**
  - `~/.local/bin/kishi`, built from the current `main` (code as of `7fc810d`)
  - the launcher entry, and the systemd user service (enabled, running from
    `~/.local/bin/kishi`)
  - the runtime `Ctrl+Space` bind and blur rule, re-applied on every start and every
    Hyprland reload
- **Your config:** `~/.config/kishi/config.toml` has `model = "inception/mercury-3"`,
  `effort = "high"`, `start_at_login = true`.
  - Inception's API shuts down on **2026-12-28**. You'll switch the model and remove the
    built-in yourself; a session should leave it alone.
  - ChatGPT was signed in earlier; tokens are in the keyring.
- **Git:**
  - `main` is at `7fc810d`, 45 commits, pushed to `https://github.com/Spandan7724/kishi`.
  - The repository is public, by choice.
  - `docs/` and `demo/` are gitignored and stay local. `demo/index.html` (the approved
    design reference) is currently **missing** from the folder.
- **CI:** green on Linux, macOS and Windows (run 46918147679).

## 2. How kishi is used

- **GUI only. There is no user command line.**
  - `kishi` with no arguments opens the popup, starting the app first if needed. The
    shortcut and the launcher entry run exactly that.
  - `kishi daemon` is internal: the login service and the first start use it.
  - Anything else prints "kishi has no command line. Open it with your shortcut…" and
    exits 2.
- **In the popup:**

  | Key | Does |
  |---|---|
  | `Enter` | ask, or explain the selection when nothing is typed |
  | `Ctrl+Enter` | replace the selection with the proposed fix |
  | `Esc`, click outside | close |
  | `Ctrl+,` | settings |
  | `Ctrl+D` | detach the detected project |
  | `Backspace` (input empty, before asking) | drop the quoted selection |
  | Middle click | paste the primary selection |

- **Which selection is shown** (`app/src/platform/selection.rs`): while the app runs, it
  watches primary-selection changes (wlr data-control) and the focused window (Hyprland
  events). A selection is offered only if:
  - it was made in the window that's focused now, and
  - it hasn't been asked about yet. Highlighting again, even the same text, makes it new.
  - Dropping it with Backspace counts as asked about.
- **Known by design:** Zed copies every selection into the primary selection, including
  search matches, so text typed into Zed's search shows up as the selection. Backspace
  drops it.
- **Long text everywhere stays inside the card:**
  - the input scrolls sideways to keep the cursor in view
  - quotes are clamped to 3 lines and end in "…"
  - answers, questions and error lines wrap
  - long model ids and project names end in "…"

## 3. Repository layout

### Workspace
- Root `Cargo.toml`: members `app`, `agent`, `tests/click-tool`; the sample projects in
  `tests/eval/projects` are excluded.
- `rust-toolchain.toml`: Rust 1.100.0, with `rustfmt` and `clippy`.
- `rustfmt.toml`: `max_width = 150`, `use_small_heuristics = "Max"`.
- GPUI comes from Zed's git repository at a pinned commit (`7ac54b3`). The crates.io
  `gpui` (0.2.2) has no layer shell; decision in §5.
- **Dev-dependencies only** (never in the shipped binary):
  - GPUI's `test-support` and `bench-support` features
  - `gpui_wgpu`, for its cosmic-text text system

### `agent/` (`kishi-agent`, no UI dependency)
| File | What |
|---|---|
| `lib.rs` | `AgentCommand`/`AgentEvent`/`AskRequest`, the `Agent` front (a worker thread per session), per-OS data folders (`paths`), debug logging |
| `http.rs` | ureq 3 + rustls, retries with `retry-after`, one-line errors (also reads validation-error lists like Inception's) |
| `sse.rs` | Spec-compliant SSE parser |
| `message.rs` | Neutral message model; provider items kept byte-for-byte for replay |
| `providers/anthropic.rs` | Messages API |
| `providers/openai_responses.rs` | Responses API: API key and ChatGPT plan |
| `providers/openai_chat.rs` | Chat Completions, with per-provider quirks |
| `providers/registry.rs` | 14 built-ins plus custom providers |
| `providers/mod.rs` | Model-list parsing, including ChatGPT's per-model `supported_reasoning_levels` (minus Codex's `ultra`) |
| `providers/scripted.rs` | Replays scripted turns (`KISHI_SCRIPT`) for tests |
| `auth/keys.rs` | Keyring → `api_key_cmd` → env var. File fallback is 0600 on Unix. |
| `auth/chatgpt.rs` | Sign in with ChatGPT (PKCE, loopback, JWKS-verified ID token, refresh, revocation) |
| `models.rs` | Listing and the cache. A failed refresh keeps the cached list. |
| `tools.rs` | `read_file`, `list_files`, `search`, `propose_replacement`. Paths shown to the model always use `/`. |
| `prompt.md`, `prompt.rs`, `session.rs` | The teaching prompt, the message builder, the ≤ 8-turn loop |

### `app/` (`kishi` and `kishi-dev`)
| File | What |
|---|---|
| `lib.rs` | The app as a library: `run_daemon`, `run_dev`, setup, desktop integration |
| `main.rs` | The shipped `kishi`: no args → popup, `daemon`, nothing else |
| `bin/kishi-dev.rs` | Test hooks, not installed: `daemon`, `toggle`, `show`, `hide`, `quit`, `dev`, `ask`, `models`, `autostart`, `uninstall` |
| `cli.rs` | `ask`/`models` for kishi-dev; `open_url` per OS (`xdg-open`, `open`, `rundll32`) |
| `config.rs` | `config.toml` (no secrets) |
| `ipc.rs` | `interprocess` local socket: a Unix socket on Linux/macOS, a per-user named pipe on Windows |
| `agent_bridge.rs` | Agent events into GPUI |
| `platform/mod.rs` | The `Desktop` and `Session` interfaces, `desktop()`/`session()`, `uninstall()`, `app_exe()` (the installed binary wins over build-folder copies) |
| `platform/hyprland.rs` | `Desktop` for Hyprland: capture, paste-back, the runtime bind and blur, re-apply on reload, active-window tracking |
| `platform/wayland.rs` | Primary-selection change watcher (wlr data-control) |
| `platform/autostart.rs` | `Session` for systemd and the freedesktop launcher entry |
| `platform/selection.rs` | The selection rules (§2), unit-tested |
| `platform/shortcut.rs` | Shortcut model independent of any desktop (XKB keysym names) |
| `platform/project.rs` | Project detection: process folders (`/proc`, Linux only) → title file → content → recent |
| `platform/unsupported.rs` | Placeholder `Desktop`/`Session` for macOS and Windows |
| `ui/popup.rs` | The popup. Linux: an overlay layer resized to the card (after the frame; §5), plus the click catcher. Elsewhere: a full-height `PopUp` window that closes when it loses focus. `fit()` keeps the card's bounds and logs `card height` with `KISHI_DEBUG`. |
| `ui/popup/settings_view.rs`, `ui/settings.rs` | Settings and the setup card |
| `ui/input.rs` | Text input: horizontal scroll and clipping, IME, masked mode, list mode, Backspace-on-empty event |
| `ui/markdown.rs`, `thread.rs`, `quote.rs`, `theme.rs` | Rendering |
| `ui/test_support.rs` | Headless UI test harness (test builds only), §4 |
| `ui/popup/tests.rs` | The popup's headless tests |

### `tests/`
| Path | Needs | What |
|---|---|---|
| `check.sh` | nothing | **The CI command:** `cargo fmt --check`, clippy `-D warnings`, all tests |
| `README.md` | | What every test covers, and what each desktop script changes |
| `fixtures/*.json` | nothing | Scripted model answers (`long-lines.json` feeds the overflow tests) |
| `desktop/*.sh` | Hyprland, `wtype`, `grim`, `wl-clipboard`, Chrome; ghostty for `sizing.sh`, `replace.sh`, `project-live.sh` (also Zed, Neovim) | Real-popup tests, compositor behaviour only |
| `eval/run.py` | a signed-in or keyed model | 12 answer-quality cases |
| `perf/measure.sh` | Hyprland | Startup, CPU, memory |
| `click-tool/` | Linux | Pointer helper (`CLICK_BUTTON=middle`) |

### Other
- `.github/workflows/ci.yml`:
  - Linux (Ubuntu 24.04) runs `tests/check.sh` (about 2 min).
  - macOS and Windows run clippy and `cargo test --workspace` (6–9 min; wgpu is
    compiled for the UI tests).
- `install.sh`: build, install to `~/.local/bin`, launcher entry, restart the service.

## 4. Testing

### Three layers
1. **Unit and CLI tests:** 54 agent, 38 app unit tests, 8 CLI integration tests. They
   need nothing and run in CI on all three systems.
2. **Headless UI tests (session 4):** 20 tests in CI on all three systems.
   - **How they work:** GPUI's test platform with cosmic-text and only kishi's bundled
     fonts, so every OS lays out identically. They check what a frame actually paints:
     every glyph and quad, clipped the way it will be drawn.
   - **Rules enforced:**
     - nothing visible is painted outside the card
     - no letter is cut in half
     - the input keeps the cursor in view, and clicks land on the letter shown
     - the card stays within its max height, and the window follows the card
     - the first-guess height equals the laid-out height
     - Enter → explain → follow-up → Replace footer works through the real agent
       (scripted answers)
   - **Cases:** long, unbroken and many-line selections (prose and monospace), long
     questions, answers with a long URL, inline code and a code line, the max-height
     scroll, flipped placement, error lines, settings and the setup card with long
     names, a long project name, a typed long question, a masked key.
3. **Desktop tests** (`tests/desktop/`, Hyprland only), for what only the compositor
   shows:

   | Script | Checks |
   |---|---|
   | `focus.sh` | focus and selection return to the source window |
   | `replace.sh` | Replace into a textarea, a read-only page, a terminal, a closed window |
   | `flow.sh` | explain → follow-up → Replace with Ctrl+Enter |
   | `lifecycle.sh` | empty selection, Esc mid-answer, click outside |
   | `sizing.sh` | the layer is the card's size: opening, a growing answer, flipped, wrapped code quotes |
   | `states.sh`, `settings.sh` | screenshots, to look at |
   | `settings-live.sh`, `integration.sh`, `install-test.sh`, `project-live.sh` | touch the real config, service or install; run when a change touches those areas |

### Every test was proven
Each new test was checked by putting back the bug it guards and watching it fail:

| Fix reverted | Caught by |
|---|---|
| input clip and scroll | 2–3 input tests |
| quote "…" | quote test, height-guess test |
| guess counts wrapped lines | 2 tests |
| settings label width cap | settings test |
| project label width cap | project-name test |
| resize after the frame (the compositor race) | `sizing.sh` |

### Latest results (2026-12-02)
| Check | Result |
|---|---|
| `tests/check.sh` (Linux) | fmt clean, clippy clean, **120 tests**: 54 agent, 58 app (20 UI), 8 CLI |
| CI run 46918147679 | Linux ✅ Windows ✅ macOS ✅ (macOS skips 5 Linux-only app tests) |
| `focus`, `replace`, `flow`, `lifecycle`, `sizing` | ALL PASSED on the current build |
| `states.sh` | 6 screenshots, all correct |
| `settings-live.sh` | ALL PASSED (session 3; settings untouched since) |
| Inception live | models, asks at 3 levels, recorded tool-call stream, custom endpoint, add key and endpoint through settings (session 2) |
| `tests/eval/run.py` | 12/12 (v1) |

## 5. Decisions

**From v1** (detail in PLAN.md):
- Click-outside uses a transparent catcher surface; on-demand focus fails with
  `follow_mouse = 1`.
- Shortcut tests call the Lua function `kishi_toggle`, because Hyprland ignores virtual
  keyboards for binds.
- Project detection runs after the first frame.
- Card height is `min(460 px, 62% of the monitor)`.
- No doc references in code comments.

**Sessions 2–3:**
- **GUI only, no user CLI.** Test tooling lives in `kishi-dev`.
- **Keep GPUI pinned from Zed's repository.** None of the bugs found came from GPUI. The
  crates.io release lacks a layer shell, the published forks are the same code, and
  vendoring or replacing it would cost ~3,200 lines of UI for no fix.
  - Revisit only for independence from Zed, or to remove the visual limits in §6.5.
- **Platform split:** `Desktop` (compositor) and `Session` (how kishi starts) vary
  independently, so they are two interfaces.
- **Selection rules** (§2) instead of trusting the primary selection as-is.
- **`app_exe()`:** the shortcut, launcher entry and service always run the installed
  binary, so test copies can't re-point them.
- **Popup outside Linux:** GPUI can't move a window, and macOS grows a resized window from
  its bottom-left while Windows grows it from the top-left. The window therefore opens at
  full height, with the card at its top or bottom, and is never resized.
- **Tool paths use `/`** on every system.

**Session 4:**
- **Resize after the frame, not during it.** On Hyprland, a resize asked for before the
  compositor's first configure is overwritten by it, and the compositor squeezes the
  taller frame into the old size. `fit()` resizes with `on_next_frame`.
- **UI checks are assertions, not screenshots.**
  - Layout goes in headless tests that CI runs everywhere.
  - Desktop scripts keep only compositor behaviour.
  - Every new test is proven by breaking the code it guards.
- **UI tests use cosmic-text with the bundled fonts on every OS.** The native text
  systems can't be used headless: the macOS platform can only be built on the main
  thread, and Windows painted no glyphs. The cost: the tests check kishi's layout, not
  each OS's own font metrics.
- **GPUI test-API workaround:** `TestAppWindow::simulate_resize` doesn't deliver the
  resize (it holds the app borrow while the window's handler needs it, and the error is
  only logged). The harness calls `Window::bounds_changed` instead, and every popup test
  asserts that the frame was drawn at the window's real size.
- **Git:** commit finished work as logical one-line commits; push only when you say so.
  The repository stays public. `GOAL.md` was deleted (the v1 `/goal` prompt, no longer
  needed).
- **Order of platforms:** Windows → macOS → other Linux desktops.

## 6. What's left

### 6.1 Windows backend (next)

**The full Windows picture (how it works, the checklist for real hardware, known gaps,
the VM workflow) is in [WINDOWS.md](WINDOWS.md).**

A real `Desktop` and `Session` in place of `platform/unsupported.rs`, built from
Microsoft's docs:

| Piece | How |
|---|---|
| Selection | UI Automation `TextPattern`; fallback: simulated Ctrl+C with the clipboard restored; skip password fields |
| Selection watching (rules in §2) | `AddClipboardFormatListener` for copies; UI Automation events for selections |
| Source window | `GetForegroundWindow` |
| Pointer and monitor | `GetCursorPos`, `MonitorFromPoint` |
| Paste back | refocus the source window, then `SendInput` Ctrl+V |
| Shortcut | `RegisterHotKey` |
| Start at login | the Startup registry key |
| Project detection | no `/proc`: window title and content search only |
| Install | **No installer (decided 2026-12-03).** An `install.ps1` mirroring `install.sh`: build, copy `kishi.exe` to `%LOCALAPPDATA%\Programs\kishi`, add a Start menu shortcut (the launcher entry). `cargo install` or a package manager (e.g. Scoop or winget with a portable zip) are also fine. Notes in §6.6 item 6 |

- **Can start now:** the code. Windows CI compiles and lints it on every push; the
  headless UI tests already run there.
- **The VM exists (2026-12-03), in `vm/` (gitignored):** Windows 11 Enterprise
  Evaluation (build 26100, licensed 90 days from 2026-12-03), installed unattended.
  - `vm/start.sh` boots it headless (`vm/start.sh install` reinstalls from the ISO); VNC
    on `127.0.0.1:5930` to watch.
  - `vm/ssh.sh '<powershell>'` runs a command (key `vm/ssh_key`, user `kishi`, password
    in `vm/password.txt`). `vm/gui.sh 'C:\path\app.exe' [args]` starts a program on the
    visible desktop (SSH sessions can't show windows). `vm/qmp.py shot|key|type|click`
    takes screenshots and sends input. Type slowly: the VM drops fast keystrokes.
  - `vm/make-unattend.py` writes the answer file (local admin, auto-logon, OpenSSH, no
    sleep or lock screen). Note: Windows' own OpenSSH firewall rule allows only Private
    networks and QEMU's network is Public; the script now opens it to all profiles.
  - Builds are copied to `C:\kishi\`; `C:\kishi\dev.cmd TEXT` opens a `kishi-dev dev`
    popup with `KISHI_DEBUG` and the `flow.json` script, logging to `C:\kishi\dev.log`.
- **Building (cross-compiled here with `cargo-xwin`, chosen 2026-12-03):**
  `RUSTFLAGS="-C target-feature=+crt-static" XWIN_ACCEPT_LICENSE=1 cargo xwin build --target x86_64-pc-windows-msvc -p kishi`
  - **Debug only.** GPUI precompiles its shaders with `fxc.exe` only when the build
    script runs on Windows, so a cross-compiled release build fails
    (`shaders_bytes.rs` not found). Debug builds compile the shaders at runtime from
    `CARGO_MANIFEST_DIR`, a Linux path, which Windows reads as
    `C:\home\spandan\.cargo\git\checkouts\zed-…\7ac54b3\crates\gpui_windows\src\`;
    `shaders.hlsl` and `alpha_correction.hlsl` are copied there in the VM. A native
    Windows build (`install.ps1`) has `fxc.exe` in the Windows SDK and isn't affected.
  - **`+crt-static` is needed:** without it the exe needs `VCRUNTIME140.dll`, which a
    clean Windows doesn't have (exit `0xC0000135`). Decide whether to make it permanent
    in `.cargo/config.toml` for the MSVC target.
- **Done and checked in the VM (2026-12-03):**

  | What | How | Commit |
  |---|---|---|
  | Runs on a clean Windows | `static_vcruntime` bundles the Visual C++ runtime (the UCRT is part of Windows); works for `cargo install` too, unlike a `.cargo/config.toml` flag | `877fd64` |
  | No console window | `windows_subsystem = "windows"` on `kishi` (`kishi-dev` stays a console tool) | `877fd64` |
  | Only the card catches clicks and draws | `SetWindowRgn` with the card's rect after each `fit()`, offset by the client area's inset in the window rect (GPUI's `set_input_region` is a no-op on Windows). Clicks below the card reach the app; the window's border is gone; the region follows a growing answer | `b14437e` |
  | Readable without blur | the card is opaque outside Linux. GPUI's `Blurred` (acrylic) turned the whole window black in the VM and ignored the region; retry on real hardware | `b14437e` |
  | The hotkey | `RegisterHotKey` on its own message-loop thread (`platform/windows.rs`); `WM_HOTKEY` sends `toggle` to kishi's own socket | `7d10699` |
  | Capture | foreground window (title, PID, exe name as the class), pointer and monitor work area in logical pixels; the popup opens at the pointer. `msedge` counts as a prose app | `7d10699` |
  | Focus on open | the hotkey doesn't count as input, so the popup opened without focus. `SendInput` of a zero mouse move, then `SetForegroundWindow`. **Rejected:** GPUI's `activate_window` (taps Alt: the app behind shows its keyboard hints) and `AttachThreadInput` (the popup activated, then GPUI saw a deactivation and closed it) | `7d10699` |

  | The selection | UI Automation `TextPattern` on the focused element (always the current selection, so Linux's watcher rules aren't needed); password fields skipped; 300 ms limit. Fallback Ctrl+C with the whole clipboard saved and put back, only outside terminals, with no Shift/Alt/Win held, and when every clipboard format can be restored | `1372f6f` |
  | Replace | text on the clipboard (it stays), wait for the source window to be in front (bring it back if not), `SendInput` Ctrl+V; no keys unless it's in front | `1372f6f` |
  | `Session` | start at login = `HKCU\…\Run` value `"<exe>" daemon`; the Start menu `kishi.lnk` (rewritten on each start); both removed from settings. `app_exe()` prefers `%LOCALAPPDATA%\Programs\kishi\kishi.exe` | `ae8461a` |
  | `api_key_cmd` | ran through `sh -c`, which Windows doesn't have: the key was silently skipped (CI hid it: GitHub's runners have Git's `sh`, and the CLI mock never checked the key). Now `cmd /d /s /c` with the line passed as is and no console window; the mock rejects requests without the key | `5bae02f` |
  | `install.ps1`, README | install to `%LOCALAPPDATA%\Programs\kishi`, Start menu shortcut; `-SkipBuild` installs a prebuilt `target\release\kishi.exe` | `b3ee4f2` |

  **Checked in the VM:** the hotkey over Notepad (typing goes to the popup, Esc returns
  focus, Ctrl+Space toggles, a click outside closes it and reaches the app); selections
  in Notepad (UI Automation), Edge (Ctrl+C fallback; clipboard restored) and Windows
  Terminal (UI Automation, no Ctrl+C); explain → fix → Ctrl+Enter replaced `args[2]` in
  Notepad; start at login survives a reboot with no console window; Remove from this
  computer clears the `Run` value and shortcut and keeps the config; `install.ps1
  -SkipBuild` then the first run from the Start menu shows the setup card; the popup
  flipped above the pointer; 150% scaling (sizes, placement, the region); the CLI tests
  and key tests in a VM without `sh`.
- **Left for the Windows backend:**
  1. **Speed:** an optimized build opens in ~190–235 ms every time (Linux: 28–32 ms),
     almost all of it creating the window and its renderer. The VM inflates it (shaders
     compiled at runtime because a cross-compiled build can't precompile them; software
     rendering). Measure a native release build on real hardware first; if it's slow,
     keep one hidden popup window and move it with `SetWindowPos` instead of creating one
     per open.
  2. **Real hardware pass:** a native `install.ps1` build (fxc shaders), a physical key
     press, real GPU, retry the blurred background, IME, apps with no text pattern
     (VS Code, Electron), multiple monitors (`display_id` isn't set outside Linux, so the
     popup opens on the primary display's scale).
  3. **Known gaps:** clipboard history (Win+V) records the fallback's temporary copy; a
     hung app can delay the popup up to the 300 ms UI Automation limit; the Ctrl+C
     fallback doesn't run while Shift/Alt/Win is held (so a shortcut using those reads no
     selection in apps without a text pattern).
  4. **CI** compiles the backend and runs its unit tests, but nothing drives it; the VM is
     the check (`vm/cli-tests.sh` runs the CLI tests there).
- **VM tooling notes:** `vm/gui.sh` registers a fresh scheduled task per launch (Windows
  won't start a task whose last run is still going). `vm/daemon.ps1` starts the daemon
  hidden, with `KISHI_DEBUG` logged to `C:\kishi\daemon.log` (through `cmd`: PowerShell
  5 doesn't stream a GUI program's stderr to a file). `vm/dev.ps1 [TEXT]` opens a
  `kishi-dev dev` popup. Windows unit tests: `cargo xwin test --no-run`, copy the test
  exe to the VM, run it with a filter (fixture tests need the Linux paths).

### 6.2 Yours
- **Inception:** switch your model and remove the built-in before **2026-12-28**.
- **`demo/index.html`:** restore the approved design reference if you have a copy.

### 6.3 Never tested live (each needs you at the browser)
- ChatGPT sign-out
- the ChatGPT sign-in started from settings

### 6.4 Can't be tested on this machine
- IME input (no fcitx5 or ibus installed)
- multiple monitors
- a physical `Ctrl+Space` press (tests trigger the shortcut through Hyprland)
- live calls to Anthropic, OpenAI, OpenCode Go, Gemini, OpenRouter, Groq, DeepSeek,
  Mistral, Cerebras and Moonshot (need their keys; their offline tests pass)

### 6.5 Known GPUI limits (differences from the demo design)
- inline code is body size, not smaller
- no fade-in
- a long quote ends in "…" instead of fading out

### 6.6 Later
1. **macOS backend:** the same pieces as Windows, plus:
   - Accessibility (`AXSelectedText`) for the selection
   - `NSWorkspace` frontmost app
   - `CGEvent` Cmd+V
   - Carbon `RegisterEventHotKey`
   - `SMAppService` (needs an app bundle)
   - `proc_pidinfo` for process folders
   - the Accessibility permission prompt
   - a signed, notarized `.app`

   Needs a real Mac; a VM on non-Apple hardware breaks Apple's license.
2. **Other Linux desktops:**
   1. Sway and other wlroots compositors (river, labwc, Wayfire): cheap, only capture and
      the shortcut differ
   2. X11 (i3, XFCE): PRIMARY selection, XTest, key grab
   3. KDE Plasma: paste needs fake-input or the remote-desktop portal
   4. COSMIC, niri: check protocol support first
   5. GNOME last: probably a GNOME Shell extension
3. **Saving history between popups:** per-project history, learner notes, or both.
4. **Editor plugins:** a small language server for Zed, Neovim and Emacs, for exact paths
   and unsaved buffers.
5. **More sign-in providers** (e.g. Copilot), where an official flow exists.
6. **Install without installers (decided 2026-12-03):** no Windows installer. Every OS
   installs with a script (`install.sh`, `install.ps1`), or through cargo or a package
   manager. Things to know:
   - `cargo install --git https://github.com/Spandan7724/kishi kishi --bin kishi`
     works; crates.io doesn't (GPUI is a git dependency, which crates.io rejects).
     `--bin kishi` keeps `kishi-dev` out. The repository's `rust-toolchain.toml` isn't
     used outside the checkout, so it needs `cargo +1.100.0 install …`.
   - On Windows, building needs the MSVC build tools. A package manager entry that
     downloads a prebuilt zip (Scoop, winget) avoids that, but needs CI to publish
     release builds.
   - `app_exe()` prefers `~/.local/bin/kishi` on Linux, so a stale copy there would win
     over a cargo-installed `~/.cargo/bin/kishi`.
   - The launcher entry and Start menu shortcut appear the first time kishi runs (it
     rewrites them on every start), so after a cargo install the user runs `kishi` once.
   - macOS still needs a signed, notarized `.app` for the Accessibility permission and
     `SMAppService`; an AUR package can come later.

## 7. Things to know before continuing

- **Before committing:**
  - `tests/check.sh`
  - after any change to popup or platform code, the desktop set **right away**: `focus`,
    `replace`, `flow`, `lifecycle`, `sizing`
  - any new text in the popup gets a case in `app/src/ui/popup/tests.rs`
- **Commit, don't push.** Commit finished work as logical one-line commits in the
  existing style; push only when you say so. To check each commit on its own, use a
  worktree with **its own** `CARGO_TARGET_DIR`. A shared target folder bakes the
  worktree's path into `env!("CARGO_MANIFEST_DIR")`, and the fixture-reading tests fail
  afterwards until `cargo clean -p kishi-agent -p kishi`.
- **Desktop tests need the session unlocked and idle.** With `follow_mouse = 1`, moving
  the mouse during a test steals focus. Every script refuses to type unless its own
  throwaway window is focused.
  - `settings-live.sh` edits your real config and stops the service: back the config up
    first and restart the service after.
- **Never pipe a script's output** while a `wl-copy` it started is still serving the
  clipboard: the pipe stays open and the command hangs. The scripts redirect `wl-copy`
  output.
- **Environment switches:**

  | Variable | Does |
  |---|---|
  | `KISHI_DEBUG=1` | debug lines: capture (selection length and window only), shortcut keystrokes, paste lengths, requests, `card height` |
  | `KISHI_POINTER=x,y` | places the popup as if the pointer were there |
  | `KISHI_SCRIPT=file` | replays scripted answers |
  | `KISHI_HOME` | redirects kishi's data folders |
  | `KISHI_NO_KEYRING` | forces the file key store |
  | `KISHI_HTTP_BACKOFF_MS` | shortens retries |
  | `KISHI_CHATGPT_ISSUER`, `KISHI_CHATGPT_PORT` | point the sign-in at a mock |

- **Logs for a bug report:** `systemctl --user stop kishi`, then
  `KISHI_DEBUG=1 ~/.local/bin/kishi daemon`.
- **Start test apps from `$HOME`,** as a launcher would. Otherwise process-based project
  detection finds this repository.
- **CI:**
  - watch a run with `gh run watch <id>`
  - macOS jobs sometimes wait several minutes for a runner. "Job was not acquired"
    means GitHub had none: `gh run rerun <id> --failed`.
- **Your Hyprland config is never written to.** Binds and rules are applied at runtime
  only.
- **Scratch files:** screenshots, logs and ad-hoc scripts are in `/tmp/kishi-work/`.
