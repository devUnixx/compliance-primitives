# jurisdiction-flag

An issuer-controlled mapping from addresses to jurisdiction codes.

| Method | Purpose |
| --- | --- |
| `initialize(issuer)` | Configure the issuer. |
| `get_issuer() -> Address` | Read the configured issuer. |
| `set_jurisdiction(issuer, address, code)` | Set or replace an address jurisdiction. |
| `set_jurisdiction_until(issuer, address, code, valid_until)` | Set or replace a jurisdiction with an inclusive ledger expiry. |
| `add_jurisdiction(issuer, address, code)` | Add a jurisdiction code without replacing existing codes. |
| `set_multiple_jurisdictions(caller, entries)` | Set codes for multiple addresses; issuer or compliance officer may call. |
| `set_mode(issuer, mode)` | Set the list interpretation mode: allow mode or block mode. |
| `get_mode() -> Mode` | Read the current mode. |
| `propose_upgrade(issuer, new_wasm_hash, delay_ledgers)` | Propose an issuer-only upgrade with at least 17,280 ledgers of delay. |
| `commit_upgrade(issuer)` | Commit a pending upgrade after its delay. |
| `cancel_upgrade(issuer)` | Cancel a pending upgrade proposal. |
| `get_jurisdiction(address)` | Read the current code and expiry state. |
| `is_permitted_jurisdiction(address, allowed_codes) -> bool` | Read whether an address matches an allowed code. |

The compliance officer can also call `set_jurisdiction`,
`set_jurisdiction_until`, `add_jurisdiction`, and
`set_multiple_jurisdictions`. Removal, pause, issuer management, and upgrade
operations remain issuer-only. The immediate `upgrade` entry point has been
removed.

## Allow mode vs block mode

`set_mode` controls how the stored jurisdiction codes are interpreted when
`is_permitted_jurisdiction` is evaluated. Only the issuer may call `set_mode`.

- **Allow mode** (the default): the listed jurisdiction codes are the
  *permitted* set. An address is permitted only when its jurisdiction code is
  present in the allowed list. Addresses with no jurisdiction code, or with a
  code not in the list, are denied.
- **Block mode**: the listed jurisdiction codes are the *denied* set. An
  address is permitted unless its jurisdiction code appears in the blocked
  list. Addresses with no jurisdiction code are permitted, because they do not
  match any blocked code.

The mode is stored on the contract and applies to every subsequent
`is_permitted_jurisdiction` call. Switching modes does not rewrite the stored
per-address codes; it only changes how they are compared against the list
passed to `is_permitted_jurisdiction`.

### Empty-code behavior

- In **allow mode**, an empty `allowed_codes` list permits no address, and an
  address with no stored jurisdiction code is never permitted.
- In **block mode**, an empty `allowed_codes` list blocks no address, so every
  address is permitted; an address with no stored jurisdiction code is
  permitted as well.

### Allow mode example

```rust
// Default mode is allow mode; set it explicitly for clarity.
client.set_mode(&issuer, &Mode::Allow);

// Permit addresses in jurisdictions US and CA.
client.set_jurisdiction(&issuer, &alice, &code("US"));
client.set_jurisdiction(&issuer, &bob, &code("CA"));
client.set_jurisdiction(&issuer, &carol, &code("KP"));

// Only US and CA are allowed.
let allowed = vec![code("US"), code("CA")];
assert!(client.is_permitted_jurisdiction(&alice, &allowed)); // US -> permitted
assert!(client.is_permitted_jurisdiction(&bob, &allowed));   // CA -> permitted
assert!(!client.is_permitted_jurisdiction(&carol, &allowed)); // KP -> denied

// An address with no jurisdiction code is denied in allow mode.
assert!(!client.is_permitted_jurisdiction(&dave, &allowed));

// An empty allow list permits nobody.
assert!(!client.is_permitted_jurisdiction(&alice, &vec![]));
```

### Block mode example

```rust
client.set_mode(&issuer, &Mode::Block);

// Block addresses in sanctioned jurisdictions KP and IR.
client.set_jurisdiction(&issuer, &carol, &code("KP"));
client.set_jurisdiction(&issuer, &erin, &code("IR"));
client.set_jurisdiction(&issuer, &alice, &code("US"));

let blocked = vec![code("KP"), code("IR")];
assert!(!client.is_permitted_jurisdiction(&carol, &blocked)); // KP -> denied
assert!(!client.is_permitted_jurisdiction(&erin, &blocked));  // IR -> denied
assert!(client.is_permitted_jurisdiction(&alice, &blocked));  // US -> permitted

// An address with no jurisdiction code is permitted in block mode.
assert!(client.is_permitted_jurisdiction(&dave, &blocked));

// An empty block list denies nobody.
assert!(client.is_permitted_jurisdiction(&carol, &vec![]));
```

### Choosing a mode

Use **allow mode** when the set of acceptable jurisdictions is small and
explicit (for example, a short list of licensed regions). Use **block mode**
when most jurisdictions are acceptable and only a few must be excluded (for
example, sanctions lists). Because the default is allow mode, a freshly
initialized contract denies every address until jurisdictions are assigned and
an allow list is supplied.