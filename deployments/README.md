# deployments/

Each file in this directory records one live deployment of `bounty_escrow`. The filename matches the
Stellar network name (e.g. `testnet.json`, `local.json`).

`local.json` is ignored by git (see `.gitignore`). All other files are committed so that
`smoke-testnet.sh` and `verify-deployment.sh` can locate the contract without extra configuration.

---

## Schema

```jsonc
{
  "network":     "testnet",                                  // Stellar network name passed to --network
  "contract_id": "CCEKBPYC…ZF4V",                           // Bech32m contract address returned by stellar contract deploy
  "wasm_hash":   "892d71d8…1855a",                          // SHA-256 hex of the deployed Wasm written by deploy scripts
  "commit":      "4646f97c…d706"                            // Git commit SHA (HEAD) the deployed Wasm was built from
}
```

### Field reference

| Field | Type | Producer | Consumers | Notes |
|---|---|---|---|---|
| `network` | string | `scripts/deploy-testnet.sh`, `scripts/deploy-mainnet.sh` | `scripts/smoke-testnet.sh` | Matches the `--network` flag accepted by the Stellar CLI. |
| `contract_id` | string (Bech32m) | `scripts/deploy-testnet.sh`, `scripts/deploy-mainnet.sh` | `scripts/smoke-testnet.sh`, `scripts/verify-deployment.sh`, `scripts/bindings.sh` | The deployed contract address. `smoke-testnet.sh` reads it with `python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["contract_id"])'`. |
| `wasm_hash` | string (64-char hex SHA-256) | `scripts/deploy-testnet.sh`, `scripts/deploy-mainnet.sh` | `scripts/verify-deployment.sh` | SHA-256 digest of the deployed Wasm artifact. Compared against on-chain Wasm bytes by `scripts/verify-deployment.sh`. |
| `commit` | string (hex SHA) | `scripts/deploy-testnet.sh`, `scripts/deploy-mainnet.sh` | `scripts/verify-deployment.sh` | Git `HEAD` commit SHA at deploy time, printed in verification output. |

---

## Producer: `scripts/deploy-testnet.sh`

Writes the deployment record with `network`, `contract_id`, `wasm_hash`, and `commit` on a successful deploy:

```bash
jq -n \
  --arg network "$NETWORK" \
  --arg contract_id "$ID" \
  --arg wasm_hash "$WASM_HASH" \
  --arg commit "$COMMIT" \
  '{network: $network, contract_id: $contract_id, wasm_hash: $wasm_hash, commit: $commit}' > "$RECORD"
```

The script refuses to overwrite an existing record unless `OVERWRITE_DEPLOYMENT=1` is set, to prevent
accidentally orphaning a live contract.

`DEPLOYMENT_FILE` overrides the default path (`deployments/<network>.json`).

## Consumer: `scripts/smoke-testnet.sh`

Reads `contract_id` to know which contract to invoke:

```bash
ID=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["contract_id"])' "$RECORD")
```

Respects the same `NETWORK` and `DEPLOYMENT_FILE` environment variables as the deploy script.

## Consumer: `scripts/verify-deployment.sh`

Fetches the on-chain Wasm bytes at `contract_id`, hashes them with the shared SHA-256 helper
(`scripts/lib-sha256.sh`), and compares the digest with `wasm_hash` in `deployments/<network>.json`.
Exits non-zero if `wasm_hash` is missing/invalid or does not match the on-chain contract.

---

## Adding a new network

1. Run `NETWORK=<name> ./scripts/deploy-testnet.sh` (or the equivalent mainnet script).
2. The script creates `deployments/<name>.json` automatically with `network`, `contract_id`, `wasm_hash`, and `commit`.
3. Verify with `bash scripts/verify-deployment.sh <name>`.
4. Commit the file if the network is shared (testnet, mainnet). Leave `local.json` untracked.
