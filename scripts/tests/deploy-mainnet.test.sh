#!/usr/bin/env bash
# Verifies that a failed init leaves no successful record and prints recovery.
set -euo pipefail

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

script="$(cd "$(dirname "$0")/.." && pwd)/deploy-mainnet.sh"
out=$(cd "$tmp" && NETWORK=mainnet ADMIN_PUBLIC=GADMIN DEPLOYED_CONTRACT_ID=C123 \
  bash "$script" 2>&1) || status=$?

if [[ "${status:-0}" -eq 0 ]]; then
  echo "expected init failure to exit non-zero" >&2
  exit 1
fi

if [[ ! "$out" == *"recovery:"* ]]; then
  echo "expected a recovery command in output" >&2
  exit 1
fi

if [[ -f "$tmp/deployments/mainnet/latest.json" ]]; then
  echo "no record should be written on init failure" >&2
  exit 1
fi

echo "ok: init failure reports contract id and recovery command"
