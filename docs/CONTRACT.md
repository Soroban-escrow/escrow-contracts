# bounty_escrow contract

Soroban escrow for GitHub issue bounties. soroban-sdk 29.0.1, target `wasm32v1-none`.

## Lifecycle
`Open -> Released | Refunded | Cancelled | Disputed -> Resolved`, plus `Disputed -> Open` when a dispute expires. `Open` bounties can be extended (`extend_deadline`) and topped up (`top_up`). `Cancelled` is reached only through `cancel_bounty`, co-signed by the maintainer and the arbiter, before the deadline; it is a full, fee-free refund distinct from the timeout-driven `refund`. One active bounty per `(repo_id, issue)`.

## Lifecycle sequence diagrams

These render on GitHub. `Escrow` is this contract, `Token SAC` is the token contract, and every token movement is a call from the escrow to the token contract. `try_transfer` failures defer a payout instead of reverting the transaction.

### Fund

```mermaid
sequenceDiagram
    autonumber
    actor M as Maintainer
    participant E as Escrow contract
    participant T as Token SAC
    M->>E: fund_bounty(params: FundBountyParams)
    Note over E: M signs, not paused, token allowlisted<br/>min ≤ amount ≤ max, deadline in window<br/>no active bounty on this issue
    Note over E: snapshot fee_bps and grace_secs, state = Open<br/>funded += amount, held += amount
    E->>T: transfer(from = Maintainer, to = Escrow, amount)
    T-->>E: transfer succeeds
    E-->>M: bounty id and Funded event
```

### Release — maintainer and relayer callers

```mermaid
sequenceDiagram
    autonumber
    actor M as Maintainer
    actor R as Relayer
    participant E as Escrow contract
    participant T as Token SAC
    actor W as Winner
    participant TR as Treasury
    alt Maintainer calls release
        M->>E: release(caller = M, id, winner, pr_number)
    else Relayer calls release, only if the bounty set relayer_allowed
        R->>E: release(caller = R, id, winner, pr_number)
        Note over E: caller must be a listed relayer (config relayer or one added with add_relayer)<br/>charge_relayer(token, amount) against the fixed-window per-token cap
    end
    Note over E: caller signs, status must be Open<br/>winner is neither the maintainer nor the contract<br/>fee = floor(amount × fee_bps ÷ 10_000), net = amount − fee<br/>state = Released
    E->>T: try_transfer(from = Escrow, to = Winner, net)
    alt transfer succeeds
        T-->>W: credit net, released_net += net
    else transfer fails, for example no trustline
        T--xE: failure
        Note over E,W: store claim and defer net<br/>winner collects later with claim(W, id)
    end
    Note over E: fee accrues in accrued_fees; withdraw_fees pays Treasury later
    Note over E: emit Released with the deferred flag
```

### Refund

```mermaid
sequenceDiagram
    autonumber
    actor M as Maintainer
    participant E as Escrow contract
    participant T as Token SAC
    M->>E: refund(M, id)
    Note over E: M signs and must be the bounty maintainer<br/>status must be Open<br/>now ≥ deadline + grace, with grace snapshotted at funding<br/>allowed while paused, state = Refunded
    E->>T: transfer(from = Escrow, to = Maintainer, full amount)
    T-->>M: credit full amount, no fee
    Note over E: refunded += amount, held -= amount
```

### Dispute and resolve

```mermaid
sequenceDiagram
    autonumber
    actor M as Maintainer
    actor A as Arbiter
    participant E as Escrow contract
    participant T as Token SAC
    actor W as Winner
    participant TR as Treasury
    M->>E: open_dispute(caller, id), or A opens it
    Note over E: caller is maintainer or arbiter, status Open → Disputed<br/>once per bounty, release and refund are frozen
    A->>E: resolve(A, id, winner, winner_bps)
    Note over E: A signs and must equal config arbiter, status Disputed<br/>winner_bps ≤ 10_000, winner required when bps > 0<br/>winner is not maintainer, contract, arbiter or treasury<br/>portion = floor(amount × winner_bps ÷ 10_000)<br/>fee = floor(portion × fee_bps ÷ 10_000)<br/>maintainer gets amount − portion, state = Resolved
    opt winner_bps > 0 and winner_net > 0
        E->>T: try_transfer(from = Escrow, to = Winner, winner_net)
        alt transfer succeeds
            T-->>W: credit winner_net
        else transfer fails
            Note over E,W: defer winner_net to claim
        end
    end
    Note over E: fee accrues in accrued_fees; withdraw_fees pays Treasury later
    opt maintainer amount > 0
        E->>T: transfer(from = Escrow, to = Maintainer, amount − portion)
        T-->>M: credit remainder
    end
    Note over E,A: resolve_with_evidence also emits the evidence event
```

`release_split` follows the release flow but transfers one share to each of up to five winners in a single transaction, with all rounding dust assigned to the first winner (see "Fee math").

### ABI change: grouped input structs (#114)

`init` and `fund_bounty` now take a **single** `#[contracttype]` argument, instead of the previous positional arguments. This is an ABI-breaking change for newly built Wasm: callers must update their contract bindings and invocation arguments before deploying or upgrading. The serialized persistent `Config` and `Bounty` layouts, function names, authorization rules, return types, and emitted events are unchanged.

| Entry point | Argument | Struct fields |
|---|---|---|
| `init` | `params: InitParams` | `admin: Address`, `relayer: Address`, `arbiter: Address`, `treasury: Address`, `fee_bps: u32`, `grace_secs: u64`, `min_duration_secs: u64`, `max_duration_secs: u64` |
| `fund_bounty` | `params: FundBountyParams` | `maintainer: Address`, `repo_id: u64`, `issue: u64`, `token: Address`, `amount: i128`, `deadline: u64`, `relayer_allowed: bool` |

Rust clients must now pass references to `InitParams` and `FundBountyParams`. Stellar CLI callers pass the JSON object using `--params '<json object>'` after `init` or `fund_bounty`. In CLI JSON, encode every `u64` and `i128` as a decimal **string** (not a JSON number); booleans remain JSON booleans. The generated TypeScript bindings use `bigint` for these wide integers. These examples pass the same values:

```bash
stellar contract invoke --id "$ID" --source "$MAINTAINER" --network testnet -- fund_bounty \
    --params "{\"maintainer\":\"$MAINTAINER_ADDR\",\"repo_id\":\"1\",\"issue\":\"42\",\"token\":\"$TOKEN_ID\",\"amount\":\"10000000\",\"deadline\":\"1800000000\",\"relayer_allowed\":true}"
```

```ts
const params: FundBountyParams = {
    maintainer: maintainerAddress,
    repo_id: 1n,
    issue: 42n,
    token: tokenAddress,
    amount: 10_000_000n,
    deadline: 1_800_000_000n,
    relayer_allowed: true,
};

const tx = await client.fund_bounty({ params });
await tx.signAndSend();
```

`FundBountyParams` itself has no `Option` fields. In generated TypeScript bindings, a Soroban `Option<T>` is typed as `T | undefined`: supply the value for `Some(value)` or `undefined` for `None`. In CLI JSON, use the value for `Some(value)` or `null` for `None`.

To regenerate the TypeScript contract client from the rebuilt Wasm, run `OUTPUT_DIR=/path/to/escrow-app/packages/contract-client ./scripts/bindings.sh`. This script rebuilds the Wasm and overwrites the target client with Stellar-generated bindings; the generated client lives in the downstream escrow-app repository and must be regenerated and deployed together with this breaking contract release. Neither old positional TypeScript calls nor old CLI flags are compatible with the new Wasm ABI.

## Entry points

### Signature authorisation

Each signature covers the complete invocation: the entry point and every
argument shown below. A signature cannot be reused to change the bounty id,
recipient, token, amount, or administrative target.

| Entry point | Required signer(s) | Arguments authorised |
|---|---|---|
| `fund_bounty` | maintainer | maintainer, repo id, issue, token, amount, deadline, relayer flag |
| `release` / `release_split` / `release_many` | caller | caller, bounty id, winner or winner shares; each leg of a batch is authorised for its own bounty |
| `refund`, `extend_deadline`, `top_up` | maintainer | maintainer, bounty id, and the requested refund, deadline, or amount change |
| `open_dispute` | caller | caller and bounty id; caller must be the maintainer or arbiter |
| `resolve` / `resolve_with_evidence` | arbiter | arbiter, bounty id, winner, split, and evidence hash where supplied |
| `claim` | winner | winner and bounty id |
| `set_admin` | current admin and incoming admin | both addresses; the incoming admin must explicitly accept the change |
| all other `set_*`, pause, unpause, and upgrade calls | admin | admin plus the complete configuration or upgrade arguments |

Read-only methods require no signature. `set_admin` is deliberately the only
two-signer administrative call: both the current and incoming administrator
must authorise the exact handoff.
| Function | Auth | Notes / errors |
|---|---|---|
| `init(params: InitParams)` | admin | once (`AlreadyInitialized`); `fee_bps <= 1000` (`InvalidFee`); `min > 0` and `min <= max` (`InvalidDeadline`) |
| `fund_bounty(params: FundBountyParams) -> id` | maintainer | `Paused`, `TokenNotAllowed`, `AmountTooSmall/Large`, `InvalidDeadline`, `IssueAlreadyFunded`. Snapshots per-token fee override if set, else global `fee_bps`. Snapshots `grace_secs` from the policy at funding time (see #163). |
| `release(caller, id, winner, pr_number)` | maintainer, or relayer if `relayer_allowed` | `InvalidStatus`, `Unauthorized`, `RelayerNotAllowed`, `SelfPayout` (winner is the maintainer or the contract itself). Allowed after deadline until refunded. Pays `amount - fee` to winner; `fee` is added to that token's accrued-fee pool, not sent to treasury directly. `withdraw_fees` later pays the whole pool to `cfg.treasury` as read at withdrawal time, not the treasury in effect when any individual bounty was released — a `set_treasury` rotation before `withdraw_fees` is called redirects fees already accrued from bounties released under the old treasury (#85). If the winner's transfer fails (for example, no trustline), the release still succeeds and the net becomes a claim (`deferred = true`). `pr_number` is recorded as-is on the `released` event (#70) so a payout can be correlated on-chain with the merged pull request; it is not validated against GitHub. |
| `release_split(caller, id, winners)` | same as `release` | 1–5 unique winners whose shares total 10,000 bps. The fee is charged once; integer dust goes to the first winner. |
| `release_many(caller, releases)` | same as `release`, per bounty | 1 to 20 `ReleaseBatchItem { bounty_id, winner, pr_number }` entries (#74). Each leg follows the `release` rules and emits `released`. Atomic: any failing leg reverts the whole batch, including earlier transfers and fee accrual. Empty or oversized lists return `InvalidBatch`. |
| `disable_relayer(maintainer, id)` | maintainer | One-way (#73): once `relayer_allowed` is turned off for a bounty there is no `enable_relayer` to turn it back on. `Unauthorized` if caller is not the maintainer; `RelayerAlreadyDisabled` if already off. A later relayer `release`/`release_split` on this bounty then fails with `RelayerNotAllowed`. Emits `relayer_disabled`. |
| `cancel_bounty(maintainer, arbiter, id) -> RefundSettlement` | maintainer and arbiter, both required (#71) | Open only (`InvalidStatus`); only strictly before `deadline` (`CancelWindowClosed`); `Unauthorized` if either address does not match the bounty's maintainer or the configured arbiter. Full refund to the maintainer, no fee; clears the active `(repo_id, issue)` lock exactly like `refund`. A maintainer transfer that fails is deferred to `claim_maintainer`. Emits `cancelled`. |
| `refund(maintainer, id)` | maintainer | only at/after `deadline + grace` (`DeadlineNotReached`); uses the `grace_secs` snapshotted into the bounty at funding time, so a later `set_grace` call cannot extend the refund window on existing bounties; full amount, no fee; works while paused |
| `refundable_at(id) -> u64` | none | returns unix timestamp at which bounty becomes refundable (`deadline + grace_secs`) |
| `open_dispute(caller, id)` | maintainer or arbiter | Open only; freezes release and refund. One dispute per bounty (`DisputeAlreadyUsed`). |
| `expire_dispute(caller, id)` | anyone | Disputed only; `now >= opened_at + dispute_timeout` (`DisputeNotExpired`). Returns the bounty to `Open` with no judgement. Default timeout 14 days. |
| `get_dispute(id) -> Result<Option<(DisputeRecord, expires_at)>, Error>` | none | read only, non-bumping. Returns the dispute record and expiry using the current timeout; `None` if no dispute exists; `Overflow` if the timestamp cannot be represented (#279). |
| `extend_deadline(maintainer, id, new_deadline)` | maintainer | Open only; `new_deadline > deadline` and `<= now + max_duration` (`InvalidDeadline`). Emits `deadline_extended`. |
| `top_up(maintainer, id, extra)` | maintainer | Open only; `Paused`, `TokenNotAllowed` if the token was removed, `AmountTooSmall` if `extra <= 0`, `AmountTooLarge` if the new total exceeds the token's `max_amount`, `TopUpLimitReached` after 10 top-ups. The fee snapshot is unchanged. Emits `topped_up`. |
| `top_ups_used(id) -> u32` | none | read only, non-bumping; number of recorded top-ups, or `0` for an unknown bounty (#280). |
| `claim(winner, id)` | the recorded winner | A deferred payout must exist (`NothingToClaim`), be unclaimed (`AlreadyClaimed`), and belong to the caller (`Unauthorized`). Pays the net. Emits `claimed`. |
| `claim_maintainer(maintainer, id)` | the recorded maintainer | Pays a deferred maintainer credit left by a refund or resolve whose maintainer transfer failed. `NothingToClaim`, `AlreadyClaimed`, `Unauthorized`, `BountyNotFound`. Emits `claimed`. |
| `get_claim(id) -> Option<ClaimRecord>` | none | read only, non-bumping (no TTL extension). Returns `None` when no deferred payout was ever recorded for the bounty; otherwise `{ winner, net, claimed }`, with `claimed == true` once `claim` has paid it (#275). |
| `claimable_total(token) -> i128` | none | read only, non-bumping. Sum of unclaimed deferred winner credits for the token; `0` for unseen tokens. Never reverts (#276). |
| `token_balance(token) -> (balance, expected)` | none | read only, non-bumping solvency check. `expected = held + claimable_total + accrued_fees`; `balance` is the contract's actual token balance. |
| `resolve(arbiter, id, winner: Option, winner_bps)` | arbiter | Disputed only. `portion = floor(amount*bps/10000)`, fee taken from portion, remainder to maintainer. `InvalidSplit`, `SelfPayout`, `ConflictOfInterest` (winner is the arbiter or the treasury). Works while paused. A winner transfer that fails is deferred to `claim` instead of reverting. |
| `resolve_with_evidence(arbiter, id, winner, winner_bps, evidence_hash)` | arbiter | Same rules and errors as `resolve`. Also emits `evidence` with the 32-byte `evidence_hash`. See "Resolution evidence". |
| `get_bounty`, `get_bounty_status`, `get_bounty_by_issue`, `active_bounty`, `get_config`, `get_totals`, `get_token` | none | read only. `get_bounty_status(id)` returns `(status, winner)` from only the state entry without extending TTL, or `BountyNotFound`; `get_bounty_by_issue(repo_id, issue)` returns the active bounty if present; `get_totals` on a token with no activity returns zero `Totals`; `get_token` returns `None` for a token that was never configured or was removed via `remove_token` (#99). |
| `set_token`, `remove_token`, `set_fee`, `set_relayer`, `set_arbiter`, `set_treasury`, `set_grace`, `set_durations` | admin | emit `config` or `token_set`/`token_removed` events. Token limits are persistent; reads fall back to legacy instance entries until an admin rewrites or removes them. |
| `set_admin(admin, new_admin)` | admin and new_admin | two-party auth |
| `set_guardian(admin, guardian)` | admin | sets or clears the optional fast-pause guardian (#266); the guardian can call `pause` only. Emits `guardian_set`. |
| `pause`, `unpause` | admin | blocks `fund_bounty` only |
| `set_dispute_timeout(admin, secs)`, `get_dispute_timeout()` | admin / none | configure and inspect dispute expiry timeout window |
| `set_relayer_limit(admin, token, window_secs, cap)` | admin | configure per-token fixed-window rate limits on relayer releases |
| `add_relayer(admin, relayer)` | admin | authorize one more relayer (#69). Any listed relayer may call `release`, `release_split` and `release_many` on opted-in bounties; all of them share the per-token relayer limit. The set holds at most `MAX_RELAYERS` (5) addresses, `Config.relayer` included. Returns `RelayerAlreadyListed` or `TooManyRelayers`. Emits `config` with field `relay_add`. |
| `remove_relayer(admin, relayer)` | admin | revoke a relayer (#69); removing `Config.relayer` promotes the oldest added relayer in its place. Returns `RelayerNotListed`, or `LastRelayer` for the only relayer. Emits `config` with field `relay_rm`. |
| `relayers()` | none | read only: every authorized relayer, `Config.relayer` first, or `NotInitialized`. |
| `remove_relayer_limit(admin, token)` | admin | delete a token's relayer limit and its usage window; returns `RelayerLimitNotSet` if the token has no limit. Emits `config` with field `rlimit`. |
| `get_relayer_limit(token) -> Option<RelayerLimit>` | none | read-only, non-bumping configured per-token window and cap |
| `relayer_remaining(token) -> Option<RelayerQuota>` | none | read-only, non-bumping current usage, remaining cap, and reset timestamp; expired windows report zero usage (#277) |
| `set_upgrade_delay(admin, delay)` | admin | configure timelock delay for contract bytecode upgrades |
| `pending_upgrade()`, `upgrade_delay()` | none | inspect the pending upgrade proposal and active timelock delay |
| `propose_upgrade`, `execute_upgrade`, `cancel_upgrade` | admin | proposal waits at least `max_duration + grace`; delay can only increase. Execution window is `eta` to `eta + delay`; `execute_upgrade` returns `UpgradeExpired` after it, so an expired proposal must be re-proposed (#264). a new proposal is rejected while one is pending (`UpgradeAlreadyPending`). Emits `upgrade_proposed`, `upgraded`, or `upgrade_cancelled`. |
| `bounty_count()` | none | total number of bounties created, including terminal bounties |
| `get_bounties(start, limit)` | none | returns a page of up to 256 bounty records; open and disputed entries have their TTL refreshed |
| `quote_release(bounty_id)`, `quote_release_split(bounty_id, winners)`, `quote_resolve(bounty_id, winner_bps)`, `quote_fee(amount, fee_bps)` | none | preview fees and payouts using checked arithmetic; split quote applies the same validation, fee, and first-winner dust rule as `release_split`; no transfers |
| `withdraw_fees(caller, token)` | admin or treasury | transfers accrued fees to the treasury and returns the amount withdrawn; emits `fees_withdrawn`. Returns `NoFeesToWithdraw` when no fees have accrued (#259). |
| `bump(bounty_ids)` | anyone | permissionless TTL extension. For nonterminal bounties it extends the bounty terms and state, `ActiveByIssue`, `Totals`, `TopUps`, and `Dispute` when the bounty is `Disputed`. For any bounty it extends an unclaimed `Claim` and the token's `ClaimableTotal`. At most 50 IDs (`BatchTooLarge` above that). |
| `upgrade(admin, wasm_hash)` | admin | immediate, untimelocked Wasm upgrade; prefer the timelocked proposal flow for operational safety |

## Errors
AlreadyInitialized=1 NotInitialized=2 Unauthorized=3 Paused=4 TokenNotAllowed=5 AmountTooSmall=6 AmountTooLarge=7 InvalidDeadline=8 IssueAlreadyFunded=9 BountyNotFound=10 InvalidStatus=11 DeadlineNotReached=12 SelfPayout=13 InvalidSplit=14 InvalidFee=15 Overflow=16 RelayerNotAllowed=17 TopUpLimitReached=18 DisputeNotExpired=19 DisputeAlreadyUsed=20 NothingToClaim=21 AlreadyClaimed=22 ConflictOfInterest=23 RelayerLimitExceeded=24 InvalidWinners=25 UpgradeNotReady=26 NoPendingUpgrade=27 UpgradeDelayCannotDecrease=28 InvalidKey=29 ContractAddressRejected=30 InvalidLimits=31 UpgradeExpired=32 UpgradeAlreadyPending=33 RefundWindowOpen=34 RelayerLimitNotSet=35 NoFeesToWithdraw=36 InvalidTimeout=37 BatchTooLarge=38 CancelWindowClosed=39 RelayerAlreadyDisabled=40 InvalidBatch=41 RelayerAlreadyListed=42 TooManyRelayers=43 RelayerNotListed=44 LastRelayer=45

### Error codes & client recovery actions

| Code | Error | Cause | Which entry points | Suggested UI action |
|---|---|---|---|---|
| 1 | `AlreadyInitialized` | Contract configuration has already been initialized. | `init` | Hide or disable the initialization form; display a notice that the contract is already configured. |
| 2 | `NotInitialized` | Contract has not yet been initialized. | All stateful entry points (`fund_bounty`, `release`, `refund`, admin functions, etc.) | Display a blocking alert stating contract setup is required before operations can proceed. |
| 3 | `Unauthorized` | Caller lacks the required role authorization or signature verification failed. | `release`, `release_split`, `release_many`, `refund`, `open_dispute`, `resolve`, `resolve_with_evidence`, `extend_deadline`, `top_up`, `claim`, `disable_relayer`, `cancel_bounty`, and admin functions | Prompt user to switch their connected wallet to the authorized role account (admin, maintainer, arbiter, or winner). |
| 4 | `Paused` | Contract funding and top-up operations are temporarily paused by the admin. | `fund_bounty`, `top_up` | Disable deposit and top-up buttons with a "Contract Paused" banner; inform users that refunds and dispute resolutions remain active. |
| 5 | `TokenNotAllowed` | The specified token contract address is not present in the allowlist. | `fund_bounty`, `top_up`, `remove_token` | Prompt user to select an accepted asset from the supported token dropdown (e.g. XLM or USDC). |
| 6 | `AmountTooSmall` | The amount provided is below the token's configured minimum deposit limit (or `<= 0`). | `fund_bounty`, `top_up`, `quote_fee`, `withdraw_fees` | Show inline validation error prompting user to enter an amount meeting or exceeding the minimum requirement. |
| 7 | `AmountTooLarge` | The bounty amount or cumulative total exceeds the token's maximum deposit limit. | `fund_bounty`, `top_up`, `bump` | Show inline validation error prompting user to lower the amount beneath the token's maximum deposit cap. |
| 8 | `InvalidDeadline` | Deadline timestamp is outside allowed min/max duration window, earlier than current deadline, or invalid duration configuration (including a zero minimum duration). | `init`, `fund_bounty`, `extend_deadline`, `set_durations` | Highlight date picker with valid bounds (between `min_duration` and `max_duration` from current time; future-only for extensions). |
| 9 | `IssueAlreadyFunded` | An active (`Open`) bounty already exists for the specified GitHub repository and issue. | `fund_bounty` | Display "Issue Already Funded" banner with a direct link to the existing bounty, or suggest topping up instead. |
| 10 | `BountyNotFound` | No bounty record was found matching the supplied bounty ID. | `release`, `release_split`, `release_many`, `refund`, `refundable_at`, `open_dispute`, `resolve`, `resolve_with_evidence`, `extend_deadline`, `top_up`, `expire_dispute`, `claim`, `claim_maintainer`, `get_bounty`, `get_bounty_status`, `quote_release`, `quote_release_split`, `quote_resolve`, `disable_relayer`, `cancel_bounty` | Display a 404 "Bounty Not Found" state; prompt user to check the bounty ID or return to the bounty index. |
| 11 | `InvalidStatus` | Bounty is not in the required status for the requested operation. | `release`, `release_split`, `release_many`, `refund`, `open_dispute`, `resolve`, `resolve_with_evidence`, `extend_deadline`, `top_up`, `expire_dispute`, `quote_release_split`, `cancel_bounty` | Refresh on-chain bounty status; disable incompatible action buttons and show a badge explaining the current state. |
| 12 | `DeadlineNotReached` | Attempted refund before the bounty deadline plus snapshotted grace period has elapsed. | `refund` | Display a countdown timer showing remaining time until the bounty becomes refundable (`refundable_at`). |
| 13 | `SelfPayout` | The recipient (winner) address matches the maintainer or the contract address. | `release`, `release_split`, `release_many`, `resolve`, `resolve_with_evidence`, `quote_release_split` | Show validation error blocking submission; inform caller that maintainer or contract cannot be designated as winner. |
| 14 | `InvalidSplit` | Winner share percentages do not sum to exactly 10,000 bps (100%), `winner_bps > 10_000`, or winner address is missing when percentage is positive. | `release_split`, `resolve`, `resolve_with_evidence`, `quote_release_split`, `quote_resolve` | Recalculate and validate split percentages in the form, ensuring total equals 100% and winner address is supplied. |
| 15 | `InvalidFee` | Configured fee basis points exceed the maximum allowable ceiling (1,000 bps = 10%), or a `set_fee` call moves the fee by more than `MAX_FEE_STEP_BPS` (100 bps). | `init`, `set_fee`, `set_token`, `quote_fee` | Constrain the fee percentage input between 0% and 10% (0–1,000 bps); move the fee in steps of at most 100 bps per call and alert admin if out of range. |
| 16 | `Overflow` | Mathematical overflow occurred during fee calculation, basis points split, timestamp arithmetic, or balance accounting. | `get_dispute`; internal math across funding, releases, splits, refunds, and timelocks | Report an unexpected arithmetic overflow error; advise reviewing input numbers or contacting technical support. |
| 17 | `RelayerNotAllowed` | Automated relayer release attempted on a bounty where maintainer opted out (`relayer_allowed == false`). | `release`, `release_split`, `release_many` | Inform contributor/relayer that automated release is disabled for this bounty; prompt maintainer to sign the release directly. |
| 18 | `TopUpLimitReached` | Bounty has already reached the maximum limit of 10 top-up deposits. | `top_up` | Disable top-up button; explain that at most 10 top-ups are permitted per bounty to conserve on-chain storage. |
| 19 | `DisputeNotExpired` | Attempted to expire a dispute before the configured dispute timeout window has elapsed. | `expire_dispute` | Display a countdown timer showing when the dispute reaches its expiration timestamp. |
| 20 | `DisputeAlreadyUsed` | A dispute was already opened previously for this bounty. | `open_dispute` | Inform caller that each bounty may only enter dispute once during its lifecycle to prevent griefing loops. |
| 21 | `NothingToClaim` | No deferred claim record exists for this bounty ID. | `claim`, `claim_maintainer` | Display notice that no deferred payout exists; prompt user to inspect transaction history for direct payout. |
| 22 | `AlreadyClaimed` | The deferred payout has already been claimed by the winner. | `claim`, `claim_maintainer` | Show "Already Claimed" status badge with link to the claiming transaction. |
| 23 | `ConflictOfInterest` | Arbiter or platform treasury named as a winner, in dispute resolution (`resolve`, `resolve_with_evidence`) or in a release (`release`, `release_split`, `release_many`). | `resolve`, `resolve_with_evidence`, `release`, `release_split`, `release_many` | Block recipient selection in dispute resolution form; remind arbiter that self or treasury awards are forbidden. |
| 24 | `RelayerLimitExceeded` | Relayer release volume has exceeded the configured fixed-window rate-limit quota for the token. | `release`, `release_split`, `release_many` | Display relayer rate limit warning; advise waiting for the fixed window to reset or ask maintainer to release manually. |
| 25 | `InvalidWinners` | Winners list for split release is empty, exceeds 5 recipients, or contains duplicate addresses. | `release_split`, `quote_release_split` | Validate split list UI; prompt user to provide between 1 and 5 unique recipient addresses. |
| 26 | `UpgradeNotReady` | Attempted to execute an upgrade before the mandatory timelock delay has elapsed. | `execute_upgrade` | Display a timelock countdown showing when the pending contract upgrade becomes executable. |
| 27 | `NoPendingUpgrade` | Attempted to execute or cancel an upgrade when no upgrade proposal exists. | `execute_upgrade`, `cancel_upgrade` | Inform admin that there is no active upgrade proposal in the queue. |
| 28 | `UpgradeDelayCannotDecrease` | Proposed upgrade delay is shorter than the currently established delay. | `set_upgrade_delay` | Validate input to enforce that timelock delay can only increase or remain the same, never decrease. |
| 29 | `InvalidKey` | Deprecated: never returned by the contract. The number stays reserved for ABI stability. | None (deprecated) | No client action needed; reserved number. |
| 30 | `ContractAddressRejected` | Deprecated: never returned by the contract. The number stays reserved for ABI stability. | None (deprecated) | No client action needed; reserved number. |
| 31 | `InvalidLimits` | Configured token limits are invalid (`min <= 0` or `max < min`), or a relayer limit has a zero window or a non-positive cap. | `set_token`, `set_relayer_limit` | Validate token configuration form; ensure minimum deposit is positive and maximum deposit is greater than or equal to minimum. |
| 32 | `UpgradeExpired` | The pending upgrade's execution window after `eta` has closed; it can no longer be executed. | `execute_upgrade` | Inform admin that the proposal expired unexecuted; cancel it and propose the upgrade again to restart the timelock. |
| 33 | `UpgradeAlreadyPending` | A pending upgrade proposal already exists, so a new proposal is rejected. The existing proposal and its ETA are unchanged. | `propose_upgrade` | Show the pending upgrade and its ETA; ask the admin to execute or cancel it before proposing a replacement. |
| 34 | `RefundWindowOpen` | The refund window has opened (`deadline + grace_secs` has passed), so the bounty can no longer be topped up. | `top_up` | Disable the top-up action and show that the bounty is refundable; funds can only be recovered through `refund`. |
| 35 | `RelayerLimitNotSet` | The token has no relayer limit, so there is nothing to remove. | `remove_relayer_limit` | Show that no relayer cap is active for this token; no change is needed. |
| 36 | `NoFeesToWithdraw` | No fees have accrued for the token, so there is nothing to withdraw. | `withdraw_fees` | Show that no fees are available yet; retry after a release or refund accrues fees. |
| 37 | `InvalidTimeout` | The dispute timeout is zero. | `set_dispute_timeout` | Reject a zero timeout in the admin form; ask for a positive duration in seconds. |
| 38 | `BatchTooLarge` | A `bump` call passed more bounty ids than the per-call limit of 50. | `bump` | Split the id list into batches of at most 50 and submit each batch in a separate call. |
| 39 | `CancelWindowClosed` | `cancel_bounty` was called at or after the bounty's deadline. | `cancel_bounty` | Hide the cancel action once the deadline has passed; point to `refund` (after the grace period) or dispute resolution instead. |
| 40 | `RelayerAlreadyDisabled` | `disable_relayer` was called on a bounty that already has `relayer_allowed == false`. | `disable_relayer` | Disable the action; relayer release is already off for this bounty. |
| 41 | `InvalidBatch` | `release_many` was called with an empty list or more entries than `MAX_RELEASE_BATCH` (20). | `release_many` | Pass between 1 and 20 releases per call and submit the remaining bounties in another batch. |
| 42 | `RelayerAlreadyListed` | `add_relayer` was called with an address that is already an authorized relayer. | `add_relayer` | Show the current list from `relayers`; the address can already release. |
| 43 | `TooManyRelayers` | `add_relayer` would grow the relayer set beyond `MAX_RELAYERS` (5). | `add_relayer` | Remove a retired relayer with `remove_relayer` first, then add the new one. |
| 44 | `RelayerNotListed` | `remove_relayer` was called with an address that is not an authorized relayer. | `remove_relayer` | Refresh the list from `relayers` and pick an address that is on it. |
| 45 | `LastRelayer` | `remove_relayer` was asked to remove the only relayer; the contract always keeps at least one. | `remove_relayer` | Add the replacement with `add_relayer` first, or use `set_relayer` to swap it in place. |

## Events
Topics `("bounty", <name>, id)`: `funded`, `released` (`deferred`, `pr_number`), `released_split`, `refunded`, `disputed`, `resolved` (`winner_deferred`), `evidence` (`evidence_hash`), `deadline_extended`, `topped_up`, `dispute_expired`, `claimed`, `config`, `token_set`, `token_removed`, `paused`, `unpaused`, `guardian_set`, `maintainer_deferred`, `upgrade_proposed`, `upgrade_cancelled`, `upgraded`, `initialized`, `fees_withdrawn`, `relayer_disabled`, `cancelled`. Data carries every field the indexer needs. See [docs/EVENTS.md](EVENTS.md) for full topic layouts, field types, and example JSON payloads for each event.

## Fee math
`fee = floor(amount*bps/10000)` (dust goes to the receiver); `portion = floor(amount*winner_bps/10000)` (dust stays with the maintainer). Checked arithmetic, `Overflow` on failure.

### Worked examples

Amounts are in the token's smallest unit (stroops for the native asset). The fee basis points are the snapshot taken at funding. Every number in these tables is asserted by `fees::tests::worked_examples` in `contracts/bounty_escrow/src/fees.rs`, which is the single source of truth shared with the TypeScript client.

**`release` — one fee on the full amount; `net = amount - fee` goes to the winner.**

| amount | fee_bps | fee | net to winner |
|---:|---:|---:|---:|
| 1_000_000 | 0 | 0 | 1_000_000 |
| 1_000_000 | 300 | 30_000 | 970_000 |
| 1 | 300 | 0 | 1 |
| 33 | 300 | 0 | 33 |
| 34 | 300 | 1 | 33 |

The last three rows are the tiny-amount case: `33 * 300 = 9_900`, which floors to `0`, so the winner receives all 33; one more stroop crosses the threshold (`34 * 300 = 10_200` floors to `1`). Dust always goes to the receiver, never to the contract.

**`resolve` — the fee is taken from the winner's portion only; the maintainer keeps `amount - portion`.**

`portion = floor(amount*winner_bps/10000)`; `fee = floor(portion*bps/10000)`; `winner_net = portion - fee`.

| amount | winner_bps | fee_bps | portion | fee | winner net | maintainer |
|---:|---:|---:|---:|---:|---:|---:|
| 1_000_000 | 0 | 300 | 0 | 0 | 0 | 1_000_000 |
| 1_000_000 | 5_000 | 300 | 500_000 | 15_000 | 485_000 | 500_000 |
| 1_000_000 | 7_000 | 300 | 700_000 | 21_000 | 679_000 | 300_000 |
| 1_000_000 | 10_000 | 300 | 1_000_000 | 30_000 | 970_000 | 0 |
| 3 | 3_333 | 300 | 0 | 0 | 0 | 3 |

The `0` row is the full-refund-to-maintainer outcome: no winner, no fee. The last row is the tiny-amount case where `3 * 3_333 = 9_999` floors to a zero portion, so the maintainer keeps everything and no fee is charged. A zero `fee_bps` makes the fee column `0` in every row.

**`release_split` — one fee on the full amount; every winner after the first gets `floor(net*share_bps/10000)` and the first winner gets the remaining dust.**

| amount | fee_bps | shares | fee | payouts |
|---:|---:|---|---:|---|
| 1_000_000 | 300 | 5_000 / 5_000 | 30_000 | 485_000 + 485_000 |
| 10_001 | 300 | 3_334 / 3_333 / 3_333 | 300 | 3_235 + 3_233 + 3_233 |
| 1_000_000 | 0 | 2_000 / 3_000 / 5_000 | 0 | 200_000 + 300_000 + 500_000 |

In the middle row the two floored shares are `3_233` each, so the first winner receives `9_701 - 3_233 - 3_233 = 3_235`: the one stroop of dust from the odd amount. The three payouts always sum exactly to `net`.

## Accounting invariant

Every state change keeps two per-token equations true:

- **Books:** `funded == released_net + fees + refunded + held`.
- **Real balance:** `held + claimable_total + accrued_fees == token.balance(contract)`, where `claimable_total` is stored under `DataKey::ClaimableTotal` and `accrued_fees` is the part of `fees` not yet withdrawn by `withdraw_fees`. `token_balance(token)` returns `(actual, expected)` with `expected = held + claimable_total + accrued_fees`.

`fees` is cumulative fees accrued (including fees already withdrawn), so `withdraw_fees` lowers `accrued_fees` and the contract balance but leaves `fees` and the books equation unchanged. A deferred payout moves its net from `held` to `claimable_total` without touching `released_net`; `claim` moves it from `claimable_total` to `released_net`. `top_up` raises `funded` and `held` together. Refund and resolve leave the fee in `accrued_fees` too.

### Worked example: deferred payout and fee withdrawal

Amounts are in the token's smallest unit; `fee_bps = 300` (3%).

| Step | `funded` | `released_net` | `fees` | `refunded` | `held` | `claimable_total` | `accrued_fees` | Contract balance |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `fund_bounty(1_000_000)` | 1_000_000 | 0 | 0 | 0 | 1_000_000 | 0 | 0 | 1_000_000 |
| `release` deferred (winner transfer fails; fee = 30_000, net = 970_000) | 1_000_000 | 0 | 30_000 | 0 | 0 | 970_000 | 30_000 | 1_000_000 |
| `withdraw_fees` (treasury receives 30_000) | 1_000_000 | 0 | 30_000 | 0 | 0 | 970_000 | 0 | 970_000 |
| `claim` (winner receives 970_000) | 1_000_000 | 970_000 | 30_000 | 0 | 0 | 0 | 0 | 0 |

Every row satisfies `funded == released_net + fees + refunded + held` and `held + claimable_total + accrued_fees == balance`. The `withdraw_fees` step is the one that reduces the real balance while the cumulative `fees` book stays at 30_000.

The property test `funds_invariant_holds` in `contracts/bounty_escrow/src/test/invariants.rs` checks both equations after every random operation across two tokens (via `Ctx::assert_invariant`). The deferred-payout plus fee-withdrawal path is also asserted by `withdrawing_fees_preserves_deferred_winner_credit` in `contracts/bounty_escrow/src/test/admin.rs`.

## Storage keys and TTL

Ledgers close about every 5 s (17,280 per day). `storage.rs` sets `TTL_THRESHOLD = 30 days` and `TTL_EXTEND_TO = 120 days`; entries under the threshold are extended to 120 days when bumped. A persistent entry that is not refreshed while under 30 days remaining is archived and unavailable to contract code until restored (reads treat it as missing); an expired instance archives the contract's instance data (`Config`, `NextId`, `DisputeTimeout`, `RelayerLimit`, `UpgradeDelay`, `PendingUpgrade`). Worst-case bounty life is 90 days + 3 days grace = 93 days, asserted at compile time; testnet max entry TTL is 3,110,400 ledgers, re-check on mainnet.

| `DataKey` | Storage | Bumped by | Consequence if it expires |
|---|---|---|---|
| `Config` | instance | `get_config`/`set_config` on config reads and writes; `bump_instance` | Instance data unavailable; calls return `NotInitialized` until restored. |
| `Roles`, `Policy`, `Paused` | instance | Reserved legacy keys; never written by this version. Kept solely to preserve the positional encoding of later `DataKey` variants (#310). | None (unused). |
| `NextId` | instance | Written by `next_id` during `fund_bounty`; instance refresh and `bump` | Bounty ID counter lost/reset; instance keys expire together. |
| `Bounty(id)` | persistent | Legacy single-record layout; reads fall back to it until the first write rewrites `BountyTerms` + `BountyState` and deletes this key; `bump` extends it while unmigrated | Before migration, a lost legacy entry makes the bounty unreadable and strands funds; after migration, none (unused). |
| `BountyTerms(id)`, `BountyState(id)` | persistent | Writes via `set_bounty`/`set_bounty_state`; `get_bounty` and lifecycle calls; `bump` (nonterminal) to max TTL; `get_bounties` for nonterminal entries | Bounty reads return `BountyNotFound`; funds stay in the contract until restored. |
| `ActiveByIssue(repo_id, issue)` | persistent | `set_active` at funding; `active_bounty`; `bump` (nonterminal) to max TTL; removed by `clear_active` when terminal | Issue lock lost: the same `(repo_id, issue)` can be funded again and `active_bounty` returns `None`. |
| `Token(token)` | persistent (legacy instance fallback) | `set_token`; `get_token` when present | Token treated as not allowlisted (`TokenNotAllowed`); `remove_token` also fails with `TokenNotAllowed`. |
| `Totals(token)` | persistent | `set_totals` on fund, top-up, settlement, claim and fee withdrawal; `bump` for nonterminal bounties of the token | Cumulative accounting for the token resets to zero, so `token_balance` reports a wrong expected balance. |
| `DisputeTimeout` | instance | `set_dispute_timeout`; instance refresh | Falls back to the 14-day default when the instance is restored without it. |
| `Dispute(id)` | persistent | `set_dispute` on `open_dispute`; `get_dispute` in `open_dispute` re-check and `expire_dispute`; the `get_dispute` view peeks without bumping; `bump` does **not** extend it | Dispute record is gone: `get_dispute` returns `None` and `expire_dispute` returns `InvalidStatus` (the bounty can still be resolved by the arbiter). |
| `TopUps(id)` | persistent | `set_top_ups` on `top_up`; `get_top_ups` during `top_up`; the `top_ups_used` view peeks without bumping | Top-up counter resets to 0, allowing more than 10 top-ups; `top_ups_used` returns 0. |
| `Claim(id)` | persistent | `set_claim` on a deferred single payout; `get_claim` in `claim` and `bump`; `bump` extends unclaimed credits to max TTL | Deferred payout record is lost; the winner gets `NothingToClaim` and the net stays stuck in the contract. |
| `SplitClaim(id, winner)` | persistent | `set_split_claim` on a deferred split or maintainer payout; `get_split_claim` in `claim`/`claim_maintainer`; not extended by `bump` | Deferred split/maintainer credit is lost; the recipient gets `NothingToClaim`. |
| `ClaimableTotal(token)` | persistent | `set_claimable_total` in `defer`/`undefer`; `get_claimable_total` on deferrals and claims; `bump` when an unclaimed single `Claim(id)` exists | Deferred credit sum resets to 0; `token_balance` expected balance and `claimable_total` become wrong while the per-claim records may still exist. |
| `RelayerLimit(token)` | instance (legacy persistent fallback) | `set_relayer_limit`; `get_relayer_limit` refreshes a legacy persistent entry; removed by `remove_relayer_limit` | Relayer cap disappears and relayer releases become uncapped until the limit is set again. |
| `RelayerUsage(token)` | persistent | `set_relayer_usage` and `get_relayer_usage` during relayer releases; removed with the limit | Usage resets, starting a fresh rolling window sooner. |
| `Relayers` | instance | `add_relayer`/`remove_relayer`/`set_relayer` write it; every relayer release reads it (#69); removed when empty | Added relayers lose release power; `Config.relayer` keeps working. |
| `UpgradeDelay` | instance | `set_upgrade_delay`; instance refresh | Falls back to the derived `max_duration + grace` window if absent. |
| `PendingUpgrade` | instance | `set_pending_upgrade`; removed by `clear_pending_upgrade` | Pending proposal is lost; `execute_upgrade`/`cancel_upgrade` return `NoPendingUpgrade` and the upgrade must be re-proposed. |

**Keeper duties.** The permissionless keeper call `bump(bounty_ids)` accepts at most 50 IDs at a time and extends the contract instance plus, for each listed bounty: `BountyTerms`, `BountyState`, the `ActiveByIssue` lock and `Totals` for non-terminal bounties; and `Claim(id)` plus `ClaimableTotal` for unclaimed single deferred payouts, including terminal bounties. Keeper batches must include:
- **Disputes:** disputed bounties are non-terminal, so `bump` refreshes their bounty state, active lock and totals; it does **not** refresh `Dispute(id)`. Refresh the dispute with `expire_dispute` or the duplicate check in `open_dispute` before the record expires.
- **Claims:** include terminal bounties that still have an unclaimed deferred payout; `bump` keeps `Claim(id)` and `ClaimableTotal` alive. Split/maintainer claims under `SplitClaim(id, winner)` are not extended by `bump` and must be claimed before expiry.
- **Totals:** include every bounty on a token whose `Totals(token)` must stay alive; `bump` extends `Totals` to max TTL only while a listed bounty on that token is non-terminal.

Non-bumping views: `get_bounty_status`, `get_bounty_by_issue`, `get_totals`, `get_claim`, `get_dispute`, `claimable_total`, `top_ups_used`, `token_balance`, `bounty_count`. (`get_bounties` does bump nonterminal entries as it reads them.)

## Trust model
- **Admin** can change config and propose code upgrades, but execution waits at least the longest refund window. The timelock creates an exit window; it does not make a malicious upgrade safe. Must be a multisig before mainnet.
- **Relayer** can release only bounties whose maintainer opted in, and only to a non-maintainer address. An optional fixed-window per-token cap bounds aggregate exposure; `RelayerLimitExceeded` means retry after the window or ask the maintainer to release.
- **Arbiter** can open a dispute on any Open bounty and split it between a winner and the maintainer.
- **Maintainer** can open a dispute on their own bounty, but only once per bounty. An unresolved dispute expires to `Open` after `dispute_timeout`, so a missing arbiter cannot freeze funds. The timeout expiry does not decide who is right: it returns the bounty to the normal rules (refund after `deadline + grace`).
- **Maintainer** can extend the deadline (never shorten it) and top up the amount while the bounty is open, up to the per-token `max_amount` and 10 top-ups.
- Pausing never traps funds: refund and resolve keep working.

## Known gaps
`upgrade` test needs the wasm built first (`./scripts/build.sh` before `cargo test`, as CI does).

## Dispute timeout (#291)
`expire_dispute` reads the **live** `dispute_timeout`, not a value snapshotted when the dispute opened. A `set_dispute_timeout` call therefore moves the expiry of disputes that are already open: shortening it can make an open dispute expirable at once, and lengthening it delays expiry. This is deliberate. The timeout is a liveness backstop for a missing arbiter, and the admin needs to be able to unstick or extend disputes that are already open. It also avoids a `DisputeRecord` storage migration. Unlike `grace_secs` (#163), the timeout does not affect who gets paid, only when a dispute falls back to `Open`. Covered by `set_dispute_timeout_moves_expiry_of_open_disputes`.

## Grace snapshot migration note (#163)
`Bounty` now stores `grace_secs` (snapshotted at funding time). Bounties written to the deployed testnet contract before this change do not have this field; they will deserialise with a default of `0` for the missing value because Soroban's XDR codec fills absent trailing fields with their zero value. This means any pre-existing testnet bounty will read `grace_secs == 0` and become immediately refundable once its deadline passes (zero grace window). **Action required before mainnet:** migrate existing open bounties by re-funding them, or note in the deployment documentation that the testnet state is considered legacy and all open bounties should be settled before the upgrade is applied.

## Resolution evidence
`resolve_with_evidence` records a 32-byte `evidence_hash` in the `evidence` event, so the evidence behind a split is anchored on-chain. Suggested digest: SHA-256 over a canonical JSON bundle of the dispute reason, the AI reviews and the arbiter's note, with keys sorted and no insignificant whitespace. The contract does not check the bundle; it stores the hash.

## Deployment verification
`scripts/reproducible-build.sh` builds twice and compares hashes. `scripts/verify-deployment.sh <network>` compares the deployed Wasm with the `wasm_hash` recorded in `deployments/<network>.json`.
