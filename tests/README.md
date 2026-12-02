# Tests

| Where | Needs | Run |
|---|---|---|
| Unit tests in `agent/src`, `app/src` | nothing | `cargo test --workspace` |
| UI tests in `app/src/ui` (headless): the popup laid out with the real fonts, typed into and driven by the agent with scripted answers | nothing | `cargo test --workspace` |
| `app/tests/cli.rs`: `kishi` refuses commands; `kishi-dev` end to end (scripted answers, a mock HTTP endpoint) | nothing | `cargo test --workspace` |
| `desktop/`: the real popup on a Hyprland session | Hyprland, `wtype`, `grim`, `wl-clipboard`, Chrome; ghostty for `sizing.sh`, `replace.sh`, `project-live.sh` (which also needs Zed and Neovim) | one script at a time |
| `eval/`: answer quality against a live model | a signed-in or keyed model | `tests/eval/run.py [provider/model]` |
| `perf/`: startup, idle CPU, memory | Hyprland | `tests/perf/measure.sh` |

`tests/check.sh` runs everything in the first three rows plus `cargo fmt --check` and
clippy with warnings as errors. CI runs it on Linux; on macOS and Windows it runs the same
clippy and tests without the format check. The rest needs a desktop or credentials.

## UI tests (headless)

`app/src/ui/test_support.rs` opens the popup in GPUI's test platform with real text
shaping (cosmic-text, as GPUI uses on Linux) and only kishi's bundled fonts, so every OS
lays out identically. It then checks what a frame actually paints:
every glyph and quad, clipped the way it will be drawn. The rules they hold the UI to:

- nothing visible is painted outside the card, for any text: long or unbroken
  selections, questions, answers, error lines, model and provider names, project names
- no letter is cut in half (quotes and labels end in "…", they aren't clipped)
- the input scrolls to keep the cursor in view, and clicks land on the letter shown
- the card stays within its max height, and the window follows the card
- the first-guess height is the height the card lays out at (no jump on open)
- Enter explains, a follow-up joins the thread, a fix shows the Replace footer

Each of these was checked by breaking the code it guards and watching the test fail.
Add a case to `app/src/ui/popup/tests.rs` for any new text in the popup.

## Fixtures

- `fixtures/*.json`: scripted model answers. `kishi-dev ask --script FILE` or
  `KISHI_SCRIPT=FILE` replays one instead of calling a model.
- `agent/tests/fixtures/`: provider streams (SSE) per wire format, including a recorded
  live Inception stream, and a test RSA key with its JWKS for the ChatGPT sign-in tests.

## Desktop tests

These cover only what needs the real compositor: focus, paste-back, click outside, the
shortcut, the layer's size. Layout belongs in the headless tests above. Every script opens a throwaway Chrome window first, so a stray keystroke can't reach a
real app, and restores the clipboard when it ends. They print `PASS`/`FAIL` lines and
`ALL PASSED`. Build first: `cargo build --release` (it builds `kishi` and `kishi-dev`, which the
scripts use to open popups and stop the app). `click-tool` (a pointer helper) is
built on first use.

| Script | Checks | Side effects |
|---|---|---|
| `flow.sh` | explain → follow-up → Replace with Ctrl+Enter | none |
| `lifecycle.sh` | empty selection, Esc mid-answer, click outside | none |
| `focus.sh` | focus and selection return to the source window | none |
| `replace.sh` | Replace into a textarea, a read-only page, a terminal, a closed window | none |
| `sizing.sh` | Hyprland's layer is the card's size once it settles: opening, a growing answer, above the pointer, wrapped code quotes | opens a terminal; uses a throwaway `KISHI_HOME` |
| `states.sh`, `settings.sh` | screenshots of popup and settings states, to look at | `settings.sh` moves the config aside and back |
| `settings-live.sh` | model choice, shortcut change, setup card, custom endpoint | one live model call |
| `project-live.sh` | project detection in Zed, a terminal, Neovim, a browser | opens those apps |
| `integration.sh` | runtime bind, blur, reload, start at login, uninstall | changes the installed service |
| `install-test.sh` | `install.sh` → setup from the launcher | reinstalls kishi |

Screenshots and logs go to `/tmp/kishi-work/`.
