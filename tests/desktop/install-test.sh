#!/usr/bin/env bash
# After ./install.sh, setup works with no terminal: the launcher entry opens the setup
# card; choosing the model and start at login there; the shortcut opens the popup from
# the installed binary; a custom endpoint can be added in settings. Hyprland config untouched.
source "$(dirname "$0")/lib.sh"
FAILED=0; pass() { echo "PASS  $*"; }; fail() { echo "FAIL  $*"; FAILED=1; }
sums() { (cd ~/.config/hypr && sha256sum $(find . -maxdepth 2 -type f \( -name '*.lua' -o -name '*.conf' \) | sort)); }
kishi_binds() { hyprctl binds -j | python3 -c 'import json,sys;[print(b["modmask"], b["key"]) for b in json.load(sys.stdin) if b.get("description")=="kishi"]'; }
BEFORE=$(sums)
INSTALLED=~/.local/bin/kishi

echo "== clean state"
"$ROOT/target/release/kishi" uninstall >/dev/null 2>&1; systemctl --user stop kishi 2>/dev/null
rm -f "$INSTALLED"; mv ~/.config/kishi/config.toml /tmp/kishi-work/config.pre-install 2>/dev/null
echo "  service: $(test -e ~/.config/systemd/user/kishi.service && echo yes || echo no), launcher: $(test -e ~/.local/share/applications/kishi.desktop && echo yes || echo no), binary: $(test -e $INSTALLED && echo yes || echo no), config: $(test -e ~/.config/kishi/config.toml && echo yes || echo no), bind: [$(kishi_binds)]"

echo "== ./install.sh"
(cd "$ROOT" && ./install.sh) 2>&1 | grep -vE "^\s+(Compiling|Finished)" | sed 's/^/  /'
[ -x "$INSTALLED" ] && pass "installed $INSTALLED" || fail "binary missing"
grep -q "^Exec=$INSTALLED toggle$" ~/.local/share/applications/kishi.desktop && pass "launcher entry: Exec=$INSTALLED toggle" || fail "launcher entry"

echo "== no terminal from here: the launcher entry"
test_window
KISHI_POINTER=500,120 gio launch ~/.local/share/applications/kishi.desktop
for _ in $(seq 60); do layer_up && break; sleep 0.1; done; sleep 0.5
layer_up && pass "the launcher entry opened a popup" || fail "nothing opened"
shot install-setup-card
DPID=$(pgrep -f "^$INSTALLED daemon" | head -1)
[ "$(readlink /proc/$DPID/exe)" = "$INSTALLED" ] && pass "daemon runs from the installed binary (pid $DPID)" || fail "daemon exe: $(readlink /proc/$DPID/exe)"
[ "$(kishi_binds)" = "4 Space" ] && pass "CTRL+Space bound at runtime" || fail "bind: $(kishi_binds)"
# The setup card: Shortcut / Model / Start at login. Choose the model.
keys -k Down; keys -k Return; sleep 1.5; keys "6.1-sol"; sleep 0.3; keys -k Return; sleep 0.4
shot install-setup-after-model
grep -q 'model = "chatgpt/gpt-6.1-sol"' ~/.config/kishi/config.toml && pass "model chosen in the setup card" || fail "no model saved"
keys -k Return; sleep 2
[ "$(systemctl --user is-enabled kishi 2>/dev/null)" = enabled ] && pass "start at login: systemctl --user is-enabled kishi → enabled" || fail "is-enabled: $(systemctl --user is-enabled kishi 2>&1)"
shot install-setup-done
keys -k Escape; sleep 0.4; shot install-normal-popup
keys -k Escape; sleep 0.5
layer_up && fail "popup still up" || pass "Esc closed the popup"

echo "== the shortcut opens the popup"
focus "$ADDR"; sleep 0.3
hyprctl eval "kishi_toggle()" >/dev/null; for _ in $(seq 40); do layer_up && break; sleep 0.05; done; sleep 0.4
layer_up && pass "CTRL+Space's action opens the popup (installed daemon)" || fail "shortcut action didn't open it"
shot install-shortcut-popup

echo "== a custom OpenAI-compatible endpoint, added in settings"
keys -M ctrl , -m ctrl; sleep 1.5; for _ in $(seq 120); do keys -k Down; done; keys -k Up -k Up -k Up; keys -k Return; sleep 0.2
keys "OpenCode test"; keys -k Return; sleep 0.2; keys "https://opencode.ai/inference/go/v1"; keys -k Return; sleep 0.2; keys -k Return
for _ in $(seq 150); do python3 -c "import json,sys;d=json.load(open('$HOME/.cache/kishi/models.json'));sys.exit(0 if any(p['provider']=='opencode-test' and p['models'] for p in d) else 1)" 2>/dev/null && break; sleep 0.1; done; sleep 0.4
shot install-custom-endpoint
grep -q 'base_url = "https://opencode.ai/inference/go/v1"' ~/.config/kishi/config.toml && pass "custom endpoint saved in [[providers]]" || fail "not saved"
python3 -c "import json;d=json.load(open('$HOME/.cache/kishi/models.json'));print('  its models:', sum(len(p['models']) for p in d if p['provider']=='opencode-test'))"
keys "OpenCode test"; sleep 0.3; keys -k Up; keys -k Return; sleep 0.3; keys -k Down; keys -k Return; sleep 0.5
grep -q opencode-test ~/.config/kishi/config.toml && fail "cleanup: custom endpoint still there" || echo "  (removed it again)"
keys -k Escape; sleep 0.3; keys -k Escape; sleep 0.4

echo "== after a reboot-like restart: the service starts kishi"
"$INSTALLED" quit; sleep 0.5; systemctl --user start kishi; sleep 1.5
[ "$(systemctl --user is-active kishi)" = active ] && pass "systemctl --user start kishi → active ($(systemctl --user show -p ExecStart kishi | grep -o 'path=[^ ;]*'))" || fail "service not active"

AFTER=$(sums)
[ "$BEFORE" = "$AFTER" ] && pass "Hyprland config files unchanged ($(echo "$AFTER" | wc -l) files)" || fail "Hyprland config changed"
echo; [ "$FAILED" = 0 ] && echo "ALL PASSED" || echo "SOME CHECKS FAILED"
