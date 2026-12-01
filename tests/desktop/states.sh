#!/usr/bin/env bash
# Screenshots of popup states: long answer (scrolls at max height), flipped above the
# pointer near the bottom edge, an error line, and an empty selection.
source "$(dirname "$0")/lib.sh"
test_window
run_state() { # NAME SCRIPT POINTER SELECTION
  KISHI_SCRIPT=$ROOT/tests/fixtures/$2 KISHI_POINTER=$3 KISHI_DEBUG=1 "$BIN" dev "$4" 2>>/tmp/kishi-work/states.log &
  DEV_PID=$!
  for _ in $(seq 40); do layer_up && break; sleep 0.1; done
  sleep 0.3
}
close_state() { keys -k Escape; sleep 0.5; wait "$DEV_PID" 2>/dev/null; DEV_PID=; }

run_state long long.json 500,150 "let task = args[2];"
keys -k Return; sleep 3; shot long-scroll; close_state

run_state flipped explain.json 500,930 "let task = args[2];"
shot flipped-open; keys -k Return; sleep 3; shot flipped-answer; close_state

run_state error error.json 500,200 "let task = args[2];"
keys -k Return; sleep 1; shot error-line; close_state

wl-copy --primary --clear 2>/dev/null
run_state empty explain.json 500,200 ""
shot empty-selection; keys -k Return; sleep 0.4; shot empty-enter-does-nothing; close_state
grep -c "ask sent" /tmp/kishi-work/states.log
