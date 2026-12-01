#!/usr/bin/env bash
# Helpers for driving kishi on the live desktop safely: every test opens a throwaway
# Chrome window first, so a stray keystroke lands in its textarea, never in a real app.
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
BIN=${KISHI_BIN:-$ROOT/target/release/kishi}
# Test hooks (dev, show, hide, quit, …); the shipped binary has no command line.
DEV=$ROOT/target/release/kishi-dev
SHOTS=${SHOTS:-/tmp/kishi-work/shots}
mkdir -p "$SHOTS"
CLICK=$ROOT/target/release/click-tool
[ -x "$CLICK" ] || cargo build --quiet --release -p click-tool --manifest-path "$ROOT/Cargo.toml"

active() { hyprctl activewindow -j | python3 -c 'import json,sys;print(json.load(sys.stdin).get("address",""))'; }
title_of() { hyprctl clients -j | python3 -c "import json,sys;[print(c['title']) for c in json.load(sys.stdin) if c['address']=='$1']"; }
layer_geom() { hyprctl layers -j | python3 -c '
import json,sys
for v in json.load(sys.stdin).values():
  for lvl in v["levels"].values():
    for s in lvl:
      if s.get("namespace")=="kishi": print("%d,%d %dx%d" % (s["x"], s["y"], s["w"], s["h"]))'; }
layer_up() { [ -n "$(layer_geom)" ]; }
focus() { hyprctl eval "hl.dispatch(hl.dsp.focus({ window = \"address:$1\" }))" >/dev/null; }

CLIP_SAVED=$(mktemp); wl-paste --no-newline >"$CLIP_SAVED" 2>/dev/null; CLIP_OK=$?
PROFILE=$(mktemp -d /tmp/kishi-ui-profile.XXXX)
cleanup() {
  pkill -f "kishi-ui-dev-marker" 2>/dev/null
  [ -n "${DEV_PID:-}" ] && kill "$DEV_PID" 2>/dev/null
  [ -n "${CHROME_PID:-}" ] && kill "$CHROME_PID" 2>/dev/null; sleep 0.3
  [ "$CLIP_OK" = 0 ] && wl-copy <"$CLIP_SAVED" >/dev/null 2>&1
  rm -rf "$PROFILE" "$CLIP_SAVED"
}
trap cleanup EXIT

# Open the test window (page.html with a textarea) and focus it.
test_window() {
  local page=${1:-$ROOT/tests/desktop/page.html}
  # Started from $HOME, like an app launcher does.
  (cd ~ && exec google-chrome-stable --user-data-dir="$PROFILE" --no-first-run --no-default-browser-check \
    --app="file://$page" >/dev/null 2>&1) &
  CHROME_PID=$!
  for _ in $(seq 50); do
    ADDR=$(hyprctl clients -j | python3 -c "import json,sys;[print(c['address']) for c in json.load(sys.stdin) if c['pid']==$CHROME_PID]" | head -1)
    [ -n "$ADDR" ] && break; sleep 0.2
  done
  [ -z "$ADDR" ] && { echo "test window never appeared"; exit 1; }
  for _try in 1 2 3 4 5; do focus "$ADDR"; sleep 0.6; [ "$(active)" = "$ADDR" ] && break; done
  [ "$(active)" = "$ADDR" ] || { echo "couldn't focus the test window"; exit 1; }
}

# Keys go out only while the popup is up and the test window is the active client.
keys() {
  layer_up || { echo "popup not up; not typing"; return 1; }
  [ "$(active)" = "$ADDR" ] || { echo "focus moved; not typing"; return 1; }
  wtype "$@"
}

shot() { # shot NAME
  local g; g=$(layer_geom)
  [ -z "$g" ] && { echo "no popup to screenshot"; return 1; }
  grim -g "$g" "$SHOTS/$1.png" && echo "shot $SHOTS/$1.png ($g)"
}
