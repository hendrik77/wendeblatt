#!/usr/bin/env bash
# Contract test against a real Paperless-ngx (ADR 0013): starts paperless + redis with
# docker compose, creates a token, uploads a generated PDF and polls the task.
# Usage: scripts/contract-test.sh [paperless-version]   (default: 2.20.5 and 3.5.1, one after the other)
set -euo pipefail
cd "$(dirname "$0")/.."
export PAPERLESS_PORT="${PAPERLESS_PORT:-8010}"
run_one() {
export PAPERLESS_VERSION="$1"
compose=(docker compose -p wendeblatt-contract -f scripts/contract/compose.yml)
# shellcheck disable=SC2329  # invoked by the EXIT trap
cleanup() { "${compose[@]}" down -v >/dev/null 2>&1 || true; }
trap cleanup EXIT
"${compose[@]}" up -d
base="http://127.0.0.1:${PAPERLESS_PORT}"
token=""
for _ in $(seq 1 100); do
  out=$(curl -s -X POST "$base/api/token/" -d username=contract -d password=contract-test-only || true)
  case "$out" in *'"token"'*) token=$(printf '%s' "$out" | sed -E 's/.*"token":"([^"]+)".*/\1/'); break ;; esac
  sleep 5
done
[ -n "$token" ] || { echo "Paperless did not come up" >&2; "${compose[@]}" logs --tail 40 paperless >&2; exit 1; }
# The connection test falls back to /api/profile/ for accounts without UI permissions.
curl -fsS -H "Authorization: Token $token" -H "Accept: application/json; version=9" \
  "$base/api/profile/" >/dev/null || { echo "/api/profile/ is not readable" >&2; exit 1; }
export PAPERLESS_CONTRACT_URL="$base" PAPERLESS_CONTRACT_TOKEN="$token"
cargo test -p wendeblatt-paperless --test contract -- --ignored --nocapture
}

if [ $# -gt 0 ]; then
  versions=("$1")
else
  versions=(2.20.5 3.5.1)
fi
for v in "${versions[@]}"; do
  echo "== Paperless-ngx $v =="
  (run_one "$v")
done
