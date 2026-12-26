# Error code reference

This page is a combined reference of every `Error` enum across the
compliance primitives contracts and examples.

It is generated from the source enums by
`scripts/generate-errors-docs.py`. Do not edit by hand — regenerate
instead:

    python3 scripts/generate-errors-docs.py

Each entry lists the numeric discriminant, the variant name, and the
variant's doc comment (if any).

## Stable discriminants

The numeric discriminants below are part of the public ABI of each
contract: clients, indexers and off-chain tooling match on the raw
`u32` error code returned by the contract. **Discriminants must never be
renumbered, reused or removed.** New errors may only be appended with
the next unused code.

Every `#[contracterror]` enum is checked in CI by
`scripts/check-contracterror-discriminants.py`, which fails the build if
a variant's discriminant changes, a variant is removed, or a new variant
is inserted before existing ones. If you need to change an enum, update
the table below in the same commit and explain the change in the PR.

| Enum | Source | Variants | Discriminant range |
|------|--------|----------|--------------------|
| `Error` (allowlist-token) | `contracts/allowlist-token/src/lib.rs` | 18 | 1–18 |
| `Error` (audit-log) | `contracts/audit-log/src/lib.rs` | 10 | 1–10 |
| `Error` (circuit-breaker) | `contracts/circuit-breaker/src/lib.rs` | 6 | 1–6 |
| `Error` (compliance-aggregator) | `contracts/compliance-aggregator/src/lib.rs` | 8 | 1–8 |
| `Error` (denylist-gate) | `contracts/denylist-gate/src/lib.rs` | 19 | 1–19 |
| `Error` (jurisdiction-flag) | `contracts/jurisdiction-flag/src/lib.rs` | 14 | 1–14 |
| `Error` (multisig-admin) | `contracts/multisig-admin/src/lib.rs` | 17 | 1–17 |
| `Error` (policy-engine) | `contracts/policy-engine/src/lib.rs` | 13 | 1–13 |
| `Error` (circuit-breaker-consumer) | `examples/circuit-breaker-consumer/src/lib.rs` | 4 | 1–4 |
| `Error` (circuit-breaker-policy-engine) | `examples/circuit-breaker-policy-engine/src/lib.rs` | 2 | 1–2 |
| `Error` (denylist-gate-consumer) | `examples/denylist-gate-consumer/src/lib.rs` | 5 | 1–5 |
| `Error` (denylist-gate-sep41) | `examples/denylist-gate-sep41/src/lib.rs` | 6 | 1–6 |
| `Error` (jurisdiction-denylist-consumer) | `examples/jurisdiction-denylist-consumer/src/lib.rs` | 5 | 1–5 |
| `Error` (jurisdiction-flag-consumer) | `examples/jurisdiction-flag-consumer/src/lib.rs` | 4 | 1–4 |
| `Error` (multisig-aggregator) | `examples/multisig-aggregator/src/lib.rs` | 1 | 1–1 |
| `Error` (pausable-consumer) | `examples/pausable-consumer/src/lib.rs` | 4 | 1–4 |
| `Error` (policy-engine-audit) | `examples/policy-engine-audit/src/lib.rs` | 3 | 1–3 |
| `Error` (rwa-token) | `examples/rwa-token/src/lib.rs` | 7 | 1–7 |
| `Error` (rwa-token-aggregator) | `examples/rwa-token-aggregator/src/lib.rs` | 9 | 1–9 |
| `Error` (tokenized-fund) | `examples/tokenized-fund/src/lib.rs` | 6 | 1–6 |

## Contracts

### allowlist-token

Source: `contracts/allowlist-token/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `InvalidInput` | Caller supplied an argument that is structurally invalid — e.g. a negative token amount. |
| 5 | `ContractPaused` |  |
| 6 | `NoPendingAdmin` |  |
| 7 | `PendingAdminMismatch` |  |
| 8 | `DelegationNotConfigured` |  |
| 9 | `InvalidSignature` |  |
| 10 | `InvalidNonce` |  |
| 11 | `ExpiredSignature` |  |
| 12 | `UpgradeNotReady` | `commit_upgrade` called with no pending upgrade, or before `activated_at`. |
| 13 | `BatchTooLarge` |  |
| 14 | `AddressFrozen` | `transfer` involves an address that is currently frozen. |
| 15 | `ClawbackRequiresFreeze` | `clawback` was called against an address that is not frozen while `clawback_requires_freeze` is enabled. |
| 16 | `MaxBalanceExceeded` | A transfer would leave the recipient above the global or per-address maximum balance. |
| 17 | `MaxHoldersReached` | A transfer would add a new holder beyond the configured `MaxHolders`. |
| 18 | `UpgradeDelayTooShort` | `propose_upgrade` was called with a delay below [`MIN_UPGRADE_DELAY_LEDGERS`]. |
| 19 | `MaxHoldersBelowCurrentCount` | `set_max_holders` was called with a cap below the current number of holders. |
| 20 | `InvalidExpiry` | `renew_allowlist_entry` was called with a `new_until` timestamp that is not in the future. |

### audit-log

Source: `contracts/audit-log/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `PageTooLarge` | `limit` passed to `list_entries` exceeds [`MAX_PAGE_SIZE`]. |
| 5 | `ContractPaused` | `record` was called while the contract is paused. |
| 6 | `DetailTooLong` | `detail` string passed to `record` exceeds [`MAX_DETAIL_LEN`] bytes. |
| 7 | `NotWriter` | The caller is not an authorized writer in the allowlist. |
| 8 | `TooManyWriters` | `add_writer` would exceed [`MAX_WRITERS`] authorized writers. |
| 9 | `UpgradeNotReady` | No upgrade is pending, or its timelock has not elapsed. |
| 10 | `UpgradeDelayTooShort` | `propose_upgrade` was called with a delay below [`MIN_UPGRADE_DELAY_LEDGERS`]. |

### circuit-breaker

Source: `contracts/circuit-breaker/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `NoPendingAdmin` |  |
| 5 | `PendingAdminMismatch` |  |
| 6 | `TooManyGuardians` |  |

### compliance-aggregator

Source: `contracts/compliance-aggregator/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `NoChecksRegistered` |  |
| 5 | `EmptyAddressList` |  |
| 6 | `BatchTooLarge` |  |
| 7 | `ContractPaused` |  |
| 8 | `IncompatibleInterfaceVersion` | A registered primitive reports an `interface_version()` that does not match [`COMPLIANCE_CHECK_INTERFACE_VERSION`]. The call is refused rather than risking a silent misdecode of the primitive's result. |

### denylist-gate

Source: `contracts/denylist-gate/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `ContractPaused` |  |
| 5 | `BatchTooLarge` |  |
| 6 | `ThresholdNotMet` |  |
| 7 | `InvalidThreshold` |  |
| 8 | `InvalidSignerSet` |  |
| 9 | `SignerNotInSet` |  |
| 10 | `UpgradeNotReady` |  |
| 11 | `SignerAlreadyExists` |  |
| 12 | `MultisigNotEnabled` |  |
| 13 | `NoPendingAdmin` |  |
| 14 | `PendingAdminMismatch` |  |
| 15 | `UpgradeDelayTooShort` |  |
| 16 | `InvalidExpiry` |  |
| 17 | `SenderDenied` | `check_pair`: the sender (`from`) is denylisted. |
| 18 | `ReceiverDenied` | `check_pair`: the receiver (`to`) is denylisted. |
| 19 | `SignerApprovalRequired` | The caller is not a current signer, or multisig mode is required for this operation but has not been enabled. |

### jurisdiction-flag

Source: `contracts/jurisdiction-flag/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `InvalidInput` | Caller supplied an argument that is structurally invalid. |
| 5 | `ContractPaused` |  |
| 6 | `InvalidJurisdictionCode` | `set_jurisdiction` was given a `code` that is not exactly two uppercase ASCII letters (ISO 3166-1 alpha-2). Also covers the empty string (#81), so there is one variant for every malformed code. |
| 7 | `EmptyAllowedCodes` | The `allowed_codes` list passed to `is_permitted_jurisdiction` was empty. |
| 8 | `NoPendingIssuer` | `accept_issuer` was called when no transfer is in progress. |
| 9 | `PendingIssuerMismatch` | The address calling `accept_issuer` does not match the pending issuer stored by `propose_issuer`. |
| 10 | `TooManyCodes` | `add_jurisdiction` was called when the address already has [`MAX_CODES_PER_ADDRESS`] codes attached. |
| 11 | `JurisdictionCooldownActive` | A jurisdiction change was attempted for an address before its configured cooldown elapsed (#777). |
| 12 | `InvalidGroup` | `set_group` was given an empty or malformed group name, or no codes. |
| 13 | `UpgradeDelayTooShort` | Upgrade delay is shorter than [`MIN_UPGRADE_DELAY_LEDGERS`]. |
| 14 | `UpgradeNotReady` | No upgrade is pending, or its timelock has not elapsed. |

### multisig-admin

Source: `contracts/multisig-admin/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` | Contract has not been initialized yet. |
| 2 | `AlreadyInitialized` | `initialize` was called more than once. |
| 3 | `ThresholdNotMet` | The number of valid signatures in the provided set is below threshold. |
| 4 | `InvalidThreshold` | Threshold value is invalid (zero, or greater than signer count). |
| 5 | `SignerNotFound` | The address to remove is not currently in the signer set. |
| 6 | `AlreadySigner` | The address to add is already in the signer set. |
| 7 | `DuplicateSignature` | The same signer address appears more than once in the provided signature set for a single `__check_auth` call. |
| 8 | `ContractPaused` | The contract is paused; no mutating operations are allowed. |
| 9 | `ProposalNotFound` | The referenced proposal does not exist. |
| 10 | `ExpiredProposal` | The proposal has passed its expiry ledger sequence. |
| 11 | `DuplicateSigner` | A duplicate signer address was found in the `signers` list passed to `initialize`. Duplicates are rejected because `__check_auth` counts distinct signer addresses, so a duplicated entry can make the threshold impossible to reach. |
| 12 | `NotASigner` | The caller is not in the current signer set. |
| 13 | `AlreadyApproved` | The signer has already approved this proposal. |
| 14 | `NotApproved` | The signer has not approved this proposal. |
| 15 | `TimelockNotMet` | Execution timelock delay has not yet passed. |
| 16 | `InvalidWeight` | Signer weight is invalid (must be >= 1). |
| 17 | `WeightsMismatch` | Number of signers does not match number of weights. |

### policy-engine

Source: `contracts/policy-engine/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `PolicyViolation` |  |
| 5 | `MaxDepthExceeded` | Returned by `add_check` when the number of registered checks would exceed `MAX_CHECKS`. Keeps per-evaluation resource cost bounded and prevents unbounded storage growth. |
| 6 | `IndexOutOfBounds` | Returned by `swap_checks` when either index `i` or `j` is out of range for the current check list. |
| 7 | `ContractPaused` | Returned by state-changing entry points while the contract is paused. |
| 8 | `CheckIndexOutOfRange` | Returned by `get_check` when the requested index is out of range. |
| 9 | `UpgradeNotReady` | Returned by `commit_upgrade` when no upgrade is pending or its delay has not elapsed. |
| 10 | `IncompatibleCheckInterface` | Returned when a configured check contract reports an `interface_version()` that does not match [`CHECK_INTERFACE_VERSION`]. |
| 11 | `PolicyAlreadyExists` | Returned by `create_policy` when the name is already in use. |
| 12 | `PolicyNotFound` | Returned when no policy with the requested name exists. |
| 13 | `MaxChecksTooHigh` | Returned by `set_max_checks` for values above [`MAX_CHECKS_HARD_LIMIT`]. |

## Examples

### circuit-breaker-consumer

Source: `examples/circuit-breaker-consumer/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `InsufficientBalance` |  |
| 4 | `FrozenByBreaker` |  |

### circuit-breaker-policy-engine

Source: `examples/circuit-breaker-policy-engine/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `CircuitBreakerFrozen` |  |
| 2 | `PolicyViolation` |  |

### denylist-gate-consumer

Source: `examples/denylist-gate-consumer/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `InsufficientBalance` |  |
| 4 | `DeniedByGate` |  |
| 5 | `FrozenByBreaker` |  |

### denylist-gate-sep41

Source: `examples/denylist-gate-sep41/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `InsufficientBalance` |  |
| 5 | `InsufficientAllowance` |  |
| 6 | `DeniedByGate` |  |

### jurisdiction-denylist-consumer

Source: `examples/jurisdiction-denylist-consumer/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `InsufficientBalance` |  |
| 4 | `DeniedByGate` |  |
| 5 | `DeniedByJurisdiction` |  |

### jurisdiction-flag-consumer

Source: `examples/jurisdiction-flag-consumer/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `InsufficientBalance` |  |
| 4 | `JurisdictionNotPermitted` |  |

### multisig-aggregator

Source: `examples/multisig-aggregator/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |

### pausable-consumer

Source: `examples/pausable-consumer/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `NotAuthorized` |  |
| 4 | `ContractPaused` | Returned whenever a state-mutating method is invoked while the contract is paused. |

### policy-engine-audit

Source: `examples/policy-engine-audit/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `PolicyViolation` |  |

### rwa-token

Source: `examples/rwa-token/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `InsufficientBalance` |  |
| 4 | `NotAllowlisted` |  |
| 5 | `DeniedByGate` |  |
| 6 | `JurisdictionNotPermitted` |  |
| 7 | `CircuitBreakerFrozen` |  |

### rwa-token-aggregator

Source: `examples/rwa-token-aggregator/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `InsufficientBalance` |  |
| 4 | `InvalidAmount` |  |
| 5 | `CircuitBreakerFrozen` |  |
| 6 | `DeniedByGate` |  |
| 7 | `JurisdictionNotPermitted` |  |
| 8 | `ComplianceUnavailable` | The aggregator call itself failed (misconfiguration or a downstream trap). Treated as a denial: the token fails closed. |
| 9 | `NotAllowlisted` |  |

### tokenized-fund

Source: `examples/tokenized-fund/src/lib.rs`

| Code | Error | Description |
|------|-------|-------------|
| 1 | `NotInitialized` |  |
| 2 | `AlreadyInitialized` |  |
| 3 | `InsufficientBalance` |  |
| 4 | `CircuitBreakerFrozen` |  |
| 5 | `NotAllowlisted` |  |
| 6 | `JurisdictionNotPermitted` |  |

