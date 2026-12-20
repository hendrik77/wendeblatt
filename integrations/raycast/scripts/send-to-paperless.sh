#!/usr/bin/env bash

# @raycast.schemaVersion 1
# @raycast.title Send to Paperless
# @raycast.mode compact
# @raycast.packageName Wendeblatt
# @raycast.icon 📨
# @raycast.argument1 { "type": "text", "placeholder": "Server name (default if empty)", "optional": true }
# @raycast.description Upload the active session to Paperless-ngx and wait for the result.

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

server="${1:-}"
if [ -n "$server" ]; then
  "$bin" send --server "$server"
else
  "$bin" send
fi
