#!/usr/bin/env bash
# M4 live: model choice reaches the ask, shortcut change, start at login, setup card,
# and adding a custom endpoint through the form. One live model call.
source "$(dirname "$0")/lib.sh"
FAILED=0; pass() { echo "PASS  $*"; }; fail() { echo "FAIL  $*"; FAILED=1; }
LOG=/tmp/kishi-work/settings-live.log; : >"$LOG"
kishi_binds() { hyprctl binds -j | python3 -c 'import json,sys;[print(b["modmask"], b["key"]) for b in json.load(sys.stdin) if b.get("description")=="kishi"]'; }
"$BIN" quit 2>/dev/null; systemctl --user stop kishi 2>/dev/null; sleep 0.3
KISHI_POINTER=500,120 KISHI_DEBUG=1 "$BIN" daemon 2>>"$LOG" & DPID=$!; sleep 1.5
test_window
toggle() { hyprctl eval "kishi_toggle()" >/dev/null; for _ in $(seq 30); do layer_up && break; sleep 0.05; done; sleep 0.4; }
cfg() { cat ~/.config/kishi/config.toml; }

# 1. Choose a model in settings → the ask uses it.
toggle; keys -M ctrl , -m ctrl; sleep 1.5
keys "6.2-sol"; sleep 0.3; keys -k Return; sleep 0.4
grep -q 'model = "chatgpt/gpt-6.2-sol"' ~/.config/kishi/config.toml && pass "settings saved model = chatgpt/gpt-6.2-sol" || fail "config: $(cfg)"
keys -k Escape; sleep 0.3; keys -k Escape; sleep 0.3; keys -k Escape; sleep 0.4
"$BIN" hide; sleep 0.3
echo "  live call: explain with the chosen model"
toggle; keys -k Return
for _ in $(seq 120); do grep -q "done completed\|: error" "$LOG" && break; sleep 0.1; done
grep -o "ask model=chatgpt/gpt-6.2-sol" "$LOG" | head -1 | sed 's/^/  log: /'
grep -q "ask model=chatgpt/gpt-6.2-sol" "$LOG" && pass "the debug log shows the chosen model" || fail "model not in log"
keys -k Escape; sleep 0.4

# 2. Shortcut: record CTRL+ALT+K, then back to CTRL+Space.
toggle; keys -M ctrl , -m ctrl; sleep 1; for _ in $(seq 120); do keys -k Down; done; keys -k Up -k Up; keys -k Return; sleep 0.3
shot settings-shortcut-recorder
wtype -M ctrl -M alt k -m alt -m ctrl; sleep 1
echo "  binds: $(kishi_binds | tr '\n' ';')"
[ "$(kishi_binds)" = "12 K" ] && pass "hyprctl binds -j shows only CTRL+ALT+K" || fail "binds: $(kishi_binds)"
grep -q 'shortcut = "CTRL + ALT + K"' ~/.config/kishi/config.toml && pass "config: shortcut = CTRL + ALT + K" || fail "config shortcut"
keys -k Escape; sleep 0.4; "$BIN" hide; sleep 0.3
toggle; layer_up && pass "the new shortcut's action opens the popup" || fail "new shortcut doesn't open"
keys -M ctrl , -m ctrl; sleep 1; for _ in $(seq 120); do keys -k Down; done; keys -k Up -k Up; keys -k Return; sleep 0.3
wtype -M ctrl -k space -m ctrl; sleep 1
[ "$(kishi_binds)" = "4 Space" ] && pass "changed back: only CTRL+Space" || fail "binds: $(kishi_binds)"

# 3. Start at login off and on.
keys -k Down; keys -k Return; sleep 1.5; S1=$(systemctl --user is-enabled kishi 2>/dev/null)
keys -k Return; sleep 1.5; S2=$(systemctl --user is-enabled kishi 2>/dev/null)
echo "  is-enabled after toggles: $S1 → $S2"
[ "$S1" != "$S2" ] && pass "start at login follows the toggle ($S1 → $S2)" || fail "is-enabled didn't change"
[ "$S2" = enabled ] || { keys -k Return; sleep 1.5; }
echo "  now: $(systemctl --user is-enabled kishi)"

# 4. Custom endpoint through the form (OpenCode Go's model list is public; no key).
for _ in $(seq 120); do keys -k Down; done; keys -k Up -k Up -k Up; keys -k Return; sleep 0.2
keys "OpenCode test"; keys -k Return; sleep 0.2; shot settings-endpoint-name-filled
keys "https://opencode.ai/inference/go/v1"; keys -k Return; sleep 0.2; shot settings-endpoint-key
keys -k Return
for _ in $(seq 200); do grep -q "endpoint opencode-test" "$LOG" && break; sleep 0.1; done; sleep 0.3; grep -o "endpoint opencode-test.*" "$LOG" | sed "s/^/  log: /"; shot settings-endpoint-added
grep -q 'base_url = "https://opencode.ai/inference/go/v1"' ~/.config/kishi/config.toml && pass "custom provider saved to [[providers]]" || fail "not in config"
python3 -c "import json;d=json.load(open('$HOME/.cache/kishi/models.json'));print('  models for opencode-test:', sum(len(p['models']) for p in d if p['provider']=='opencode-test'))"
keys "OpenCode test"; sleep 0.3; keys -k Up; sleep 0.2; shot settings-custom-group
keys -k Return; sleep 0.3; shot settings-custom-menu; keys -k Down; keys -k Return; sleep 0.5
grep -q opencode-test ~/.config/kishi/config.toml && fail "custom provider not removed" || pass "custom provider removed"
keys -k Escape; sleep 0.3; keys -k Escape; sleep 0.4
"$BIN" hide; sleep 0.3

# 5. Delete the config → the next popup is the setup card.
cp ~/.config/kishi/config.toml /tmp/kishi-work/config.keep; rm ~/.config/kishi/config.toml
toggle; shot setup-card-daemon; keys -k Escape; sleep 0.4
cp /tmp/kishi-work/config.keep ~/.config/kishi/config.toml
"$BIN" quit; wait $DPID
echo; [ "$FAILED" = 0 ] && echo "ALL PASSED" || echo "SOME CHECKS FAILED"
