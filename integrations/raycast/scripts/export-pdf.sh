#!/usr/bin/env bash

# @raycast.schemaVersion 1
# @raycast.title Export PDF
# @raycast.mode compact
# @raycast.packageName Wendeblatt
# @raycast.icon 💾
# @raycast.description Write the merged PDF of the active session to ~/Downloads.

set -euo pipefail

# Fixed locations only: no PATH lookup, no eval (spec FR-7, CR-30).
bin=""
for candidate in /opt/homebrew/bin/wendeblatt /usr/local/bin/wendeblatt "$HOME/.cargo/bin/wendeblatt"; do
  if [ -x "$candidate" ]; then
    bin="$candidate"
    break
  fi
done
if [ -z "$bin" ]; then
  echo "wendeblatt not found in /opt/homebrew/bin, /usr/local/bin or ~/.cargo/bin" >&2
  exit 127
fi

notify() {
  osascript -e 'on run argv' -e 'display notification (item 1 of argv) with title "Wendeblatt"' -e end -- "$1" >/dev/null 2>&1 || true
}

out="$HOME/Downloads/wendeblatt-$(date +%Y%m%d-%H%M%S).pdf"
"$bin" export --output "$out" >/dev/null
echo "Saved $out"
