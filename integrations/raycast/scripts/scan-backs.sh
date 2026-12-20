#!/usr/bin/env bash

# @raycast.schemaVersion 1
# @raycast.title Scan backs
# @raycast.mode compact
# @raycast.packageName Wendeblatt
# @raycast.icon 🔄
# @raycast.description Pass 2 (back sides) of the active session; the pages are merged in order.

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

"$bin" scan pass2 --detach >/dev/null
if "$bin" scan wait >/dev/null; then
  notify "Backs done. Run Export PDF or Send to Paperless."
  echo "Backs done"
else
  code=$?
  notify "Scan of the backs failed (exit $code). Run Status or Doctor."
  echo "Scan of the backs failed (exit $code)" >&2
  exit "$code"
fi
