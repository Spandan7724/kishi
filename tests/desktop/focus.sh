#!/usr/bin/env bash
# M0 focus-return test (PLAN.md section 12). Opens a throwaway Chrome window with
# "world" selected in a textarea, opens the popup over it, closes it, and checks that
# focus, the selection, typing and paste-based Replace all reach the original window.
# Keystrokes are only sent when the test window is verified to be focused.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
BIN="$HERE/../../target/release/kishi"
DEV="$HERE/../../target/release/kishi-dev"
PROFILE=$(mktemp -d /tmp/kishi-focus-profile.XXXX)

title_of() { hyprctl clients -j | python3 -c "import json,sys;[print(c['title']) for c in json.load(sys.stdin) if c['address']=='$1']"; }
active() { hyprctl activewindow -j | python3 -c 'import json,sys;print(json.load(sys.stdin).get("address",""))'; }
layer_up() { hyprctl layers -j | python3 -c '
import json,sys
up=any(s.get("namespace")=="kishi" for v in json.load(sys.stdin).values() for lvl in v["levels"].values() for s in lvl)
print("yes" if up else "no")'; }
pass() { echo "PASS  $*"; }
fail() { echo "FAIL  $*"; FAILED=1; }
FAILED=0

# Save the user's clipboard so we can restore it.
CLIP_SAVED=$(mktemp); wl-paste --no-newline >"$CLIP_SAVED" 2>/dev/null; CLIP_OK=$?
cleanup() {
  kill "${CHROME_PID:-0}" 2>/dev/null; sleep 0.3
  [ "${STARTED_DAEMON:-0}" = 1 ] && "$DEV" quit 2>/dev/null
  [ "$CLIP_OK" = 0 ] && wl-copy <"$CLIP_SAVED" >/dev/null 2>&1
  rm -rf "$PROFILE" "$CLIP_SAVED"
}
trap cleanup EXIT

# 1. Test window
google-chrome-stable --user-data-dir="$PROFILE" --no-first-run --no-default-browser-check \
  --app="file://$HERE/page.html" >/dev/null 2>&1 &
CHROME_PID=$!
for _ in $(seq 50); do
  ADDR=$(hyprctl clients -j | python3 -c "import json,sys;[print(c['address']) for c in json.load(sys.stdin) if c['pid']==$CHROME_PID]" | head -1)
  [ -n "$ADDR" ] && break; sleep 0.2
done
[ -z "$ADDR" ] && { echo "test window never appeared"; exit 1; }
# Hyprland 0.57+: dispatchers are Lua (`hyprctl dispatch focuswindow …` no longer works).
focus() { hyprctl eval "hl.dispatch(hl.dsp.focus({ window = \"address:$1\" }))" >/dev/null; }
for _try in 1 2 3 4 5; do focus "$ADDR"; sleep 0.6; [ "$(active)" = "$ADDR" ] && break; done
echo "test window $ADDR  title: $(title_of "$ADDR")"
[ "$(active)" = "$ADDR" ] || { echo "couldn't focus the test window; aborting before any keystrokes"; exit 1; }
case "$(title_of "$ADDR")" in "T|hello world|world|F|H") pass "before: selection 'world', textarea focused";; *) fail "before: unexpected state";; esac

# 2. Daemon
if ! "$DEV" hide 2>/dev/null; then
  KISHI_DEBUG=1 "$BIN" daemon 2>&1 | sed 's/^/  [app] /' & STARTED_DAEMON=1; sleep 1.5
fi

# 3. Open the popup over the test window
T0=$(date +%s%N); "$BIN"; T1=$(date +%s%N)
sleep 0.5
echo "  toggle command returned in $(( (T1-T0)/1000000 )) ms"
[ "$(layer_up)" = yes ] && pass "popup surface is up (overlay layer)" || fail "popup surface not found"

# 4. Keys while open must go to the popup, not to Chrome
if [ "$(active)" = "$ADDR" ] && [ "$(layer_up)" = yes ]; then
  wtype "zz"; sleep 0.4
  case "$(title_of "$ADDR")" in "T|hello world|world|"*) pass "keys typed while open went to the popup, not Chrome";; *) fail "keys leaked to Chrome: $(title_of "$ADDR")";; esac
  wtype -k Escape; sleep 0.5
else
  fail "popup not up or focus moved; skipping key tests"; exit 1
fi

# 5. After Esc: popup gone, focus back, selection intact
[ "$(layer_up)" = no ] && pass "Esc closed the popup" || fail "popup still up after Esc"
[ "$(active)" = "$ADDR" ] && pass "Chrome is the active window" || fail "active window is $(active)"
case "$(title_of "$ADDR")" in "T|hello world|world|F|H") pass "after: selection 'world' intact, textarea focused";; *) fail "after: $(title_of "$ADDR")";; esac

# 6. Replace the way the app will: clipboard + Ctrl+V sent to the window
if [ "$(active)" = "$ADDR" ]; then
  wl-copy "REPLACED" >/dev/null 2>&1; sleep 0.2
  for METHOD in wtype; do
    case $METHOD in
      wtype) [ "$(active)" = "$ADDR" ] && wtype -M ctrl v -m ctrl ;;
    esac
    sleep 0.5
    case "$(title_of "$ADDR")" in
      "T|hello REPLACED|"*) pass "paste replaced the selection (method: $METHOD)"; break;;
      *) echo "  paste via $METHOD did nothing: $(title_of "$ADDR")";;
    esac
  done
  case "$(title_of "$ADDR")" in "T|hello REPLACED|"*) ;; *) fail "no paste method worked";; esac
  # 7. Typing reaches the window again
  wtype "!"; sleep 0.4
  case "$(title_of "$ADDR")" in "T|hello REPLACED!|"*) pass "typing reaches Chrome after close";; *) fail "typing: $(title_of "$ADDR")";; esac
fi

echo; [ "$FAILED" = 0 ] && echo "ALL PASSED" || echo "SOME CHECKS FAILED"
