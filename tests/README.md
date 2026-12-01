# Tests

| Where | Needs | Run |
|---|---|---|
| Unit tests in `agent/src`, `app/src` | nothing | `cargo test --workspace` |
| `app/tests/cli.rs`: `kishi` refuses commands; `kishi-dev` end to end (scripted answers, a mock HTTP endpoint) | nothing | `cargo test --workspace` |
| `desktop/`: the real popup on a Hyprland session | Hyprland, `wtype`, `grim`, `wl-clipboard`, Chrome | one script at a time |
| `eval/`: answer quality against a live model | a signed-in or keyed model | `tests/eval/run.py [provider/model]` |
| `perf/`: startup, idle CPU, memory | Hyprland | `tests/perf/measure.sh` |

`tests/check.sh` runs everything in the first two rows plus `cargo fmt --check` and
clippy with warnings as errors. That's what CI runs; the rest needs a desktop or
credentials.

## Fixtures

- `fixtures/*.json`: scripted model answers. `kishi-dev ask --script FILE` or
  `KISHI_SCRIPT=FILE` replays one instead of calling a model.
- `agent/tests/fixtures/`: provider streams (SSE) per wire format, including a recorded
  live Inception stream, and a test RSA key with its JWKS for the ChatGPT sign-in tests.

## Desktop tests

Every script opens a throwaway Chrome window first, so a stray keystroke can't reach a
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
| `states.sh`, `settings.sh` | screenshots of popup and settings states | `settings.sh` moves the config aside and back |
| `settings-live.sh` | model choice, shortcut change, setup card, custom endpoint | one live model call |
| `project-live.sh` | project detection in Zed, a terminal, Neovim, a browser | opens those apps |
| `integration.sh` | runtime bind, blur, reload, start at login, uninstall | changes the installed service |
| `install-test.sh` | `install.sh` → setup from the launcher | reinstalls kishi |

Screenshots and logs go to `/tmp/kishi-work/`.
