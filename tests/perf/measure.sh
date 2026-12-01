#!/usr/bin/env bash
# kishi performance numbers: keybind → first frame, Enter → request sent, idle CPU over
# 30 s, memory idle and while answering, binary size. No model calls.
source "$(dirname "$0")/../desktop/lib.sh"
LOG=/tmp/kishi-work/perf.log; : >"$LOG"
CFG=~/.config/kishi/config.toml; cp "$CFG" /tmp/kishi-work/config.perf-backup
"$DEV" quit 2>/dev/null; systemctl --user stop kishi 2>/dev/null; sleep 0.3
echo "binary: $(stat -c %s "$BIN" | awk '{printf "%.1f MB", $1/1048576}') ($BIN, stripped release)"
KISHI_POINTER=500,150 KISHI_DEBUG=1 "$BIN" daemon 2>>"$LOG" & DPID=$!; sleep 2
rss() { awk '/VmRSS/{printf "%.1f MB", $2/1024}' /proc/$DPID/status; }
anon() { awk '/RssAnon/{printf "%.1f MB", $2/1024}' /proc/$DPID/status; }
ticks() { awk '{print $14+$15}' /proc/$DPID/stat; }
test_window
echo "idle after start: RSS $(rss) (own memory RssAnon $(anon))"
for i in 1 2 3 4 5; do
  T0=$(date +%s%N); hyprctl eval "kishi_toggle()" >/dev/null; for _ in $(seq 100); do layer_up && break; sleep 0.005; done; T1=$(date +%s%N)
  echo "  open $i: kishi_toggle() → surface mapped $(( (T1-T0)/1000000 )) ms; $(grep -o 'first frame .*' "$LOG" | tail -1)"
  "$DEV" hide; sleep 0.4
done
# Enter → request sent, against a local endpoint that refuses (no model call).
printf 'model = "perf-local/x"\n\n[[providers]]\nid = "perf-local"\nname = "Perf"\nbase_url = "http://127.0.0.1:9/v1"\n' > "$CFG"
for i in 1 2 3; do
  "$DEV" show; for _ in $(seq 40); do layer_up && break; sleep 0.05; done; sleep 0.3
  keys -k Return; sleep 0.8; "$DEV" hide; sleep 0.3
done
grep -E "ask sent|POST " "$LOG" | sed 's/^/    /'
grep -E "ask sent|POST " "$LOG" | python3 -c '
import re,sys
t=None
for l in sys.stdin:
    s=float(re.search(r"\[([0-9.]+)\]",l).group(1))
    if "ask sent" in l: t=s
    elif t is not None: print("  Enter → request sent: %.2f ms" % (((s-t)%60)*1000)); t=None'
cp /tmp/kishi-work/config.perf-backup "$CFG"
# Memory while a long answer streams (scripted), then idle CPU for 30 s.
"$DEV" quit; wait $DPID
KISHI_SCRIPT=$ROOT/tests/fixtures/long-slow.json KISHI_POINTER=500,150 "$BIN" daemon 2>/dev/null & DPID=$!; sleep 2
"$DEV" show; for _ in $(seq 40); do layer_up && break; sleep 0.05; done; sleep 0.3; keys -k Return; sleep 4
echo "while answering (popup open, streaming): RSS $(rss) (RssAnon $(anon))"
"$DEV" hide; sleep 1
echo "idle after a popup: RSS $(rss) (RssAnon $(anon))"
A=$(ticks); sleep 30; B=$(ticks)
echo "idle CPU over 30 s: $((B-A)) ticks ($(awk -v t=$((B-A)) -v hz=$(getconf CLK_TCK) 'BEGIN{printf "%.2f", t/hz/30*100}')% of one core); threads: $(ls /proc/$DPID/task | wc -l)"
"$DEV" quit; wait $DPID
