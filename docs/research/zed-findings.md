# Zed / GPUI findings (M0 research)

- Zed clone: `/home/spandan/code/zed`, shallow, commit **`7ac54b354902618be46dccf90c06edffdf0b87dd`** (2026-11-30, "git_ui: Show staged or unstaged diff in solo diff view (#61507)").
- Machine: Hyprland 0.57.2, one monitor eDP-1 3200x2000 at scale 2 (1600x1000 logical), installed Zed 1.28.1 (Arch package `zed`), 32 cores.
- All line references below point into the Zed clone at that commit.

---

## Verdicts

| Assumption | Verdict |
|---|---|
| A. Upstream GPUI (pinned git commit) can create a wlr-layer-shell popup on the overlay layer at the pointer, with exclusive keyboard focus, on this Hyprland | **CONFIRMED** (tested live) |
| A'. The crates.io `gpui` can be used instead | **NOT CONFIRMED**: crates.io `gpui` 0.2.2 (Oct 2025) has no layer shell, and the companion crates `gpui_platform` and `gpui_linux` aren't published |
| B. Zed window → project folder by matching the title's project name against `workspaces.paths` in Zed's DB | **CONFIRMED, with caveats**: it works on the live window. The DB is internal: 20 of its 45 migrations touch `workspaces`. The title format is user-configurable. Same-named folders are ambiguous. |

---

## A. GPUI layer shell

### A1. Where it lives and the API
- Public types: `crates/gpui/src/platform/layer_shell.rs` (whole file, 83 lines), exported as `gpui::layer_shell::*`
  - `enum Layer { Background, Bottom, Top, Overlay (default) }` (l.9-22)
  - `bitflags Anchor { TOP, BOTTOM, LEFT, RIGHT }` (l.29-39)
  - `enum KeyboardInteractivity { None, Exclusive, OnDemand (default) }` (l.43-55)
  - `struct LayerShellOptions { namespace: String, layer, anchor, exclusive_zone: Option<Pixels>, exclusive_edge: Option<Anchor>, margin: Option<(top,right,bottom,left)>, keyboard_interactivity }` (l.59-77)
  - `LayerShellNotSupportedError` (l.82-83) is returned by `open_window` if the compositor lacks `zwlr_layer_shell_v1`
- How to use it: `WindowOptions { kind: WindowKind::LayerShell(LayerShellOptions{..}), .. }`. The variant is at `crates/gpui/src/platform.rs:2955-2958` and only exists with `#[cfg(all(target_os="linux", feature="wayland"))]`.
- Size comes from `window_bounds` (its origin is ignored). The position comes only from anchor plus margin.
- Choosing the output: `WindowOptions.display_id` (`platform.rs:2760`) is mapped to a `wl_output` in `crates/gpui_linux/src/linux/wayland/client.rs:1341-1348` and passed to `get_layer_surface`. `None` lets the compositor choose (in practice, the focused monitor).
- Wayland implementation: `crates/gpui_linux/src/linux/wayland/layer_shell.rs` (enum mapping) and `crates/gpui_linux/src/linux/wayland/window.rs:163-207`, which creates the layer surface and sets size, anchor, keyboard interactivity, margin, exclusive zone and exclusive edge.
- What can change at runtime:
  - `Window::set_exclusive_zone` and `set_exclusive_edge` (`crates/gpui/src/window.rs:2860-2872`)
  - resizing, which calls `layer_surface.set_size` (`wayland/window.rs` ~l.436-440)
  - **Margins can't be changed after creation**: `set_margin` is only called at l.188. So to move the popup, create a new window, which is cheap (see below).
- Example: `crates/gpui/examples/layer_shell.rs`. It draws a clock bar on the Overlay layer, anchored LEFT|RIGHT|BOTTOM, with keyboard `None` and namespace "gpui".
- The crate split matters. At this commit GPUI is split into `gpui` (the API) and `gpui_platform` + `gpui_linux` + `gpui_wgpu` (the backends). An app needs both `gpui` and `gpui_platform`, using `gpui_platform::application()`.
- Gotcha: the default `QuitMode` on Linux is `LastWindowClosed` (`crates/gpui/src/app.rs:530-538`). The planned "destroy the surface on hide, keep the app running" lifecycle **requires** `application().with_quit_mode(QuitMode::Explicit)`. Without it, the app exited when the first popup closed (seen in testing).

### A2. Consuming GPUI from outside
- crates.io `gpui`:
  - owners are maxbrunsfeld, mikayla-maki, MrSubidubi and the `github:zed-industries:crates-io` team, so it is official
  - versions: 0.2.2 (2025-10-22), 0.2.1, 0.2.0 (2025-10-09) and test releases; 0.1.0 (2022) belongs to an earlier owner
  - I downloaded the 0.2.2 `.crate`: there is **no layer_shell** (`WindowKind` has only Normal/PopUp/Floating, and there is no `examples/layer_shell.rs`)
- `gpui_platform` and `gpui_linux` → crates.io: "crate does not exist".
- The clone's `crates/gpui/Cargo.toml` says `version = "0.2.2"`, `publish = true`. Default features are `["font-kit","wayland","x11","windows-manifest"]`; there are also `wayland` and `x11` features. `gpui_platform` and `gpui_linux` have `publish.workspace = true`, and the workspace sets `publish = false` (root `Cargo.toml:281`). So upstream HEAD **cannot** currently come from crates.io.
- Fork: `gpui-ce` 0.3.0 (2026-10-20, repository github.com/gpui-ce/gpui-ce) does contain `src/platform/layer_shell.rs`. I didn't build or test it.
- **Git dependency, tested:**
  - `cargo generate-lockfile` with the git+rev form resolved (it cloned a 423 MB git db and took 326 s the first time). See `research/gpui-git-dep-check/`.
  - The live tests were built and run with the equivalent path dependency (`research/gpui-layer-test/`).
- **Toolchain:** at this commit Zed needs **Rust 1.100.0** (`rust-toolchain.toml`). The probe failed on stable 1.98.1 with `E0658 unstable library feature drop_guard` (`gpui/src/app.rs:8`). Pin it with a `rust-toolchain.toml` (channel "1.100.0"). Note that rustup auto-installed 1.100.0 into `~/.rustup` when cargo was first run in the Zed clone.
- `[patch.crates-io]`: Zed's root `Cargo.toml:1049-1061` patches `calloop` (zed fork), `async-task` (waker fix), `async-process` and others. Downstream crates don't inherit these patches. The probe built and ran fine **without** them (it used crates.io `calloop 0.14.5` and `async-task 4.7.1`). For parity with what Zed ships, consider copying the `calloop` and `async-task` patch lines.

**Recommended Cargo.toml:**
```toml
# rust-toolchain.toml: [toolchain] channel = "1.100.0"
[dependencies]
gpui          = { git = "https://github.com/zed-industries/zed", rev = "7ac54b354902618be46dccf90c06edffdf0b87dd", default-features = false, features = ["wayland", "font-kit"] }
gpui_platform = { git = "https://github.com/zed-industries/zed", rev = "7ac54b354902618be46dccf90c06edffdf0b87dd", default-features = false, features = ["wayland", "font-kit"] }

# optional, matches Zed's own build:
# [patch.crates-io]
# calloop    = { git = "https://github.com/zed-industries/calloop", rev = "3759371fee14c40066d64777e2a36b6ffcc22590" }
# async-task = { git = "https://github.com/smol-rs/async-task", rev = "41fd3359c75e221bd8b187a8ee361aa309c1714c" }
```
(Use `features = ["wayland", "x11", "font-kit"]` if an X11 fallback is ever wanted.)

### A3. Live tests on Hyprland
System libraries: nothing was missing. The binary links `libxkbcommon`, `libxcb` and libc. Wayland and Vulkan are loaded at runtime with dlopen. Installed: wayland 1.26.0, libxkbcommon 1.13.2, vulkan-icd-loader 1.4.363, fontconfig, freetype2. No pacman packages are needed.

**1) Zed's example**, `timeout 8 target/release/examples/layer_shell`:
```
BEFORE 0x557053e86480 zen
eDP-1 level 3 overlay {'x': 550, 'y': 760, 'w': 500, 'h': 200, 'namespace': 'gpui', ...}
DURING 0x557053e86480 zen
exit=0
AFTER 0x557053e86480 zen
```
The surface is on the overlay layer (level 3), at the bottom with a 40 px margin, centred. It exited cleanly at the timeout.

**2) Probe matching the plan**, `research/gpui-layer-test/`, run with `run_probe.sh <mode>`:
- Overlay layer, anchor TOP|LEFT, margin = `hyprctl cursorpos`, 440x160, transparent background.
- After 3 s it destroys the surface and creates a new one 40 px further along.
- Each run is under `timeout 8`.
- Keys are injected with `wtype` only in Exclusive mode, so a stray key can't land in the user's terminal.
```
== mode=exclusive cursor=600,509
BEFORE active: 0x5570536cad60 com.mitchellh.ghostty
  LAYER eDP-1 overlay x=600 y=509 w=440 h=160
DURING active (hyprctl): 0x5570536cad60 com.mitchellh.ghostty
  [probe] STARTUP app_ready=19.8ms
  [probe] DISPLAY id=DisplayId(4) bounds=... 1600px × 1000px
  [probe] TIMING open_window=120.9ms first_frame=122.5ms
  [probe] ACTIVE(#1 @1s)=true
  [probe] KEY f13                      <- wtype key delivered to the popup
  [probe] CLOSED #1
  LAYER eDP-1 overlay x=640 y=549 w=440 h=160
  [probe] TIMING open_window=10.9ms first_frame=11.1ms   <- recreated surface
  [probe] KEY f14                      <- re-created surface gets keyboard too
  [probe] ACTIVE(#2 @1s)=true
AFTER active: 0x5570536cad60 com.mitchellh.ghostty
== mode=ondemand  -> ACTIVE(#1)=true, ACTIVE(#2)=true (Hyprland focuses an on-demand layer when it maps); open 131.5ms / recreate 10.8ms
== mode=none      -> ACTIVE(#1)=false, ACTIVE(#2)=false; open 143.5ms / recreate 18.0ms
```
Findings:
- **Position:** with the default exclusive zone (0), Hyprland pushed the surface down by 40 px (y=549 for cursor y=509) to stay clear of the bar's reserved area. Setting **`exclusive_zone: Some(px(-1.))`** made the margins absolute to the monitor (x=600 y=509 exactly matched `cursorpos`). The plan needs `-1`.
- Margins are in logical pixels; the monitor is at scale 2 and it matched. With more than one monitor, subtract the monitor's x/y from `cursorpos` and pass `display_id`. Untested here: there is only one monitor.
- **Keyboard:**
  - Exclusive: confirmed, keys are delivered.
  - OnDemand: the surface gets focus when it maps.
  - None: no focus.
  - `hyprctl activewindow` keeps showing the previous app (ghostty/zen) the whole time, because layer surfaces aren't clients. So the source window the plan captures stays correct while the popup is open, and there is nothing to "restore" through the client list after the popup closes.
- **Not directly verified:** that keystrokes go back to the previous window after the popup exits. I didn't inject keys after exit, because that would have typed into the user's live terminal. The protocol says exclusive focus ends when the surface is destroyed, and Hyprland showed no focus change.
- **Lifecycle:** the first surface takes ~120-145 ms, most of it GPU/wgpu context setup. Later destroy-and-recreate takes **~11 ms to the first frame**. Create-on-show is fine as long as the app stays resident (`QuitMode::Explicit`).

### A4. Build time, size, resources
- Zed's example (`cargo build --release -p gpui --example layer_shell`, inside Zed's workspace with thin LTO and codegen-units=1): **8 min 23 s** wall time, including fetching every git dependency of the whole Zed workspace. Output is 172 MB unstripped (debug="limited") and 23 MB stripped.
- Standalone probe (its own workspace, normal release profile, no LTO): **~50 s cold** for 412 crates, ~1-2 s incremental. 37 MB unstripped, **27 MB stripped**. The `target/` directory is 2.7 GB.
- Runtime (Zed example, which redraws every 500 ms):
  - RSS ~180 MB, of which **RssAnon 36 MB** and RssFile 147 MB (mapped libraries and Vulkan driver)
  - CPU: 2 ticks in 4 s ≈ **0.5 % of one core**
  - `ps pcpu` for the probe shows 8-10 %, but that is a lifetime average dominated by startup

---

## B. Zed workspace DB and window title

### B1. The `workspaces` table
- Defined and migrated in `crates/workspace/src/persistence.rs`: `impl Domain for WorkspaceDb`, `MIGRATIONS` at l.560-1136. It was created at l.562 (`workspace_location BLOB`). The current layout dates from the rebuild at l.913ff (`paths TEXT, paths_order TEXT, remote_connection_id ...`, unique index on `(remote_connection_id, paths)`).
- `identity_paths` and `identity_paths_order` were added at l.1067-1068.
- **Serialization** (`crates/util/src/path_list.rs`):
  - `paths`: absolute paths **sorted lexicographically and joined with `\n`** (`serialize` l.120)
  - `paths_order`: comma-separated indices. `order[i]` is the original (user/display) position of the i-th sorted path; `ordered_paths()` (l.84) restores the original order.
  - If the paths aren't sorted, or the counts don't match, `deserialize` (l.96) falls back to sorted order
  - For a while paths were stored as JSON arrays; migration l.888 repairs those
- **Multi-folder workspaces:** one row holding several `\n`-separated roots.
- **`identity_paths`** (`crates/workspace/src/persistence/model.rs:126-132`): "the workspace's main worktree paths at the time this workspace was saved", used for grouping, deduping and display in the recent-projects UI. It is computed from `ProjectGroupKey` (`crates/project/src/project.rs:6871-6900`), which maps **git linked worktrees to their main repo path**. It isn't authoritative for reopening; `paths` is. For finding the folder actually open in a window, use `paths`.
- Other columns:
  - `window_id` is GPUI's internal window id. It is **not** the Hyprland address and can't be joined with `hyprctl`; for example, it is 4294967297 on most rows.
  - `timestamp` is UTC (`CURRENT_TIMESTAMP`)
  - `remote_connection_id` is non-NULL for SSH/WSL/remote projects
- **Schema churn:** `MIGRATIONS` has 45 entries, and **20** of them touch the `workspaces` table (create/alter/rebuild/update/index). The table was rebuilt with copy-and-rename at least 3 times. The live DB (Zed 1.28.1) records 42 WorkspaceDb migrations, so upstream HEAD has added 3 more since that release.
- **Bonus, more precise file path:**
  - the `editors` table (EditorDb, `crates/editor/src/persistence.rs:132`) stores each open editor tab's **absolute path** per `workspace_id`
  - the `items` table (`persistence.rs:603`) has `active` per pane
  - On the live DB, workspace 13 lists `/home/spandan/code/test/auto/src/auto/browser_test.py` as the active item, which gives the exact file without walking the filesystem

### B2. Window title
- `crates/workspace/src/workspace.rs`:
  - `apply_window_title` l.6984-7041
  - template renderer `render_window_title_format` l.282-312
  - `window_title_context` l.7047ff
  - `project_window_title` l.9610-9627
- **It is user-configurable.** Settings `window_title_format` (default `"${projectName}${separator}${fileName}"`) and `window_title_separator` (default `" — "`, an em dash with spaces) are in `assets/settings/default.json:254-270`.
  - Variables: `${projectName} ${fileName} ${filePath} ${relativePath} ${fileStem} ${remoteName} ${remoteHost} ${appName} ${branch} ${separator}`
  - `${separator}` is dropped when the adjacent segments are empty
  - The installed 1.28.1 binary contains these settings (checked with `strings`)
  - The user's `~/.config/zed/settings.json` doesn't set them, so the defaults apply
- `projectName` = the root folder names of the visible worktrees joined with **`", "`**, or `"empty project"` when there are none. For a single-file worktree it is the file name.
- `fileName`:
  - the active item's file name
  - the worktree root name if the path is empty
  - absent when no item is active, giving a title like just `auto`
- Remote projects: the title still uses the root folder name. The host is only included if the template uses `${remoteName}`/`${remoteHost}`.
- Collaboration suffix: `" ↙"` when joined through collab, `" ↗"` when shared (l.7017-7021).
- **No dirty marker on Linux:** `set_edited` is a no-op except on macOS (`gpui/src/platform.rs:1432`; only `gpui_macos` implements it).
- Multi-workspace windows (sidebar): only the active workspace sets the title (`owns_window_chrome`, l.6963).

### B3. DB path and release channel
`crates/db/src/db.rs:194-198`: `db_path = <database_dir>/0-<scope>/db.sqlite`, where scope = `ReleaseChannel::dev_name()` = `stable|preview|nightly|dev` (`crates/release_channel/src/lib.rs:216-223`).
- `database_dir` = `data_dir()/db` (`crates/paths/src/paths.rs:258`)
- `data_dir` = `$FLATPAK_XDG_DATA_HOME`, or the XDG data dir (`~/.local/share/zed`), or `--user-data-dir` (`paths.rs:144-156`)
- `0-global` is a separate, channel-shared key-value DB (`GlobalDbScope`, `db.rs:178-188`)
- The Wayland app_id identifies the channel: `dev.zed.Zed`, `dev.zed.Zed-Preview`, `dev.zed.Zed-Nightly`, `dev.zed.Zed-Dev` (`release_channel/src/lib.rs:228-235`). Map the Hyprland `class` to the `0-<channel>` directory.
- The DB uses WAL. `sqlite3 "file:...?mode=ro"` sees current data; `immutable=1` would miss the WAL and must not be used.

### B4. Is there a more stable or public route?
- **CLI:** `zed --help` has no "list windows/projects" command.
  - `--debug-state` (`crates/cli/src/main.rs:131-134`, handler `crates/zed/src/zed/open_listener.rs:697`) prints JSON of GPUI window state: id, **title**, bounds, display. It has **no project paths** (`gpui/src/window.rs:2605ff`), and the installed 1.28.1 doesn't offer this flag.
- **IPC:** the CLI talks to Zed over an internal IPC channel (`CliRequest::{Open, SetOpenBehavior, DebugState}`, `crates/cli/src/cli.rs:56-77`). It can open paths but can't query them.
- **URL scheme:** `zed://file`, `zed://ssh` and others are for opening only.
- **Extensions:** WASM extensions see `worktree.root-path` (`crates/extension_api/wit/since_v0.8.0/extension.wit:71-75`), but only inside LSP/slash-command/context-server callbacks, with no window identity. Not usable.
- **/proc:** all Zed windows are one process, so `/proc/<pid>/cwd` is useless.
- **The most robust option is user-controlled:** set `"window_title_format": "${projectName}${separator}${filePath}"` (or `${relativePath}`). The title then carries the **absolute** file path, and the project root becomes the matching DB root or the git root above that file, with no ambiguity. This is opt-in and changes what Zed's title shows; the plan could offer it as a recommended tweak and keep the DB lookup as the default.

### B5. Script: `research/zed_project_for_window.py`
It reads Zed clients from `hyprctl clients -j` (the active one, else the most recently focused, or `--all`/`--address`). It parses `project — file` (rsplit on the separator, strips the collab markers, and also tries the whole title as the project name). It opens `0-<channel>/db.sqlite` with `mode=ro` and works in five steps:
1. Matches `", ".join(basename(root) for root in ordered_paths)` against the title, with an order-insensitive fallback for multi-folder workspaces.
2. On duplicate names, takes the most recent `timestamp` and lists the others in `other_matches`.
3. Marks remote rows.
4. Resolves the file from `editors`+`items` (active tab first), falling back to a bounded filesystem walk ordered by newest mtime.
5. Reports when there is no match or the window is an "empty project".

Live run (the user's Zed window):
```
$ python3 -I research/zed_project_for_window.py
{
  "address": "0x5570547e3ef0",
  "class": "dev.zed.Zed",
  "title": "auto — browser_test.py",
  "db": "/home/spandan/.local/share/zed/db/0-stable/db.sqlite",
  "project_name": "auto",
  "file_name": "browser_test.py",
  "workspace_id": 13,
  "project_roots": ["/home/spandan/code/test/auto"],
  "project_root": "/home/spandan/code/test/auto",
  "multi_folder": false,
  "remote": false,
  "timestamp_utc": "2026-11-29 14:05:26",
  "other_matches": [],
  "file_candidates": ["/home/spandan/code/test/auto/src/auto/browser_test.py"],
  "file_source": "zed-db editors table",
  "file_path": "/home/spandan/code/test/auto/src/auto/browser_test.py"
}
```
Edge cases, run against a throwaway synthetic DB with `--db` (since deleted):
```
proj — main.rs        => workspace 2 (/b/proj, newer); other_matches: [1 (/a/proj, older)]
alpha, zeta — lib.rs  => workspace 3 roots [/y/alpha, /x/zeta]   (paths "/x/zeta\n/y/alpha", order "1,0")
zeta, alpha — a.rs    => workspace 3 (order-insensitive fallback)
app — x.py ↗          => workspace 4, remote: true
empty project         => error: window has no folder open
nonexistent — x.rs    => error: no workspace row matched the title   (tested against the live DB)
```
The file fallback was also checked on the live DB with `--title "mu — README.md"`: there was no editor row, so the walk found `/home/spandan/code/mu/README.md` first, with 4 other candidates.

---

## Recommended approach for PLAN.md

**Frontend (§8):**
- Use the git dependency pinned to `7ac54b35…` (snippet above) plus `rust-toolchain.toml` = 1.100.0. Don't use crates.io `gpui`. Keep `gpui-ce` as the fallback.
- Window:
  - `WindowKind::LayerShell { layer: Overlay, anchor: TOP|LEFT, margin: (cursor_y - mon_y, 0, 0, cursor_x - mon_x), exclusive_zone: Some(px(-1.)), keyboard_interactivity: Exclusive, namespace: "overlay" }`
  - `display_id` = the monitor under the pointer
  - transparent background
- `application().with_quit_mode(QuitMode::Explicit)`; create the surface on show and destroy it on hide (~11 ms once warm). The window-rules fallback looks unnecessary on Hyprland.
- To move the popup, recreate it: margins can't change at runtime. Changing height works through resize, as `set_size` is supported.
- Hyprland `layerrule` should match the namespace `overlay`.

**Zed `project_for` (§9):**
1. Find the channel from the Hyprland class; DB = `${XDG_DATA_HOME:-~/.local/share}/zed/db/0-<channel>/db.sqlite`, opened with `mode=ro`.
2. Remove a trailing ` ↙`/` ↗` from the title and rsplit once on ` — ` to get `(project, file)`; also try the whole title as `project`.
3. Select `workspace_id, paths, paths_order, remote_connection_id, timestamp` ordered by timestamp DESC. Rebuild the ordered roots (split on `\n`, apply `paths_order`) and match `", ".join(basenames)` against `project` (order-insensitive for more than one root). Take the newest match and skip remote rows.
4. For the file, use the `editors.path` rows in that workspace whose basename is `file`, active `items` row first. Otherwise use the first `root/**/file` with the newest mtime.
5. Fallbacks: search roots (`~/code/*`), then the last project detected.
6. If the user opts in to `${filePath}` in `window_title_format`, skip the DB and use the absolute path from the title plus its git root.

Make the DB code tolerate schema drift: check the columns with `PRAGMA table_info`, catch `sqlite3.Error`, and treat failure as "no match".

## What I couldn't test
- Keystrokes reaching the previous window after the popup exits. I didn't inject keys after exit, to avoid typing into the user's terminal.
- Multiple monitors or `display_id` targeting: only one monitor is attached.
- IME and text input inside a layer surface.
- The `gpui-ce` fork: not built.
- A full build with the git dependency: only lockfile resolution was done. The build used the path dependency to the same commit.
- Multi-folder and duplicate-name resolution against a real Zed: only a synthetic DB was used.
- Whether `visible_worktrees` order in the title always equals `paths_order`. The script handles both orders.
