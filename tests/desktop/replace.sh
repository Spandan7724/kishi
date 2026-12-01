#!/usr/bin/env bash
# M3: the real Replace path (KISHI_SCRIPT returns a replacement "REPLACED"), end to end:
# editable field, read-only page text, a terminal, and a source window that went away.
source "$(dirname "$0")/lib.sh"
FAILED=0; pass() { echo "PASS  $*"; }; fail() { echo "FAIL  $*"; FAILED=1; }
LOG=/tmp/kishi-work/replace.log; : >"$LOG"
popup_replace() { # SELECTION: open, ask for a fix, wait for the footer, Ctrl+Enter
  KISHI_SCRIPT=$ROOT/tests/fixtures/replace.json KISHI_DEBUG=1 "$DEV" dev "$1" 2>>"$LOG" & DEV_PID=$!
  for _ in $(seq 40); do layer_up && break; sleep 0.1; done; sleep 0.3
  keys "fix it"; keys -k Return
  for _ in $(seq 40); do grep -q "event session .*: replacement" "$LOG" && break; sleep 0.1; done; sleep 0.3
  "${@:2}"   # optional step before Ctrl+Enter
  wtype -M ctrl -k Return -m ctrl; sleep 1.5; wait $DEV_PID 2>/dev/null; DEV_PID=
}

# 1. Chrome textarea: replaced.
test_window
popup_replace "world"
case "$(title_of "$ADDR")" in "T|hello REPLACED|"*) pass "textarea: selection replaced ($(title_of "$ADDR"))";; *) fail "textarea: $(title_of "$ADDR")";; esac
kill $CHROME_PID; sleep 0.5

# 2. Chrome page text (read-only): unchanged, and the text is on the clipboard.
wl-copy "before" >/dev/null 2>&1
test_window "$ROOT/tests/desktop/page-readonly.html"
popup_replace "world"
case "$(title_of "$ADDR")" in "R|hello world|"*) pass "page text unchanged ($(title_of "$ADDR"))";; *) fail "page text: $(title_of "$ADDR")";; esac
[ "$(wl-paste --no-newline)" = "REPLACED" ] && pass "page text: replacement is on the clipboard" || fail "clipboard: $(wl-paste --no-newline)"
kill $CHROME_PID; sleep 0.5

# 3. A throwaway terminal: plain Ctrl+V doesn't paste there.
rm -f /tmp/kishi-term-test
ghostty --class=kishi.termtest -e sh -c 'cat > /tmp/kishi-term-test' >/dev/null 2>&1 & TERM_PID=$!
for _ in $(seq 50); do TADDR=$(hyprctl clients -j | python3 -c "import json,sys;[print(c['address']) for c in json.load(sys.stdin) if c['class']=='kishi.termtest']" | head -1); [ -n "$TADDR" ] && break; sleep 0.2; done
focus "$TADDR"; sleep 0.6; ADDR=$TADDR
if [ "$(active)" = "$TADDR" ]; then
  popup_replace "cat"
  sleep 0.3; kill $TERM_PID 2>/dev/null; sleep 0.4
  grep -q REPLACED /tmp/kishi-term-test 2>/dev/null && fail "terminal received REPLACED" || pass "terminal: no REPLACED (file: $(od -An -c /tmp/kishi-term-test 2>/dev/null | tr -s ' ' | head -c 40))"
else fail "couldn't focus the terminal"; kill $TERM_PID; fi
rm -f /tmp/kishi-term-test

# 4. The source window is gone when Replace runs: no keys are sent.
test_window
A=$ADDR
google-chrome-stable --user-data-dir="$PROFILE-b" --no-first-run --no-default-browser-check --app="file://$ROOT/tests/desktop/page.html" >/dev/null 2>&1 & B_PID=$!
for _ in $(seq 50); do B=$(hyprctl clients -j | python3 -c "import json,sys;[print(c['address']) for c in json.load(sys.stdin) if c['pid']==$B_PID]" | head -1); [ -n "$B" ] && break; sleep 0.2; done
focus "$B"; sleep 0.6; ADDR=$B
close_b() { kill $B_PID; sleep 0.8; }
popup_replace "world" close_b
ADDR=$A
grep -q "replace: the source window isn't active\|replace: .*not sending keys\|source window" "$LOG" && pass "source gone: no keys sent ($(grep -o 'replace: .*' "$LOG" | tail -1))" || fail "no refusal in log"
case "$(title_of "$A")" in "T|hello world|"*) pass "the other window is untouched ($(title_of "$A"))";; *) fail "other window changed: $(title_of "$A")";; esac
rm -rf "$PROFILE-b"
echo; [ "$FAILED" = 0 ] && echo "ALL PASSED" || echo "SOME CHECKS FAILED"
