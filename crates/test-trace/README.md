# test-trace

Test-time tracing and pretty-printing for captured Soroban contract events.

`test-trace` is a small helper crate used by the test suites in this workspace to make
Soroban contract events readable when a test fails. It decodes the raw
`ContractEvent` values captured by the test harness into human-friendly
`ScVal`/`Symbol`/`Address` representations, compares event lists, and prints them
in a stable, diff-friendly format.

It is intended for **tests only** — it is never linked into wasm or release builds.

## Enabling it in a crate

Add the crate as a dev-dependency in the `Cargo.toml` of the crate whose tests you
want to trace:

```toml
[dev-dependencies]
compliance-test-trace = { path = "../test-trace" }
```

Because it is a `[dev-dependencies]` entry, it is only compiled for `cargo test`
and is not part of the crate's normal (or wasm) dependency graph.

## Public API

The crate exposes the following helpers (see `src/lib.rs` and `src/imp.rs`):

| Function | Description |
| --- | --- |
| `assert_events_eq(actual, expected)` | Asserts that two event lists are equal. On mismatch, prints both sides in decoded, pretty-printed form so the failure output is readable. |
| `print_events(events)` | Pretty-prints a list of captured events to stdout (visible with `--nocapture`). |
| `format_events(events)` | Returns the pretty-printed representation of the events as a `String`, for embedding in your own assertion messages or logs. |
| `decoded_events(events)` | Decodes raw `ContractEvent`s into structured, inspectable values (topics and data as `ScVal`s). |
| `assert_val_eq(actual, expected)` | Asserts that two `ScVal`s are equal, printing a decoded diff on failure. |

## Seeing the output

Tracing output is written to stdout, so it is:

- **shown automatically on test failure** (the assertion helpers print the decoded
  events before panicking), and
- **hidden on passing tests** unless you opt in with `--nocapture`:

```sh
cargo test -- --nocapture
```

You can also target a single test:

```sh
cargo test my_event_test -- --nocapture
```

## Example

```rust
use compliance_test_trace::{assert_events_eq, print_events};

#[test]
fn emits_transfer_event() {
    // `env` is your Soroban test environment; `events` is the list of
    // `ContractEvent`s captured from the invocation under test.
    let events = run_contract_and_capture_events();

    // Print the decoded events to stdout (visible with `--nocapture`).
    print_events(&events);

    // Compare against the expected events; on failure the decoded
    // representation of both sides is printed.
    assert_events_eq(&events, &expected_events());
}
```

If you only want the formatted text (for example to include it in a custom
assertion message), use `format_events`:

```rust
use compliance_test_trace::format_events;

let rendered = format_events(&events);
assert!(!events.is_empty(), "no events captured:\n{rendered}");
```

## Notes

- `test-trace` is a **dev-only** dependency. It is not compiled into wasm targets
  or release builds, so it adds no runtime or binary-size cost to deployed
  contracts.
- Output formatting is deterministic, making it suitable for snapshot-style
  comparisons and copy-pasting into test expectations.