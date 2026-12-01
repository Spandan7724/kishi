#!/usr/bin/env bash
# Build kishi, install it to ~/.local/bin and add it to the app launcher.
# Everything else (start at login, the shortcut, blur, providers) is set up from kishi's
# own popup: open "kishi" from your app launcher after this.
set -euo pipefail
cd "$(dirname "$0")"

cargo build --release

BIN="$HOME/.local/bin/kishi"
# Stop a running kishi so the new binary takes over.
if [ -x "$BIN" ]; then "$BIN" quit 2>/dev/null || true; fi
install -Dm755 target/release/kishi "$BIN"

APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$APPS"
cat > "$APPS/kishi.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=kishi
Comment=Ask about selected text
Exec=$BIN toggle
Terminal=false
NoDisplay=false
Categories=Development;Education;
EOF

# If start at login was already on, restart the service with the new binary.
if systemctl --user is-enabled kishi.service >/dev/null 2>&1; then
  systemctl --user restart kishi.service
fi

echo "Installed $BIN"
echo "Open kishi from your app launcher to finish setup."
