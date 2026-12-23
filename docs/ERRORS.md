# Error failure responses

Every state-changing entry point returns `Result<T, Error>`. A failure is
surfaced by the Stellar SDK / RPC as a `HostError` with `contract_code_id`
equal to the numeric `Error` discriminant in `contracts/bounty_escrow/src/errors.rs`.
The stable code table and client recovery actions live in
[CONTRACT.md](CONTRACT.md#error-codes--client-recovery-actions).

## Response envelope

```json
{
  "status": "failed",
  "error": {
    "type": "contract",
    "code_id": 3,
    "code_name": "Unauthorized",
    "message": "The calling address lacks the required role authorization"
  }
}
```

To construct the example failure response for any error in the table, substitute
its `Code` and `Error` name above; the surrounding envelope is identical for all
45 variants. Examples for common failures:

| Code | Error | Example `error.code_name` | Example client message |
|---:|---|---|---|
| 1 | `AlreadyInitialized` | `AlreadyInitialized` | Contract configuration has already been initialized. |
| 2 | `NotInitialized` | `NotInitialized` | Contract setup is required before this call. |
| 3 | `Unauthorized` | `Unauthorized` | Switch to the authorized role wallet. |
| 4 | `Paused` | `Paused` | Funding and top-ups are temporarily paused. |
| 5 | `TokenNotAllowed` | `TokenNotAllowed` | Select an accepted asset from the supported token list. |
| 6 | `AmountTooSmall` | `AmountTooSmall` | Enter an amount meeting the minimum deposit limit. |
| 13 | `SelfPayout` | `SelfPayout` | The maintainer or contract cannot be designated as winner. |
| 16 | `Overflow` | `Overflow` | Arithmetic overflow; review inputs or contact support. |

Tests pin the numeric discriminants in `test::errors::error_codes_are_pinned`,
so codes never shift between deployments.
