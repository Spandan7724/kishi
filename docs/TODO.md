# TODO

The work list for finishing v1. Read [PROJECT.md](PROJECT.md) and [PLAN.md](PLAN.md)
first, and [PROVIDERS.md](PROVIDERS.md) before touching any provider code. Paths are
relative to the repository root (`~/code/kishi`).

> **Reading the v1 items below:** they're a dated record. Commands they name (`kishi
> toggle`, `kishi ask`, `kishi models`, `kishi uninstall`, `kishi login|logout chatgpt`)
> were moved in session 3: the shipped `kishi` now has no command line, the test hooks
> are `kishi-dev <same command>`, and ChatGPT sign-in/out is only in settings (PLAN.md
> §11). What's left now is at the end of this file and in HANDOFF.md §6.

**How to use this file**
- Work top to bottom; milestones build on each other.
- Check a box (`[x]`) **only after its validation has run and passed**. Paste the key
  output (or a one-line summary with the command) into the session, so the evidence is in
  the transcript.
- If something turns out differently than planned, update PLAN.md/PROJECT.md in the same
  step, and add a dated note under the milestone.
- kishi is **native Rust built from scratch**. Don't add Bun/Node, mu, or an LLM SDK
  dependency. mu's source (`~/code/mu`) may be *read* as a reference for wire details;
  it's never a dependency and never an authority. Official docs are the authority.
- Don't edit the user's Hyprland config, the mu repository or anything outside this
  repository (except `~/.config/kishi/` and temporary files in `/tmp`).
- **Git (since session 4):** commit finished work as logical one-line commits in the
  repository's style; push only when the user explicitly says so. (During v1 the rule was
  "don't commit or push".)
- **Live model calls:** prefer the scripted test provider for everything that doesn't
  need a real model. For live calls, use whatever credentials the user has made available. **For v1 the user provides an Inception API key (`INCEPTION_API_KEY`) and a
  ChatGPT plan sign-in;** these are the live-test providers. Other providers are still
  built (they're part of v1); their live checks are recorded as "pending: needs
  credentials" (not faked), and their offline tests must still pass.
- **No terminal for the user after install.** Anything a user would otherwise do in a
  terminal or a config file (autostart, keybind, blur, adding a provider) must be doable
  from the popup (PLAN.md §4 Settings, §9.1).

---

## M0: GPUI spike ✅ (2026-12-01)

- [x] App skeleton in `app/`: daemon, `toggle|show|hide|quit` over a Unix socket, capture
      on the socket thread, warm-up, styled popup at the pointer, `Esc` closes,
      `kishi dev [TEXT]`.
- [x] Layer-shell surface on the overlay layer at the pointer (`exclusive_zone = -1`,
      `QuitMode::Explicit`).
- [x] `tests/desktop/focus.sh` → `ALL PASSED`:
  - keys go to the popup while it's open
  - after `Esc`, focus and selection return and typing works
  - `wl-copy` plus `wtype -M ctrl v -m ctrl` replaces the selection
- [x] 17 ms from command to first frame; full build from the GPUI git dependency works.
- [x] Blur via a Hyprland layer rule verified (runtime only, with `hyprctl eval`).

## M1: The native agent (crate `agent`), tested on its own

Spec: PLAN.md §5–7 and §10–11; PROVIDERS.md for every wire detail.

- [x] **Workspace restructure:**
  - root `Cargo.toml` with `members = ["app", "agent"]`
  - move `rust-toolchain.toml` to the root
  - `app` keeps building (`cargo build --release -p kishi`)
- [x] **`agent` crate skeleton:** `AgentCommand` / `AgentEvent` / `AskRequest` (PLAN.md
      §6); a session worker thread per session; a cancel flag.
- [x] **`http.rs`:**
  - `ureq` with rustls
  - User-Agent `kishi/<version>`
  - streaming body reader
  - retries for 429/5xx/connection errors (≤ 2, backoff, `retry-after`)
  - error mapping to one-line messages
- [x] **`sse.rs`:** a spec-compliant SSE parser (`event:`/`data:` multi-line, comments,
      `[DONE]`). Unit tests cover split chunks and CRLF.
- [x] **A neutral message model** with opaque replay items; append-only history.
- [x] **`providers/anthropic.rs`** per PROVIDERS.md §2:
  - `anthropic-version: 2026-10-21`
  - cached system prompt
  - strict tools
  - `output_config.effort`
  - no `thinking`, no sampling parameters
  - every SSE event type
  - thinking blocks and signatures replayed unchanged
  - `refusal` / `max_tokens` handling
  - model listing with pagination
- [x] **`providers/openai_responses.rs`** per PROVIDERS.md §3:
  - `instructions`, input items, function tools
  - every streaming event; success only on `response.completed`
  - `failed` / `incomplete` handling
  - `reasoning.effort`
  - `phase` preserved
  - **ChatGPT mode:** `store:false`, `stream:true`, none of the rejected parameters,
    full history in `input`, `subscription_sharing_*` error codes mapped to a clear line
  - model listing for both modes (`data[].id` vs `models[]` with `visibility=="list"`)
- [x] **`providers/openai_chat.rs`** per PROVIDERS.md §4:
  - messages/tools mapping
  - `stream_options.include_usage`
  - tool-call deltas concatenated by `index`
  - `reasoning_effort`
  - `[DONE]`
  - **OpenCode Go quirks** (PROVIDERS.md §5): base `https://opencode.ai/inference/go/v1`,
    a fresh `x-opencode-session` per session, the kishi User-Agent, the `401`/`403`
    meanings, models filtered to `type=="chat"`
  - Gemini base and auth (§7)
  - **Inception quirks** (PROVIDERS.md §8): base `https://api.inceptionlabs.ai/v1`,
    effort levels `instant|low|medium|high`, never `diffusing`, `null` argument deltas
    treated as empty, models filtered to `chat.completions`, no `parallel_tool_calls`
  - **custom endpoints:** plain §4 behaviour, no auth header when the key is empty,
    `/models` optional (fall back to configured or typed model ids)
- [x] **`providers/registry.rs`:**
  - built-ins: `anthropic`, `openai`, `chatgpt`, `opencode-go`, `google`, `inception`
  - custom providers from config (`format`, `base_url`, `api_key_cmd`, optional
    `models`), with an API to add/edit/remove one at runtime (used by settings in M4)
- [x] **Validate the OpenAI-compatible built-in candidates** (PROVIDERS.md §6: OpenRouter,
      Groq, DeepSeek, Mistral, xAI, Cerebras, Moonshot, Z.AI, Ollama, llama.cpp, LM Studio)
      against **each provider's official docs**:
  - check the base URL, auth header, models endpoint, streaming/tool support and
    reasoning parameter
  - record the source URL and date in PROVIDERS.md
  - add each validated one to the registry
  - leave unvalidated ones as custom-only, with the reason noted
- [x] **`auth/keys.rs`:** resolve keyring → `api_key_cmd` → env var; save/delete keys in
      the keyring (`keyring` crate, Secret Service); 0600 file fallback.
- [x] **`auth/chatgpt.rs`** per PROVIDERS.md §3b (official open-source token sharing):
  - PKCE S256, `state` / `nonce`
  - loopback listener on `127.0.0.1:1455` with port fallback; never `localhost`
  - dynamic registration via `dynamic_agent_client` + `agent_name_hint=kishi`
  - a per-machine `ext_agent_host_id`
  - the code exchange with `resource`
  - ID-token validation (`iss`, `aud`, `nonce`, `sub`)
  - storage of the issued client ID and tokens
  - on-demand refresh (rotating refresh token)
  - revocation on logout
  - **No `chatgpt.com/backend-api`.**
- [x] **`models.rs`:** on-demand listing per provider, a merged and sorted list, the
      `~/.cache/kishi/models.json` cache, one-line per-provider errors.
- [x] **`tools.rs`:** `read_file`, `list_files`, `search`, `propose_replacement` (PLAN.md
      §7.3) using `ignore` + `regex` + `canonicalize`, with limits. Schemas are defined
      once and rendered per format.
- [x] **`prompt.md` + `prompt.rs`:** the static teaching prompt (PLAN.md §7.4) and the
      user-message builder (a recent project is marked optional).
- [x] **`session.rs`:** the loop of PLAN.md §7.1, with ≤ 8 turns, parallel read-only
      tools, `Replacement` emitted from the tool call, and `Done` reasons.
- [x] **`providers/scripted.rs`:** replays scripted turns from JSON. Enabled with
      `KISHI_SCRIPT=<file>` or `--script <file>` for offline end-to-end tests.
- [x] **CLI in `app`:**
  - `kishi ask [--selection T] [--root DIR] [--model P/M] [--effort E] QUESTION`
  - `kishi models [PROVIDER]`
  - `kishi login chatgpt`
  - `kishi logout chatgpt`

**Validation**
- [x] `cargo build --release` (workspace) exits 0 with **no warnings**; `cargo clippy
      --workspace` is clean.
- [x] `cargo test -p kishi-agent` exits 0, covering:
  - **SSE parser:** chunk splits, CRLF, multi-line data, `[DONE]`
  - **each wire format against recorded fixture streams:** text only; one tool call; two
    parallel tool calls; argument deltas split mid-token; refusal / failed / incomplete;
    error event. For Responses, both API-key and ChatGPT modes; for Chat, the OpenCode
    session header is present.
  - **request bodies (snapshots):** no forbidden fields per provider (no `thinking` or
    `temperature` for Anthropic; none of the rejected ChatGPT parameters; `store:false`
    for ChatGPT), cache control on the Anthropic system prompt
  - **replay:** Anthropic thinking blocks and Responses reasoning items go back
    byte-for-byte
  - **the session loop with a local mock HTTP server:** explain → `Delta`s + `Done`; fix →
    `Replacement`; abort mid-stream → `Done(Aborted)`; 429 then success (retry); 400 →
    `Error`
  - **tools:** `..`, an absolute path outside, a symlink out → rejected; caps; gitignore
    respected; no project → no file tools
  - **ChatGPT auth against a mock auth server:** PKCE values, the exact authorize URL
    parameters, registration storing the issued client ID, refresh rotation, revocation
  - **key resolution order**
- [x] `kishi ask --script fixtures/explain.json --selection "args[2]" ""` streams text and
      exits 0 (offline; show the output).
- [x] **Live checks** (show trimmed output; "pending: needs credentials" where none
      exist):
      **Status (2026-12-01):** done for the ChatGPT plan (models, explain ask, a fix ask
      printing `[replacement]`, `reasoning.effort` accepted and recorded in PROVIDERS.md)
      and the public OpenCode Go list. **Inception (second session, same day):**
      `kishi models inception` lists mercury-2, -2.5 and -3; `kishi ask --model
      inception/mercury-3 --selection "args[2]" --root …/todo-cli ""` answers at
      `default`, `instant` and `high` ("[done completed]"); a live stream with two
      parallel `read_file` calls is recorded as `chat/inception_live_tool.sse` and the
      test asserts on it; the delta shape and effort levels are in PROVIDERS.md §8. A
      custom provider at `https://api.inceptionlabs.ai/v1` (key through `api_key_cmd`)
      lists 4 models and answers.
  - `kishi models` for each credentialed provider, and the public OpenCode Go model list
  - one `kishi ask` explaining `args[2]` per credentialed provider/format: at least
    **Inception (`mercury-3`, Chat Completions)** and **ChatGPT plan (Responses)**; others
    if credentials exist
  - record one live Inception stream with a tool call as a fixture, and confirm the
    tool-call delta shape and the effort levels in PROVIDERS.md §8
  - a custom endpoint pointed at Inception's base URL (as if added in settings) lists
    models and answers, proving the generic path
  - a "how do I fix this?" ask prints a `[replacement]` line
  - **ChatGPT:** ask the user once to run `kishi login chatgpt` and finish the browser
    sign-in, then a live ask. Note whether `reasoning.effort` is accepted on that path,
    and record it in PROVIDERS.md.

**Notes (2026-12-01)**
- The fixture streams in `agent/tests/fixtures/{anthropic,responses,chat}/` are written
  from the documented event shapes (PROVIDERS.md §2–4). A live Inception stream with a
  tool call is added as `chat/inception_live_tool.sse` once the key is available, and a
  test parses it.
- `reasoning.effort` on the ChatGPT path was verified live (PROVIDERS.md §3b); `max` was
  added to the Responses levels.
- The OpenAI-compatible candidates were validated on 2026-12-01: eight became built-ins;
  xAI, Z.AI and llama.cpp stay custom-only (PROVIDERS.md §6).
- `AgentCommand::Ask` carries a `Box<AskRequest>` (keeps the enum small).

## M2: UI wired to the agent

Spec: PLAN.md §4 (interaction) and §8 (frontend); the reference is `demo/index.html`.

- [x] **`app/src/agent_bridge.rs`:** spawn sessions; forward `AgentEvent`s into GPUI (a
      futures channel polled by a GPUI task); `Close` on popup close.
- [x] **Text input:** based on GPUI's input example (`~/code/zed/crates/gpui/examples/`;
      look for the `EntityInputHandler` example).
  - placeholder; cursor and selection; IME hooks
  - `Enter` = ask/explain, `Ctrl+Enter` = replace, `Esc` = close
- [x] **The thread:**
  - each exchange shows the question (muted, small; omitted for a plain explain) and then
    the answer
  - a mini markdown renderer: paragraphs, `inline code`, fenced code blocks
  - while streaming, a blinking block cursor at the end; the placeholder becomes
    `Follow up` after the first answer
- [x] **The window grows with its content:**
  - use `Window::resize` (verify it on a layer surface), up to `min(460 px, 62%)` of the
    monitor height (the demo's limit);
    then the thread scrolls
  - a popup placed above the pointer is anchored `BOTTOM|LEFT` so it grows upward
- [x] **Click-through margin:** `Window::set_input_region` limited to the card.
- [x] **Click outside closes the popup.** Exclusive keyboard focus means clicks elsewhere
      don't deactivate the surface. Investigate (OnDemand keyboard plus deactivation,
      Hyprland events, …), pick one, and document it in PLAN.md.
- [x] **Footer:** `Replace selection  ctrl ↵`, only after a `Replacement` for the latest
      answer.
- [x] **Lifecycle:** follow-ups reuse the session; `Esc` mid-stream → `Abort` then
      `Close`; `Error` and refusals → one muted line.
- [x] **`kishi dev [TEXT]`** works with the agent (and with `KISHI_SCRIPT` offline).

**Validation**
- [x] `cargo build --release` exits 0, no warnings; `cargo test --workspace` exits 0.
      App unit tests cover markdown parsing, quote dedent/truncation, placement (below,
      flipped above, clamped) and bridge event handling.
- [x] Screenshots with `grim`, compared against `demo/index.html` and described:
  - just opened
  - streaming
  - an answer with a code block
  - with the Replace footer
  - a long answer (scrolling at the max height)
  - flipped above the pointer near the bottom edge
  - an error line
- [x] **Scripted end-to-end** (`KISHI_SCRIPT`): open → Enter → the answer renders → a
      follow-up → the Replace footer appears.
- [x] **Live:** `kishi dev "let task = args[2];"` → Enter streams a real answer; `Esc`
      mid-stream aborts (debug log shows `Aborted`).
- [x] `tests/desktop/focus.sh` still prints `ALL PASSED`.
- [x] IME: test with an installed input method (`fcitx5`/`ibus`), or record "not testable
      here".
      **Not testable here (2026-12-01):** neither `fcitx5` nor `ibus` is installed, and
      installing system packages is outside this work. The input implements GPUI's
      `EntityInputHandler` (marked text, `replace_and_mark_text_in_range`), the same IME
      path as GPUI's example.

## M3: Hyprland platform and Replace

Spec: PLAN.md §9.

- [x] **Replace:**
  1. `wl-copy` the text and close the popup.
  2. Poll until the active window equals the captured address (≤ 300 ms). Otherwise
     focus it with Lua `hl.dsp.focus` and re-check.
  3. Then `wtype -M ctrl v -m ctrl`.

  **Never send keys** unless the source window is active. Leave the text on the
  clipboard.
- [x] **Empty selection:** no quote; placeholder `Ask anything`; `Enter` with an empty
      input does nothing.
- [x] **Quote font:** monospace for code, editors and terminals; the UI font for prose
      apps. Review the app-class heuristic.
- [x] **`kishi toggle` with no daemon:** start it detached, wait for the socket, show.
- [x] **Robustness:** `wl-paste`/`hyprctl`/`wtype` missing or failing → the popup still
      works; log once with `KISHI_DEBUG`.
- [x] **Desktop integration (PLAN.md §9.1), no terminal and no config edits:**
  - on daemon start, apply the shortcut (`hl.bind`, default `CTRL + Space` →
    `kishi toggle`) and the blur `hl.layer_rule` with `hyprctl eval`
  - conflict check against `hyprctl binds -j` before binding
  - find out how to remove a runtime bind in Hyprland 0.57 (for shortcut changes and
    `kishi uninstall`); record it in PLAN.md §9.1
  - a blocking reader on Hyprland's event socket re-applies both after a config reload
    (find and record the event name)
  - `platform/autostart.rs`: write/enable/disable `~/.config/systemd/user/kishi.service`
    (`WantedBy=graphical-session.target`); detect when that target isn't active
  - the launcher entry `~/.local/share/applications/kishi.desktop`
  - `kishi uninstall`: disable and delete the service and launcher entry, remove the
    runtime bind

**Validation**
- [x] Extend `tests/desktop/` to drive the **real** Replace path (with
      `KISHI_SCRIPT` returning a replacement):
  - Chrome textarea: replaced
  - Chrome page text: unchanged, and the text is on the clipboard
  - a throwaway terminal (`ghostty -e sh -c 'cat > /tmp/kishi-term-test'`): no
    `REPLACED`
  - focus not returned (simulated): no keys sent

  Clean up every test window and restore the clipboard.
- [x] Empty-selection screenshot; `kishi toggle` with no daemon → the popup appears (show
      the timing with `KISHI_DEBUG=1`).
- [x] **Integration (live, on this session):**
  - start the daemon → `hyprctl binds -j` shows the kishi bind; pressing it (send the
    combination with `wtype`) opens the popup; the layer rule gives blur (screenshot)
  - `hyprctl reload` → the bind and blur come back on their own (show `hyprctl binds -j`
    after the reload)
  - `systemctl --user enable/disable` via kishi's code works; `systemctl --user
    is-enabled kishi` reflects it; `systemctl --user start kishi` runs the daemon
  - the user's Hyprland config files are unchanged (compare checksums before and after)
  - `kishi uninstall` leaves no bind, service or launcher entry; then re-install for
    the rest of the work
  - `cargo test`: the generated service file and `.desktop` file contents, the Lua
    strings (shortcut escaping)

**Notes (2026-12-01)**
- Tests: `tests/desktop/replace.sh` (real Replace path, ALL PASSED),
  `tests/desktop/integration.sh` (bind, reload, autostart, uninstall, checksums;
  ALL PASSED), `tests/desktop/{flow,states,lifecycle}.sh`.
- **The shortcut can't be pressed with `wtype`:** Hyprland ignores binds for
  virtual-keyboard input, and `/dev/uinput` needs root. The bind calls the Lua function
  `kishi_toggle`; tests call it with `hyprctl eval` (PLAN.md §9.1).
- Removing a runtime bind: `hl.unbind("<keys>")`. Reload event: `configreloaded>>`.
- The quote heuristic: browsers, document readers, note apps and chat apps get the
  prose quote; editors, terminals and unknown apps get monospace.
- `kishi autostart [on|off]` was added for troubleshooting (the settings line does the same).

## M4: Settings, credentials and first run

Spec: PLAN.md §4 (Settings), §7.2, §7.5, §10.

- [x] **`app/src/config.rs`:** `~/.config/kishi/config.toml` (`model`, `effort`,
      `[projects]`, `[[providers]]`) read and write with `toml` + `serde`; no secrets.
- [x] **Settings view (`Ctrl+,`):**
  - same card and input; typing filters the merged model list, grouped by provider;
    `↑`/`↓`, `Enter` chooses; `←`/`→` set the effort (`default` + the format's levels);
    `Esc` returns; saved immediately
  - minimal, text only
- [x] **Providers without credentials** appear as one line each:
  - `<Provider> · add key`: `Enter` → masked input → saved to the keyring → the list
    refreshes
  - `ChatGPT plan · sign in`: `Enter` → the browser sign-in; the line shows the progress
    as text; on success, ChatGPT models appear
  - a signed-in provider offers `sign out` / `remove key`
- [x] **`Add OpenAI-compatible endpoint`** (PLAN.md §4): name → base URL → key
      (masked, may be empty) in the same input; `GET {base}/models` or a typed model id;
      saved to `[[providers]]` + keyring; `edit` / `remove` on custom lines.
- [x] **Shortcut line:** `Enter` → "Press the new shortcut" → record the combination,
      check conflicts, apply it at runtime (M3), save `shortcut` in config.
- [x] **Start at login line:** toggles the systemd user service (M3); shows one line if
      `graphical-session.target` isn't available.
- [x] **`Remove from this computer` line:** runs the same steps as `kishi uninstall`,
      after one confirmation line.
- [x] **First run:** no model configured → the popup opens as the **setup card**
      (shortcut, model/provider, start at login), plain text, no welcome copy or
      branding; done when a model is chosen.
- [x] **`Ask` uses the configured model and effort.** Missing credentials → one line
      pointing to settings.

**Validation**
- [x] `cargo test`: config round trip; invalid file handled; effort levels per format.
- [x] Screenshots: the list, a filtered list, the effort shown, an "add key" line, masked
      key entry, the ChatGPT sign-in state, the add-endpoint steps, the shortcut
      recorder, the first-run setup card.
- [x] **Live:**
  **Status (2026-12-01):** all done. The two Inception steps ran in the second session
  in an isolated `KISHI_HOME` with the file key store (the user's keyring and config
  untouched): `Inception · add key` → Ctrl+V of the key from `INCEPTION_API_KEY` →
  Enter → "Checking…" → the three Mercury models appear; then the add-endpoint form
  (Mercury, the base URL, the key) → "Mercury: 4 models" → chose `mercury/mercury-3` →
  Enter → the answer streamed → removed through the group menu (its key and the chosen
  model went with it). See the M4 notes for the rest.
  - choose a model in settings → ask → the debug log shows that model
  - add a key through settings (from the user's own env var, with their OK) → that
    provider's models appear
  - delete the config → the next popup opens as the setup card
  - add Inception's base URL as a custom endpoint through the settings form (key from
    `INCEPTION_API_KEY`) → its models appear → an ask works → remove it
  - change the shortcut in settings → `hyprctl binds -j` shows only the new one → it
    opens the popup; change it back to `Ctrl+Space`
  - toggle start at login off and on → `systemctl --user is-enabled kishi` follows

**Notes (2026-12-01)**
- Tests: `tests/desktop/settings.sh` (screenshots), `tests/desktop/settings-live.sh`
  (model choice → ask, shortcut change and back, start at login, custom endpoint add
  and remove, setup card; ALL PASSED).
- The ChatGPT sign-in from settings closes the popup and reopens settings with the
  result (PLAN.md §4). It uses the same sign-in code as `kishi login chatgpt`, which
  was verified live in M1; the close-and-reopen path itself wasn't run live (it would
  need a second browser sign-in).
- The custom-endpoint form was verified live against OpenCode Go's public `/models`
  (35 models). The Inception variant and adding a key from an environment variable
  wait for the Inception key.

## M5: Project context (works in any app)

Spec: PLAN.md §9 `project_for`, PROJECT.md §6.8.

- [x] **The detection chain** in `app/src/platform/project.rs` (OS-agnostic; `/proc` is
      Linux-specific):
  1. the window process's working folder (deepest child first) → git root; ignore
     `$HOME` and `/`
  2. file names in the title → a native search (`ignore` walk) under the search roots →
     confirmed by the selection's content → file and line; unsaved code → the most
     recently modified match
  3. the selection's most distinctive line → a native literal search with a strict time
     limit
  4. the recent project (≤ 10 min, in memory), `how: recent`
  5. none
- [x] **Total budget about 200 ms,** only at popup time; log the method and timing with
      `KISHI_DEBUG`.
- [x] **In the popup:** the project name in faint text at the right of the input row;
      `Ctrl+D` detaches it.
- [x] **The agent** receives `project`; the file tools work in that folder.

**Validation**
- [x] `cargo test` with temporary git repositories: title parsing, content matching,
      ambiguity, ignored folders, the time limit.
- [x] **Live (show the debug lines):**
  - a Zed window resolves the right folder and file
  - a terminal in a repository (ghostty) resolves through its working folder
  - Neovim in a terminal resolves
  - a browser shortly after → `recent`
  - a fresh daemon in a non-code app → none
- [x] **Live grounding:** a docs sentence highlighted after working in a
      project → the answer refers to the project's code.

**Notes (2026-12-01)**
- Detection runs in the background after the popup is on screen (it would otherwise add
  up to 200 ms to the open time); an `Enter` before it finishes waits for it. Measured:
  5–8 ms per popup in the live runs.
- With several projects under one process (one Zed instance, several windows), the
  process method keeps the project the window title names.
- Projects are git roots, or the nearest folder with a manifest (`Cargo.toml`,
  `package.json`, `pyproject.toml`, …) when there's no git.
- Live test: `tests/desktop/project-live.sh`. Test apps are started from `$HOME`, as a
  launcher does; started from the repository folder, their own working folder pointed
  at this repository.
- Grounding: the first live try didn't look at the recent project; the wording for a
  recent project and the prompt's grounding rule were made explicit (search it for the
  concept, cite file:line, else leave it out). The second try cited `src/main.rs:17`.

## M6: Teaching quality, performance, README

- [x] **Evaluation set** in `tests/eval/`: about 12 cases covering:
  - Rust, Python and JS errors
  - unfamiliar syntax
  - a docs paragraph
  - a terminal error
  - "how do I fix this?"
  - something unrelated to code

  A script runs them with `kishi ask` (live, a credentialed model) and checks:
  - explain → **no corrected code and no replacement**
  - fix → a replacement when it's a drop-in
  - ≤ about 4 short paragraphs; no headings
  - grounded when a project is attached
- [x] **Iterate the prompt** until the set passes; keep `tests/eval/results.md`.
- [x] **Performance:**
  - keybind → visible
  - Enter → request sent
  - idle CPU over 30 s = 0%
  - idle and active memory (RSS)
  - binary size

  Record the numbers in PLAN.md §13.
- [x] **`README.md` at the repository root:**
  - what it is
  - requirements (Hyprland, `wl-clipboard`, `wtype`, a Secret Service keyring
    recommended)
  - build and install
  - providers and how to add keys or sign in with ChatGPT (eligible plans; preview)
  - **setup is automatic**: install, open kishi from the app launcher, finish the setup
    card; no config editing (explain what kishi does to the session: runtime bind and
    blur, systemd user service, launcher entry, and how to remove it all)
  - the `Ctrl+Space` note (Hyprland takes it from every app; Zed uses it for completions)
  - adding any OpenAI-compatible provider from settings
  - a short **manual fallback** section in Lua syntax (`exec-once`, the bind, the blur
    `hl.layer_rule`) only for setups without uwsm/`graphical-session.target`
  - first run, keys, privacy (what is sent where), troubleshooting
- [x] **The install script (`install.sh`):** `cargo build --release` → install `kishi`
      to `~/.local/bin` → write the launcher entry. That's the only command a user runs.
- [x] **Never edit the user's Hyprland config.** kishi's setup works at runtime (§9.1).
      Show checksums of `~/.config/hypr/*.lua` from the start and the end of the work.

**Validation**
- [x] The eval summary shows all cases passing (paste it).
- [x] The install script runs; then, **with no further commands**: open kishi from the
      launcher (launch the `.desktop` entry the way the launcher does, e.g. `gio launch`)
      → the setup card appears → after setup, `Ctrl+Space` opens the popup from the
      installed binary, and `systemctl --user is-enabled kishi` is `enabled`.
- [x] Every README command was run once and worked.

**Notes (2026-12-01)**
- Evaluation: `tests/eval/run.py` (12 cases, `chatgpt/gpt-6.2-sol`), 12/12 after two
  prompt changes (grounding in an attached project; multi-line replacements in the
  runner). Results and earlier runs in `tests/eval/results.md`.
- Performance: PLAN.md §13 (`tests/perf/measure.sh`).
- No-terminal install: `tests/desktop/install-test.sh`, ALL PASSED. The setup card
  stays open after the model is chosen, with `Start at login` selected (PLAN.md §4).
- README commands: all were run, with three exceptions. `kishi logout chatgpt` was only
  exercised against the mock auth server (`full_login_registration_refresh_and_revocation`),
  because running it live would sign the user out of the ChatGPT plan. The `pacman` line
  wasn't run (needs sudo; the packages are installed: `pacman -Q` shows all four). The
  `git clone` line has no remote yet.

---

## Definition of done (v1)

All boxes above are checked, with evidence in the transcript, and these pass in one final
run (paste the output):

1. `cargo build --release` exits 0 with no warnings; `cargo clippy --workspace` is clean;
   `cargo test --workspace` exits 0.
2. `tests/desktop/focus.sh` and the M3 Replace test both print `ALL PASSED`.
3. The scripted end-to-end flow (open → explain → follow-up → Replace) passes.
4. Live asks succeeded for every provider the user gave credentials for. Any without
   credentials are listed as pending, with their offline tests passing.
5. The M6 evaluation summary passes.
6. A final screenshot set matches the reference design (described).
7. `README.md` exists, and its commands were exercised.
8. After `install.sh`, everything (start at login, shortcut, blur, provider keys, ChatGPT
   sign-in, custom endpoints) works from the popup, without a terminal, and the user's
   Hyprland config files are unchanged.

## After v1 (2026-12-02)

v1 is done. Sessions 3–4 added: no user CLI (`kishi-dev` for tests), the selection rules,
macOS/Windows groundwork with CI on all three, headless UI tests and four overflow and
sizing fixes. **The current list of what's left, in order, is HANDOFF.md §6;** this list
is kept short to avoid two copies.

- **Next: the Windows backend** (HANDOFF.md §6.1). The Windows 11 VM is set up in `vm/`
  and the first popup checks are done (HANDOFF.md §6.1). No installer:
  `install.ps1`, `cargo install` or a package manager (decided 2026-12-03).
- **The user's:** switch off Inception and remove the built-in before 2026-12-28; restore
  `demo/index.html`.
- **Never tested live:** ChatGPT sign-out; ChatGPT sign-in started from settings.
- **Can't test here:** IME (no fcitx5/ibus), multiple monitors (needs a second display),
  a physical `Ctrl+Space` press, live calls to the 10 providers without keys.

## Later (not v1)

- **macOS backend** (needs a real Mac), then **other Linux desktops** (wlroots first,
  GNOME last).
- **Persistence:** per-project history and/or learner notes.
- **Editor plugins:** a language server via a Zed extension, and the same for
  Neovim/Emacs, for exact paths and unsaved buffers.
- More sign-in providers (Copilot, Kimi Code, …), if officially supported flows exist.
- **Packaging:** no installers. Scripts (`install.sh`, `install.ps1`), `cargo install
  --git`, or package managers (Scoop/winget with a prebuilt zip, an AUR package). macOS
  still needs a signed, notarized `.app`.
