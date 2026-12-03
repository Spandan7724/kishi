#!/usr/bin/env python3
"""Resolve a Zed window (Hyprland) to its project root and current file.

Read-only: uses `hyprctl clients -j` and opens Zed's SQLite DB with
mode=ro. Never writes anything.

Usage:
    zed_project_for_window.py               # active Zed window, else most recently focused Zed window
    zed_project_for_window.py --all         # every Zed window
    zed_project_for_window.py --address 0x...
    zed_project_for_window.py --title "auto — browser_test.py" [--class dev.zed.Zed]

Assumes the default title template "${projectName}${separator}${fileName}"
with separator " — " (Zed settings `window_title_format` /
`window_title_separator`; override with --separator).
"""

import argparse
import json
import os
import sqlite3
import subprocess
import sys
from pathlib import Path

# Wayland app_id per release channel -> DB scope dir name
# (zed: crates/release_channel/src/lib.rs app_id()/dev_name())
CHANNELS = {
    "dev.zed.Zed": "stable",
    "dev.zed.Zed-Preview": "preview",
    "dev.zed.Zed-Nightly": "nightly",
    "dev.zed.Zed-Dev": "dev",
}
COLLAB_MARKERS = (" ↙", " ↗")  # appended when the project is shared / joined
SKIP_DIRS = {".git", "node_modules", "target", ".venv", "venv", "__pycache__", ".cache", "dist", "build"}


def data_dir() -> Path:
    xdg = os.environ.get("XDG_DATA_HOME")
    return Path(xdg) / "zed" if xdg else Path.home() / ".local/share/zed"


def db_path_for_class(cls: str) -> Path:
    channel = CHANNELS.get(cls, "stable")
    return data_dir() / "db" / f"0-{channel}" / "db.sqlite"


def hypr_clients():
    out = subprocess.run(["hyprctl", "clients", "-j"], capture_output=True, text=True, check=True).stdout
    return json.loads(out)


def hypr_active():
    out = subprocess.run(["hyprctl", "activewindow", "-j"], capture_output=True, text=True).stdout
    try:
        return json.loads(out)
    except json.JSONDecodeError:
        return {}


def parse_title(title: str, sep: str):
    """Return list of (project_part, file_part_or_None) candidate splits."""
    for m in COLLAB_MARKERS:
        if title.endswith(m):
            title = title[: -len(m)]
    cands = []
    if sep in title:
        proj, file = title.rsplit(sep, 1)
        cands.append((proj, file))
    cands.append((title, None))  # no file open (or project name contains the separator)
    return cands


def ordered_paths(paths: str, order: str):
    """Mirror of zed util::PathList::deserialize + ordered_paths()."""
    ps = paths.split("\n") if paths else []
    try:
        idx = [int(x) for x in order.split(",") if x != ""]
    except ValueError:
        idx = []
    if ps != sorted(ps) or len(idx) != len(ps):
        return sorted(ps)
    return [p for _, p in sorted(zip(idx, ps))]


def load_workspaces(db: Path):
    uri = f"file:{db}?mode=ro"
    con = sqlite3.connect(uri, uri=True, timeout=1.0)
    con.row_factory = sqlite3.Row
    cols = {r["name"] for r in con.execute("PRAGMA table_info(workspaces)")}
    remote_col = "remote_connection_id" if "remote_connection_id" in cols else "NULL"
    rows = con.execute(
        f"SELECT workspace_id, paths, paths_order, {remote_col} AS remote, timestamp, session_id "
        "FROM workspaces WHERE paths IS NOT NULL AND paths != '' ORDER BY timestamp DESC"
    ).fetchall()
    return con, rows


def editor_paths(con, workspace_id: int, file_name: str):
    """Full paths of serialized editor tabs in this workspace whose basename matches.
    Active tab first. Tables: editors (EditorDb), items (WorkspaceDb)."""
    try:
        rows = con.execute(
            "SELECT CAST(e.path AS TEXT) AS path, COALESCE(i.active, 0) AS active "
            "FROM editors e LEFT JOIN items i ON i.item_id = e.item_id AND i.workspace_id = e.workspace_id "
            "WHERE e.workspace_id = ? AND e.path IS NOT NULL ORDER BY active DESC",
            (workspace_id,),
        ).fetchall()
    except sqlite3.Error:
        return []
    return [r["path"] for r in rows if r["path"] and os.path.basename(r["path"]) == file_name]


def walk_for(roots, file_name: str, limit=20000):
    hits, seen = [], 0
    for root in roots:
        for dirpath, dirnames, filenames in os.walk(root):
            dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
            seen += 1
            if file_name in filenames:
                hits.append(os.path.join(dirpath, file_name))
            if seen > limit:
                break
    hits.sort(key=lambda p: os.path.getmtime(p) if os.path.exists(p) else 0, reverse=True)
    return hits


def resolve(client, sep: str, db_override=None):
    title, cls = client["title"], client["class"]
    db = Path(db_override) if db_override else db_path_for_class(cls)
    result = {"address": client.get("address"), "class": cls, "title": title, "db": str(db)}
    if not db.exists():
        result["error"] = "db not found"
        return result
    con, rows = load_workspaces(db)

    for proj, file in parse_title(title, sep):
        matches = []
        for r in rows:
            roots = ordered_paths(r["paths"], r["paths_order"] or "")
            names = [os.path.basename(p.rstrip("/")) or p for p in roots]
            # project_window_title(): visible worktree root names joined by ", "
            if ", ".join(names) == proj:
                matches.append((r, roots))
            elif len(names) > 1 and sorted(names) == sorted(proj.split(", ")):
                # worktree order in the title may differ from the stored order
                matches.append((r, roots))
        if not matches:
            continue
        r, roots = matches[0]  # rows are sorted by timestamp DESC -> most recent wins
        result.update(
            project_name=proj,
            file_name=file,
            workspace_id=r["workspace_id"],
            project_roots=roots,
            project_root=roots[0],
            multi_folder=len(roots) > 1,
            remote=r["remote"] is not None,
            timestamp_utc=r["timestamp"],
            other_matches=[{"workspace_id": m[0]["workspace_id"], "roots": m[1], "timestamp_utc": m[0]["timestamp"]} for m in matches[1:]],
        )
        if file and not result["remote"]:
            cands = editor_paths(con, r["workspace_id"], file)
            source = "zed-db editors table"
            if not cands:
                cands = walk_for(roots, file)
                source = "filesystem walk (newest mtime first)"
            result["file_candidates"] = cands[:5]
            result["file_source"] = source if cands else None
            result["file_path"] = cands[0] if cands else None
            if cands:
                # the root that contains the file, for multi-folder workspaces
                for root in roots:
                    if cands[0].startswith(root.rstrip("/") + "/"):
                        result["project_root"] = root
        return result

    result["error"] = "no workspace row matched the title"
    if title == "empty project":
        result["error"] = "window has no folder open"
    return result


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--address")
    ap.add_argument("--title")
    ap.add_argument("--class", dest="cls", default="dev.zed.Zed")
    ap.add_argument("--separator", default=" — ")
    ap.add_argument("--db", help="override DB path (testing)")
    a = ap.parse_args()

    if a.title is not None:
        clients = [{"title": a.title, "class": a.cls, "address": None}]
    else:
        zeds = [c for c in hypr_clients() if c.get("class", "") in CHANNELS]
        if a.address:
            zeds = [c for c in zeds if c["address"] == a.address]
        elif not a.all:
            active = hypr_active()
            if active.get("class") in CHANNELS:
                zeds = [c for c in zeds if c["address"] == active.get("address")]
            else:
                zeds = sorted(zeds, key=lambda c: c.get("focusHistoryID", 1 << 30))[:1]
        clients = zeds
    if not clients:
        print(json.dumps({"error": "no Zed window found"}))
        return 1
    for c in clients:
        print(json.dumps(resolve(c, a.separator, a.db), indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
