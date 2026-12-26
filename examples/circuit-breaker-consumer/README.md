# circuit-breaker-consumer

Minimal example token that calls `circuit-breaker.is_frozen()` before every transfer.

## Pattern

This example demonstrates the emergency-stop integration: resolve the breaker's address from storage, ask it whether it is frozen, and fail the transfer before any balance is touched if it is.

The contract uses a `#[contractclient]` trait to call the primitive via a cross-contract call, avoiding linking its implementation into the same wasm binary.

## Scoped freeze demonstration

The example also shows how `freeze_scope` can block a single operation without freezing the whole contract. Instead of flipping the global freeze switch, the caller opens a scope around one operation:

```rust
breaker.freeze_scope(&env, &scope_id);
// ... perform the guarded operation ...
breaker.release_scope(&env, &scope_id);
```

While the scope is active, only operations that check that scope are rejected; every other operation (for example, transfers that do not consult the scope) continues to succeed. This lets an integrator pause a specific path — such as a single asset transfer or a single user action — while leaving the rest of the contract fully operational.

The accompanying test exercises this behaviour: it freezes one scope, asserts that the guarded operation fails, and asserts that an unrelated operation still succeeds.

## Primitives composed

- `circuit-breaker` — emergency freeze switch and scoped freeze

## Build

```sh
cargo build -p circuit-breaker-consumer --target wasm32v1-none --release