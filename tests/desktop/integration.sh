#!/usr/bin/env bash
# M3 desktop integration on the live session: runtime bind + blur, reload survival,
# start at login, uninstall, and the user's Hyprland config left untouched.
source "$(dirname "$0")/lib.sh"
FAILED=0; pass() { echo "PASS  $*"; }; fail() { echo "FAIL  $*"; FAILED=1; }
sums() { (cd ~/.config/hypr && sha256sum $(find . -maxdepth 2 -type f \( -name '*.lua' -o -name '*.conf' \) | sort)); }
kishi_binds() { hyprctl binds -j | python3 -c 'import json,sys;[print(b["modmask"], b["key"], b["description"]) for b in json.load(sys.stdin) if b.get("description")=="kishi"]'; }
BEFORE=$(sums)
"$DEV" quit 2>/dev/null; systemctl --user stop kishi 2>/dev/null; sleep 0.5

KISHI_DEBUG=1 "$BIN" daemon 2>/tmp/kishi-work/integration-daemon.log & DPID=$!
for _ in $(seq 50); do [ -n "$(kishi_binds)" ] && break; sleep 0.1; done
echo "kishi binds: $(kishi_binds)"
[ "$(kishi_binds)" = "4 Space kishi" ] && pass "hyprctl binds -j shows CTRL+Space → kishi" || fail "bind missing"

test_window
press() { hyprctl eval "kishi_toggle()" >/dev/null; }  # the function the CTRL+Space bind calls
press; sleep 0.6
layer_up && pass "the bound action (kishi_toggle) opens the popup" || fail "the bound action didn't open it"
sleep 0.3; shot integration-blur
press; sleep 0.5
layer_up && fail "toggling again didn't close" || pass "the bound action again closes the popup"

hyprctl reload >/dev/null; sleep 1.5
echo "after reload: $(kishi_binds)"
[ "$(kishi_binds)" = "4 Space kishi" ] && pass "the bind came back after hyprctl reload" || fail "bind gone after reload"
grep -q "config reloaded; re-applying" /tmp/kishi-work/integration-daemon.log && pass "daemon log: re-applied on configreloaded" || fail "no re-apply log"
focus "$ADDR"; sleep 0.4
press; sleep 0.6
layer_up && pass "the bound action works after the reload" || fail "bound action dead after reload"
sleep 0.3; shot integration-blur-after-reload
keys -k Escape; sleep 0.4

"$DEV" quit; wait $DPID 2>/dev/null
"$DEV" autostart on && [ "$(systemctl --user is-enabled kishi)" = enabled ] && pass "kishi autostart on → is-enabled: enabled" || fail "enable"
cat ~/.config/systemd/user/kishi.service | sed 's/^/    /'
"$DEV" autostart off && [ "$(systemctl --user is-enabled kishi)" = disabled ] && pass "kishi autostart off → is-enabled: disabled" || fail "disable"
"$DEV" autostart on >/dev/null
systemctl --user start kishi; sleep 1.5
[ "$(systemctl --user is-active kishi)" = active ] && pass "systemctl --user start kishi runs the daemon" || fail "service not active"
[ "$(kishi_binds)" = "4 Space kishi" ] && pass "the service's daemon applied the bind" || fail "service: no bind"

"$DEV" uninstall | sed 's/^/    /'; sleep 0.5
[ -z "$(kishi_binds)" ] && pass "uninstall: no bind" || fail "uninstall left a bind"
[ ! -e ~/.config/systemd/user/kishi.service ] && pass "uninstall: no service file" || fail "service file left"
[ ! -e ~/.local/share/applications/kishi.desktop ] && pass "uninstall: no launcher entry" || fail "launcher entry left"
[ "$(systemctl --user is-active kishi)" != active ] && pass "uninstall: daemon stopped" || fail "daemon still running"

AFTER=$(sums)
[ "$BEFORE" = "$AFTER" ] && pass "Hyprland config files unchanged ($(echo "$AFTER" | wc -l) files, same sha256)" || fail "Hyprland config changed!"
echo; [ "$FAILED" = 0 ] && echo "ALL PASSED" || echo "SOME CHECKS FAILED"
