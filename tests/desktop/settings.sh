#!/usr/bin/env bash
# Screenshots of settings: list, filter, effort, add key (masked), add-endpoint steps,
# shortcut recorder, and the first-run setup card. Uses the real registry (no model calls;
# model lists are fetched as settings opens).
source "$(dirname "$0")/lib.sh"
test_window
LOG=/tmp/kishi-work/settings.log; : >"$LOG"
start() { KISHI_POINTER=500,120 KISHI_DEBUG=1 "$DEV" dev "let task = args[2];" 2>>"$LOG" & DEV_PID=$!; for _ in $(seq 40); do layer_up && break; sleep 0.1; done; sleep 0.4; }
down() { for _ in $(seq "$1"); do keys -k Down; done; }
up() { for _ in $(seq "$1"); do keys -k Up; done; }
start
keys -M ctrl , -m ctrl; sleep 2.5; shot settings-list
keys "sol"; sleep 0.3; shot settings-filtered
keys -k BackSpace -k BackSpace -k BackSpace; sleep 0.3
keys -k Right; sleep 0.3; shot settings-effort
keys -k Left; sleep 0.2
keys "anthropic"; sleep 0.3; keys -k Return; sleep 0.3; keys "sk-ant-not-a-real-key"; sleep 0.2; shot settings-add-key-masked
keys -k Escape; sleep 0.3
down 120; up 3; sleep 0.2; shot settings-bottom-lines
keys -k Return; sleep 0.2; keys "Groq"; shot settings-endpoint-name
keys -k Return; sleep 0.2; shot settings-endpoint-url
keys -k Escape; sleep 0.3
down 120; up 2; keys -k Return; sleep 0.3; shot settings-shortcut-recorder
keys -k Escape; sleep 0.3
keys -k Escape; sleep 0.3; keys -k Escape; sleep 0.6; wait $DEV_PID 2>/dev/null
# First run: no model configured → the setup card.
mv ~/.config/kishi/config.toml /tmp/kishi-work/config.moved
start; shot setup-card
keys -k Escape; sleep 0.6; wait $DEV_PID 2>/dev/null
mv /tmp/kishi-work/config.moved ~/.config/kishi/config.toml
grep -vE "delta|first frame" "$LOG" | tail -5
