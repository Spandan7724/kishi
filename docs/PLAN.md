# PLAN: technical specification

> Part of the project docs: [PROJECT.md](PROJECT.md) explains the project and its
> decisions, [TODO.md](TODO.md) is the work list, [PROVIDERS.md](PROVIDERS.md) holds the validated
> provider facts, [HANDOFF.md](HANDOFF.md) is the current state. **All paths in these docs are relative to the repository root**
> (`~/code/kishi`), not to `docs/`.
>
> **Name: kishi.** It is used for the binary, socket, config folder, layer-shell namespace
> and `KISHI_` environment variables. It never appears in the UI.

## 1. What this is

A small, ephemeral popup for people learning to code. You highlight text anywhere (code
in your editor, a compiler error, a sentence in the docs), press a keybind, and a minimal
popup appears at the selection. You ask about it, or just press Enter to have it
explained. It answers, then disappears when you're done.

It is a teacher, not a code-writing assistant. You write the code. It explains, points
the way and asks questions back. It only gives fixes when you explicitly ask for one.

Everything is native Rust in one binary, built from scratch: the GPUI front end and our
own agent (providers, tools, session loop). There's no external agent framework.

The reference design is `demo/index.html`. The look, layout and interaction there are
approved. The GPUI app should match it.

## 2. Principles

1. **Invoke-only.** Nothing happens until you press the keybind. No notifications, no
   proactive hints, no polling, and no model calls between popups. The only listeners
   between popups sleep in a blocking read and note *that* the selection or the focused
   window changed, never what was selected (§4 "Which selection is offered").
2. **Ephemeral.** One popup is one short conversation. Closing it discards it. Nothing
   carries over between popups in v1.
3. **Minimal and intentional.** No name or branding in the UI, no icons, no suggestions,
   no decoration. Every element must earn its place: the quoted selection, one input,
   the answer, and an action only when one applies.
4. **Teaching first.** Explain by default and withhold fixes until asked. Ground answers
   in the learner's own code.
5. **Fast and light.** A resident process, so the popup appears instantly. Zero CPU when
   idle.
6. **You choose the model.** There is no default model. You pick the model and reasoning
   level in settings.
7. **Never surprising.** Replace behaves exactly like a normal paste, and the popup shows
   exactly what it captured.
8. **Works in any app.** The selection is always the context. A coding project is extra
   context, added only when one can be found. There is no editor-specific code in v1.

## 3. Decisions so far

| Topic | Decision |
|---|---|
| Form | Popup at the selection, opened by a keybind; works in any app |
| Popup content | Quoted selection, one input, streamed answer, follow-ups in the same popup |
| Enter with nothing typed | Explain; no fixes unless the user asks for one |
| Replace | Shown only when the agent proposes a drop-in replacement; `Ctrl+Enter` |
| Replace mechanics | Put the text on the clipboard, return focus to the source window, send plain `Ctrl+V`. The app decides whether to accept it. The text stays on the clipboard afterwards |
| Context | Always: the selection, plus the app and window title. When a coding project is found (with methods that work for any app): its files, read-only. While reading docs: the recent project, used only if relevant. Shown in faint text, and one key detaches it |
| Persistence | None in v1. An in-memory session per popup, discarded on close |
| Agent | **Native Rust, written from scratch** (crate `agent`): our own session loop, providers and tools. No mu, no Bun, no SDKs |
| Providers | Three wire formats: Anthropic Messages, OpenAI Responses, OpenAI Chat Completions. Built-ins: Anthropic, OpenAI, **ChatGPT plan** (official Sign in with ChatGPT), **OpenCode Go**, Gemini, **Inception**, plus OpenAI-compatible providers once validated. All are validated against official docs (PROVIDERS.md). **Any OpenAI-compatible endpoint can be added from settings** (name, base URL, key); no code change or config editing needed |
| Setup | **No terminal and no config editing after install.** kishi sets itself up: a systemd user service starts it at login, and it applies its own keybind and blur rule to the running Hyprland session (`hyprctl eval`) every time it starts, re-applying them after a Hyprland config reload. The user's Hyprland config files are never touched. First run shows a setup card (shortcut, model, start at login). See §9.1 |
| Keybind | **`Ctrl+Space`** by default (decided 2026-12-01), changeable in settings by pressing a new combination |
| Tools | Our own read-only tools scoped to the project folder, plus `propose_replacement` |
| Model | Chosen by the user in a settings view; no default. Keys in the system keyring (or `api_key_cmd` / env var); ChatGPT plan via browser sign-in |
| Frontend | GPUI (Rust): fast, GPU-rendered, and portable to macOS and Windows later |
| Platform | Hyprland on Wayland first; OS-specific parts sit behind one interface |

## 4. Interaction spec

### Opening
- The keybind (default **`Ctrl+Space`**, changeable in settings) runs `kishi` (no
  arguments), which toggles the popup and starts the app first if it isn't running.
  kishi registers it itself in the running Hyprland session (§9.1); the user never
  edits a config file. Hyprland binds don't tell left and right Ctrl apart, so either
  Ctrl works. While kishi runs, Hyprland takes `Ctrl+Space` from every app (Zed uses it
  for "show completions" and "git: stage all"); the user can pick another shortcut in
  settings.
- The app captures, **at that moment**:
  - the selected text
  - the focused window (app, title, window address)
  - the pointer position
- The popup opens at the pointer, below the selection point, kept inside the screen. If
  there isn't room below, it flips above.
- **Selection present:** the popup shows it as a quote (at most 3 lines, ending in "…"
  when longer, since GPUI can't fade text out; monospace for code and terminals, the UI
  font for prose).
- **Selection empty:** the popup opens without a quote, as a plain question box.

### Which selection is offered (decided 2026-12-02, session 3)
The primary selection keeps the last highlighted text from any app until something else
is highlighted; deselecting doesn't clear it. Trusting it as-is showed stale text from
other windows. So while the app runs it watches primary-selection changes (wlr
data-control, `platform/wayland.rs`; it counts changes and never reads the text) and the
focused window (Hyprland's event socket). A selection is offered only if:
- it was made in the window that's focused now, and
- it hasn't been asked about yet. Highlighting again, even the same text, makes it new.
- Dropping the quote with `Backspace` (input empty, before asking) counts as asked about.

Without the data-control protocol, or in a one-off `kishi-dev dev` popup, the current
selection is offered as is. Rules and tests: `app/src/platform/selection.rs`. Known by
design: Zed copies every selection into the primary selection, including search matches,
so text typed into Zed's search shows up as the selection; `Backspace` drops it.

### Long text (decided 2026-12-02, session 4)
Nothing ever leaves the card: the input scrolls sideways to keep the cursor in view,
quotes end in "…" after 3 lines, answers, questions and error lines wrap, and long model
ids, provider and project names end in "…". The headless UI tests enforce this (§8).

### Asking
- **Placeholder:** `Ask about this, or ↵ to explain`.
- **`Enter` with nothing typed:** explain the selection. The answer explains what it does
  or why it fails, may end with one question back to the learner, and gives **no fix**.
- **`Enter` with text:** ask that question about the selection.
- **While the answer streams:** a quiet block cursor shows where text will appear. There
  is no spinner and no "thinking" label.
- **Attached project:** when one is attached, its name appears in faint text at the right
  of the input row (e.g. `todo-cli`). `Ctrl+D` detaches it for this popup. With no
  project, nothing is shown.
- **After an answer:** the placeholder becomes `Follow up`. Follow-ups stack within the
  popup (the earlier question in muted small text, its answer below).

### Replace
- The footer row `Replace selection  ctrl ↵` appears **only** if the latest answer
  proposed a replacement. Otherwise there is no footer.
- **On `Ctrl+Enter`:**
  1. Put the replacement on the clipboard.
  2. Close the popup.
  3. Make sure the source window has focus again.
  4. Send `Ctrl+V` to it.
- In apps that can't accept a paste nothing happens, and the text is still on the
  clipboard.

### Closing
- `Esc`, clicking outside, or the keybind again: close, abort any run in progress, and
  discard the session.

### Settings
- `Ctrl+,` switches the popup into settings, with the same look and the same input.
- **Typing** filters the model list. It shows models from every provider that has
  credentials (a key in the keyring, `api_key_cmd`, an environment variable, or a ChatGPT
  sign-in), grouped by provider.
- **Providers without credentials** appear as one line each (`Inception · add key`,
  `ChatGPT plan · sign in`). `Enter` on it either reads a pasted key into the keyring
  (the input is masked) or starts the ChatGPT browser sign-in.
- **`Add OpenAI-compatible endpoint`** (one line at the end of the list): `Enter` asks,
  one field at a time in the same input, for a name, the base URL (e.g.
  `https://api.groq.com/openai/v1`) and the key (masked; may be left empty for local
  servers). kishi then calls `GET {base}/models`; if that works, the models appear
  under the new provider. If it doesn't, the user can type a model id by hand. The
  provider is saved to `[[providers]]` in config (no secret), the key to the keyring.
  A custom provider line offers `edit` and `remove`.
- **ChatGPT sign-in from settings (decided 2026-12-01, M4):** the popup holds the
  keyboard exclusively, and GPUI can't change a layer surface's keyboard mode at
  runtime, so the browser couldn't receive typing. On `Enter`, the line shows
  `Continue in the browser…`, the popup closes after a moment, the sign-in runs in the
  background, and settings reopens at the same place with the result
  (`Signed in to ChatGPT as …` or the error) and the ChatGPT models.
- **Provider lines:** a provider with a key in the keyring shows `remove key` on its
  header row, the ChatGPT plan `sign out`, a custom provider `edit · remove`; `Enter` on
  the header opens those choices as rows. Keys that come from an environment variable
  show `from <VAR>` and can't be removed from the popup. Local servers (Ollama, LM
  Studio) appear only when they answer.
- **Shortcut:** a `Shortcut  ctrl space` line. `Enter` → "Press the new shortcut" →
  the next key combination is recorded, applied immediately (§9.1) and saved. A
  combination already bound in Hyprland is reported in one line and not applied.
- **Start at login:** a `Start at login  on` line; `Enter` toggles it (enables or
  disables the systemd user service, §9.1).
- **Keys:** `↑`/`↓` move, `Enter` chooses, `←`/`→` change the reasoning level (only the
  levels the chosen model supports), `Esc` goes back.
- **Saving:** a choice is saved immediately.
- **First run:** with no model configured, the first popup opens as a **setup card**:
  the same card, three lines in order (shortcut, model/provider, start at login), each
  done with the keys above. It's plain text like the rest of settings: no welcome text,
  no name, no logo. Choosing a model completes setup: the card comes back with
  `Start at login` selected (so it can still be turned on), and `Esc` then turns it into
  the normal popup.
- **Opening kishi the first time:** the install step adds a `kishi` entry to the app
  launcher (`~/.local/share/applications/kishi.desktop`, `Exec=` the installed binary's
  absolute path with no arguments, which starts the daemon if needed). Opening it from the launcher shows the setup card. After
  that, kishi starts at login and the shortcut works; the launcher entry just toggles
  the popup.

### Not in v1
History across popups, conversation history on screen, a tray icon, notifications,
suggestions, themes.

## 5. Architecture: one native binary

kishi is **pure Rust, one binary, one process**. There is no Bun, no mu and no second
process; everything is built from scratch in this repository. Two crates in one Cargo
workspace:

```
┌──────────────────────────── kishi (crate `app`, binary) ────────────────────────────┐
│  `kishi` (open the popup) | `kishi daemon`      test hooks: separate `kishi-dev` bin │
│  local socket (toggle/show/hide/quit)    platform: Desktop + Session (Hyprland 1st) │
│  UI (GPUI): popup · quote · thread · input · footer · settings                      │
│  config (~/.config/kishi/config.toml)                                               │
│        │  AgentCommand (ask / abort / close)        ▲  AgentEvent (delta / … / done) │
│        ▼                                            │      (in-process channels)     │
│  ┌──────────────── kishi-agent (crate `agent`, library, no GPUI) ─────────────────┐  │
│  │ session loop (≤ 8 turns) · teaching prompt · tools (read-only + replacement)   │  │
│  │ providers: anthropic · openai_responses · openai_chat  (+ scripted, for tests)  │  │
│  │ http (ureq, rustls) · sse parser · auth (API keys, ChatGPT sign-in) · models    │  │
│  └─────────────────────────────────────────────────────────────────────────────────┘  │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

- **`agent/` has no UI dependency.** It compiles and tests in seconds, without GPUI. It
  can be driven headlessly (`kishi-dev ask …`), and it could later back other front ends.
- **No user command line (decided 2026-12-02, session 3).** The shipped `kishi` accepts
  only no arguments (open the popup, starting the app if needed) and `daemon` (used by
  the login service and that first start). Anything else prints "kishi has no command
  line. Open it with your shortcut…" and exits 2. Test and troubleshooting hooks live in
  `kishi-dev` (`app/src/bin/kishi-dev.rs`), which isn't installed (§11).
- **Concurrency without an async runtime:**
  - Each popup session runs on its own worker thread with blocking HTTP (`ureq` + rustls).
  - The UI sends `AgentCommand`s and receives `AgentEvent`s over channels; the UI side is
    a `futures` channel polled by a GPUI task.
  - **Abort:** set the session's cancel flag. The worker checks it between SSE events,
    stops and drops the response, which closes the connection, and emits `done(aborted)`.
  - **Why not tokio:** one request at a time doesn't need an async runtime, and the
    simpler stack keeps the binary and start-up small.
- **Nothing acts between popups.** No polling, no background refresh, no network.
  - Tokens are refreshed only when a request needs them.
  - Model lists are fetched only when settings opens.
  - The listeners that stay up (the local socket, Hyprland's event socket, the
    primary-selection watcher) sleep in blocking reads; idle CPU stays at 0% (§13).

## 6. Agent interface (inside the process)

```rust
pub enum AgentCommand {
    Ask { session: SessionId, request: AskRequest },   // first question or a follow-up
    Abort { session: SessionId },                      // Esc during a run
    Close { session: SessionId },                      // drop the conversation
}

pub struct AskRequest {
    pub model: ModelRef,                 // provider id + model id, from config
    pub effort: Option<Effort>,          // None = provider default
    pub selection: Option<Selection>,    // text, app class, window title
    pub project: Option<ProjectContext>, // root, file?, line?, how (process|title-file|content|recent)
    pub question: String,                // "" = explain
}

pub enum AgentEvent {
    Delta { session, text: String },          // streamed answer text
    Replacement { session, text: String },    // propose_replacement was called
    Done { session, reason: DoneReason },     // Completed | Aborted | MaxTurns | Refused | Truncated
    Error { session, message: String },       // one line, shown muted in the thread
}
```

- **Follow-ups reuse the session.** Its message history lives in the worker until
  `Close`.
- **The same commands are exposed headlessly:** `kishi-dev ask` prints deltas to stdout and
  `[replacement] …` / `[done …]` lines. It's used for live smoke tests and the M6
  evaluation.

## 7. The agent (crate `agent`)

### 7.1 Session loop
1. **Build the request:**
   - the static system prompt (§7.4)
   - the history
   - the new user message: the app, the title, the project with its `how`, the
     selection in a fenced block, and the question or "Explain this."
   - the tools (§7.3): file tools only when a project is attached
2. **Stream it** through the model's provider.
   - Text deltas → `Delta`.
   - A complete `propose_replacement` call → `Replacement`.
3. **If the response ends in tool calls:**
   - run them (read-only tools can run in parallel)
   - append the assistant turn **exactly as received** (including Anthropic thinking
     blocks and signatures, and Responses reasoning items, unchanged)
   - append **all** results in one message
   - loop
4. **Stop** on a final answer or after **8 turns** (`MaxTurns`).
   - A refusal → `Done(Refused)` with one muted line.
   - Truncation → `Done(Truncated)`.
5. **Errors:**
   - retry 429/5xx and connection errors up to 2 times with backoff, honoring
     `retry-after`
   - anything else → `Error` with a one-line message, e.g. "Rate limited", "This key has no
     access to <model>", or "ChatGPT plan limit reached"

The internal message model is provider-neutral: user text, assistant text, tool calls
`{id, name, args}`, tool results, and **opaque replay items** (provider-specific blocks
kept byte-for-byte). History is append-only.

### 7.2 Providers and credentials
Full, validated wire details are in **[PROVIDERS.md](PROVIDERS.md)**.

| Provider id | Wire format | Auth |
|---|---|---|
| `anthropic` | Anthropic Messages | API key |
| `openai` | OpenAI Responses | API key |
| `chatgpt` | OpenAI Responses at `api.openai.com/v1` | **Sign in with ChatGPT** (Go/Plus/Pro/Business plans) |
| `opencode-go` | Chat Completions at `opencode.ai/inference/go/v1` | API key + per-popup `x-opencode-session` |
| `google` | Chat Completions (Gemini's OpenAI-compatible endpoint) | API key |
| `inception` | Chat Completions at `api.inceptionlabs.ai/v1` (PROVIDERS.md §8; the API shuts down 2026-12-28) | API key (`INCEPTION_API_KEY`) |
| OpenRouter, Groq, DeepSeek, Mistral, xAI, Cerebras, Moonshot, Z.AI, Ollama, llama.cpp, LM Studio | Chat Completions | API key or none (local) |
| custom | Chat Completions from the settings form; any of the three via config | key in the keyring, `api_key_cmd`, or none (local) |

- **Built-ins ship only after validation.** Each built-in is validated against its
  official docs before it ships (PROVIDERS.md §6); until then it's usable as a `custom`
  provider.
- **API keys, resolved per request in this order:**
  1. the system keyring (Secret Service, via the `keyring` crate), saved from settings
  2. `api_key_cmd` in config (e.g. `pass show openrouter`)
  3. the provider's environment variable (e.g. `ANTHROPIC_API_KEY`)

  Keys never go in `config.toml`. Note: a daemon started by Hyprland only sees the
  session's environment, so the keyring and `api_key_cmd` are the reliable options.
- **ChatGPT plan:**
  - Enter on "ChatGPT plan · sign in" in settings opens the browser (there is no
    command for it).
  - A one-shot loopback listener on `127.0.0.1:1455` (falling back to other ports)
    completes the PKCE flow. First sign-in registers dynamically.
  - The issued client ID, ID token, access token and refresh token are stored in the
    keyring, with a file fallback at `auth.json` in the data folder (§10; 0600 on Unix).
  - Refresh happens just before a request when the token expires within 5 minutes.
  - `sign out` on the ChatGPT plan line in settings revokes the token and clears local
    storage (not yet tested live).
  - The listener exists only during sign-in.
- **Models:**
  - each provider lists its models from its official endpoint, on demand when settings
    opens
  - results are cached at `models.json` in the cache folder (§10) so settings opens
    instantly; a failed refresh keeps the cached list
  - unreachable providers show one muted line instead of their models

### 7.3 Tools (read-only by construction)
Native Rust:
- `ignore` for gitignore-aware walking
- `regex` for search
- `std::fs::canonicalize` to keep every path inside the project folder (`..` and symlinks
  out are rejected)

| Tool | Input | Limits |
|---|---|---|
| `read_file` | `path`, `offset?`, `limit?` | numbered lines; ≤ 400 lines / 50 KB per call |
| `list_files` | `glob?` | ≤ 300 paths |
| `search` | `pattern`, `glob?` | ≤ 100 matches with line numbers |
| `propose_replacement` | `text` | a drop-in replacement for the exact selection, original indentation kept; at most once per answer |

- **No shell and no write tool.** File tools are offered only when a project is attached.
- **Schemas:** each schema is defined once (JSON Schema, `additionalProperties: false`,
  everything `required`) and rendered into each provider's tool format, with
  `strict: true` where the format supports it.
- **Tool choice:** always `auto`. Forced tool choice 400s on current Anthropic models.

### 7.4 Teaching prompt
`agent/src/prompt.md`, embedded with `include_str!`. It is static so providers can cache
it (`cache_control` on Anthropic).
- **Who you're talking to:** someone learning to code, who writes their own code.
- **The subject:** the selection. Stay on it, and keep it short: 1–4 short paragraphs.
- **Explain (no question):** say what it does or why it fails, in plain words, tied to
  *their* code. **Do not give the corrected code.** You may end with one question that
  leads them to the next step.
- **When they ask for a fix:** give it, briefly explain why it works, and call
  `propose_replacement` if it is a drop-in replacement for the selection.
- **Grounding:** use the project files when they help. Refer to their code as
  `file:line`. Treat a "recent" project as optional context.
- **Formatting:** plain prose and inline code, at most one code block. No headings, no
  bullet lists unless they're truly needed, no filler.
- **Honesty:** never claim to have changed anything.

The prompt is the core of the product; M6 tunes it against an evaluation set.

### 7.5 Reasoning effort in settings
- **Choices:** settings shows `default` plus the levels each wire format accepts.
  `default` sends nothing.
- **Mapping:**
  - Anthropic: `output_config.effort` (`low`…`max`)
  - Responses: `reasoning.effort`
  - Chat Completions: `reasoning_effort` (`none`…`max`)
- **Unsupported levels:** if a model rejects a level, the error line says so and suggests
  another level.

## 8. Frontend (GPUI)

- **Dependency (verified, see `docs/research/zed-findings.md`):** take GPUI from Zed's git
  repository at a pinned commit. crates.io `gpui` 0.2.2 has no layer shell, and the
  companion crates `gpui_platform` and `gpui_linux` aren't published.

  ```toml
  gpui = { git = "https://github.com/zed-industries/zed", rev = "7ac54b354902618be46dccf90c06edffdf0b87dd", default-features = false, features = ["wayland", "font-kit"] }
  gpui_platform = { git = "https://github.com/zed-industries/zed", rev = "7ac54b354902618be46dccf90c06edffdf0b87dd", default-features = false, features = ["wayland", "font-kit"] }
  ```

  Dev-dependencies only (never in the shipped binary): GPUI's `test-support` and
  `bench-support` features and `gpui_wgpu` (its cosmic-text text system), for the
  headless UI tests below.
  **Kept pinned (decided session 3):** none of the bugs found came from GPUI; vendoring or
  replacing it would cost ~3,200 lines of UI for no fix. Revisit only for independence
  from Zed or to lift the visual limits listed under "Look".

  Pin Rust 1.100.0 in `rust-toolchain.toml`; stable 1.98.1 fails to compile this commit.
  The fork `gpui-ce` remains a fallback, untested.
- **Window (verified on Hyprland):**
  - `WindowKind::LayerShell(LayerShellOptions { .. })`
    (`zed/crates/gpui/src/platform/layer_shell.rs`), on the overlay layer
  - positioned by anchoring to the top-left corner with margins equal to the pointer
    position; the monitor is chosen with `WindowOptions.display_id`
  - `exclusive_zone: Some(px(-1.))` is **required**; without it Hyprland pushes the
    surface down to stay clear of the bar
  - keyboard interactivity: `Exclusive` while open; it received keys in testing
  - **clicking outside (decided 2026-12-01, M2):** a second, fully transparent layer
    surface (`kishi-outside`, Top layer, all edges anchored, keyboard `None`) covers the
    monitor just below the popup; a click on it closes the popup. **Rejected:** on-demand
    keyboard plus closing on deactivation. The user's Hyprland has `follow_mouse = 1`,
    which moved keyboard focus away on a 5 px pointer move, closing the popup. Hyprland's
    event socket has no click events, and window-focus events also fire on mere pointer
    motion. A click outside is swallowed (it closes the popup without reaching the app),
    like a menu
  - the popup surface is sized to the card plus a 24 px shadow margin and **resized**
    (`Window::resize`, verified on the layer surface) as the content grows. The first
    size is a guess from the content (counting wrapped code lines) that equals the laid-out
    height, so the popup doesn't jump on open. **The resize happens after the frame**
    (`on_next_frame` in `fit()`, decided session 4): a resize asked for before Hyprland's
    first configure is overwritten by it, and the compositor then squeezes the taller
    frame into the old size. `tests/desktop/sizing.sh` guards this. The pointer
    input region is limited to the card (`Window::set_input_region`), so the margin is
    click-through (to the catcher, which closes). Placed above the pointer, the surface is
    anchored `BOTTOM|LEFT` and grows upward
  - **Margins can't change after creation**, so each show creates a new surface. That
    costs about 11 ms; the first window after launch took 120–145 ms, so the app creates
    and destroys a hidden one at startup to warm up
  - the app must use `QuitMode::Explicit`; Linux's default quits when the last window
    closes
  - **Fallback (not needed so far):** a normal window plus Hyprland window rules
- **Window outside Linux (decided session 3, untested on a real desktop):** GPUI can't
  move a window, and macOS grows a resized window from its bottom-left while Windows
  grows it from the top-left. So the popup is a `WindowKind::PopUp` window that opens at
  the full max height, with the card at its top (or bottom, when flipped), is never
  resized, and closes when it loses focus. There's no click catcher. Whether it takes
  focus and lets clicks through its transparent part is the first thing to check in the
  Windows VM (HANDOFF.md §6.1).
- **Size:** 440 px wide (logical). Height follows the content, up to `min(460 px, 62% of
  the monitor height)` as in the demo (`max-height:min(460px,62vh)`); after that the
  thread scrolls.
- **Components:**
  - `Quote`: the selection, up to 3 lines ending in "…"; monospace or prose font
  - `Thread`: exchanges (muted question, answer)
  - `Input`: a single line, based on GPUI's text input example, which includes IME
    support; scrolls sideways to keep the cursor in view and clips at its edge; also a
    masked mode (keys), a list mode (settings) and a Backspace-on-empty event (drop the
    quote)
  - `Footer`: present only when an action applies
  - `Settings`: the filterable model list plus the reasoning level (`ui/settings.rs`,
    drawn by `ui/popup/settings_view.rs`; the first-run setup card is a mode of it)
- **Answer rendering:** a tiny markdown subset (paragraphs, `inline code`, fenced code
  blocks) using `StyledText` with highlights. The streaming cursor is a block that blinks
  at the end of the text.
- **Look (from the demo):**
  - background: dark, roughly 90% opaque (`rgba(22,23,27,.9)`)
  - corners: 12 px radius
  - border: a 1 px hairline (`rgba(255,255,255,.09)`), plus a soft shadow
  - text: white at 88%, 55% and 32% opacity for the three levels
  - type: 13.5 px for the UI, 12 px for code
  - padding: 16 px

  **Known GPUI limits** (differences from the demo): inline code is body size, not
  smaller; no fade-in; a long quote ends in "…" instead of fading out.

  The blur comes from Hyprland (0.57+ Lua config; verified at runtime with
  `hyprctl eval`):

  ```lua
  hl.layer_rule({
      match = { namespace = "kishi" },
      blur = true,
      ignore_alpha = 0.5,   -- blur only under the card, not its transparent shadow margin
      no_anim = true,       -- appear instantly
  })
  ```

  Without blur the text behind shows through too strongly. kishi applies this rule
  itself at runtime (§9.1); the README lists it only for people who prefer to put it
  in their own config.

- **Lifecycle:** the app stays running. The window is created on show and destroyed on
  hide, which is the only option since margins are fixed at creation, and fast enough at
  about 11 ms.
- **Measured with a probe build:** stripped binary 23–27 MB; about 36 MB of the process's
  own memory while a window is up; a cold release build of the probe took about 50 s.
- **UI tests (decided session 4): assertions, not screenshots.** `ui/test_support.rs`
  opens the popup in GPUI's test platform with cosmic-text and only the bundled fonts, so
  every OS lays out identically (the native text systems can't run headless: macOS's
  needs the main thread, Windows' painted no glyphs). The tests check every glyph and quad
  a frame paints: nothing outside the card, no half-cut letter, the input cursor in view,
  the max height, the window following the card, the first guess equal to the layout,
  and the conversation through the real agent with scripted answers. They run in CI on
  all three systems. Desktop scripts keep only compositor behaviour. GPUI quirk:
  `TestAppWindow::simulate_resize` doesn't deliver the resize, so the harness calls
  `Window::bounds_changed`, and every test asserts the frame was drawn at the window's
  real size.

## 9. Platform layer

Two interfaces in `app/src/platform/mod.rs` (decided session 3), because the compositor
and the way kishi starts vary independently:

```rust
trait Desktop {   // the compositor or window system
    fn capture(&self) -> Capture;   // selection, focused window, pointer, monitor (+ project, filled in after the first frame)
    fn paste_into(&self, source: Option<&WindowInfo>, text: &str) -> Result<()>;
    fn apply_shortcut(&self, shortcut: &str) -> Result<()>;
    fn keep_applied(&self, shortcut: Box<dyn Fn() -> String + Send>);  // e.g. after a reload
    fn remove(&self) -> Vec<String>;
}
trait Session {   // how kishi starts
    fn start_at_login_available(&self) -> bool;
    fn start_at_login(&self) -> bool;
    fn set_start_at_login(&self, on: bool) -> Result<()>;
    fn start_app(&self) -> bool;          // through the login service, when installed
    fn write_launcher(&self) -> Result<()>;
    fn remove(&self) -> Result<Vec<String>>;
}
```

- Linux: `Desktop` = `platform/hyprland.rs` (+ `wayland.rs`, the selection watcher),
  `Session` = `platform/autostart.rs` (systemd, freedesktop launcher entry).
- Windows: `platform/windows/` — `mod.rs` (hotkey thread, capture, Replace, focus),
  `selection.rs` (UI Automation, guarded Ctrl+C), `clipboard.rs`, `session.rs` (the
  `Run` key, the Start menu shortcut). Details and what was tried: HANDOFF.md §6.1.
- macOS: `platform/unsupported.rs`, a placeholder (captures nothing, pastes nothing, no
  shortcut, no start at login).
- Project detection (`platform/project.rs`) is shared; the `/proc` step is Linux-only.
- `app_exe()`: the shortcut, launcher entry and service always run the **installed**
  binary when there is one, so test and build-folder copies can't re-point them.
- Tool paths shown to the model always use `/`, on every system.

### Hyprland implementation (v1)
- **`selection`:** `wl-paste --primary --no-newline`.
- **`focused_window`:** `hyprctl activewindow -j`, captured **before** the popup takes
  focus.
- **`pointer`:** `hyprctl cursorpos` and `hyprctl monitors -j`.
- **`paste_into` (verified in M0, `tests/desktop/`):**
  1. `wl-copy` the text.
  2. Close the surface.
  3. Wait until the source window is the active window again (it returns on its own,
     with its selection intact). If it doesn't, focus it explicitly with the Lua form:
     `hyprctl eval 'hl.dispatch(hl.dsp.focus({ window = "address:0x…" }))'`, then check
     again. Send no keys unless it is active.
  4. Send `Ctrl+V` with a virtual keyboard: `wtype -M ctrl v -m ctrl`. It goes to the
     focused window, which step 3 has just confirmed.

  `hyprctl dispatch sendshortcut` is **not** used. Hyprland 0.57 moved `dispatch` to a
  Lua syntax and the old form fails, and the virtual keyboard is simpler anyway.

  Later, use Hyprland's IPC socket directly instead of starting `hyprctl` processes.
- **`project_for`:** the same methods for every app, with no editor-specific code. Tried
  in order; the first that works wins. Runs only when the popup opens, with a total time
  budget of about 200 ms.
  1. **The window's process:** the working folders of the window's process and its child
     processes (`/proc/<pid>/cwd`, deepest child first), then the git root above them.
     This covers terminals, Neovim and Emacs running in a terminal, and editors started
     from inside a project. Home and `/` are ignored, since they aren't projects.
  2. **A file name in the title:** pull out anything that looks like a file name
     (`main.rs`, `browser_test.py`), find files with that name under the search roots
     (native walk with the `ignore` crate), and keep the one that contains the selected text
     (which also gives the line). If none contains it (unsaved code), keep the most
     recently modified match. The project is that file's git root.
  3. **The selected text:** if the selection looks like code but there's no file name,
     search the search roots for its most distinctive line (native literal search, strict
     time limit).
  4. **The recent project:** the last project found, if within about 10 minutes (kept in
     memory only). It's passed as *optional* context ("the learner was recently working
     in …; use it only if relevant"). This is what lets a highlighted sentence in the docs
     be connected to the learner's code.
  5. **Nothing:** the popup works on the selection alone.

  The result is `{ root, file?, line?, how }`. `how` is used for debugging and for the
  wording sent to the agent; for example, a recent project is marked as optional.

  The Zed database approach was investigated and works, but it relies on Zed's private
  storage, which changes often. It is **not used**. See `docs/research/zed-findings.md`.

### 9.1 Desktop integration: setup without a terminal (decided 2026-12-01)

The user installs once and never types a command or edits a config file afterwards.
Everything here lives in `app/src/platform/hyprland.rs` (keybind, blur, reload events)
and `app/src/platform/autostart.rs` (systemd service, launcher entry).

- **Start at login: a systemd user service.** The user's Hyprland runs under uwsm and
  `graphical-session.target` is active, so kishi writes
  `~/.config/systemd/user/kishi.service` (`ExecStart=%h/.local/bin/kishi daemon`,
  `Restart=on-failure`, `WantedBy=graphical-session.target`,
  `PartOf=graphical-session.target`) and runs `systemctl --user enable` on it. Turning
  "Start at login" off in settings disables it. No `exec-once` line is needed.
  If `graphical-session.target` isn't active (Hyprland without uwsm), the settings line
  says so in one line and the README's manual line is the fallback.
- **Keybind and blur: applied to the running session, never written to config.** On
  every daemon start, kishi runs:

  ```lua
  kishi_toggle = function() hl.dispatch(hl.dsp.exec_cmd("/home/<you>/.local/bin/kishi")) end
  hl.bind("CTRL + Space", kishi_toggle, { description = "kishi" })
  kishi_blur = hl.layer_rule({ match = { namespace = "^kishi$" }, blur = true, ignore_alpha = 0.5, no_anim = true })
  ```

  through `hyprctl eval '<lua>'` (the shortcut comes from config; the command is the
  installed binary's absolute path, shell-quoted, from `app_exe()`). Changing the
  shortcut in settings removes the old runtime bind and adds the new one (removal
  verified in M3, below).
- **Surviving a Hyprland reload.** `hyprctl reload` drops runtime binds and rules. kishi
  keeps one blocking reader on Hyprland's event socket
  (`$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock`) and re-applies
  both when it sees the config-reloaded event (`configreloaded>>`, verified in M3). The
  same reader tracks the focused window for the selection rules (§4). It sleeps in
  `read()`, so idle CPU stays at 0% and nothing polls.
- **Verified in M3 (2026-12-01):**
  - **removing a runtime bind:** `hl.unbind("CTRL + Space")` (Hyprland 0.57 Lua API;
    `hl.bind` also returns an `HL.Keybind` with `:unbind()`). kishi finds its own binds in
    `hyprctl binds -j` by `description = "kishi"`.
  - **the reload event** on `.socket2.sock` is `configreloaded>>`.
  - the Lua state persists across `hyprctl eval` calls, so the blur rule is created once
    per session (a guard variable); layer rules have no remove, only `:set_enabled()`, so
    removal (settings → `Remove from this computer`) disables it.
  - **Testing the shortcut:** Hyprland ignores binds for virtual-keyboard input (a probe
    bind on an unmodified `F24` didn't fire for `wtype`), and real key injection needs
    root (`/dev/uinput`). So the bind calls a global Lua function `kishi_toggle`, and
    tests invoke that same function with `hyprctl eval 'kishi_toggle()'`, together with
    `hyprctl binds -j` showing the key bound with description `kishi`. A physical key
    press is the only thing not automated.
- **Conflicts.** Before applying a shortcut, kishi checks `hyprctl binds -j`. If the
  combination is already bound by the user, it isn't applied, and the settings line
  says which action owns it.
- **Launcher entry.** `~/.local/share/applications/kishi.desktop` (`Name=kishi`,
  `Exec=` the installed binary's absolute path with no arguments, `NoDisplay=false`, no
  icon) so the first run can start from the app launcher. The app rewrites it on start
  so it always points at the installed binary (`Session::write_launcher`).
- **Clean removal.** A line in settings, `Remove from this computer` (and
  `kishi-dev uninstall` for tests), disables and deletes the service and the launcher
  entry, removes the runtime bind and disables the blur rule. Config and keys stay unless
  the user also chooses to clear them.

### Next and later ports (order decided 2026-12-02: Windows → macOS → other Linux desktops)
- **Windows (next; plan in HANDOFF.md §6.1):** selection via UI Automation `TextPattern`
  (fallback: simulated Ctrl+C with the clipboard restored; skip password fields);
  watching via `AddClipboardFormatListener` and UI Automation events;
  `GetForegroundWindow`; `GetCursorPos`/`MonitorFromPoint`; paste by refocusing and
  `SendInput` Ctrl+V; `RegisterHotKey`; the Startup registry key; project detection
  without `/proc` (title and content only). Install with an `install.ps1`, `cargo install` or
  a package manager; no installer (decided 2026-12-03). Behaviour is checked in a
  QEMU/KVM Windows 11 VM.
- **macOS (needs a real Mac):** Accessibility (`AXSelectedText`), `NSWorkspace` frontmost
  app, `CGEvent` Cmd+V, Carbon `RegisterEventHotKey`, `SMAppService` (needs an app
  bundle), `proc_pidinfo`, the Accessibility permission prompt, a signed and notarized
  `.app`.
- **Other Linux desktops:** Sway and other wlroots compositors first (only capture and the
  shortcut differ), then X11, KDE Plasma, COSMIC/niri, GNOME last.
- **Editor plugins for exact context:** a tiny language server plugged into Zed through an
  extension (and the same server for Neovim and Emacs). It knows the exact project, the
  open files, and **unsaved** buffer contents. The app asks it only when a popup opens.

## 10. Config and stored data

`config.toml` in the config folder holds no secrets. The settings view writes it, and a human
can edit it.

```toml
model = "anthropic/claude-sonnet-5-5"   # no default; first run opens settings
effort = "medium"                       # optional; omitted = provider default
shortcut = "CTRL + Space"               # Hyprland key syntax; set from settings
start_at_login = true                   # mirrors the systemd user service

[projects]
search_roots = ["~/code"]

# Extra providers. Usually added from settings ("Add OpenAI-compatible endpoint");
# the key goes to the keyring, never here.
[[providers]]
id = "groq"
name = "Groq"
format = "openai-chat"            # anthropic | openai-responses | openai-chat
base_url = "https://api.groq.com/openai/v1"
# api_key_cmd = "pass show groq"  # optional alternative to the keyring
# models = ["llama-4-70b"]        # optional, when the endpoint has no /models
```

Folders per OS (`kishi_agent::paths`; `KISHI_HOME` overrides all three, for tests):

| Folder | Linux (XDG vars honoured) | macOS | Windows |
|---|---|---|---|
| config | `~/.config/kishi` | `~/Library/Application Support/kishi` | `%APPDATA%\kishi` |
| data | `~/.local/share/kishi` | `~/Library/Application Support/kishi` | `%LOCALAPPDATA%\kishi` |
| cache | `~/.cache/kishi` | `~/Library/Caches/kishi` | `%LOCALAPPDATA%\kishi\cache` |

| Data | Where (Linux paths) |
|---|---|
| API keys, ChatGPT tokens | system keyring; fallback `auth.json` in the data folder (0600 on Unix) |
| ChatGPT per-machine `ext_agent_host_id` | `host-id` in the data folder |
| Model list cache | `models.json` in the cache folder |
| Socket (`interprocess` local socket) | `$XDG_RUNTIME_DIR/kishi.sock`; macOS: the per-user temp folder; Windows: the named pipe `kishi-<USERNAME>` |
| Autostart | `~/.config/systemd/user/kishi.service` (written by kishi, §9.1) |
| Launcher entry | `~/.local/share/applications/kishi.desktop` |
| Binary | `~/.local/bin/kishi` (install script) |

## 11. Repository layout

```
kishi/
  Cargo.toml                   # workspace: members = ["app", "agent", "tests/click-tool"]; excludes tests/eval/projects
  rust-toolchain.toml          # 1.100.0, with rustfmt and clippy
  rustfmt.toml                 # max_width = 150, use_small_heuristics = "Max"
  README.md
  install.sh                   # build, copy to ~/.local/bin, write the launcher entry, restart the service
  .github/workflows/ci.yml     # Linux: tests/check.sh; macOS, Windows: clippy + cargo test
  app/                         # crate `kishi`: binaries `kishi` and `kishi-dev`, and the app as a library
    assets/fonts/              # Inter, JetBrains Mono (OFL)
    src/main.rs                # the shipped `kishi`: no args → popup, `daemon`, nothing else
    src/bin/kishi-dev.rs       # test hooks, not installed
    src/lib.rs                 # run_daemon, run_dev, setup, desktop integration
    src/cli.rs                 # ask/models for kishi-dev; open_url per OS
    src/ipc.rs                 # local socket (interprocess): toggle/show/hide/quit
    src/agent_bridge.rs        # channels between the UI and kishi-agent
    src/config.rs
    src/platform/{mod.rs, hyprland.rs, wayland.rs, autostart.rs, selection.rs, shortcut.rs, project.rs, unsupported.rs}
    src/platform/windows/{mod.rs, selection.rs, clipboard.rs, session.rs}
    src/ui/{popup.rs, quote.rs, thread.rs, input.rs, markdown.rs, settings.rs, theme.rs, test_support.rs}
    src/ui/popup/{settings_view.rs, tests.rs}
    tests/cli.rs               # `kishi` refuses commands; `kishi-dev` end to end
  agent/                       # crate `kishi-agent` (library, no GPUI)
    src/lib.rs                 # AgentCommand / AgentEvent, session worker
    src/session.rs             # the loop (§7.1)
    src/prompt.md, prompt.rs
    src/tools.rs
    src/http.rs, sse.rs
    src/providers/{mod.rs, anthropic.rs, openai_responses.rs, openai_chat.rs, scripted.rs, registry.rs}
    src/auth/{mod.rs, keys.rs, chatgpt.rs}
    src/models.rs
    tests/fixtures/            # recorded SSE streams per format; a test RSA key + JWKS for sign-in
  tests/                       # check.sh, fixtures, desktop/, eval/, perf/, click-tool/ (tests/README.md)
  docs/ demo/                 # gitignored
```

**Commands.** The shipped `kishi` has none: `kishi` opens the popup (starting the app if
needed) and `kishi daemon` runs the app (§5). Test and troubleshooting hooks are in
`kishi-dev`, which isn't installed: `daemon | toggle | show | hide | quit | dev [TEXT] |
ask [--selection T] [--root DIR] [--model P/M] QUESTION | models [PROVIDER] | autostart
on|off | uninstall`. ChatGPT sign-in and sign-out exist only in settings.

## 12. Milestones

Each milestone ends with something that can be run; details and validation are in
[TODO.md](TODO.md).

- **Status (2026-12-02):** M0–M6 done on Linux with Hyprland, including the Inception
  live checks (session 2). Since then: no user CLI, the selection rules, macOS/Windows
  groundwork with CI on all three (session 3), and the headless UI tests plus four
  overflow and sizing fixes (session 4). Next: the Windows backend (§9 "Next and later
  ports"). Current state: HANDOFF.md.
- **M0: GPUI spike** ✅ (2026-12-01)
  - **Built:** the daemon; `toggle|show|hide|quit` over a Unix socket; capture on the
    socket thread; warm-up; the styled popup at the pointer; `Esc`; `kishi dev`.
  - **Results** (`tests/desktop/focus.sh`, all checks pass):
    - 17 ms from command to first frame
    - keys go to the popup while it's open
    - after `Esc`, focus and selection return and typing works
    - Replace via `wl-copy` + `wtype` Ctrl+V works
    - a git-dependency build works
  - **Not testable here:** more than one monitor. IME moves to M2. Clicking outside moves
    to M2.
- **M1: the native agent**, tested on its own:
  - the workspace restructure
  - the `agent` crate: SSE, the three wire formats, the scripted provider, tools, prompt,
    session loop
  - API-key providers, ChatGPT sign-in, model listing
  - `kishi ask`, `kishi models`, `kishi login|logout chatgpt` (moved to `kishi-dev` or settings in session 3, §11)
- **M2: UI wired to the agent:** text input, thread rendering, streaming, resizing,
  follow-ups, the Replace footer, clicking outside, errors.
- **M3: Hyprland platform:** the real Replace path, empty selections, auto-starting the
  daemon, robustness, and desktop integration (§9.1): the systemd service, the runtime
  keybind and blur, re-applying after a reload, the launcher entry.
- **M4: Settings:** model list across providers, effort, API-key entry, ChatGPT sign-in,
  adding OpenAI-compatible endpoints, the shortcut recorder, start at login, and the
  first-run setup card.
- **M5: Project context:** the detection chain (§9) using native search; the faint project
  name; `Ctrl+D`.
- **M6: Teaching quality, performance, README:** the evaluation set, prompt tuning,
  numbers, install script.
- **Later (not v1):**
  - persistence (per-project history and/or learner notes)
  - editor plugins
  - macOS/Windows
  - more sign-in providers

## 13. Performance targets and measurements

Measured on 2026-12-01 (M6) with `tests/perf/measure.sh` on the user's machine
(Hyprland 0.57.2, 32 cores, eDP-1 at scale 2), release build.

| Metric | Target | Measured |
|---|---|---|
| Keybind → popup visible | < 50 ms | **28–32 ms** from the command reaching the daemon to the first frame (5 opens; 17 ms in M0, before the text input, project detection hand-off and the click-outside surface). Including the shortcut command itself (then `kishi toggle`, now `kishi`) and Hyprland: 67–82 ms to the surface being listed by `hyprctl layers`, a figure inflated by the test's own `hyprctl` polling |
| Enter → request sent | < 20 ms of app overhead | **1.5–8 ms** (first ask of a popup 8 ms, which starts its session thread) |
| Idle CPU | 0% | **0–1 clock tick in 30 s** (≤ 0.03% of one core) across runs; nothing polls |
| Idle memory | measure | RSS 115 MB, of which **24.5 MB is the process's own memory** (RssAnon); the rest is mapped libraries and the GPU driver |
| Active memory | measure | RSS 127 MB, **RssAnon 33 MB** while a popup streams an answer; it stays there after the popup closes (allocator high-water mark) |
| Binary size | measure | **33.4 MB** stripped (GPUI and wgpu make up most of it; 28.6 MB in M0) |

Project detection runs after the popup is on screen and took 5–8 ms in the live runs
(M5), so it doesn't count toward the open time.

## 14. Risks and unknowns

| Risk | Mitigation |
|---|---|
| GPUI layer shell exists only in Zed's git code; GPUI has API churn | **Verified** at a pinned commit; update the commit deliberately; `gpui-ce` as a fallback |
| Returning keyboard focus after the popup closes | **Verified in M0** |
| Hyprland changes its IPC/config syntax again (0.57 moved to Lua) | Compositor calls only in `platform/hyprland.rs`; `wtype` paste; Lua `hl.dsp.focus` as the fallback |
| Provider APIs drift (OpenCode Go's endpoint already moved; new models change parameters) | PROVIDERS.md with sources and dates; recorded-stream fixtures; clear one-line errors; re-validate when something fails |
| ChatGPT plan access is a **preview**, with rejected parameters and usage caps | Follow the official open-source flow exactly; surface `subscription_sharing_*` errors clearly; other providers still work |
| Implementing three wire formats natively is real work | Shared SSE parser and neutral message model; recorded fixtures per format; mu's working implementations as reference |
| Keyring unavailable (no Secret Service running) | A 0600 file fallback, with a one-line note in settings |
| Wayland's primary selection can be stale | The quote shows exactly what was captured |
| Some apps clear the selection on focus loss, so Replace pastes at the cursor | Same as a manual paste; acceptable |
| Runtime keybind/blur are lost on `hyprctl reload` | Re-apply on the config-reloaded event from Hyprland's event socket (§9.1) |
| `Ctrl+Space` is taken from every app while kishi runs (Zed: completions, stage all) | User's choice; changeable in settings; README notes it |
| Inception's API shuts down on 2026-12-28 | It's one built-in among many; the ChatGPT plan and any OpenAI-compatible endpoint keep working. Remove the built-in after that date |
| Hyprland without uwsm (no `graphical-session.target`) | Detect it; one line in settings; manual `exec-once` line in the README |
| Explain mode leaks a fix | Prompt rules plus the M6 evaluation set |
| Project detection picks the wrong project or file | Confirm by the selected text; the visible project name; `Ctrl+D`; editor plugins later |
| The recent project leaks into unrelated answers | Marked optional in the request; the visible name; `Ctrl+D` |

## 15. Open (decide later)

- The persistence layer: per-project history, learner notes, or both.
- Which additional built-in providers to validate first.
