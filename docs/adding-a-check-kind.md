# Adding a New Check Kind to Policy Engine

This tutorial walks you through adding a new compliance check kind to the `policy-engine` contract. By the end you will have a new `CheckKind` variant, a check contract implementation, validation wiring, tests, and updated docs.

> **Prerequisites:** Read [`DESIGN_COMPLIANCE_CHECK_TRAIT.md`](../DESIGN_COMPLIANCE_CHECK_TRAIT.md) first. It explains the `ComplianceCheck` trait design, the `interface_version` handshake, and why checks are wrapped in single-tuple structs.

---

## 1. Understand the existing `CheckKind` enum

Open `contracts/policy-engine/src/lib.rs` and locate the `CheckKind` enum. It looks roughly like this:

```rust
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckKind {
    AmountLimit(AmountLimitCheck),
    Allowlist(AllowlistCheck),
    Denylist(DenylistCheck),
    // ...
}
```

Key facts:

- **Every variant is a single-tuple wrapper** around a `#[contracttype]` struct (e.g. `AmountLimit(AmountLimitCheck)`). The Soroban SDK does **not** support named-field enum variants in `#[contracttype]` enums, so you must always wrap a struct rather than writing `AmountLimit { max: i128 }`.
- Each wrapper struct holds the check contract's address plus any per-policy configuration.
- The `ComplianceCheck` trait (see `DESIGN_COMPLIANCE_CHECK_TRAIT.md`) defines the contract interface every check must implement:
  - `interface_version() -> u32`
  - `run_check(...) -> CheckResult` (or the project's equivalent result type)
- The policy engine verifies compatibility by comparing the check contract's reported `interface_version` against the constant `CHECK_INTERFACE_VERSION` in `lib.rs`. A mismatch must be rejected at registration time.

Before writing code, confirm the current value of `CHECK_INTERFACE_VERSION` and the exact signature of `run_check` in the existing check contracts (e.g. `contracts/amount-limit-check/src/lib.rs`). Copy the pattern from the most recently added check.

---

## 2. Define the wrapper struct and `CheckKind` variant

In `contracts/policy-engine/src/lib.rs`:

1. Add a new `#[contracttype]` struct for your check's configuration:

```rust
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MyNewCheck {
    pub check_address: Address,
    // add any per-policy config fields here, e.g.:
    pub threshold: i128,
}
```

2. Add a single-tuple variant to `CheckKind`:

```rust
pub enum CheckKind {
    AmountLimit(AmountLimitCheck),
    Allowlist(AllowlistCheck),
    Denylist(DenylistCheck),
    MyNew(MyNewCheck), // <-- new variant
}
```

> **Reminder:** Do **not** write `MyNew { check_address: Address }`. Soroban's `#[contracttype]` macro rejects named-field enum variants. Always wrap a struct.

---

## 3. Declare the check client and implement the match arms

Still in `contracts/policy-engine/src/lib.rs`, declare a local `#[contractclient]` for the new check contract so the policy engine can call it:

```rust
#[contractclient(name = "MyNewCheckClient")]
pub trait MyNewCheckInterface {
    fn interface_version(env: Env) -> u32;
    fn run_check(env: Env, /* args matching your check */) -> CheckResult;
}
```

Then update every `match` on `CheckKind` in the policy engine. At minimum you will touch:

- **`verify_check_interface`** — call `interface_version()` on the check contract and compare to `CHECK_INTERFACE_VERSION`:

```rust
CheckKind::MyNew(check) => {
    let client = MyNewCheckClient::new(&env, &check.check_address);
    let version = client.interface_version();
    if version != CHECK_INTERFACE_VERSION {
        return Err(Error::IncompatibleCheckInterface);
    }
}
```

- **`run_check`** — dispatch to the check contract:

```rust
CheckKind::MyNew(check) => {
    let client = MyNewCheckClient::new(&env, &check.check_address);
    client.run_check(&/* args */)
}
```

- **`check_kind_symbol`** — return a stable symbol used for indexing/events:

```rust
CheckKind::MyNew(_) => Symbol::short("my_new"),
```

Search the file for `CheckKind::Denylist` (or any existing variant) to find every match site that needs a new arm. The compiler will flag any you miss.

---

## 4. Wire the check into registration and validation

Locate `add_check` and `add_check_to_policy` in `contracts/policy-engine/src/lib.rs`.

- **`add_check`**: ensure the new variant passes through the same validation path as existing checks — in particular, call `verify_check_interface` so an incompatible `interface_version` is rejected before the check is stored.
- **`add_check_to_policy`**: if there is per-policy validation (e.g. checking that the check address is registered, or that the policy's check count does not exceed `MAX_CHECKS`), make sure the new variant is handled. If `MAX_CHECKS` is enforced by counting `CheckKind` entries, no change is needed; if there is an explicit match, add your variant.
- **Interface-version handling**: if `CHECK_INTERFACE_VERSION` was bumped for this change, update the constant and note it in `CHANGELOG.md`. If the new check conforms to the existing version, no bump is required.

---

## 5. Add tests

### Unit tests — `contracts/policy-engine/src/test.rs`

Add tests covering:

1. **Happy path** — register the new check via `add_check`, attach it with `add_check_to_policy`, and assert `run_check` returns the expected result.
2. **Failure reason codes** — configure the check to fail and assert the specific error/reason code returned by the policy engine.
3. **Incompatible interface version** — deploy a mock check contract that returns a different `interface_version` and assert `add_check` fails with `Error::IncompatibleCheckInterface`.

Use the existing test helpers and mock check contracts in `test.rs` as templates. For the incompatible-version test, you can reuse or adapt an existing mock that returns a hardcoded version.

### Integration tests — `contracts/policy-engine/src/integration_test.rs`

Add an end-to-end test that deploys the real check contract alongside the policy engine, registers the check, attaches it to a policy, and exercises a full check run. Mirror the structure of the existing integration tests for `AmountLimit` or `Allowlist`.

### Run the tests

```bash
cargo test -p policy-engine
```

Fix any failures before proceeding. Also run the full workspace test suite if your change touches shared types:

```bash
cargo test --workspace
```

---

## 6. Regenerate docs and update the changelog

Regenerate the contract interface documentation:

```bash
./scripts/regenerate-docs.sh
```

Commit the regenerated files under `docs/` (or wherever the script writes them).

Update `CHANGELOG.md` under the `policy-engine` heading. Add an entry describing the new check kind, for example:

```markdown
### policy-engine
- Added `MyNew` check kind (`CheckKind::MyNew`) with interface version validation.
```

---

## Checklist of files touched

- [ ] `contracts/policy-engine/src/lib.rs` — new wrapper struct, `CheckKind` variant, `#[contractclient]`, match arms (`verify_check_interface`, `run_check`, `check_kind_symbol`), registration/validation wiring
- [ ] `contracts/policy-engine/src/test.rs` — unit tests (happy path, failure reason codes, incompatible interface version)
- [ ] `contracts/policy-engine/src/integration_test.rs` — end-to-end integration test
- [ ] `contracts/<your-check>/src/lib.rs` — the check contract itself (if new)
- [ ] `docs/` — regenerated interface docs from `./scripts/regenerate-docs.sh`
- [ ] `CHANGELOG.md` — entry under the `policy-engine` heading

---

## Quick reference commands

```bash
# Run policy-engine tests
cargo test -p policy-engine

# Run the full workspace
cargo test --workspace

# Regenerate interface docs
./scripts/regenerate-docs.sh