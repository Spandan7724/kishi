#!/usr/bin/env bash
# M5 live: project detection in Zed, a terminal, Neovim, a browser (recent) and a fresh
# daemon in a non-code app (none). Shows the daemon's debug lines.
source "$(dirname "$0")/lib.sh"
# A copy outside this repository, with its own .git, so detection finds it and not kishi.
P=/tmp/kishi-work/projects/todo-cli
rm -rf "$P"; mkdir -p "$(dirname "$P")"; cp -r "$ROOT/tests/eval/projects/todo-cli" "$P"; git -C "$P" init -q
PRIMARY_SAVED=$(mktemp); wl-paste --primary --no-newline >"$PRIMARY_SAVED" 2>/dev/null
LOG=/tmp/kishi-work/project-live.log; : >"$LOG"
addr_of_class() { hyprctl clients -j | python3 -c "import json,sys;[print(c['address']) for c in json.load(sys.stdin) if c['class']=='$1' and '$2' in c['title']]" | head -1; }
close_win() { hyprctl eval "hl.dispatch(hl.dsp.window.close({ window = \"address:$1\" }))" >/dev/null; }
show_in() { # ADDR SELECTION
  focus "$1"; sleep 0.5
  [ "$(active)" = "$1" ] || { echo "  couldn't focus $1"; return; }
  wl-copy --primary "$2" >/dev/null 2>&1; sleep 0.2
  "$BIN" show; sleep 0.8; "$BIN" hide; sleep 0.3
  grep "project:" "$LOG" | tail -1 | sed 's/^/  /'
}
"$BIN" quit 2>/dev/null; systemctl --user stop kishi 2>/dev/null; sleep 0.3
KISHI_DEBUG=1 "$BIN" daemon 2>>"$LOG" & DPID=$!; sleep 1.2

echo "== Zed window on the project"
(cd ~ && zeditor "$P" "$P/src/main.rs" >/dev/null 2>&1 &)
for _ in $(seq 60); do Z=$(addr_of_class dev.zed.Zed todo-cli); [ -n "$Z" ] && break; sleep 0.25; done
echo "  window: $(title_of "$Z")"; sleep 1.5
show_in "$Z" "let task = args[2];"

echo "== ghostty in the repository"
(cd ~ && exec ghostty --class=kishi.termtest --working-directory="$P" >/dev/null 2>&1) & G1=$!
for _ in $(seq 50); do T=$(addr_of_class kishi.termtest ""); [ -n "$T" ] && break; sleep 0.2; done; sleep 1
show_in "$T" "error[E0507]: cannot move out of index of Vec<String>"
kill $G1 2>/dev/null; sleep 0.5

echo "== Neovim in a terminal"
(cd ~ && exec ghostty --class=kishi.nvimtest --working-directory="$P" -e nvim src/main.rs >/dev/null 2>&1) & G2=$!
for _ in $(seq 50); do N=$(addr_of_class kishi.nvimtest ""); [ -n "$N" ] && break; sleep 0.2; done; sleep 1.5
echo "  window: $(title_of "$N")"
show_in "$N" "            let task = args[2];"
kill $G2 2>/dev/null; sleep 0.5

echo "== a browser shortly after"
test_window
show_in "$ADDR" "Ownership is the set of rules Rust uses to manage memory."

echo "== a fresh daemon in a non-code app"
"$BIN" quit; wait $DPID; KISHI_DEBUG=1 "$BIN" daemon 2>>"$LOG" & DPID=$!; sleep 1.2
show_in "$ADDR" "Ownership is the set of rules Rust uses to manage memory."
"$BIN" quit; wait $DPID
[ -n "$Z" ] && close_win "$Z"; sleep 0.5
wl-copy --primary <"$PRIMARY_SAVED" >/dev/null 2>&1; rm -f "$PRIMARY_SAVED"
