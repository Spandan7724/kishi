#!/usr/bin/env bash
# What only a real compositor shows: the popup's layer is exactly the card's size (plus the
# shadow margin) once it settles, opening and while an answer grows it. A resize asked for
# before Hyprland's first configure used to be dropped, leaving the card squashed into the
# first guess. Layout itself (nothing outside the card) is covered by `cargo test`.
source "$(dirname "$0")/lib.sh"
export KISHI_HOME; KISHI_HOME=$(mktemp -d /tmp/kishi-sizing-home.XXXX)
export KISHI_NO_KEYRING=1
LOG=/tmp/kishi-work/sizing.log
SHADOW_PAD=24
FAILS=0
LONG=$(printf 'abcdefghij%.0s' $(seq 25))

open_popup() { # SCRIPT POINTER SELECTION
  : >"$LOG"
  KISHI_SCRIPT=$ROOT/tests/fixtures/$1 KISHI_POINTER=$2 KISHI_DEBUG=1 "$DEV" dev "$3" 2>>"$LOG" &
  DEV_PID=$!
  for _ in $(seq 40); do layer_up && break; sleep 0.1; done
}
close_popup() { keys -k Escape >/dev/null; sleep 0.4; kill "$DEV_PID" 2>/dev/null; wait "$DEV_PID" 2>/dev/null; DEV_PID=; }

check() { # NAME: the layer's height equals the last card height kishi measured, plus the margin
  sleep 0.6
  local card layer want
  card=$(grep -o 'card height [0-9.]*' "$LOG" | tail -1 | awk '{print $3}')
  layer=$(layer_geom | sed 's/.*x//')
  [ -z "$card" ] && { echo "FAIL  $1: kishi logged no card height"; FAILS=$((FAILS + 1)); return; }
  want=$(python3 -c "print(round($card + 2 * $SHADOW_PAD))")
  if python3 -c "import sys; sys.exit(0 if abs($layer - $card - 2 * $SHADOW_PAD) <= 1 else 1)"; then
    echo "PASS  $1 (layer $layer, card $card)"
  else
    echo "FAIL  $1: layer is $layer px tall, the card needs $want"; FAILS=$((FAILS + 1))
  fi
}

test_window
open_popup explain.json 500,150 "let task = args[2];"; check "short selection, browser"; close_popup
open_popup long.json 500,150 "let task = args[2];"; keys -k Return >/dev/null; sleep 3; check "long answer, at the max height"; close_popup
open_popup explain.json 500,930 "let task = args[2];"; keys -k Return >/dev/null; sleep 2; check "answer above the pointer"; close_popup

# A terminal: monospace quotes, whose long lines wrap past the first guess.
(cd ~ && exec ghostty --gtk-single-instance=false -e sh -c 'cat >/dev/null' >/dev/null 2>&1) &
TERM_PID=$!
for _ in $(seq 50); do
  TADDR=$(hyprctl clients -j | python3 -c "import json,sys;[print(c['address']) for c in json.load(sys.stdin) if c['pid']==$TERM_PID]" | head -1)
  [ -n "$TADDR" ] && break; sleep 0.2
done
if [ -n "$TADDR" ]; then
  ADDR=$TADDR
  for _try in 1 2 3; do focus "$ADDR"; sleep 0.6; [ "$(active)" = "$ADDR" ] && break; done
  open_popup explain.json 500,150 "$LONG"; check "one long code line, terminal"; close_popup
  open_popup explain.json 500,150 "$(for i in 1 2 3 4 5; do echo "line $i: $LONG"; done)"; check "many long code lines, terminal"; close_popup
else
  echo "FAIL  the terminal window never appeared"; FAILS=$((FAILS + 1))
fi
kill "$TERM_PID" 2>/dev/null
rm -rf "$KISHI_HOME"

[ "$FAILS" = 0 ] && echo && echo "ALL PASSED" || { echo; echo "$FAILS FAILED"; exit 1; }
