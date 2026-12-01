#!/usr/bin/env bash
# Scripted end-to-end: open → Enter (explain) → answer renders → follow-up → Replace footer
# → Ctrl+Enter replaces the selection in the test window. Prints ALL PASSED.
source "$(dirname "$0")/lib.sh"
FAILED=0; pass() { echo "PASS  $*"; }; fail() { echo "FAIL  $*"; FAILED=1; }
test_window
echo "test window $ADDR  title: $(title_of "$ADDR")"
KISHI_SCRIPT=$ROOT/tests/fixtures/flow.json KISHI_DEBUG=1 "$DEV" dev "world" 2>/tmp/kishi-work/flow.log &
DEV_PID=$!
for _ in $(seq 40); do layer_up && break; sleep 0.1; done
layer_up && pass "popup opened" || { fail "popup never opened"; exit 1; }
sleep 0.3; shot flow-1-open
keys -k Return; sleep 0.25; shot flow-2-streaming
sleep 4; shot flow-3-answer
grep -q "done completed" /tmp/kishi-work/flow.log && pass "explain answer completed" || fail "no completed explain"
keys "how do I fix this?"; sleep 0.2; keys -k Return; sleep 5
shot flow-4-replace-footer
[ "$(grep -c 'replacement' /tmp/kishi-work/flow.log)" -ge 1 ] && pass "follow-up proposed a replacement" || fail "no replacement"
keys -M ctrl -k Return -m ctrl; sleep 1.5
layer_up && fail "popup still up after Ctrl+Enter" || pass "popup closed on Ctrl+Enter"
case "$(title_of "$ADDR")" in "T|hello args[2].clone()|"*) pass "selection replaced: $(title_of "$ADDR")";; *) fail "title after replace: $(title_of "$ADDR")";; esac
[ "$(wl-paste --no-newline)" = "args[2].clone()" ] && pass "replacement left on the clipboard" || fail "clipboard: $(wl-paste --no-newline | head -c 60)"
echo; [ "$FAILED" = 0 ] && echo "ALL PASSED" || echo "SOME CHECKS FAILED"
