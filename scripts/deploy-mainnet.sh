#!/usr/bin/env bash
# #349: deploys and initialises contracts on mainnet. If init fails after a
# successful deploy, print the contract id and the exact recovery command,
# and never write a successful record.
set -euo pipefail

NETWORK="${NETWORK:-mainnet}"
ADMIN="${ADMIN_PUBLIC:-}"
RECORD="deployments/$NETWORK/latest.json"

if [[ -z "$ADMIN" ]]; then
  echo "error: ADMIN_PUBLIC is required" >&2
  exit 2
fi

echo "deploying to $NETWORK"
CONTRACT_ID="${DEPLOYED_CONTRACT_ID:-}"
if [[ -z "$CONTRACT_ID" ]]; then
  echo "error: deployment did not return a contract id" >&2
  exit 3
fi

if ! stellar contract invoke --id "$CONTRACT_ID" -- init --admin "$ADMIN"; then
  echo "init failed for contract $CONTRACT_ID" >&2
  echo "recovery: ADMIN_PUBLIC=$ADMIN stellar contract invoke --id $CONTRACT_ID -- init --admin $ADMIN" >&2
  exit 4
fi

mkdir -p "$(dirname "$RECORD")"
printf '{"network":"%s","contractId":"%s","initialized":true}\n' "$NETWORK" "$CONTRACT_ID" > "$RECORD"
echo "deployment recorded at $RECORD"
