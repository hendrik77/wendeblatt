#!/usr/bin/env bash

# @raycast.schemaVersion 1
# @raycast.title Scan fronts
# @raycast.mode compact
# @raycast.packageName Wendeblatt
# @raycast.icon 📄
# @raycast.argument1 { "type": "text", "placeholder": "Profile slug", "optional": false }
# @raycast.description Pass 1 (front sides) of a scan profile. Notifies when the pass ends; flip the stack and run Scan backs.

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

profile="$1"
"$bin" scan start --profile "$profile" --detach >/dev/null
if "$bin" scan wait >/dev/null; then
  notify "Fronts done. Flip the stack, then run Scan backs."
  echo "Fronts done"
else
  code=$?
  notify "Scan of the fronts failed (exit $code). Run Status or Doctor."
  echo "Scan of the fronts failed (exit $code)" >&2
  exit "$code"
fi
