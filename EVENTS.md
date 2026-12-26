# Event Schema Reference

This document describes the Soroban contract events emitted by each contract
in this repository, the naming and topic/data-shape conventions they follow,
and any intentional exceptions to those conventions.

## Convention

### Naming

Event struct names use `PascalCase` and describe the action that occurred
(e.g. `DenyAdd`, `AllowRemove`, `JurisdictionSet`). The Soroban SDK derives a
`snake_case` topic name from the struct name (e.g. `DenyAdd` → `"deny_add"`).
This becomes the first element of the topic vector on-chain, so event
indexers can filter by contract address + first topic to distinguish event
types.

### Topic/data split

The convention across this repo is:

| Field role | Placement | Rationale |
|---|---|---|
| The **primary key** (the address being added/removed/flagged) | `#[topic]` | Enables log bloom / topic-indexed filtering by address |
| A second address that is also a natural filter key | `#[topic]` | Same reason — see `Blocked` below |
| **Payload** values (amounts, codes, etc.) | data map | Not filter keys; kept off the topic vector to keep topics lean |

All `#[topic]` fields appear **before** non-topic fields in the struct.

### Shape summary

Every event body is either:
- **Empty data map** — for single-topic events where no extra payload is
  needed (`AllowAdd`, `AllowRemove`, `DenyAdd`, `DenyRemove`).
- **Non-empty data map** — for events that carry additional payload
  (`JurisdictionSet`, `Blocked`).

---

## Events by contract

### Proposal lifecycle

Proposal lifecycle event names and field names are consistent across the
contracts that support each operation. All successful `propose_admin` calls
emit `AdminProposed`; its two address fields are indexed topics. Contracts
that expose `cancel_admin_proposal` emit `AdminProposalCancelled` with the
current admin as its topic. `accept_admin` emits the existing
`AdminTransferred` event.

`allowlist-token`, `audit-log` and `denylist-gate` emit the following typed upgrade events:

```
UpgradeProposed  topics: ["upgrade_proposed", admin]
                data: { "new_wasm": BytesN<32>, "activated_at": u64 }
UpgradeCancelled topics: ["upgrade_cancelled", admin]
                 data: {}
UpgradeCommitted topics: ["upgrade_committed", admin]
                 data: { "new_wasm": BytesN<32> }
```

Upgrade events are emitted only after the corresponding authorized call has
passed validation. `UpgradeProposed` includes the computed activation ledger,
not the relative delay, so watchers can determine when the upgrade becomes
committable.

### `allowlist-token`

#### `AdminProposed`

Emitted when `propose_admin(current_admin, proposed)` records a pending admin.

```
topics: ["admin_proposed", <current: Address>, <proposed: Address>]
data: {}
```

#### `AllowAdd`

Emitted when an address is added to the allowlist.

```
topics : ["allow_add", <address: Address>]
data   : { "by": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address added to the allowlist |
| `by` | `Address` | data | Admin or compliance officer that authorized the change |

#### `AllowRemove`

Emitted when an address is removed from the allowlist. Also emitted when
`remove_from_allowlist` is called for an address that was never added — the
removal is a no-op but the event is still emitted for auditability.

```
topics : ["allow_remove", <address: Address>]
data   : { "by": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address removed from the allowlist |
| `by` | `Address` | data | Admin or compliance officer that authorized the change |

#### `AllowRenew`

Emitted when `renew_allowlist_entry(admin, addr, new_until)` extends the
expiry of an existing allowlist entry. Calls with a `new_until` in the past
are rejected and emit nothing.

```
topics : ["allow_renew", <address: Address>]
data   : { "new_until": <u64> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address whose allowlist entry was renewed |
| `new_until` | `u64` | data | New expiry timestamp (ledger timestamp) for the entry |

#### `MaxHoldersSet`

Emitted when the admin changes the maximum number of allowlist holders via
`set_max_holders(admin, new_max)`.

```
topics : ["max_holders_set", <admin: Address>]
data   : { "old_max": <u32>, "new_max": <u32> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that changed the cap |
| `old_max` | `u32` | data | Maximum holder count before the call |
| `new_max` | `u32` | data | Maximum holder count after the call |

#### `AddressFrozen`

Emitted when the admin or compliance officer calls `freeze(caller, address)`.
Freezing does not touch the address's allowlist entry.

```
topics : ["address_frozen", <caller: Address>, <address: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `caller` | `Address` | topic | Admin or compliance officer who froze the address |
| `address` | `Address` | topic | Address that can no longer send or receive |

#### `AddressUnfrozen`

Emitted when the admin or compliance officer calls `unfreeze(caller, address)`.

```
topics : ["address_unfrozen", <caller: Address>, <address: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `caller` | `Address` | topic | Admin or compliance officer who lifted the freeze |
| `address` | `Address` | topic | Address whose freeze was lifted |

#### `Clawback`

Emitted when the admin calls `clawback(admin, from, amount)` and the
underlying token's `clawback` succeeds.

```
topics : ["clawback", <admin: Address>, <from: Address>]
data   : { "amount": <i128> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin who executed the clawback |
| `from` | `Address` | topic | Address whose tokens were clawed back |
| `amount` | `i128` | data | Amount of the underlying token clawed back |

#### `Blocked`

Emitted when a `transfer` call is rejected because at least one party is
not on the allowlist. The transaction still succeeds (returns `Ok(false)`)
so that this audit event is persisted.

```
topics : ["blocked", <from: Address>, <to: Address>]
data   : { "amount": <i128> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `from` | `Address` | topic | Sender of the attempted transfer |
| `to` | `Address` | topic | Intended recipient |
| `amount` | `i128` | data | Token amount that was blocked |

> **Note — two-topic exception**: `Blocked` carries two `#[topic]` address
> fields (`from` and `to`) rather than the single-topic pattern used by the
> add/remove events. Both parties are natural filter keys for off-chain
> indexers ("show me all blocked attempts involving address X"), so placing
> both in topics is intentional and consistent with the spirit of the
> convention.

#### `AdminTransferred`

Emitted when the admin role changes hands — either immediately via
`transfer_admin(current_admin, new_admin)`, or when a proposed admin
completes the two-step `propose_admin` / `accept_admin` flow.

```
topics : ["admin_transferred", <old_admin: Address>, <new_admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `old_admin` | `Address` | topic | Admin before the transfer (loses all privileges immediately) |
| `new_admin` | `Address` | topic | Admin after the transfer |

#### `ComplianceOfficerSet`

Emitted when `set_compliance_officer(admin, officer)` assigns the
compliance-officer role.

```
topics : ["compliance_officer_set", <admin: Address>, <officer: Address>]
data   : { "previous": <Option<Address>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that made the change |
| `officer` | `Address` | topic | Newly assigned compliance officer |
| `previous` | `Option<Address>` | data | Officer that was replaced, if any |

#### `ComplianceOfficerRevoked`

Emitted when `revoke_compliance_officer(admin)` clears the compliance-officer
role. Emitted even when no officer was assigned (`previous` is `None`).

```
topics : ["compliance_officer_revoked", <admin: Address>]
data   : { "previous": <Option<Address>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that made the change |
| `previous` | `Option<Address>` | data | Officer that was revoked, if any |

#### `DelegatedAdminKeySet`

Emitted when `set_delegated_admin_key(admin, pubkey)` registers or rotates
the ed25519 key that may sign delegated admin actions.

```
topics : ["delegated_admin_key_set", <admin: Address>]
data   : { "previous": <Option<BytesN<32>>>, "pubkey": <BytesN<32>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that made the change |
| `previous` | `Option<BytesN<32>>` | data | Key that was replaced, if any |
| `pubkey` | `BytesN<32>` | data | Newly registered delegated signing key |

#### `MaxBalanceSet`

Emitted when `set_global_max_balance` or `set_address_max_balance` changes
a balance limit.

```
topics : ["max_balance_set", <admin: Address>]
data   : { "address": <Option<Address>>, "limit": <Option<i128>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that made the change |
| `address` | `Option<Address>` | data | Holder address, or `None` for global limit |
| `limit` | `Option<i128>` | data | New limit, or `None` if removed |

#### `AllowlistRootSet`

Emitted when `set_allowlist_root` publishes a new proof-mode allowlist root.

```
topics : ["allowlist_root_set", <admin: Address>]
data   : { "root": <BytesN<32>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that set the root |
| `root` | `BytesN<32>` | data | Merkle root of the proof-mode allowlist |

---

### `denylist-gate`

#### `DenyAdd`

Emitted when an address is added to the denylist. Also emitted for each
address in a batch `add_multiple_to_denylist` call.

```
topics : ["deny_add", <address: Address>]
data   : { "by": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address added to the denylist |
| `by` | `Address` | data | Admin or compliance officer that authorized the change |

#### `DenyRemove`

Emitted when an address is removed from the denylist. Also emitted when
`remove_from_denylist` is called for an address that was never added — the
removal is a no-op but the event is still emitted for auditability.

```
topics : ["deny_remove", <address: Address>]
data   : { "by": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address removed from the denylist |
| `by` | `Address` | data | Admin or compliance officer that authorized the change |

#### `DenyRenew`

Emitted when `renew_denylist_entry(admin, addr, new_until)` extends the expiry
of an existing time-limited denylist entry. The entry's `until` value is
replaced with `new_until`; the address stays denied until the new expiry.

```
topics : ["deny_renew", <address: Address>]
data   : { "until": <u64>, "by": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address whose denylist entry was renewed |
| `until` | `u64` | data | New expiry ledger sequence for the entry |
| `by` | `Address` | data | Admin or compliance officer that authorized the renewal |

#### `AdminTransferred`

Emitted when `transfer_admin(current_admin, new_admin)` reassigns the admin
role. Takes effect immediately and is not blocked by `pause`.

```
topics : ["admin_transferred", <old_admin: Address>, <new_admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `old_admin` | `Address` | topic | Admin before the transfer (loses all privileges immediately) |
| `new_admin` | `Address` | topic | Admin after the transfer |

#### `Paused`

Emitted when the admin pauses denylist mutations via `pause(admin)`.

```
topics : ["paused", <admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin address that paused the contract |

#### `Unpaused`

Emitted when the admin resumes denylist mutations via `unpause(admin)`.

```
topics : ["unpaused", <admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin address that unpaused the contract |

#### `ComplianceOfficerSet`

Emitted when `set_compliance_officer(admin, officer)` assigns the
compliance-officer role. Replaces any previously assigned officer.

```
topics : ["compliance_officer_set", <officer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `officer` | `Address` | topic | Address newly assigned the compliance-officer role |

#### `ComplianceOfficerRevoked`

Emitted when `revoke_compliance_officer(admin)` removes an assigned
compliance officer. Not emitted if no officer was assigned (the call is a
no-op).

```
topics : ["compliance_officer_revoked", <officer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `officer` | `Address` | topic | Address whose compliance-officer role was revoked |

#### `AuditLogSet`

Emitted when `set_audit_log(admin, audit_log)` configures the append-only
audit log contract that receives denylist mutation records.

```
topics : ["audit_log_set", <audit_log: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `audit_log` | `Address` | topic | Audit-log contract address now receiving records |

#### `AuditLogCleared`

Emitted when `clear_audit_log(admin)` detaches the audit log so denylist
mutations stop being recorded. Emitted even when no audit log was configured
(`previous` is `None`).

```
topics : ["audit_log_cleared", <admin: Address>]
data   : { "previous": <Option<Address>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that detached the audit log |
| `previous` | `Option<Address>` | data | Audit-log contract that was detached, if any |

#### `DenyAddSourced`

Emitted when `add_to_denylist_with_source` adds an address with a source list tag.

```
topics : ["deny_add_sourced", <address: Address>, <source: Symbol>]
data   : { "by": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address added to the denylist |
| `source` | `Symbol` | topic | Sanctions list source |
| `by` | `Address` | data | Admin or compliance officer that authorized the change |

#### `AuditLogFailed`

Emitted when the optional audit-log write fails (paused, archived, or reverting).
The denylist mutation itself still succeeds.

```
topics : ["audit_log_failed", <subject: Address>]
data   : { "kind": <Symbol> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `subject` | `Address` | topic | Address involved in the failed audit log |
| `kind` | `Symbol` | data | Type of event that failed to be logged |

#### `MultisigInitialized`

Emitted when `initialize_multisig` sets up the multisig signer set.

```
topics : ["multisig_initialized"]
data   : { "threshold": <u32>, "signer_count": <u32> }
```

| Field | Type | Description |
|---|---|---|
| `threshold` | `u32` | Required number of signers for authorization |
| `signer_count` | `u32` | Number of initial signers |

#### `SignerApproved`

Emitted when a signer approves a pending multisig action.

```
topics : ["signer_approved", <signer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `signer` | `Address` | topic | Signer that approved |

#### `SignerAdded`

Emitted when a new signer is added to the multisig set.

```
topics : ["signer_added", <signer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `signer` | `Address` | topic | Address added as signer |

#### `SignerRemoved`

Emitted when a signer is removed from the multisig set.

```
topics : ["signer_removed", <signer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `signer` | `Address` | topic | Address removed from signer set |

#### `ThresholdChanged`

Emitted when the signing threshold is updated.

```
topics : ["threshold_changed"]
data   : { "old_threshold": <u32>, "new_threshold": <u32> }
```

| Field | Type | Description |
|---|---|---|
| `old_threshold` | `u32` | Previous threshold |
| `new_threshold` | `u32` | New threshold |

---

### `jurisdiction-flag`

#### `JurisdictionSet`

Emitted when a jurisdiction code is attached to an address (or updated if
one was already set).

```
topics : ["jurisdiction_set", <address: Address>]
data   : { "code": <String>, "previous": <Vec<String>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address whose jurisdiction was set |
| `code` | `String` | data | ISO 3166-1 alpha-2 (or similar) jurisdiction code |
| `previous` | `Vec<String>` | data | Stored codes before the call (empty if none) |

> **Note — payload in data**: unlike `DenyAdd`/`AllowAdd` where the topic
> address is the entire meaningful payload, `JurisdictionSet` carries a
> `code` value that is not a natural filter key (you'd filter by address,
> then read the code from the data map). Placing `code` in the data map
> rather than as a topic is therefore intentional and consistent with the
> topic/data split convention above.

#### `IssuerTransferred`

Emitted when `transfer_issuer(current_issuer, new_issuer)` reassigns the
issuer role. Takes effect immediately, is not blocked by `pause`, and leaves
any compliance-officer assignment unchanged.

```
topics : ["issuer_transferred", <old_issuer: Address>, <new_issuer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `old_issuer` | `Address` | topic | Issuer before the transfer (loses all privileges immediately) |
| `new_issuer` | `Address` | topic | Issuer after the transfer |

#### `IssuerProposed`

Emitted when `propose_issuer(current_issuer, proposed_issuer)` records a pending issuer.

```
topics : ["issuer_proposed", <current_issuer: Address>, <proposed_issuer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `current_issuer` | `Address` | topic | Current issuer making the proposal |
| `proposed_issuer` | `Address` | topic | Proposed new issuer |

#### `IssuerProposalCancelled`

Emitted when the current issuer cancels a pending proposal via `cancel_issuer_proposal`.

```
topics : ["issuer_proposal_cancelled", <issuer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `issuer` | `Address` | topic | Issuer that cancelled the proposal |

#### `GroupSet`

Emitted when a named jurisdiction group is defined or replaced via `set_group`.

```
topics : ["group_set", <name: String>]
data   : { "codes": <Vec<String>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `name` | `String` | topic | Name of the jurisdiction group |
| `codes` | `Vec<String>` | data | ISO 3166-1 alpha-2 codes in the group |

#### `ModeSet`

Emitted when the contract-level jurisdiction mode changes via `set_mode`.

```
topics : ["mode_set"]
data   : { "mode": <JurisdictionMode> }
```

| Field | Type | Description |
|---|---|---|
| `mode` | `JurisdictionMode` | New mode (Inclusive or Exclusive) |

#### `JurisdictionExpired`

Emitted when a read encounters a flag whose `valid_until` has passed.

```
topics : ["jurisdiction_expired", <address: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address whose jurisdiction expired |

#### `JurisdictionRemoved`

Emitted when `remove_jurisdiction` clears a jurisdiction code.

```
topics : ["jurisdiction_removed", <address: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `address` | `Address` | topic | Address whose jurisdiction was removed |

#### `ComplianceOfficerSet`

Emitted when `set_compliance_officer` assigns the compliance-officer role.

```
topics : ["compliance_officer_set", <issuer: Address>]
data   : { "officer": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `issuer` | `Address` | topic | Issuer that made the change |
| `officer` | `Address` | data | Newly assigned compliance officer |

#### `ComplianceOfficerRevoked`

Emitted when `revoke_compliance_officer` removes an existing officer.

```
topics : ["compliance_officer_revoked", <issuer: Address>]
data   : { "officer": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `issuer` | `Address` | topic | Issuer that revoked the officer |
| `officer` | `Address> | data | Officer that was revoked |

---

### `circuit-breaker`

#### `Frozen`

Emitted when the admin or a guardian freezes the circuit breaker.

```
topics : ["frozen", <caller: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `caller` | `Address` | topic | Admin or guardian address that froze the contract |

#### `TimedFrozen`

Emitted by `freeze_for(caller, ledgers)`. The freeze lifts automatically once
the ledger sequence reaches `until_ledger`; `is_frozen` then returns `false`.

```
topics : ["timed_frozen", <caller: Address>]
data   : { "until_ledger": u32 }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `caller` | `Address` | topic | Admin or guardian that initiated the timed freeze |
| `until_ledger` | `u32` | data | Ledger at which the freeze automatically lifts |

#### `GuardianAdded`

Emitted when the admin adds a new guardian via `add_guardian`.

```
topics : ["guardian_added", <admin: Address>]
data   : { "guardian": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address> | topic | Admin that added the guardian |
| `guardian` | `Address` | data | Newly added guardian address |

#### `GuardianRemoved`

Emitted when the admin removes a guardian via `remove_guardian`.

```
topics : ["guardian_removed", <admin: Address>]
data   : { "guardian": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address> | topic | Admin that removed the guardian |
| `guardian` | `Address` | data | Removed guardian address |

#### `ScopeFrozen`

Emitted when `freeze_scope(caller, scope)` freezes a specific scope.

```
topics : ["scope_frozen", <caller: Address>, <scope: Symbol>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `caller` | `Address` | topic | Admin or guardian that froze the scope |
| `scope` | `Symbol` | topic | Name of the frozen scope |

#### `ScopeUnfrozen`

Emitted when `unfreeze_scope(admin, scope)` unfreezes a specific scope.

```
topics : ["scope_unfrozen", <admin: Address>, <scope: Symbol>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that unfroze the scope |
| `scope` | `Symbol` | topic | Name of the unfrozen scope |

#### `AdminTransferred`

Emitted when the admin role changes via `propose_admin` / `accept_admin`.

```
topics : ["admin_transferred", <new_admin: Address>]
data   : { "old_admin": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `new_admin` | `Address` | topic | New admin after the transfer |
| `old_admin` | `Address` | data | Admin before the transfer |

#### `Unfrozen`

Emitted when the admin unfreezes the circuit breaker. Also emitted when the
contract is not frozen — the state write is a no-op but the event is still
emitted for auditability.

```
topics : ["unfrozen", <admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin address that unfroze the contract |

#### `UpgradeProposed`

Emitted when the admin proposes a timelocked upgrade.

```
topics : ["upgrade_proposed", <admin: Address>]
data   : { new_wasm: BytesN<32>, activated_at: u64 }
```

`activated_at` is the first ledger sequence at which the upgrade can be committed.

#### `UpgradeCancelled`

Emitted when the admin cancels the pending upgrade.

```
topics : ["upgrade_cancelled", <admin: Address>]
data   : {}
```

#### `UpgradeCommitted`

Emitted when the admin installs the pending upgrade.

```
topics : ["upgrade_committed", <admin: Address>]
data   : { new_wasm: BytesN<32> }
```

---

#### `Paused` / `Unpaused`

Emitted by `pause()` and `unpause()`, which block and resume config writes
(guardian changes and admin transfer calls). They do not change the freeze state.

---

#### `Paused` / `Unpaused`

Emitted by `pause()` and `unpause()`, which block and resume config writes
(guardian changes and admin transfer calls). They do not change the freeze state.

```
topics : ["paused", <admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that paused/unpaused the contract |

---

### `compliance-aggregator`

#### `AdminSet`

Emitted when the aggregator's admin is set, either during `initialize` or
when `set_admin` replaces it.

```
topics : ["admin_set", <admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin address after the change |

#### `DenylistGateSet`

Emitted when the `denylist-gate` address is registered, either during
`initialize` (if provided) or when `set_denylist_gate` replaces it.

```
topics : ["denylist_gate_set", <gate: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `gate` | `Address` | topic | `denylist-gate` contract address now registered |

#### `JurisdictionFlagSet`

Emitted when the `jurisdiction-flag` address is registered, either during
`initialize` (if provided) or when `set_jurisdiction_flag` replaces it.

```
topics : ["jurisdiction_flag_set", <flag: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `flag` | `Address` | topic | `jurisdiction-flag` contract address now registered |

#### `CircuitBreakerSet`

Emitted when the `circuit-breaker` address is registered, either during
`initialize` (if provided) or when `set_circuit_breaker` replaces it.

```
topics : ["circuit_breaker_set", <breaker: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `breaker` | `Address` | topic | `circuit-breaker` contract address now registered |

#### `UpgradePerformed`

Emitted when the admin swaps the contract's WASM via `upgrade`. Emitted
before the WASM swap so the upgrade is visible to indexers.

```
topics : ["upgrade_performed", <admin: Address>]
data   : { "new_wasm_hash": <BytesN<32>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that authorized the upgrade |
| `new_wasm_hash` | `BytesN<32>` | data | Hash of the WASM the contract is upgraded to |

#### `Paused` / `Unpaused`

Emitted by `pause` and `unpause` respectively. These are raw events published
via `env.events().publish((), Symbol)` rather than `#[contractevent]` structs,
so they carry an empty topic vector and the event name as the data payload.

```
topics : []
data   : "Paused" | "Unpaused"   (Symbol)
```

> **Note — no topics**: because these events have no address topic, they
> cannot be filtered by address. Index them by contract address and by the
> `data` symbol. This shape differs from every other event in this file.

#### `AllowlistTokenSet`

Emitted when the `allowlist-token` address is registered or replaced via `set_allowlist`.

```
topics : ["allowlist_token_set", <allowlist: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `allowlist` | `Address` | topic | `allowlist-token` contract address now registered |

#### `DenylistGateCleared`

Emitted when `clear_denylist_gate` unregisters the denylist-gate check.

```
topics : ["denylist_gate_cleared", <previous: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `previous` | `Address` | topic | Denylist-gate address that was cleared |

#### `JurisdictionFlagCleared`

Emitted when `clear_jurisdiction_flag` unregisters the jurisdiction-flag check.

```
topics : ["jurisdiction_flag_cleared", <previous: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `previous` | `Address` | topic | Jurisdiction-flag address that was cleared |

---

### `policy-engine`

#### `PolicyCreated`

Emitted by `create_policy` when a named policy is created.

```
topics : ["policy_created", <policy_id: Symbol>]
data   : { "admin": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `policy_id` | `Symbol` | topic | Id (name) of the new policy |
| `admin` | `Address` | data | Admin that created the policy |

#### `PolicyRemoved`

Emitted by `remove_policy` when a named policy is removed.

```
topics : ["policy_removed", <policy_id: Symbol>]
data   : { "admin": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `policy_id` | `Symbol` | topic | Id (name) of the removed policy |
| `admin` | `Address` | data | Admin that removed the policy |

#### `PolicyAdminChanged`

Emitted by `set_policy_admin` when a named policy's admin changes.

```
topics : ["policy_admin_changed", <policy_id: Symbol>]
data   : { "new_admin": <Address>, "old_admin": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `policy_id` | `Symbol` | topic | Id (name) of the policy |
| `old_admin` | `Address` | data | Policy admin before the call |
| `new_admin` | `Address` | data | Policy admin after the call |

#### `Paused`

Emitted by `pause`. Nothing is emitted if the engine is already paused.

```
topics : ["paused", <admin: Address>]
data   : {}
```

#### `Unpaused`

Emitted by `unpause`. Nothing is emitted if the engine is not paused.

```
topics : ["unpaused", <admin: Address>]
data   : {}
```

#### `UpgradePerformed`

Emitted whenever the contract is upgraded to a new WASM implementation,
for on-chain auditability of the upgrade path.

```
topics : ["upgrade_performed", <admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that authorized the upgrade |

#### `PolicyResult`

Emitted by `evaluate` regardless of the pass/fail outcome so that
off-chain compliance tooling can build a full audit trail even when the
policy passes.

```
topics : ["policy_result", <passed: bool>]
data   : { "from": <Address>, "to": <Address>, "code": <Symbol> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `passed` | `bool` | topic | Whether the policy passed |
| `from` | `Address` | data | Sender address |
| `to` | `Address` | data | Recipient address |
| `code` | `Symbol` | data | Reason code (e.g. "OK", "DENYLISTED") |

---

### `audit-log`

#### `ComplianceEvent`

Emitted on every successful `record` call so off-chain indexers can track
events without having to read persistent storage.

```
topics : ["compliance_event", <kind: Symbol>, <subject: Address>]
data   : { "source": <Address>, "detail": <String> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `kind` | `Symbol` | topic | Type of compliance event |
| `subject` | `Address` | topic | Address involved in the event |
| `source` | `Address` | data | Contract that recorded the event |
| `detail` | `String` | data | Human-readable details |

#### `WriterAdded`

Emitted when a writer is added to the allowlist via `add_writer`.

```
topics : ["writer_added", <admin: Address>, <writer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that added the writer |
| `writer` | `Address` | topic | Newly added writer address |

#### `WriterRemoved`

Emitted when a writer is removed from the allowlist via `remove_writer`.

```
topics : ["writer_removed", <admin: Address>, <writer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that removed the writer |
| `writer` | `Address> | topic | Removed writer address |

#### `UpgradeProposed`

Emitted when an upgrade is proposed.

```
topics : ["upgrade_proposed", <admin: Address>]
data   : { "new_wasm": <BytesN<32>>, "activated_at": <u64> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that proposed the upgrade |
| `new_wasm` | `BytesN<32>` | data | Hash of the new WASM |
| `activated_at` | `u64` | data | Ledger at which upgrade can be committed |

#### `UpgradeCancelled`

Emitted when a pending upgrade is cancelled.

```
topics : ["upgrade_cancelled", <admin: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that cancelled the upgrade |

#### `UpgradeCommitted`

Emitted when a pending upgrade is committed.

```
topics : ["upgrade_committed", <admin: Address>]
data   : { "new_wasm": <BytesN<32>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `admin` | `Address` | topic | Admin that committed the upgrade |
| `new_wasm` | `BytesN<32>` | data | Hash of the committed WASM |

Admin transfer events:

#### `AdminProposed`

Emitted when a new admin is proposed via `propose_admin`.

```
topics : ["admin_proposed", <current: Address>]
data   : { "proposed": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `current` | `Address` | topic | Current admin making the proposal |
| `proposed` | `Address` | data | Proposed new admin |

#### `AdminProposalCancelled`

Emitted when a pending proposal is cancelled via `cancel_admin_proposal`.

```
topics : ["admin_proposal_cancelled", <current: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `current` | `Address` | topic | Current admin that cancelled the proposal |

#### `AdminTransferred`

Emitted when the proposed admin accepts via `accept_admin`.

```
topics : ["admin_transferred", <new_admin: Address>]
data   : { "old_admin": <Address> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `new_admin` | `Address> | topic | New admin after the transfer |
| `old_admin` | `Address` | data | Admin before the transfer |

---

---

### `multisig-admin`

#### `SignerAdded`

Emitted when a new signer is added to the set.

```
topics : ["signer_added", <signer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `signer` | `Address` | topic | Address added as signer |

#### `SignerRemoved`

Emitted when a signer is removed from the set.

```
topics : ["signer_removed", <signer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `signer` | `Address` | topic | Address removed from signer set |

#### `ThresholdSet`

Emitted when the signing threshold is updated.

```
topics : ["threshold_set"]
data   : { "threshold": <u32> }
```

| Field | Type | Description |
|---|---|---|
| `threshold` | `u32` | New required signature count |

#### `AuthOk`

Emitted on every successful `__check_auth` call.

```
topics : ["auth_ok"]
data   : { "valid_count": <u32>, "threshold": <u32> }
```

| Field | Type | Description |
|---|---|---|
| `valid_count` | `u32` | Number of valid signatures |
| `threshold` | `u32` | Required threshold |

#### `ContractPausedEvent`

Emitted when the contract is paused.

```
topics : ["paused"]
data   : {}
```

#### `ContractUnpausedEvent`

Emitted when the contract is unpaused.

```
topics : ["unpaused"]
data   : {}
```

#### `Upgraded`

Emitted when the contract is upgraded to a new WASM.

```
topics : ["upgraded"]
data   : { "new_wasm_hash": <BytesN<32>> }
```

| Field | Type | Description |
|---|---|---|
| `new_wasm_hash` | `BytesN<32>` | Hash of the new WASM |

#### `ProposalCreated`

Emitted when a new proposal is created.

```
topics : ["proposal_created", <id: u64>]
data   : { "expiry": <u32>, "payload_hash": <BytesN<32>>, "description_hash": <Option<BytesN<32>>> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `id` | `u64` | topic | Unique proposal identifier |
| `expiry` | `u32` | data | Expiry ledger for the proposal |
| `payload_hash` | `BytesN<32>` | data | Hash of the proposed call |
| `description_hash` | `Option<BytesN<32>>` | data | Hash of the proposal description |

#### `ProposalApproved`

Emitted when a signer approves a proposal.

```
topics : ["proposal_approved", <id: u64>, <signer: Address>]
data   : { "approvals": <u32> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `id` | `u64` | topic | Proposal identifier |
| `signer` | `Address` | topic | Signer that approved |
| `approvals` | `u32` | data | New approval count |

#### `ProposalUnapproved`

Emitted when a signer removes their approval from a proposal.

```
topics : ["proposal_unapproved", <id: u64>, <signer: Address>]
data   : { "approvals": <u32> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `id` | `u64` | topic | Proposal identifier |
| `signer` | `Address` | topic | Signer that unapproved |
| `approvals` | `u32` | data | New approval count |

#### `ProposalCancelled`

Emitted when a proposal is cancelled.

```
topics : ["proposal_cancelled", <id: u64>, <signer: Address>]
data   : {}
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `id` | `u64` | topic | Cancelled proposal identifier |
| `signer` | `Address` | topic | Signer that cancelled |

#### `ProposalExecuted`

Emitted when a proposal is successfully executed.

```
topics : ["proposal_executed"]
data   : { "proposal_id": <u64> }
```

| Field | Type | Description |
|---|---|---|
| `proposal_id` | `u64` | Executed proposal identifier |

#### `ExecutionDelaySet`

Emitted when the execution delay is changed.

```
topics : ["execution_delay_set"]
data   : { "delay": <u32> }
```

| Field | Type | Description |
|---|---|---|
| `delay` | `u32` | New execution delay in ledgers |

#### `SignerWeightSet`

Emitted when a signer's weight is set (weighted multisig mode).

```
topics : ["signer_weight_set", <signer: Address>]
data   : { "weight": <u32> }
```

| Field | Type | Placement | Description |
|---|---|---|---|
| `signer` | `Address` | topic | Signer whose weight was set |
| `weight` | `u32` | data | New weight for the signer |

#### `MigratedToWeighted`

Emitted when the contract is migrated to weighted multisig mode.

```
topics : ["migrated_to_weighted"]
data   : { "total_weight": <u32> }
```

| Field | Type | Description |
|---|---|---|
| `total_weight` | `u32` | Total weight of all signers |

---

## Cross-contract event ordering guarantees

There are none. Each contract emits events only for its own state changes.
If a caller invokes both `denylist-gate` and `jurisdiction-flag` in the same
transaction, events from both contracts will appear in that transaction's
event list in invocation order, but each contract's events are independent.

---

## For indexer authors

To subscribe to all compliance events in this repo, index by:

1. **Contract address** — each deployed instance has a fixed address.
2. **First topic (event name symbol)** — use the table above; all event
   names are stable across versions of these contracts.
3. **Second topic (address)** — available on every event; lets you filter
   to all events touching a given user address across event types.

For `Blocked` events, a third topic (`to` address) is also available.
