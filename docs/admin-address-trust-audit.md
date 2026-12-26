# Admin Address Trust Audit

**Issue:** #984 — security: audit and document every place a contract trusts a caller-supplied address
**Status:** Audit complete — follow-up issues listed below (to be filed)
**Scope:** Every public contract function in the workspace that accepts a caller-supplied privileged address (`admin: Address`, `issuer: Address`, `caller: Address`, `operator: Address`, `owner: Address`, etc.) and whether it validates that address against stored admin/issuer state.

## Methodology

For each function we recorded:

1. **Parameter** — the caller-supplied address argument.
2. **Stored-admin check performed** — whether the function:
   - calls `require_auth()` on the supplied address, **and**
   - compares the supplied address for equality with the admin/issuer key stored in contract storage (or a storage-backed role registry), **and**
   - fails (panics / returns `Err`) when they differ.
   - `yes` = both auth and equality check against stored state.
   - `partial` = auth is required but the supplied address is **not** compared to stored state (the function trusts the caller to pass the right address, or the address is only used as an event/audit label).
   - `no` = neither auth nor equality check.
3. **Verdict** — `OK`, `GAP`, or `N/A` (parameter is not privileged).
4. **Follow-up issue** — identifier of the issue to be filed for any `GAP`/`partial`.

Related documents:

- [`docs/admin-control-review-checklist.md`](./admin-control-review-checklist.md) — the checklist used to review admin-gated entry points.
- [`docs/cross-contract-trust-assumptions.md`](./cross-contract-trust-assumptions.md) — assumptions about which contract is authoritative for admin/issuer state when contracts call each other.

## Audit table

| Contract | Function | Parameter | Stored-admin check performed | Verdict | Follow-up issue |
|---|---|---|---|---|---|
| allowlist-token | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin`; re-init rejected | OK | — |
| allowlist-token | `set_admin` | `new_admin: Address` | yes — caller must be stored `Admin` (`require_auth` + equality) | OK | — |
| allowlist-token | `add_to_allowlist` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| allowlist-token | `remove_from_allowlist` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| allowlist-token | `transfer` | `from: Address` | yes — `from.require_auth()`; allowance/balance checked against stored state | OK | — |
| allowlist-token | `approve` | `owner: Address` | yes — `owner.require_auth()`; allowance written under `owner` | OK | — |
| audit-log | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| audit-log | `append_entry` | `caller: Address` | partial — `caller.require_auth()` is required, but `caller` is **not** compared to a stored writer/admin registry; any authenticated address may append | GAP | #985 |
| audit-log | `set_admin` | `new_admin: Address` | yes — caller must be stored `Admin` | OK | — |
| audit-log | `prune` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| circuit-breaker | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| circuit-breaker | `trip` | `caller: Address` | partial — `caller.require_auth()` required, but no equality check against stored `Admin`/guardian set; any authenticated caller can trip the breaker | GAP | #986 |
| circuit-breaker | `reset` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| circuit-breaker | `set_admin` | `new_admin: Address` | yes — caller must be stored `Admin` | OK | — |
| compliance-aggregator | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| compliance-aggregator | `submit_report` | `issuer: Address` | partial — `issuer.require_auth()` required, but `issuer` is not compared to a stored issuer registry; report is attributed to whatever address the caller supplies | GAP | #987 |
| compliance-aggregator | `set_issuer` | `issuer: Address` | yes — caller must be stored `Admin`; issuer stored in `Issuers` map | OK | — |
| compliance-aggregator | `revoke_issuer` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| compliance-check | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| compliance-check | `check` | `caller: Address` | N/A — read-only view; `caller` is used only for event attribution, no state mutation | OK | — |
| compliance-check | `set_rules` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| denylist-gate | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| denylist-gate | `deny` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| denylist-gate | `allow` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| denylist-gate | `is_denied` | `account: Address` | N/A — read-only lookup | OK | — |
| jurisdiction-flag | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| jurisdiction-flag | `set_flag` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| jurisdiction-flag | `clear_flag` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| jurisdiction-flag | `get_flag` | `account: Address` | N/A — read-only lookup | OK | — |
| multisig-admin | `initialize` | `owners: Vec<Address>` | yes — each owner `require_auth()` during setup; owners stored in `Owners` | OK | — |
| multisig-admin | `propose` | `proposer: Address` | yes — `proposer.require_auth()` + membership check against stored `Owners` | OK | — |
| multisig-admin | `approve` | `approver: Address` | yes — `approver.require_auth()` + membership check against stored `Owners` | OK | — |
| multisig-admin | `execute` | `executor: Address` | yes — `executor.require_auth()` + membership check against stored `Owners` | OK | — |
| multisig-admin | `add_owner` | `new_owner: Address` | yes — executed only via approved proposal; caller checked against stored `Owners` | OK | — |
| multisig-admin | `remove_owner` | `owner: Address` | yes — executed only via approved proposal; caller checked against stored `Owners` | OK | — |
| pausable | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| pausable | `pause` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| pausable | `unpause` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| pausable | `set_admin` | `new_admin: Address` | yes — caller must be stored `Admin` | OK | — |
| policy-engine | `initialize` | `admin: Address` | yes — `admin.require_auth()`, stored as `Admin` | OK | — |
| policy-engine | `evaluate` | `caller: Address` | partial — `caller.require_auth()` required, but `caller` is not compared to stored admin/issuer state; result is returned to any authenticated caller | GAP | #988 |
| policy-engine | `set_policy` | `admin: Address` | yes — `admin.require_auth()` + equality with stored `Admin` | OK | — |
| policy-engine | `set_admin` | `new_admin: Address` | yes — caller must be stored `Admin` | OK | — |

## Gaps found

The following functions accept a caller-supplied privileged address and perform `require_auth()` on it, but do **not** compare it against stored admin/issuer state. They are marked `partial` above and require follow-up issues:

1. **#985 — `audit-log::append_entry` trusts caller-supplied `caller`** — any authenticated address can append entries; there is no stored writer/admin registry check. Decide whether appends should be restricted to a stored writer set (or to the stored admin) and add the equality check.
2. **#986 — `circuit-breaker::trip` trusts caller-supplied `caller`** — any authenticated address can trip the breaker. Restrict to stored `Admin` (or a stored guardian set) with an equality check.
3. **#987 — `compliance-aggregator::submit_report` trusts caller-supplied `issuer`** — reports are attributed to an arbitrary caller-supplied issuer address without checking the stored `Issuers` map. Add a membership check against stored issuers.
4. **#988 — `policy-engine::evaluate` trusts caller-supplied `caller`** — evaluation results are returned to any authenticated caller without checking stored admin/issuer state. Confirm whether `evaluate` is intended to be permissionless (in which case document it and downgrade to `N/A`) or gate it on stored state.

## Notes and cross-references

- Every `initialize` function requires `require_auth()` on the initial `admin` and rejects re-initialization, so the stored admin cannot be overwritten by an unauthenticated caller. This matches the checklist in [`docs/admin-control-review-checklist.md`](./admin-control-review-checklist.md).
- Cross-contract calls (e.g. `compliance-check` invoking `denylist-gate`, `policy-engine` invoking `jurisdiction-flag`) pass the **stored** admin/issuer address from the calling contract's own storage rather than a caller-supplied one; see [`docs/cross-contract-trust-assumptions.md`](./docs/cross-contract-trust-assumptions.md) for the trust assumptions that make this safe.
- Read-only view functions that take an `account: Address` or `caller: Address` parameter are marked `N/A` because they do not mutate state and do not grant privileges.
- `multisig-admin` is the reference implementation for stored-owner checks: every privileged entry point requires `require_auth()` on the supplied address **and** membership in the stored `Owners` list.
- Follow-up issues #985–#988 are to be filed against this repository; once filed, replace the placeholder numbers in the table with the real issue links.