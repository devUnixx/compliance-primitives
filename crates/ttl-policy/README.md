# ttl-policy

Single source of truth for storage TTL policy across compliance contracts.

## Purpose

Soroban contract storage entries expire unless their TTL is extended. If a
compliance contract lets a critical entry lapse, the contract can fail open
(e.g. a denylist entry silently disappearing) or lose state that callers rely
on. To avoid contributors picking TTLs ad hoc, this crate centralises the
recommended thresholds and extension targets so every contract uses the same
values.

The constants here are derived from the storage layout documented in
`docs/STORAGE_LAYOUT.md` and are intended to be imported rather than
re-declared.

## Usage

Add the crate as a dependency and reference the constants when extending
storage TTLs:

```rust
use ttl_policy::{
    DENYLIST_ENTRY_TTL_EXTEND_TO, DENYLIST_ENTRY_TTL_THRESHOLD, TTL_EXTEND_TO,
    TTL_THRESHOLD,
};

// Standard instance / persistent entry
env.storage().persistent().extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);

// Denylist entry
env.storage()
    .persistent()
    .extend_ttl(&denylist_key, DENYLIST_ENTRY_TTL_THRESHOLD, DENYLIST_ENTRY_TTL_EXTEND_TO);
```

`*_THRESHOLD` is the remaining-TTL floor below which an entry must be
extended; `*_EXTEND_TO` is the TTL the entry is extended to once the threshold
is crossed.

## Recommended TTL values

| Storage type / data category | Threshold constant | Threshold (ledgers) | Threshold (~time) | Extend-to constant | Extend-to (ledgers) | Extend-to (~time) |
| --- | --- | --- | --- | --- | --- | --- |
| Standard instance / persistent entries | `TTL_THRESHOLD` | 120,960 | ~7 days | `TTL_EXTEND_TO` | 1,555,200 | ~90 days |
| Denylist entries | `DENYLIST_ENTRY_TTL_THRESHOLD` | 3,155,760 | ~182 days | `DENYLIST_ENTRY_TTL_EXTEND_TO` | 6,311,520 | ~365 days |

Time estimates assume ~5 second ledger close times.

## When to bump / extend

- Extend an entry whenever its remaining TTL drops to or below the matching
  `*_THRESHOLD`. Contracts should perform this check on every read/write path
  that touches the entry.
- Never extend below the `*_EXTEND_TO` target; doing so forces more frequent
  extensions and increases the chance of an entry lapsing between calls.
- If a new storage category is introduced, add its constants here and update
  the table above rather than hard-coding values in the contract.

## Why denylist entries use a longer TTL

Denylist entries are safety-critical: if one expires, the contract may treat a
previously blocked address as allowed, i.e. it fails open. The denylist TTLs
are therefore set substantially longer (~182 day threshold, ~365 day
extend-to) than standard entries so that even infrequently touched denylist
records remain live between maintenance windows and cannot silently disappear.
</｜｜DSML｜｜ parameter>
</｜｜DSML｜｜ invoke>
</｜｜DSML｜｜ calls>