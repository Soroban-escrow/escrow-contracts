# Production parameters and their rationale

Every bound or default used by `scripts/deploy-testnet.sh`, `scripts/deploy-mainnet.sh`,
and the constants compiled into `bounty_escrow`, with the reasoning behind each value and
whether it is enforced at compile time, at `init`/admin-call time, or is just a deploy
script default that can be overridden. See [#72](https://github.com/Soroban-escrow/escrow-contracts/issues/72).

## Deploy script parameters (env-overridable)

These are `init` arguments. `deploy-testnet.sh` prints the effective values before
sending the deploy transaction; see [README.md "Deploying your own"](../README.md#deploying-your-own)
for how to override them.

| Variable | Default | Why this value |
|---|---|---|
| `FEE_BPS` | `300` (3%) | Covers relayer/infra costs without materially shrinking small bounties; well under the `MAX_FEE_BPS` ceiling below so there is headroom to adjust without a contract change. Checked at `init` and `set_fee` against `MAX_FEE_BPS`; not a compile-time bound. |
| `GRACE_SECS` | `259200` (3 days) | Gives a winner whose payout failed to transfer (no trustline) or a maintainer who just missed the deadline a few days to react before `refund` becomes callable. Long enough to survive a weekend, short enough that funds are not locked for long after a bounty goes stale. Snapshotted into each bounty at funding time (#163), so changing it later never affects bounties already open. |
| `MIN_DURATION_SECS` | `86400` (1 day) | A bounty open for less than a day gives contributors no realistic chance to see and act on it. Must be at least 1: `init` and `set_durations` reject zero (#75). Checked at `fund_bounty` and `extend_deadline` against the live `Config`, not snapshotted. |
| `MAX_DURATION_SECS` | `7776000` (90 days) | Bounds how long funds can sit escrowed before either release, dispute, or refund; also bounds the TTL math below (see "90 days" in the TTL comment). Checked the same way as `MIN_DURATION_SECS`. |
| `TOKEN_MIN` | `10000000` (1 USDC / 1 XLM at 7 decimals) | Below this, the platform fee and transfer overhead stop being worth the operational cost of tracking a bounty. Checked at `fund_bounty`/`top_up` against the token's `TokenLimits`. |
| `TOKEN_MAX` | `5000000000` (500 USDC / 500 XLM at 7 decimals) | Caps single-bounty exposure to one token allowlist entry while `set_token` is still a manual, low-frequency admin action; raise it per-token via `set_token` as trust in the deployment grows. |

## Compile-time constants (`fees.rs`, `storage.rs`, `lib.rs`)

These are not deploy-time inputs. Changing them requires a new Wasm build (and, for the
ones with a `const _: () = assert!(...)`, the build fails outright if the new value
violates the invariant it protects).

| Constant | Value | Why | Compile-time assert? |
|---|---|---|---|
| `fees::MAX_FEE_BPS` | `1_000` (10%) | Ceiling admins cannot exceed via `set_fee`/`set_token`, so a compromised or careless admin key cannot set an extortionate fee. | No — enforced at call time (`InvalidFee`) in `init`, `set_fee`, `set_token`, `quote_fee`. |
| `fees::MAX_FEE_STEP_BPS` | `100` (1 percentage point) | Largest fee move accepted by one `set_fee` call (#76), so a large change takes several admin calls and gives maintainers warning before new bounties reach the 10% ceiling. | No — enforced at call time (`InvalidFee`) in `set_fee`. |
| `storage::DAY_LEDGERS` | `17_280` | Stellar ledgers close roughly every 5 seconds; `86_400 / 5`. Converts the duration parameters above into ledger counts for TTL extension. | No — a fixed conversion factor, not a safety bound. |
| `storage::TTL_THRESHOLD` | `30 * DAY_LEDGERS` (30 days) | Persistent entries are refreshed once fewer than this many ledgers remain, well before the worst case below. | No. |
| `storage::TTL_EXTEND_TO` | `120 * DAY_LEDGERS` (120 days) | Must outlive `MAX_DURATION_SECS` (90 days) plus `GRACE_SECS` (3 days) by a safety margin, or a bounty's storage entry could expire while it is still legitimately open. | **Yes** — `TTL_EXTEND_TO - TTL_THRESHOLD >= 90 * DAY_LEDGERS` fails the build if the margin between the refresh threshold and the extended TTL ever drops below the worst-case bounty lifetime. |
| (same) | | Testnet's maximum persistent-entry TTL is 3,110,400 ledgers (180 days); exceeding it makes every `extend_ttl` call revert. | **Yes** — `TTL_EXTEND_TO <= 3_110_400` fails the build if `TTL_EXTEND_TO` is ever raised past the network ceiling. |
| `storage::MAX_BOUNTIES_LIMIT` | `256` | Caps the page size of `get_bounties` so one call cannot be made to exceed the host's CPU/memory budget for a single invocation. | No. |
| `lib::MAX_TOP_UPS` | `10` | Bounds the storage and event volume a single bounty can accumulate via repeated top-ups. | No. |
| `lib::MAX_WINNERS` | `5` | Bounds the loop size (and therefore CPU budget) of `release_split`, `quote_release_split`, and dispute-adjacent split math. | No. |
| `lib::MAX_BUMP_LIMIT` | `50` | Caps how many bounty ids the permissionless `bump` keeper call can process per invocation, bounding its worst-case CPU cost. | No — enforced at call time (`BatchTooLarge`). |
| `lib::MAX_RELAYERS` | `5` | Caps the relayer set, `Config.relayer` included (#69): enough for a rotation overlap and a few parallel relayers, while keeping the per-release membership check cheap. | No — enforced at call time (`TooManyRelayers`). |
| `lib::MAX_RELEASE_BATCH` | `20` | Caps how many bounties one `release_many` call can pay out (#74), bounding relayer batch CPU cost while still cutting transaction fees during busy periods. | No — enforced at call time (`InvalidBatch`). |
| `storage::DEFAULT_DISPUTE_TIMEOUT_SECS` | `14 * 86_400` (14 days) | Default window before an unresolved dispute can be returned to `Open` via `expire_dispute`, used until an admin calls `set_dispute_timeout`. Long enough for an arbiter to investigate, short enough that a disappeared arbiter cannot freeze a bounty forever. | No. |

## Where these live in code

- Deploy defaults: `scripts/deploy-testnet.sh` (also documented in `README.md`).
- `MAX_FEE_BPS`, `MAX_FEE_STEP_BPS`, `BPS_DENOMINATOR`: `contracts/bounty_escrow/src/fees.rs`.
- TTL and bump-batch constants: `contracts/bounty_escrow/src/storage.rs`.
- `MAX_TOP_UPS`, `MAX_WINNERS`, `MAX_BUMP_LIMIT`: `contracts/bounty_escrow/src/lib.rs`.
- `DEFAULT_DISPUTE_TIMEOUT_SECS`: `contracts/bounty_escrow/src/storage.rs`.
