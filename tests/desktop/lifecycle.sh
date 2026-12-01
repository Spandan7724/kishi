#!/usr/bin/env bash
# Empty selection, Esc mid-stream (abort), and clicking outside the popup.
source "$(dirname "$0")/lib.sh"
FAILED=0; pass() { echo "PASS  $*"; }; fail() { echo "FAIL  $*"; FAILED=1; }
test_window
LOG=/tmp/kishi-work/lifecycle.log; : >"$LOG"
start() { KISHI_SCRIPT=$ROOT/tests/fixtures/$1 KISHI_POINTER=500,200 KISHI_DEBUG=1 "$DEV" dev "$2" 2>>"$LOG" & DEV_PID=$!; for _ in $(seq 40); do layer_up && break; sleep 0.1; done; sleep 0.3; }

# 1. Empty selection: no quote, "Ask anything", Enter with empty input does nothing.
start explain.json ""
shot empty-selection
keys -k Return; sleep 0.5
[ "$(grep -c 'ask sent' "$LOG")" = 0 ] && pass "Enter with nothing selected or typed does nothing" || fail "an ask was sent"
keys -k Escape; sleep 0.6; wait $DEV_PID 2>/dev/null
layer_up && fail "Esc didn't close" || pass "Esc closed the popup"

# 2. Esc mid-stream aborts the run.
start long-slow.json "let task = args[2];"
keys -k Return; sleep 0.8; shot streaming-mid
keys -k Escape; sleep 0.8; wait $DEV_PID 2>/dev/null
grep -q "session .*: Aborted" "$LOG" && pass "Esc mid-stream → Aborted ($(grep -o 'session [0-9]*: Aborted' "$LOG" | tail -1))" || fail "no Aborted in the log"
layer_up && fail "popup still up" || pass "popup closed"

# 3. Pointer motion keeps the popup; a click inside the card keeps it; a click outside closes it.
start explain.json "let task = args[2];"
read -r PX PY PW PH < <(layer_geom | tr ',x' '  ')
read -r X Y < <(hyprctl clients -j | python3 -c "import json,sys;[print(c['at'][0]+c['size'][0]//2, c['at'][1]+c['size'][1]-40) for c in json.load(sys.stdin) if c['address']=='$ADDR']")
hyprctl eval "hl.dispatch(hl.dsp.cursor.move({ x = $((X-30)), y = $((Y-30)) }))" >/dev/null; sleep 0.4
layer_up && pass "pointer motion over other windows keeps the popup" || fail "motion closed the popup"
"$CLICK" $((PX+200)) $((PY+PH-40)); sleep 0.5
layer_up && pass "a click inside the card keeps the popup" || fail "a click inside closed it"
echo "  clicking at $X,$Y (inside the test window, outside the popup)"
"$CLICK" "$X" "$Y"; sleep 0.6
layer_up && fail "popup still up after clicking outside" || pass "click outside closed the popup"
grep -q "click outside; closing" "$LOG" && pass "log: click outside; closing" || fail "no close log"
wait $DEV_PID 2>/dev/null
[ "$(active)" = "$ADDR" ] && pass "focus is back on the test window" || fail "active window: $(active)"
echo; [ "$FAILED" = 0 ] && echo "ALL PASSED" || echo "SOME CHECKS FAILED"
