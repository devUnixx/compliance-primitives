extern crate std;

use super::*;
use crate::test_utils::{
    MockCircuitBreaker, MockCircuitBreakerClient, MockDenylist, MockDenylistClient,
    MockJurisdiction, MockJurisdictionClient,
};
use circuit_breaker::{CircuitBreaker, CircuitBreakerClient as CbClient};
use denylist_gate::{DenylistGate, DenylistGateClient};
use jurisdiction_flag::{JurisdictionFlag, JurisdictionFlagClient};
use soroban_sdk::testutils::{Address as _, Events as _};
use soroban_sdk::{vec, Event as _, IntoVal, Val, BytesN, Env, String};

// ---------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------

/// Registers a mock denylist contract, returns its address.
fn setup_denylist(env: &Env) -> Address {
    env.register(MockDenylist, ())
}

/// Registers a mock jurisdiction contract, returns its address.
fn setup_jurisdiction(env: &Env) -> Address {
    env.register(MockJurisdiction, ())
}

/// Registers and initialises a policy-engine contract with `All` semantics,
/// returns `(admin, contract_id, client)`.
fn setup_engine_all(env: &Env) -> (Address, Address, PolicyEngineClient<'_>) {
    let admin = Address::generate(env);
    let id = env.register(PolicyEngine, ());
    let client = PolicyEngineClient::new(env, &id);
    client.initialize(&admin, &CombineOp::All, &None);
    (admin, id, client)
}

/// Same as above but with `Any` semantics.
fn setup_engine_any(env: &Env) -> (Address, Address, PolicyEngineClient<'_>) {
    let admin = Address::generate(env);
    let id = env.register(PolicyEngine, ());
    let client = PolicyEngineClient::new(env, &id);
    client.initialize(&admin, &CombineOp::Any, &None);
    (admin, id, client)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// With All semantics: a denylist check (addresses clear) and a jurisdiction
/// check (addresses in permitted list) both pass → evaluate returns true.
#[test]
fn test_all_checks_pass() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Set permitted jurisdictions for both addresses.
    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    let result = client.evaluate(&from, &to);
    assert!(result);
}

/// With All semantics: one of two checks fails (sender is on the denylist)
/// → evaluate returns false.
#[test]
fn test_one_check_fails_and_semantics() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Both addresses have valid jurisdiction codes.
    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);

    // But `from` is denied.
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&from);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    let result = client.evaluate(&from, &to);
    assert!(!result);
}

/// With Any semantics: the denylist check fails (both addresses denied) but
/// the jurisdiction check passes → evaluate returns true because at least
/// one check passes for both parties.
#[test]
fn test_one_check_passes_or_semantics() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Both addresses are on the denylist (denylist check will fail).
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&from);
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&to);

    // But both have valid jurisdiction codes (jurisdiction check will pass).
    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);

    let (admin, _engine_id, client) = setup_engine_any(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    // With Any: the jurisdiction check passes for both → result is true.
    let result = client.evaluate(&from, &to);
    assert!(result);
}

/// Verify that add_check and remove_check correctly mutate the checks list.
#[test]
fn test_add_and_remove_check() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Initially empty.
    assert_eq!(client.get_checks().len(), 0);

    // Add one check.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    assert_eq!(client.get_checks().len(), 1);

    // Add a second check.
    let juri_id = setup_jurisdiction(&env);
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );
    assert_eq!(client.get_checks().len(), 2);

    // Remove the first check (index 0); list should shrink to 1.
    client.remove_check(&admin, &0);
    assert_eq!(client.get_checks().len(), 1);
}

#[test]
fn test_remove_check_out_of_bounds_returns_contract_error() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _engine_id, client) = setup_engine_all(&env);

    let result = client.try_remove_check(&admin, &0u32);
    assert_eq!(result, Err(Ok(Error::IndexOutOfBounds)));
}

#[test]
fn test_clear_checks_resets_policy_to_empty() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let (admin, _engine_id, client) = setup_engine_all(&env);
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    assert_eq!(client.get_checks().len(), 2);
    client.clear_checks(&admin);
    assert_eq!(client.get_checks().len(), 0);
}

/// `swap_checks` exchanges the positions of two checks so that `evaluate`
/// follows the new order, including short-circuit behaviour under `CombineOp::All`.
#[test]
fn test_swap_checks_reorders_and_short_circuits() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // `from` is on the denylist — under CombineOp::All this check will fail.
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&from);

    // Both addresses have valid jurisdiction codes so the jurisdiction check passes.
    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Add jurisdiction check first (index 0), then denylist check (index 1).
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );

    // Before swap: jurisdiction (passes) then denylist (fails) → false.
    assert!(!client.evaluate(&from, &to));

    // Swap positions 0 and 1: denylist is now index 0, jurisdiction is index 1.
    client.swap_checks(&admin, &0, &1);
    let checks = client.get_checks();
    assert_eq!(checks.len(), 2);
    // The first check must now be the denylist check.
    match checks.get(0).unwrap() {
        CheckKind::Denylist(_) => {}
        _ => panic!("expected Denylist at index 0 after swap"),
    }
    match checks.get(1).unwrap() {
        CheckKind::Jurisdiction(_) => {}
        _ => panic!("expected Jurisdiction at index 1 after swap"),
    }

    // After swap the denylist short-circuits first — result is still false,
    // but the cheaper check now fires before the jurisdiction check.
    assert!(!client.evaluate(&from, &to));
}

/// `swap_checks` with equal indices is a no-op — the list is unchanged.
#[test]
fn test_swap_checks_same_index_is_noop() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let (admin, _engine_id, client) = setup_engine_all(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    assert_eq!(client.get_checks().len(), 1);

    // Swapping index 0 with itself must not panic and must leave the list intact.
    client.swap_checks(&admin, &0, &0);
    assert_eq!(client.get_checks().len(), 1);
}

/// `swap_checks` with an out-of-range index panics (the generated client
/// surfaces the contract error as a panic in test environments).
#[test]
#[should_panic]
fn test_swap_checks_out_of_bounds() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let (admin, _engine_id, client) = setup_engine_all(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );

    // Only one check at index 0; index 1 is out of range.
    client.swap_checks(&admin, &0, &1);
}

/// `get_policy` returns a `PolicyNode` whose `op` and `checks` fields exactly
/// match what was configured via `initialize` / `add_check`.
#[test]
fn test_get_policy_matches_configuration() {
    let env = Env::default();
    env.mock_all_auths();

    // Set up two external contracts to use as checks.
    let deny_admin = Address::generate(&env);
    let juri_issuer = Address::generate(&env);
    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    // Initialise with `Any` semantics and add two checks.
    let (admin, _engine_id, client) = setup_engine_any(&env);

    let allowed_codes = vec![&env, String::from_str(&env, "US"), String::from_str(&env, "GB")];

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: allowed_codes.clone(),
        }),
    );

    // Fetch the full policy tree.
    let policy = client.get_policy(&Symbol::new(&env, "default"));

    // The combine operator must match what was passed to `initialize`.
    assert_eq!(policy.op, CombineOp::Any);

    // There must be exactly two checks, in insertion order.
    assert_eq!(policy.checks.len(), 2);

    // First check must be the denylist check with the correct contract address.
    match policy.checks.get(0).unwrap() {
        CheckKind::Denylist(inner) => assert_eq!(inner.contract, deny_id),
        _ => panic!("expected Denylist check at index 0"),
    }

    // Second check must be the jurisdiction check with correct contract and codes.
    match policy.checks.get(1).unwrap() {
        CheckKind::Jurisdiction(inner) => {
            assert_eq!(inner.contract, juri_id);
            assert_eq!(inner.allowed_codes, allowed_codes);
        }
        _ => panic!("expected Jurisdiction check at index 1"),
    }
}

// ---------------------------------------------------------------------------
// TTL extension
// ---------------------------------------------------------------------------

fn instance_ttl(env: &Env, contract_id: &Address) -> u32 {
    use soroban_sdk::testutils::storage::Instance as _;
    env.as_contract(contract_id, || env.storage().instance().get_ttl())
}

/// A write refreshes the instance TTL, so the policy stays readable after the
/// ledger advances past the TTL the entries were originally given.
#[test]
fn test_write_extends_instance_ttl_past_original_expiry() {
    use soroban_sdk::testutils::Ledger as _;

    let env = Env::default();
    env.mock_all_auths();
    let (admin, contract_id, client) = setup_engine_all(&env);
    let deny_id = setup_denylist(&env);

    // `initialize` is a write path and must extend the TTL.
    assert_eq!(instance_ttl(&env, &contract_id), INSTANCE_TTL_EXTEND_TO);

    // Advance until the remaining TTL drops below the extension threshold.
    env.ledger().with_mut(|li| {
        li.sequence_number += INSTANCE_TTL_EXTEND_TO - INSTANCE_TTL_THRESHOLD + 1;
    });
    assert!(instance_ttl(&env, &contract_id) < INSTANCE_TTL_THRESHOLD);

    // A write refreshes the TTL back to the target.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    assert_eq!(instance_ttl(&env, &contract_id), INSTANCE_TTL_EXTEND_TO);

    // Advance past the ledger at which the original TTL would have expired.
    env.ledger().with_mut(|li| {
        li.sequence_number += INSTANCE_TTL_THRESHOLD + 1;
    });

    // State written before and after the refresh is still readable.
    assert_eq!(client.get_checks().len(), 1);
    assert!(client.get_op() == CombineOp::All);

    // Remaining write paths also refresh the TTL. Remaining TTL is currently
    // EXTEND_TO - THRESHOLD - 1; drop it just below the threshold.
    env.ledger().with_mut(|li| {
        li.sequence_number += INSTANCE_TTL_EXTEND_TO - 2 * INSTANCE_TTL_THRESHOLD;
    });
    assert!(instance_ttl(&env, &contract_id) < INSTANCE_TTL_THRESHOLD);
    client.remove_check(&admin, &0);
    assert_eq!(instance_ttl(&env, &contract_id), INSTANCE_TTL_EXTEND_TO);

    env.ledger().with_mut(|li| {
        li.sequence_number += INSTANCE_TTL_EXTEND_TO - INSTANCE_TTL_THRESHOLD + 1;
    });
    let breaker = Address::generate(&env);
    client.set_circuit_breaker(&admin, &breaker);
    assert_eq!(instance_ttl(&env, &contract_id), INSTANCE_TTL_EXTEND_TO);
    assert_eq!(client.circuit_breaker(), Some(breaker));
}

// ---------------------------------------------------------------------------
// Tests for issue #403: CircuitBreaker check kind
// ---------------------------------------------------------------------------

/// Registers a mock circuit-breaker contract, returns its address.
fn setup_circuit_breaker(env: &Env) -> Address {
    env.register(MockCircuitBreaker, ())
}

/// Policy with all three check kinds under `CombineOp::All`: denylist passes,
/// jurisdiction passes, circuit-breaker is not frozen → `evaluate` returns true.
#[test]
fn test_all_three_check_kinds_all_pass() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);
    let cb_id = setup_circuit_breaker(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Both addresses have valid jurisdiction codes; circuit-breaker is not frozen.
    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);
    // MockCircuitBreaker starts unfrozen by default.

    let (admin, _engine_id, client) = setup_engine_all(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::CircuitBreaker(CircuitBreakerCheck {
            contract: cb_id.clone(),
        }),
    );

    let result = client.evaluate(&from, &to);
    assert!(result, "expected all-pass with three check kinds (All)");
}

/// Policy with all three check kinds under `CombineOp::All`: circuit-breaker
/// is frozen → the circuit-breaker check fails → `evaluate` returns false.
#[test]
fn test_circuit_breaker_check_kind_frozen_fails_all() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);
    let cb_id = setup_circuit_breaker(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Both addresses clear denylist and jurisdiction.
    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);

    // Freeze the circuit-breaker — this check should fail.
    MockCircuitBreakerClient::new(&env, &cb_id).freeze();

    let (admin, _engine_id, client) = setup_engine_all(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::CircuitBreaker(CircuitBreakerCheck {
            contract: cb_id.clone(),
        }),
    );

    let result = client.evaluate(&from, &to);
    assert!(!result, "expected false when circuit-breaker is frozen (All)");
}

/// Policy with all three check kinds under `CombineOp::Any`: denylist and
/// jurisdiction both fail but circuit-breaker is not frozen → circuit-breaker
/// check passes for both parties → `evaluate` returns true.
#[test]
fn test_circuit_breaker_check_kind_passes_any_semantics() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);
    let cb_id = setup_circuit_breaker(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Both addresses are denied (denylist check fails).
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&from);
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&to);
    // No jurisdiction codes set (jurisdiction check fails).
    // Circuit-breaker is not frozen (circuit-breaker check passes).

    let (admin, _engine_id, client) = setup_engine_any(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::CircuitBreaker(CircuitBreakerCheck {
            contract: cb_id.clone(),
        }),
    );

    // With Any: circuit-breaker passes for both → result is true.
    let result = client.evaluate(&from, &to);
    assert!(result, "expected true: circuit-breaker passes under Any semantics");
}

/// Policy with all three check kinds under `CombineOp::Any`: all three checks
/// fail → `evaluate` returns false.
#[test]
fn test_all_three_check_kinds_all_fail_any() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);
    let cb_id = setup_circuit_breaker(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Denylist check fails: both denied.
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&from);
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&to);
    // Jurisdiction check fails: no codes set.
    // Circuit-breaker check fails: frozen.
    MockCircuitBreakerClient::new(&env, &cb_id).freeze();

    let (admin, _engine_id, client) = setup_engine_any(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::CircuitBreaker(CircuitBreakerCheck {
            contract: cb_id.clone(),
        }),
    );

    let result = client.evaluate(&from, &to);
    assert!(!result, "expected false when all three checks fail under Any");
}

// ---------------------------------------------------------------------------
// Tests for issue #404: get_admin view function
// ---------------------------------------------------------------------------

/// `get_admin` returns the address that was passed to `initialize`.
#[test]
fn test_get_admin_returns_initialized_admin() {
    let env = Env::default();
    env.mock_all_auths();

    let (admin, _engine_id, client) = setup_engine_all(&env);

    let returned_admin = client.get_admin();
    assert_eq!(returned_admin, admin, "get_admin should return the initialized admin address");
}

/// `get_admin` returns `Err(NotInitialized)` when called before `initialize`.
#[test]
fn test_get_admin_not_initialized_returns_error() {
    let env = Env::default();
    env.mock_all_auths();

    // Register the contract but do NOT call initialize.
    let id = env.register(PolicyEngine, ());
    let client = PolicyEngineClient::new(&env, &id);

    let result = client.try_get_admin();
    assert!(
        result.is_err(),
        "get_admin should return an error before initialization"
    );
}

// ---------------------------------------------------------------------------
// Tests for issue #405: evaluate_verbose surfaces CheckFailure
// ---------------------------------------------------------------------------

/// `evaluate_verbose` returns `(true, None)` when all checks pass (All op).
#[test]
fn test_evaluate_verbose_passes_returns_none_failure() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    let (passed, failure) = client.evaluate_verbose(&from, &to);
    assert!(passed, "expected policy to pass");
    assert!(failure.is_none(), "expected no CheckFailure when policy passes");
}

/// `evaluate_verbose` returns `(false, Some(CheckFailure))` with the correct
/// index and kind when the denylist check fails under All semantics.
#[test]
fn test_evaluate_verbose_fails_surfaces_check_failure() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    // Both addresses have valid jurisdiction codes but `from` is denied.
    let code_us = String::from_str(&env, "US");
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&from, &code_us);
    MockJurisdictionClient::new(&env, &juri_id).set_jurisdiction(&to, &code_us);
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&from);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Register Denylist at index 0, Jurisdiction at index 1.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    let (passed, failure) = client.evaluate_verbose(&from, &to);
    assert!(!passed, "expected policy to fail");

    let f = failure.expect("expected Some(CheckFailure) when policy fails");
    assert_eq!(f.check_index, 0, "denylist is at index 0");
    assert_eq!(
        f.kind,
        soroban_sdk::Symbol::new(&env, "Denylist"),
        "kind should be 'Denylist'"
    );
}

/// A failed `Any` policy reports that all checks failed, not an arbitrary
/// check at index zero.
#[test]
fn test_evaluate_verbose_any_failure_does_not_blame_first_check() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);
    let from = Address::generate(&env);
    let to = Address::generate(&env);
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&from);

    let (admin, _engine_id, client) = setup_engine_any(&env);
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id,
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id,
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    let (passed, failure) = client.evaluate_verbose(&from, &to);
    assert!(!passed, "expected policy to fail");

    let failure = failure.expect("expected failure details for failed Any policy");
    assert_eq!(failure.check_index, u32::MAX);
    assert_eq!(failure.kind, soroban_sdk::Symbol::new(&env, "AllFailed"));
}

// ---------------------------------------------------------------------------
// Tests for issue #628: timelocked upgrades
// ---------------------------------------------------------------------------

#[test]
fn test_upgrade_requires_admin() {
    let env = Env::default();
    env.mock_all_auths();
    let (_admin, _engine_id, client) = setup_engine_all(&env);
    let impostor = Address::generate(&env);
    let wasm_hash = BytesN::from_array(&env, &[1; 32]);

    assert_eq!(
        client.try_propose_upgrade(&impostor, &wasm_hash, &10),
        Err(Ok(Error::NotAuthorized)),
    );
}

/// Every upgrade entry point must reject a non-admin caller with
/// `Error::NotAuthorized`, even when a pending proposal exists.
#[test]
fn test_all_upgrade_entry_points_reject_non_admin() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _engine_id, client) = setup_engine_all(&env);
    let impostor = Address::generate(&env);
    let wasm_hash = BytesN::from_array(&env, &[1; 32]);

    // propose_upgrade
    assert_eq!(
        client.try_propose_upgrade(&impostor, &wasm_hash, &10),
        Err(Ok(Error::NotAuthorized)),
    );

    // Create a pending proposal as the real admin so commit/cancel have
    // something to act on.
    client.propose_upgrade(&admin, &wasm_hash, &10);

    // commit_upgrade
    assert_eq!(
        client.try_commit_upgrade(&impostor),
        Err(Ok(Error::NotAuthorized)),
    );

    // cancel_upgrade
    assert_eq!(
        client.try_cancel_upgrade(&impostor),
        Err(Ok(Error::NotAuthorized)),
    );

    // The pending proposal must still be intact after the rejected calls.
    assert_eq!(client.try_commit_upgrade(&admin), Err(Ok(Error::UpgradeNotReady)));
}

/// Re-calling `initialize` must fail with `Error::AlreadyInitialized`.
#[test]
fn test_initialize_rejects_reinitialization() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _engine_id, client) = setup_engine_all(&env);
    let other_admin = Address::generate(&env);

    assert_eq!(
        client.try_initialize(&other_admin, &CombineOp::Any, &None),
        Err(Ok(Error::AlreadyInitialized)),
    );
    assert_eq!(
        client.try_initialize(&admin, &CombineOp::All, &None),
        Err(Ok(Error::AlreadyInitialized)),
    );

    // The original admin and operator must be unchanged.
    assert_eq!(client.get_admin(), admin);
    assert_eq!(client.get_op(), CombineOp::All);
}

#[test]
fn test_upgrade_cannot_commit_before_delay() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _engine_id, client) = setup_engine_all(&env);
    let wasm_hash = BytesN::from_array(&env, &[1; 32]);

    client.propose_upgrade(&admin, &wasm_hash, &10);
    assert_eq!(client.try_commit_upgrade(&admin), Err(Ok(Error::UpgradeNotReady)));
}

#[test]
fn test_cancel_upgrade_clears_pending_proposal() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _engine_id, client) = setup_engine_all(&env);
    let wasm_hash = BytesN::from_array(&env, &[1; 32]);

    client.propose_upgrade(&admin, &wasm_hash, &10);
    client.cancel_upgrade(&admin);
    assert_eq!(client.try_commit_upgrade(&admin), Err(Ok(Error::UpgradeNotReady)));
}

// ---------------------------------------------------------------------------
// Tests for issue #406: get_check(index) view function
// ---------------------------------------------------------------------------

/// `get_check` returns the correct `CheckKind` for a valid index.
#[test]
fn test_get_check_valid_index() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Register two checks: denylist at 0, jurisdiction at 1.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    // Fetch index 0 — should be the denylist check.
    let check0 = client.get_check(&0);
    match check0 {
        CheckKind::Denylist(params) => assert_eq!(params.contract, deny_id),
        _ => panic!("expected Denylist at index 0"),
    }

    // Fetch index 1 — should be the jurisdiction check.
    let check1 = client.get_check(&1);
    match check1 {
        CheckKind::Jurisdiction(params) => {
            assert_eq!(params.contract, juri_id);
        }
        _ => panic!("expected Jurisdiction at index 1"),
    }
}

/// `get_check` returns `Err(CheckIndexOutOfRange)` for an out-of-range index.
#[test]
fn test_get_check_out_of_range_returns_error() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);

    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Register one check at index 0.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );

    // Requesting index 1 should fail — only index 0 exists.
    let result = client.try_get_check(&1);
    assert!(
        result.is_err(),
        "expected Err(CheckIndexOutOfRange) for index 1 with only 1 check registered"
    );
}

// ---------------------------------------------------------------------------
// Negative-auth tests — issue #462
//
// Every admin-gated mutation must reject a caller that is not the stored
// admin with `Error::NotAuthorized`.  We use `mock_all_auths()` so that
// Soroban's auth framework does not reject the call before our own admin
// check runs, which lets us test the *contract-level* guard in isolation.
// ---------------------------------------------------------------------------

/// `add_check` must return `Err(Error::NotAuthorized)` when called by an
/// address that is not the stored admin.
#[test]
fn test_add_check_rejects_non_admin() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let (_, _engine_id, client) = setup_engine_all(&env);
    let impostor = Address::generate(&env);

    let result = client.try_add_check(
        &impostor,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    assert_eq!(
        result,
        Err(Ok(Error::NotAuthorized)),
        "add_check must reject a non-admin caller"
    );
}

/// `remove_check` must return `Err(Error::NotAuthorized)` when called by a
/// non-admin, even when a check exists at the requested index.
#[test]
fn test_remove_check_rejects_non_admin() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Register one check so the index is valid.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );

    let impostor = Address::generate(&env);
    let result = client.try_remove_check(&impostor, &0u32);
    assert_eq!(
        result,
        Err(Ok(Error::NotAuthorized)),
        "remove_check must reject a non-admin caller"
    );
}

/// `swap_checks` must return `Err(Error::NotAuthorized)` when called by a
/// non-admin, even when both indices are valid.
#[test]
fn test_swap_checks_rejects_non_admin() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let juri_id = setup_jurisdiction(&env);
    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Register two checks so both indices 0 and 1 are valid.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );
    client.add_check(
        &admin,
        &CheckKind::Jurisdiction(JurisdictionCheck {
            contract: juri_id.clone(),
            allowed_codes: vec![&env, String::from_str(&env, "US")],
        }),
    );

    let impostor = Address::generate(&env);
    let result = client.try_swap_checks(&impostor, &0u32, &1u32);
    assert_eq!(
        result,
        Err(Ok(Error::NotAuthorized)),
        "swap_checks must reject a non-admin caller"
    );
}

/// `clear_checks` must return `Err(Error::NotAuthorized)` when called by a
/// non-admin.
#[test]
fn test_clear_checks_rejects_non_admin() {
    let env = Env::default();
    env.mock_all_auths();

    let deny_id = setup_denylist(&env);
    let (admin, _engine_id, client) = setup_engine_all(&env);

    // Register a check so there is something to clear.
    client.add_check(
        &admin,
        &CheckKind::Denylist(DenylistCheck {
            contract: deny_id.clone(),
        }),
    );

    let impostor = Address::generate(&env);
    let result = client.try_clear_checks(&impostor);
    assert_eq!(
        result,
        Err(Ok(Error::NotAuthorized)),
        "clear_checks must reject a non-admin caller"
    );
}

/// `set_circuit_breaker` must return `Err(Error::NotAuthorized)` when called
/// by a non-admin.
#[test]
fn test_set_circuit_breaker_rejects_non_admin() {
    let env = Env::default();
    env.mock_all_auths();

    let (_admin, _engine_id, client) = setup_engine_all(&env);
    let impostor = Address::generate(&env);
    let fake_breaker = Address::generate(&env);

    let result = client.try_set_circuit_breaker(&impostor, &fake_breaker);
    assert_eq!(
        result,
        Err(Ok(Error::NotAuthorized)),
        "set_circuit_breaker must reject a non-admin caller"
    );
}

/// `is_paused` reflects the shared pausable state.
#[test]
fn test_is_paused_returns_current_state() {
    let env = Env::default();
    env.mock_all_auths();
    let (_admin, engine_id, client) = setup_engine_all(&env);

    assert!(!client.is_paused());

    env.as_contract(&engine_id, || compliance_pausable::pause(&env));
    assert!(client.is_paused());
}

// ---------------------------------------------------------------------------
// Tests for issue #914: pause / unpause
// ---------------------------------------------------------------------------

#[test]
fn test_guarded_writes_rejected_while_paused() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, engine_id, client) = setup_engine_all(&env);
    let check = CheckKind::Denylist(DenylistCheck { contract: setup_denylist(&env) });
    client.add_check(&admin, &check);

    let impostor = Address::generate(&env);
    assert_eq!(client.try_pause(&impostor), Err(Ok(Error::NotAuthorized)));
    assert!(!client.is_paused());

    client.pause(&admin);
    assert_eq!(
        env.events().all(),
        std::vec![Paused { admin: admin.clone() }.to_xdr(&env, &engine_id)]
    );
    assert!(client.is_paused());

    let paused = Err(Ok(Error::ContractPaused));
    assert_eq!(client.try_add_check(&admin, &check), paused);
    assert_eq!(client.try_remove_check(&admin, &0), paused);
    assert_eq!(client.try_clear_checks(&admin), paused);
    assert_eq!(client.get_checks().len(), 1);

    assert_eq!(client.try_unpause(&impostor), Err(Ok(Error::NotAuthorized)));
    assert!(client.is_paused());

    client.unpause(&admin);
    assert_eq!(
        env.events().all(),
        std::vec![Unpaused { admin: admin.clone() }.to_xdr(&env, &engine_id)]
    );
    client.remove_check(&admin, &0);
    assert_eq!(client.get_checks().len(), 0);
}

// ---------------------------------------------------------------------------
// Tests for issue #915: PolicyCreated / PolicyRemoved
// ---------------------------------------------------------------------------

#[test]
fn test_policy_created_and_removed_event_payloads() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, engine_id, client) = setup_engine_all(&env);
    let policy_id = Symbol::new(&env, "transfer");
    let data: Val = Map::<Symbol, Val>::from_array(
        &env,
        [(Symbol::new(&env, "admin"), admin.to_val())],
    )
    .into_val(&env);

    client.create_policy(&admin, &policy_id, &CombineOp::All);
    assert_eq!(
        env.events().all(),
        vec![
            &env,
            (
                engine_id.clone(),
                (Symbol::new(&env, "policy_created"), policy_id.clone()).into_val(&env),
                data,
            ),
        ]
    );

    client.remove_policy(&admin, &policy_id);
    assert_eq!(
        env.events().all(),
        vec![
            &env,
            (
                engine_id,
                (Symbol::new(&env, "policy_removed"), policy_id).into_val(&env),
                data,
            ),
        ]
    );
}

// ---------------------------------------------------------------------------
// Tests for issue #916: list_policies
// ---------------------------------------------------------------------------

#[test]
fn test_list_policies_empty_page() {
    let env = Env::default();
    env.mock_all_auths();
    let uninitialized = PolicyEngineClient::new(&env, &env.register(PolicyEngine, ()));
    assert_eq!(uninitialized.list_policies(&0, &10).len(), 0);

    let (_admin, _id, client) = setup_engine_all(&env);
    assert_eq!(client.list_policies(&0, &0).len(), 0);
    assert_eq!(client.list_policies(&1, &10).len(), 0);
    assert_eq!(client.list_policies(&u32::MAX, &u32::MAX).len(), 0);
}

#[test]
fn test_list_policies_partial_page() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _id, client) = setup_engine_all(&env);
    let mint = Symbol::new(&env, "mint");
    let redeem = Symbol::new(&env, "redeem");
    client.create_policy(&admin, &redeem, &CombineOp::All);
    client.create_policy(&admin, &mint, &CombineOp::Any);

    let default = Symbol::new(&env, "default");
    assert_eq!(client.list_policies(&0, &10), vec![&env, default, mint.clone(), redeem.clone()]);
    assert_eq!(client.list_policies(&1, &10), vec![&env, mint, redeem]);
}

#[test]
fn test_list_policies_full_pages_are_bounded() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _id, client) = setup_engine_all(&env);
    // With the default policy this makes MAX_POLICY_PAGE_SIZE + 1 ids.
    for i in 0..MAX_POLICY_PAGE_SIZE {
        let name = Symbol::new(&env, &std::format!("policy_{i}"));
        client.create_policy(&admin, &name, &CombineOp::All);
    }

    let first = client.list_policies(&0, &u32::MAX);
    assert_eq!(first.len(), MAX_POLICY_PAGE_SIZE);
    let second = client.list_policies(&MAX_POLICY_PAGE_SIZE, &u32::MAX);
    assert_eq!(second.len(), 1);
    assert!(!first.contains(second.get(0).unwrap()));
    assert_eq!(client.list_policies(&0, &2).len(), 2);
}

#[test]
fn create_policy_rejects_beyond_max_policies() {
    extern crate std;
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let id = env.register(PolicyEngine, ());
    let client = PolicyEngineClient::new(&env, &id);
    client.initialize(&admin, &CombineOp::All, &None);

    // `initialize` already created the default policy.
    for i in 1..MAX_POLICIES {
        let name = Symbol::new(&env, &std::format!("p{i}"));
        client.create_policy(&admin, &name, &CombineOp::All);
    }

    let overflow = Symbol::new(&env, "overflow");
    assert_eq!(
        client.try_create_policy(&admin, &overflow, &CombineOp::All),
        Err(Ok(Error::TooManyPolicies))
    );

    // Removing one frees a slot again.
    client.remove_policy(&admin, &Symbol::new(&env, "p1"));
    client.create_policy(&admin, &overflow, &CombineOp::All);
}

// ---------------------------------------------------------------------------
// Tests for issues #921, #922 and #923
// ---------------------------------------------------------------------------

#[test]
fn test_evaluate_with_amount_rejects_negative_amounts() {
    let env = Env::default();
    env.mock_all_auths();
    let (_admin, _id, client) = setup_engine_all(&env);
    let name = Symbol::new(&env, "default");
    let (from, to) = (Address::generate(&env), Address::generate(&env));

    for amount in [-1, i128::MIN] {
        assert_eq!(
            client.try_evaluate_with_amount(&name, &from, &to, &Some(amount)),
            Err(Ok(Error::NegativeAmount))
        );
    }
    for amount in [Some(0), Some(1), Some(i128::MAX), None] {
        assert!(client.evaluate_with_amount(&name, &from, &to, &amount));
    }
}

#[test]
fn test_evaluate_with_amount_still_applies_policy() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _id, client) = setup_engine_all(&env);
    let deny_id = setup_denylist(&env);
    client.add_check(&admin, &CheckKind::Denylist(DenylistCheck { contract: deny_id.clone() }));
    let (from, to) = (Address::generate(&env), Address::generate(&env));
    MockDenylistClient::new(&env, &deny_id).add_to_denylist(&to);

    assert!(!client.evaluate_with_amount(&Symbol::new(&env, "default"), &from, &to, &Some(0)));
}

#[test]
fn test_policy_version_bumps_on_each_mutation() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, _id, client) = setup_engine_all(&env);
    let name = Symbol::new(&env, "default");
    let check = CheckKind::Denylist(DenylistCheck { contract: setup_denylist(&env) });
    assert_eq!(client.get_policy_version(&name), 1);

    client.add_check(&admin, &check);
    assert_eq!(client.get_policy_version(&name), 2);
    client.add_check(&admin, &check);
    assert_eq!(client.get_policy_version(&name), 3);
    client.swap_checks(&admin, &0, &1);
    assert_eq!(client.get_policy_version(&name), 4);
    client.remove_check(&admin, &0);
    assert_eq!(client.get_policy_version(&name), 5);
    client.clear_checks(&admin);
    assert_eq!(client.get_policy_version(&name), 6);
    client.set_max_checks(&admin, &name, &4);
    assert_eq!(client.get_policy_version(&name), 7);
    client.set_policy_admin(&admin, &name, &Address::generate(&env));
    assert_eq!(client.get_policy_version(&name), 8);

    client.set_circuit_breaker(&admin, &setup_circuit_breaker(&env));
    client.pause(&admin);
    client.unpause(&admin);
    assert_eq!(client.get_policy_version(&name), 8);
}

#[test]
fn test_set_policy_admin_event_payload() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, engine_id, client) = setup_engine_all(&env);
    let name = Symbol::new(&env, "transfer");
    client.create_policy(&admin, &name, &CombineOp::All);
    let (first, second) = (Address::generate(&env), Address::generate(&env));

    let data = |old: &Address, new: &Address| -> Val {
        Map::<Symbol, Val>::from_array(
            &env,
            [
                (Symbol::new(&env, "new_admin"), new.to_val()),
                (Symbol::new(&env, "old_admin"), old.to_val()),
            ],
        )
        .into_val(&env)
    };
    // The second call is made by the contract admin, so `old_admin` must be
    // the stored policy admin rather than the caller.
    for (old, new) in [(&admin, &first), (&first, &second)] {
        client.set_policy_admin(&admin, &name, new);
        assert_eq!(
            env.events().all(),
            vec![
                &env,
                (
                    engine_id.clone(),
                    (Symbol::new(&env, "policy_admin_changed"), name.clone()).into_val(&env),
                    data(old, new),
                ),
            ]
        );
    }

    assert_eq!(
        client.try_set_policy_admin(&first, &name, &first),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(env.events().all().events().is_empty());
}
