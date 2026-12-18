# Escrow test coverage notes: #303–#306

These issues reference `contracts/bounty_escrow`, which is not present in this
repository snapshot. The available contracts are `escrow`, `recurring`,
`vesting`, `stream`, `batch_payout` and `common`. The notes below record the
tests to add when the bounty escrow contract is restored.

## #303 — fee snapshot on the split path

Fund a bounty with the global fee, change the global fee, then call the split
release. Assert both the fee and each winner's share use the fee captured at
funding time. Repeat with a per-token fee override to confirm the override is
snapshotted rather than read from config at release time.

## #304 — conservation property for split payouts

Property-test with 1–5 winners whose basis-point shares sum to 10_000 and
random amounts/fees. For every case assert:

- sum(payouts) + fee == bounty amount
- no payout is negative
- rounding dust goes to the first winner only

## #305 — `quote_resolve` with a token override

Fund with a per-token fee override that differs from the global fee, then
change the global fee. `quote_resolve` must use the snapshotted override and
equal the amount returned by a real `resolve` call.

## #306 — event payload decoding

`docs/EVENTS.md` is the source of truth for topics and field order. Add one
test per event that decodes topics and data and compares them with the
documented table, so a field-order or topic change fails with a pointer to the
changed event rather than a vague "event was emitted" failure.
