# The project

> Docs in this folder: **PROJECT.md** (this file: what, why, how, decisions),
> [PLAN.md](PLAN.md) (technical specification), [PROVIDERS.md](PROVIDERS.md)
> (model providers, validated against official docs), [TODO.md](TODO.md) (work list with
> validation), [HANDOFF.md](HANDOFF.md) (the current state and what's left).
> All paths are relative to the repository root, `~/code/kishi`.
>
> **Name: kishi** (decided 2026-12-01): the binary, socket (`kishi.sock`), config folder
> (`~/.config/kishi`), layer-shell namespace and env prefix (`KISHI_`). In Japanese,
> *kishi* (棋士) is a professional Go/shogi player: a master of a thinking game, someone
> you learn from. The name is free on crates.io and npm. It appears **only** in commands,
> files and docs, **never in the UI** (no branding). **Never call it "mentor"**: the user
> dislikes that name.

---

## 1. In one paragraph

A tiny popup for people **learning to code**. You highlight text anywhere on your
desktop (a line of your code, a compiler error, a sentence in the docs), press a keybind,
and a small, quiet popup appears right there. You ask about the selection, or press Enter
to have it explained. The answer streams in as plain text. If you asked for a fix and
there is a drop-in replacement, `Ctrl+Enter` pastes it over your selection. `Esc` closes
it, and nothing is left behind. Behind it is kishi's own AI agent, written
from scratch in Rust inside the same binary, which reads your project when that helps. It **teaches**: it
explains and points the way, and only gives fixes when you ask.

## 2. Why it exists

The user is learning programming with an AI coding agent (Claude Code in a terminal next
to Zed). The friction:

- A full terminal agent is heavy and always on screen. When the user is writing code
  themselves, they need only the editor.
- The user wants to **write all the code themselves**, and only needs help when stuck,
  when unsure what to do next, or when something needs explaining.
- Existing tools are *helpers*: they write code for you. Plenty of those exist. This
  project is a **teacher** that stays out of the way until called.

## 3. What using it is like

1. You're in Zed. `cargo build` fails on `let task = args[2];`. You highlight `args[2]`.
2. You press the keybind. In about 17 ms a small dark, blurred card appears just below
   the pointer. It shows your selection as a quote and one line: *"Ask about this, or ↵
   to explain"*. If a project was found, its name sits in faint text at the right
   (`todo-cli`).
3. You press Enter. A quiet block cursor appears, then the answer streams in: what
   `args[2]` does, why Rust refuses to move a String out of a Vec, and a question back
   to you ("`todos.push` needs a String it owns. Which of the two options gives you
   that?"). **No fix.**
4. You type "how do I fix this?". The answer gives the fix and why it works. A footer
   appears: `Replace selection  ctrl ↵`.
5. `Ctrl+Enter`: the popup closes, focus returns to Zed (with your selection still
   there), and the fix is pasted over it. It's an ordinary paste, so `Ctrl+Z` undoes it.
6. Later you're reading the Rust book in a browser, highlight a sentence about ownership,
   and press Enter. The answer explains it **and connects it to your line 17**, because
   you were working in that project a few minutes ago.

The approved look and interaction are in **`demo/index.html`** (open it in a browser;
highlight text, press `Ctrl+Space`). The real app must match it.

## 4. How it works

```
keybind ──> `kishi` ──local socket──> kishi app (Rust + GPUI, stays running)
                                           │ 1. capture: selection, focused window, pointer
                                           │ 2. find the project (any app; see §6.8)
                                           │ 3. open the popup (Wayland layer-shell surface)
                                           │ 4. on Enter: AgentCommand::Ask ───┐  (in-process channel)
                                           │                                   ▼
                                           │      kishi-agent (crate `agent`, same process)
                                           │      · one session per popup (in memory)
                                           │      · teaching system prompt
                                           │      · read-only tools in the project folder
                                           │      · propose_replacement tool
                                           │      · providers: Anthropic · OpenAI · ChatGPT
                                           │        plan · OpenCode Go · Gemini · …
                                           │ 5. stream answer text  <──────────┘  (AgentEvent)
                                           │ 6. Ctrl+Enter: wl-copy + virtual Ctrl+V
                                           └ 7. Esc: close; the session is discarded
```

- **The app** (`app/`, Rust, GPUI) owns the window, the keybind socket, the
  OS-specific parts (behind a platform interface), the settings view and the config.
- **The agent** (`agent/`, the Rust library crate `kishi-agent`, no UI dependency) owns
  everything about the model:
  - the prompt and the tools
  - the session loop
  - three native wire formats and the providers built on them
  - credentials (keyring, ChatGPT sign-in) and model lists

  It runs on a worker thread per popup and talks to the UI through in-process channels
  (PLAN.md §5–7). It can also run headless through the test tool: `kishi-dev ask`.
- **One binary, one process, built from scratch.** No Bun, no mu, no LLM SDKs. The
  shipped `kishi` has no command line (only `kishi`, which opens the popup, and the
  internal `kishi daemon`); test hooks live in a separate `kishi-dev` binary that isn't
  installed.
- **Nothing acts between popups.** No polling, no model calls, no network, nothing on
  screen. The only thing alive is a few listeners that sleep in a blocking read (0% CPU):
  the socket, Hyprland's event socket (to re-apply the shortcut after a reload and to
  know the focused window), and the primary-selection watcher that the selection rules
  need (PLAN.md §4 "Which selection is offered"). They record *which* window a selection
  was made in; they never read it out, send it anywhere or show anything.

## 5. Principles (non-negotiable)

1. **Invoke-only.** Nothing happens until the user presses the keybind. No stuck
   detection, no hints that appear on their own, no notifications, no background work.
   (Sleeping listeners that only note *that* the selection or focus changed, so the
   popup can tell a fresh selection from a stale one, are allowed: §4.)
2. **Ephemeral.** A popup is one short conversation, discarded on close. No history on
   screen. (Persistence across popups is a later, optional layer.)
3. **Minimal and intentional.** No product name or logo in the UI, no icons, no
   suggestion lists, no glowing orbs, no decoration. Every element must earn its place:
   the quote, one input, the answer, and an action only when one applies.
4. **Teaching first.** Explain by default and **withhold fixes** until asked. Ground
   answers in the learner's own code.
5. **The learner writes the code.** The agent has read-only tools. Replace only happens
   when the user asks for a fix *and* presses `Ctrl+Enter`.
6. **Works in any app.** The selection is always the context. A coding project is extra
   context, found with methods that work for any app.
7. **The user chooses the model.** There is no default model anywhere. First run opens
   settings.
8. **Fast and light.** A resident process, a popup in tens of milliseconds, 0% CPU idle.
9. **Never surprising.** Replace behaves exactly like a normal paste. The popup shows
   exactly what it captured. A project in use is named in the popup.

## 6. Decisions, with the reasons and the alternatives rejected

### 6.1 Form: a popup at the selection
- **Chosen:** highlight → keybind → small popup at the selection.
- **Rejected:**
  - a floating companion bubble, a docked side panel, a centred command palette with
    suggestions, a chat window; all are "helper" archetypes (the user's words: "classic
    AI slop")
  - an always-visible panel (intrusive)
  - an edge-docked panel (the user preferred a centred/anchored popup)
- Two earlier demos were rejected for decoration (an orb, suggestion rows, branding).

### 6.2 Invoke-only, no proactive features
- **Rejected:** stuck detection, gentle hint underlines, file watching, idle bubbles.
- **Why:** the user explicitly does not want it to be intrusive: "it should be the second
  thing, it shouldn't work unless directly invoked".

### 6.3 Ephemeral now, persistent later
- **Considered:** a permanent per-project "teacher" session with the popup as an
  ephemeral view onto it.
- **Decision:** v1 has no persistence; explanations and quick fixes don't need it.
  Follow-ups within one popup do keep a session.
- **Later:** a per-project history store, and/or a small "what this learner understands"
  notes file fed as context. The agent keeps one session per popup, so adding either is
  local.

### 6.4 Agent: native Rust, written from scratch
- **History of the decision:**
  1. first, a Claude Code session
  2. then the user's own agent framework, mu (`~/code/mu`), through its TypeScript SDK in a
     Bun sidecar
  3. finally (2026-12-01) the user chose to make kishi **completely native**: the front
     end and the agent both in Rust, built from scratch, with no framework and no SDKs
- **Why:**
  - one binary and one process
  - nothing else to install
  - full control over every request
  - fast start-up and low memory
  - kishi is independent of any other project
- **The cost:** kishi implements three wire formats, credential handling and model lists
  itself. This is contained by a neutral message model, one SSE parser and recorded
  fixtures per format.
- **mu as a reference only:** its provider code is a working *reference* for wire details
  (it is the user's own project). It is never a dependency, and never an authority over
  the official docs.
- **Replacement via a tool:** a `propose_replacement({ text })` tool keeps the answer
  streaming as text; the call itself carries the replacement.

### 6.5 Models and providers: the user chooses
- **No default model.** The user rejected defaulting to `inception/mercury-3`.
- **Three wire formats** (Anthropic Messages, OpenAI Responses, OpenAI Chat Completions)
  cover every provider. Gemini uses Google's official OpenAI-compatible endpoint.
- **Built-ins:**
  - **Anthropic** and **OpenAI**: API key
  - **ChatGPT plan**: Go/Plus/Pro/Business, through OpenAI's **official open-source
    "Sign in with ChatGPT"** flow: dynamic client registration, PKCE on `127.0.0.1`, the
    public Responses API. Not ChatGPT's private `backend-api`, which older tools (including
    mu) use.
  - **OpenCode Go**: the $10/month open-model subscription, at
    `opencode.ai/inference/go`, with the required `x-opencode-session` header
  - **Gemini**
  - **Inception** (Mercury models, API key; added 2026-12-01). The user has a key, so it
    and the ChatGPT plan are the providers used for live testing during v1. Its API
    shuts down on 2026-12-28 (PROVIDERS.md §8).
  - OpenAI-compatible providers (OpenRouter, Groq, DeepSeek, …) once each is validated
  - **any OpenAI-compatible endpoint, added from settings** (name, base URL, key), so
    several providers can be added easily without code or config editing
- **Every provider is validated against its official docs,** with sources recorded in
  [PROVIDERS.md](PROVIDERS.md).
- **Settings** (`Ctrl+,` in the popup) lists the models of every credentialed provider
  plus effort levels, accepts a pasted API key (stored in the system keyring), and starts
  the ChatGPT browser sign-in. Choices are saved to `~/.config/kishi/config.toml`, which
  never holds secrets.

### 6.6 Frontend: GPUI
- **Chosen:** GPUI (Zed's Rust UI framework): fast, GPU-rendered, light, at home next to
  Zed, and portable to macOS and Windows later.
- **Rejected:**
  - Tauri/webview (heavier; it would have reused the demo HTML)
  - GTK4 + gtk-layer-shell (Linux-only)
- **Verified** (docs/research/zed-findings.md and M0):
  - layer-shell overlay windows work on the user's Hyprland
  - GPUI must come from Zed's git repository at a pinned commit (crates.io `gpui` 0.2.2
    lacks layer shell; `gpui_platform` isn't published)
  - Rust 1.100.0 is pinned

### 6.7 Replace = a normal paste
- **How:** put the text on the clipboard (`wl-copy`), close the popup, confirm the source
  window is active again, then send `Ctrl+V` with a virtual keyboard (`wtype -M ctrl v -m
  ctrl`). The app decides what to do with it, exactly like a manual paste: editable
  fields get replaced, read-only places ignore it, terminals don't paste on plain
  `Ctrl+V`.
- **The clipboard is not restored.** The text stays there, so a manual paste still
  works.
- **No per-app allowlist** in v1.
- **Rejected:** `hyprctl dispatch sendshortcut`. Hyprland 0.57 moved `dispatch` to Lua
  syntax and the old form fails; M0 proved the virtual keyboard works.
- **Rejected:** editing files on disk directly (conflicts with unsaved buffers; editor
  specific).

### 6.8 Context: works in any app
- **Always:** the selection, plus the app class and window title.
- **When found, the coding project:** its folder (read-only tools), and the file and line
  if possible.
- **Detection** (same for every app, runs only at popup time, about 200 ms budget):
  1. the window process's working folder → git root
  2. a file name in the window title, confirmed by finding the selection in that file
  3. a search for the selected text itself
  4. the recent project (last 10 min), marked "use only if relevant"
  5. nothing
- **Rejected:** reading Zed's internal workspace database. It works and was verified, but
  it's private and changes often (20 of 45 migrations touch the table), and it's
  Zed-only.
- **Later:** small editor plugins (a language server via a Zed extension, and the same
  for Neovim/Emacs) for exact paths and **unsaved** buffer contents.

### 6.9 Explain mode withholds fixes
- **Enter with nothing typed** = explain what it does or why it fails, possibly ending
  with one question that leads the learner forward. **No corrected code.**
- **A fix is given only** when the user asks for one ("how do I fix this?"), plus
  `propose_replacement` when it is a drop-in replacement.

### 6.10 Setup without a terminal (decided 2026-12-01)
- **The user's requirement:** after installing, no terminal commands and no config
  editing. Everything is done from the popup.
- **How:**
  - **start at login:** kishi writes and enables a systemd user service
    (`WantedBy=graphical-session.target`; the user's Hyprland runs under uwsm)
  - **keybind and blur:** kishi applies them to the running Hyprland session with
    `hyprctl eval` each time it starts, and again after a Hyprland reload. **The user's
    Hyprland config files are never modified.**
  - **first run:** opened from the app launcher (an entry written by the install script, and rewritten by kishi on every start); a
    setup card asks for the shortcut, the model/provider and start at login
  - **later changes:** all in settings (`Ctrl+,`), including removing kishi
- **The keybind:** **`Ctrl+Space`** (the user's choice). Hyprland can't easily tell left
  from right Ctrl, so either works. Zed's own `Ctrl+Space` (completions, stage all) is
  shadowed while kishi runs; the shortcut can be changed in settings.
- **What remains a command:** the one-time install: `./install.sh` (Windows:
  `install.ps1`), or `cargo install` / a package manager. There will be no graphical
  installer (decided 2026-12-03).
- **Rejected:** writing lines into the user's Hyprland config (they asked for no config
  editing, and kishi shouldn't own their files); the GlobalShortcuts portal (Hyprland
  still needs a config line to bind it).

### 6.11 Platform: Hyprland first, portable by design
- **Two interfaces in `app/src/platform/mod.rs`,** because they vary independently:
  - `Desktop` (the compositor or OS): capture (selection, focused window, pointer and
    monitor), paste-back, applying the shortcut and keeping it applied, removal.
    Hyprland's is `platform/hyprland.rs` (with `platform/wayland.rs` for the selection
    watcher).
  - `Session` (how kishi starts): start at login and the launcher entry. systemd's is
    `platform/autostart.rs`.
  - Windows: `platform/windows/` (`RegisterHotKey`, UI Automation with a guarded Ctrl+C
    fallback, `SendInput` paste, the `Run` registry key, a Start menu shortcut).
  - `platform/unsupported.rs` is the placeholder for macOS: the app builds and runs
    there, but captures nothing, pastes nothing and sets no shortcut.
- **Order of ports (decided 2026-12-02):** Windows (UI Automation, `SendInput`,
  `RegisterHotKey`) → macOS (Accessibility API, `CGEvent`; needs a real Mac) → other
  Linux desktops. Plan in HANDOFF.md §6.

## 7. UI rules (for anyone touching the UI)

- **Match `demo/index.html`.** It is the approved reference.
- **No name, logo, icons, suggestions, decoration, spinners or "thinking" labels.**
  Loading is a blinking block cursor.
- **Card:** 440 px wide, 12 px radius, background `rgba(22,23,27,.9)` plus Hyprland blur,
  1 px hairline border `rgba(255,255,255,.09)`, soft shadow.
- **Text:** white at 88/55/32% for primary/secondary/tertiary. Inter 13.5 px (UI),
  JetBrains Mono 12 px (code). Both fonts are bundled in `app/assets/fonts/` (OFL).
- **Structure, top to bottom:**
  1. the quote (≤ 3 lines; monospace for code, the UI font for prose apps)
  2. the thread (muted question, then the answer)
  3. the input
  4. the footer, only when an action applies
- **Keys:**
  - `Enter`: ask / explain
  - `Ctrl+Enter`: replace
  - `Esc`: close
  - `Ctrl+,`: settings
  - `Ctrl+D`: detach the project
- **Keybind:** `Ctrl+Space` by default (toggles the popup).
- **Long text never leaves the card:** the input scrolls sideways, quotes end in "…"
  after 3 lines, answers and error lines wrap, long model and project names end in "…".
  The headless UI tests enforce this (`app/src/ui/popup/tests.rs`).
- **Blur** needs a Hyprland layer rule for namespace `kishi`; kishi applies it itself
  at runtime (PLAN.md §9.1).
- **Settings and the first-run setup card** follow the same rules: plain text lines in
  the same card, no welcome copy, no name, no logo.

## 8. Current state (2026-12-02)

**Done: M0–M6 on Linux with Hyprland** (details and evidence notes in TODO.md and PLAN.md
§12–13; the full picture, including what's left, is in [HANDOFF.md](HANDOFF.md)).
- **The agent** (`agent/`): Anthropic Messages, OpenAI Responses (API key and ChatGPT
  plan), Chat Completions; 14 built-in providers plus custom endpoints; Sign in with
  ChatGPT (verified live); read-only tools; the session loop; 54 tests.
- **The app** (`app/`): the popup (text input, streaming markdown, Replace, click
  outside, resize, flip), settings and the first-run setup card, the selection rules,
  project detection, runtime shortcut and blur, start at login, launcher entry; 38 unit
  tests, 20 headless UI tests and 8 CLI integration tests (120 in all with the agent's,
  run in CI on Linux, macOS and Windows). GUI only: the shipped `kishi` has no command line;
  test hooks live in `kishi-dev`.
- **Live:** the ChatGPT plan (`gpt-6.1-sol`, `gpt-6.2-sol`) and Inception (`mercury-3`,
  including a recorded tool-call stream and a custom endpoint) answer in the popup and
  through `kishi-dev`; the evaluation set passes 12/12 (`tests/eval/results.md`).
- **Install:** `./install.sh`, then everything from the popup (verified by
  `tests/desktop/install-test.sh`).
- **Windows (2026-12-03):** the backend works in a Windows 11 VM: hotkey, selection,
  Replace, start at login, `install.ps1`. Left: speed and a pass on real hardware
  (HANDOFF.md §6.1).
- **macOS:** builds and passes its tests in CI; the desktop backend is a placeholder
  (`app/src/platform/unsupported.rs`).
- **Pending, needs credentials:** live asks for Anthropic, OpenAI, OpenCode Go, Gemini,
  OpenRouter, Groq, DeepSeek, Mistral, Cerebras and Moonshot. Their offline tests pass.

**Files:**

| Path | What | In git? |
|---|---|---|
| `app/` | The `kishi` and `kishi-dev` binaries: popup, settings, platform | yes |
| `agent/` | `kishi-agent`: providers, auth, tools, session loop; `tests/fixtures/` | yes |
| `tests/` | `check.sh` (the CI command), scripted fixtures, desktop tests, eval, perf, click-tool (tests/README.md) | yes, except `tests/eval/results.md` |
| `.github/workflows/ci.yml` | CI on Linux, macOS and Windows | yes |
| `README.md`, `install.sh` | User docs and the install script (no installers; `install.ps1` for Windows to come) | yes |
| `docs/` | These docs, including `research/zed-findings.md` | no (gitignored) |
| `demo/index.html` | Approved interactive design reference (**missing from the folder since session 4**; restore it from a copy) | no (gitignored) |

The repository is on GitHub (`Spandan7724/kishi`, `main`), public by choice. Commit
finished work as logical commits; push only when the user explicitly asks.

## 9. Environment facts

- **System:** Arch Linux, **Hyprland 0.57.2, configured in Lua**
  (`~/.config/hypr/hyprland.lua`, `rules.lua`, `keybinds.lua`). The old `hyprctl
  dispatch` syntax fails, and rules use `hl.layer_rule({...})`. `hyprctl eval '<lua>'`
  applies a rule to the running session only (gone on reload). It's useful for testing.
  **Dispatchers must use Lua too:** `hyprctl dispatch focuswindow …` and
  `sendshortcut …` fail. The working focus command is
  `hyprctl eval 'hl.dispatch(hl.dsp.focus({ window = "address:0x…" }))'`. A newly
  opened window does **not** always get focus by itself.
  **Never edit the user's Hyprland config.** kishi sets up its keybind and blur at
  runtime instead (PLAN.md §9.1).
- **Session:** Hyprland runs under **uwsm**; `graphical-session.target` is active, so a
  systemd user service with `WantedBy=graphical-session.target` starts at login.
  `Ctrl+Space` is free in the user's Hyprland binds (`Super+Space` and `Alt+Space` are
  taken). Runtime binds use `hl.bind(keys, hl.dsp.exec_cmd(cmd), { description = … })`,
  the same API as `~/.config/hypr/keybinds.lua`.
- **One monitor:** `eDP-1`, 3200×2000 at scale 2 (1600×1000 logical).
- **Rust:** pinned 1.100.0 via `rust-toolchain.toml` at the repository root (stable 1.98.1
  can't build this GPUI). The GPUI git checkout is cached under `~/.cargo/git`. A cold build takes about
  54 s; incremental builds take seconds.
- **No runtime dependencies besides the binary:** kishi does **not** use Bun or mu. The
  user's mu credentials in `~/.mu/` are **not** read by kishi; kishi has its own
  credentials (keyring, ChatGPT sign-in).
- **Tools available:** `wl-copy`/`wl-paste`, `wtype`, `grim` (screenshots), `rg`,
  `sqlite3`, `google-chrome-stable` (for test windows), `python3`.
- **The mu source** is at `~/code/mu`. It's a *reference only*, for wire-format details:
  - providers in `packages/ai/src/providers/` (`anthropic.ts`, `openai.ts`,
    `openai-completions.ts`) and the shared SSE code in `packages/ai/src/sse.ts`
  - sign-in flows in `packages/sdk/src/auth.ts`
  - a scripted test provider in `packages/core/src/testing/fake-provider.ts`

  Where mu and the official docs disagree (OpenCode Go's endpoint, ChatGPT's
  `backend-api`), the docs win.
- **The Zed source** is at `~/code/zed` (commit `7ac54b3`, the same commit GPUI is pinned
  to). It's useful for reading GPUI's code and examples.
