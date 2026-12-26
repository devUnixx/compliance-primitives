# allowlist-token

A SEP-41-compatible token wrapper that gates transfers against an on-chain allowlist.

| Method | Purpose |
| --- | --- |
| `initialize(admin, token)` | Configure the administrator and underlying token. |
| `get_admin() -> Address` | Read the configured administrator. |
| `add_to_allowlist(admin, address, expiration_ledger: Option<u32>)` | Add an address to the allowlist. With `Some(n)` the entry auto-expires after ledger `n` (valid while sequence `<= n`); `None` never expires. |
| `add_multiple_to_allowlist(admin, addresses, expiration_ledger: Option<u32>)` | Add up to `MAX_BATCH_SIZE` addresses with one optional expiration ledger. |
| `remove_from_allowlist(admin, address)` | Remove an address from the allowlist. |
| `remove_multiple_from_allowlist(admin, addresses)` | Remove up to `MAX_BATCH_SIZE` addresses. |
| `renew_allowlist_entry(admin, address, new_until)` | Extend the expiration ledger of an existing allowlist entry to `new_until` without re-adding it. Rejects timestamps in the past. Emits an allowlist-renewal event carrying the address and the new expiration ledger. |
| `is_allowed(address) -> bool` | Read whether an address is currently allowed. Expired entries read as `false`. |
| `get_allowlist_entry(address) -> Option<AllowlistEntry>` | Read the raw stored entry, including its `expiration_ledger`. |
| `set_max_holders(admin, max_holders)` | Update the maximum number of allowlisted holders. Rejects values below the current `holder_count` with `MaxHoldersBelowCurrentCount`. Emits a max-holders-changed event carrying the old and new values. |
| `transfer(from, to, amount)` | Transfer only when the compliance policy permits it. |

## Errors

| Error | Meaning |
| --- | --- |
| `MaxHoldersBelowCurrentCount` | Returned by `set_max_holders` when the requested cap is lower than the number of addresses currently on the allowlist. |

## Events

| Event | Payload |
| --- | --- |
| Allowlist entry renewed | `address`, `new_until` |
| Max holders changed | `old_max_holders`, `new_max_holders` |

This is a reference interface; confirm the deployed contract configuration before invoking write methods.
