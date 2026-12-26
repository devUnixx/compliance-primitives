use super::*;
use soroban_sdk::testutils::storage::Persistent as _;
use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _};
use soroban_sdk::{vec, Env, IntoVal, Map, Symbol, Val};
use std::path::{Path, PathBuf};

fn setup(env: &Env) -> (Address, Address, DenylistGateClient<'_>) {
    env.mock_all_auths();
    let admin = Address::generate(env);
    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(env, &contract_id);
    client.initialize(&admin);
    (admin, contract_id, client)
}

fn read_baseline(path: &Path, section: &str) -> (u64, u64) {
    let contents = std::fs::read_to_string(path).unwrap();
    let section_header = format!("[{section}]");
    let mut in_section = false;
    let mut cpu = None;
    let mut memory = None;

    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = trimmed == section_header;
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(value) = trimmed.strip_prefix("cpu = ") {
            cpu = Some(value.parse::<u64>().unwrap());
        } else if let Some(value) = trimmed.strip_prefix("memory = ") {
            memory = Some(value.parse::<u64>().unwrap());
        }
    }

    let cpu = cpu.expect("missing cpu baseline");
    let memory = memory.expect("missing memory baseline");
    (cpu, memory)
}

fn baseline_path_for_manifest_dir(manifest_dir: PathBuf) -> PathBuf {
    manifest_dir.join("..").join("..").join("budget-baselines.toml")
}

fn assert_budget_within_threshold(measured: (u64, u64), baseline: (u64, u64), label: &str) {
    let (measured_cpu, measured_memory) = measured;
    let (baseline_cpu, baseline_memory) = baseline;
    let cpu_limit = (baseline_cpu as f64 * 1.10).ceil() as u64;
    let memory_limit = (baseline_memory as f64 * 1.10).ceil() as u64;

    assert!(
        measured_cpu <= cpu_limit,
        "{label} CPU regression: measured {measured_cpu}, baseline {baseline_cpu}, limit {cpu_limit}"
    );
    assert!(
        measured_memory <= memory_limit,
        "{label} memory regression: measured {measured_memory}, baseline {baseline_memory}, limit {memory_limit}"
    );
}

#[test]
fn test_check_defaults_to_clear() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    assert!(client.check(&alice));
}

#[test]
fn test_compliance_officer_view_tracks_assignment_and_revocation() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let officer = Address::generate(&env);

    assert_eq!(client.get_compliance_officer(), None);
    client.set_compliance_officer(&admin, &officer);
    assert_eq!(client.get_compliance_officer(), Some(officer));
    client.revoke_compliance_officer(&admin);
    assert_eq!(client.get_compliance_officer(), None);
}

#[test]
fn bench_add_to_denylist_with_and_without_audit_log() {
    let env = Env::default();
    let (admin, gate_id, client) = setup(&env);
    let without_audit = Address::generate(&env);
    env.cost_estimate().budget().reset_default();
    client.add_to_denylist(&admin, &without_audit);
    let without_cpu = env.cost_estimate().budget().cpu_instruction_cost();
    let without_memory = env.cost_estimate().budget().memory_bytes_cost();

    let audit_admin = Address::generate(&env);
    let audit_id = env.register(audit_log::AuditLog, ());
    let audit_client = audit_log::AuditLogClient::new(&env, &audit_id);
    audit_client.initialize(&audit_admin);
    audit_client.add_writer(&audit_admin, &gate_id);
    client.set_audit_log(&admin, &audit_id);
    let with_audit = Address::generate(&env);
    env.cost_estimate().budget().reset_default();
    client.add_to_denylist(&admin, &with_audit);
    let with_cpu = env.cost_estimate().budget().cpu_instruction_cost();
    let with_memory = env.cost_estimate().budget().memory_bytes_cost();

    std::println!("denylist add without audit: cpu={without_cpu} memory={without_memory}; with audit: cpu={with_cpu} memory={with_memory}");
}

#[test]
fn test_budget_regression_denylist_check() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    let mut budget = env.cost_estimate().budget();
    budget.reset_default();
    let is_clear = client.check(&alice);
    assert!(is_clear);

    let measured = (budget.cpu_instruction_cost(), budget.memory_bytes_cost());
    let baseline_path = baseline_path_for_manifest_dir(PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()));
    let baseline = read_baseline(&baseline_path, "denylist-gate.check");
    assert_budget_within_threshold(measured, baseline, "denylist-gate check");
}

#[test]
fn test_add_and_remove_from_denylist() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    client.add_to_denylist(&admin, &alice);
    assert!(!client.check(&alice));

    client.remove_from_denylist(&admin, &alice);
    assert!(client.check(&alice));
}

#[test]
fn test_is_denylisted_is_inverse_of_check() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    assert_eq!(client.is_denylisted(&alice), !client.check(&alice));

    client.add_to_denylist(&admin, &alice);
    assert_eq!(client.is_denylisted(&alice), !client.check(&alice));

    client.remove_from_denylist(&admin, &alice);
    assert_eq!(client.is_denylisted(&alice), !client.check(&alice));
}

#[test]
fn test_add_to_denylist_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let alice = Address::generate(&env);

    let result = client.try_add_to_denylist(&impostor, &alice);
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
    assert!(client.check(&alice));
}

/// Soroban's `Address` type has no literal "empty" or "invalid" value the
/// way a raw string (`""`) would: every `Address` is either a well-formed
/// account or contract identifier, and the host rejects malformed ones
/// before they can ever reach contract code. So there is no empty-address
/// input to test directly.
///
/// What this test guards instead is the default-value invariant for a
/// storage key that has never been written: `check` reads
/// `DataKey::Denied(address)` and falls back via `unwrap_or(false)`, so an
/// untouched address must read as "clear" (`true`) rather than panicking
/// or defaulting to denied.
#[test]
fn test_empty_address_key_is_well_defined() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let never_seen = Address::generate(&env);
    assert!(client.check(&never_seen));
}

#[test]
fn test_check_fresh_address_never_referenced_is_clear() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);

    // Touch the denylist with other addresses so storage is not pristine.
    let bob = Address::generate(&env);
    let carol = Address::generate(&env);
    client.add_to_denylist(&admin, &bob);
    client.add_to_denylist(&admin, &carol);
    client.remove_from_denylist(&admin, &carol);

    // A freshly generated address the contract has never seen in any call.
    let fresh = Address::generate(&env);
    assert!(client.check(&fresh));
    assert!(!client.check(&bob));
}

#[test]
fn test_add_then_remove_returns_to_default_clear_state() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    client.add_to_denylist(&admin, &alice);
    assert!(!client.check(&alice));

    client.remove_from_denylist(&admin, &alice);
    assert!(client.check(&alice));

    // The storage entry itself must be gone, not left behind as a stale
    // `false` or `true` value.
    env.as_contract(&contract_id, || {
        assert!(!env
            .storage()
            .persistent()
            .has(&DataKey::Denied(alice.clone())));
    });
}

#[test]
fn test_remove_from_denylist_never_added_is_noop() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let never_added = Address::generate(&env);

    assert!(client.check(&never_added));

    client.remove_from_denylist(&admin, &never_added);

    assert_eq!(
        env.events().all(),
        vec![
            &env,
            (
                contract_id.clone(),
                (Symbol::new(&env, "deny_remove"), never_added.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(&env, [(Symbol::new(&env, "by"), admin.to_val())]).into_val(&env),
            ),
        ]
    );
    assert!(client.check(&never_added));
}

#[test]
fn test_remove_multiple_from_denylist_removes_all_and_emits_events() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    env.as_contract(&contract_id, || {
        env.storage().persistent().set(&DataKey::Denied(alice.clone()), &true);
    });
    env.as_contract(&contract_id, || {
        env.storage().persistent().set(&DataKey::Denied(bob.clone()), &true);
    });

    client.remove_multiple_from_denylist(&admin, &vec![&env, alice.clone(), bob.clone()]);

    assert_eq!(
        env.events().all(),
        vec![
            &env,
            (
                contract_id.clone(),
                (Symbol::new(&env, "deny_remove"), alice.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(&env, [(Symbol::new(&env, "by"), admin.to_val())]).into_val(&env),
            ),
            (
                contract_id.clone(),
                (Symbol::new(&env, "deny_remove"), bob.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(&env, [(Symbol::new(&env, "by"), admin.to_val())]).into_val(&env),
            ),
        ]
    );
    assert!(client.check(&alice));
    assert!(client.check(&bob));
}

#[test]
fn test_proposal_lifecycle_events_include_payloads() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let proposed_admin = Address::generate(&env);
    let new_wasm = soroban_sdk::BytesN::from_array(&env, &[7; 32]);
    let activated_at = u64::from(env.ledger().sequence()) + u64::from(MIN_UPGRADE_DELAY_LEDGERS);

    client.propose_admin(&admin, &proposed_admin);

    compliance_test_trace::assert_events_eq(
        &env,
        &env.events().all(),
        &vec![
            &env,
            (
                contract_id.clone(),
                (
                    Symbol::new(&env, "admin_proposed"),
                    admin.clone(),
                    proposed_admin,
                )
                    .into_val(&env),
                Map::<Symbol, Val>::new(&env).into_val(&env),
            ),
        ],
    );

    client.propose_upgrade(&admin, &new_wasm, &MIN_UPGRADE_DELAY_LEDGERS);

    compliance_test_trace::assert_events_eq(
        &env,
        &env.events().all(),
        &vec![
            &env,
            (
                contract_id,
                (Symbol::new(&env, "upgrade_proposed"), admin.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(
                    &env,
                    [
                        (Symbol::new(&env, "activated_at"), activated_at.into_val(&env)),
                        (Symbol::new(&env, "new_wasm"), new_wasm.into_val(&env)),
                    ],
                )
                .into_val(&env),
            ),
        ],
    );
}

#[test]
fn test_cancel_events_are_emitted_for_pending_proposals() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let proposed_admin = Address::generate(&env);
    let new_wasm = soroban_sdk::BytesN::from_array(&env, &[9; 32]);
    client.propose_admin(&admin, &proposed_admin);
    client.propose_upgrade(&admin, &new_wasm, &MIN_UPGRADE_DELAY_LEDGERS);

    client.cancel_admin_proposal(&admin);
    let events = compliance_test_trace::decoded_events(&env);
    let (_, admin_topics, admin_data) = events.last().unwrap();
    assert_eq!(
        admin_topics,
        (Symbol::new(&env, "admin_proposal_cancelled"), admin.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &admin_data, &Map::<Symbol, Val>::new(&env).into_val(&env));

    client.cancel_upgrade(&admin);
    let events = compliance_test_trace::decoded_events(&env);
    let (_, upgrade_topics, upgrade_data) = events.last().unwrap();
    assert_eq!(
        upgrade_topics,
        (Symbol::new(&env, "upgrade_cancelled"), admin).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &upgrade_data, &Map::<Symbol, Val>::new(&env).into_val(&env));
    assert_eq!(events.last().unwrap().0, contract_id);
}

#[test]
fn test_remove_multiple_from_denylist_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let alice = Address::generate(&env);

    let result = client.try_remove_multiple_from_denylist(&impostor, &vec![&env, alice.clone()]);
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
    assert!(client.check(&alice));
}

#[test]
fn test_remove_multiple_from_denylist_empty_vec_is_noop() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);

    client.remove_multiple_from_denylist(&admin, &vec![&env]);

    assert_eq!(env.events().all(), vec![&env]);
}

#[test]
fn test_remove_multiple_from_denylist_batch_limit_succeeds() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let mut addresses: Vec<Address> = Vec::new(&env);

    for _ in 0..MAX_BATCH_SIZE {
        let address = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().persistent().set(&DataKey::Denied(address.clone()), &true);
        });
        addresses.push_back(address);
    }

    env.cost_estimate().budget().reset_default();
    client.remove_multiple_from_denylist(&admin, &addresses);

    for address in addresses.iter() {
        assert!(client.check(&address));
    }
}

#[test]
fn test_remove_multiple_from_denylist_over_batch_limit_rejected() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let mut addresses: Vec<Address> = Vec::new(&env);

    for _ in 0..(MAX_BATCH_SIZE + 1) {
        let address = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().persistent().set(&DataKey::Denied(address.clone()), &true);
        });
        addresses.push_back(address);
    }

    let first = addresses.get_unchecked(0);
    let result = client.try_remove_multiple_from_denylist(&admin, &addresses);
    assert_eq!(result, Err(Ok(Error::BatchTooLarge)));
    assert!(!client.check(&first));
}

#[test]
fn test_is_paused_tracks_pause_and_unpause() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    assert!(!client.is_paused());

    client.pause(&admin);
    assert!(client.is_paused());

    client.unpause(&admin);
    assert!(!client.is_paused());
}

#[test]
fn test_is_paused_false_before_initialize() {
    let env = Env::default();
    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(&env, &contract_id);
    assert!(!client.is_paused());
}

#[test]
fn test_is_paused_matches_mutation_rejection() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let target = Address::generate(&env);

    client.pause(&admin);
    assert!(client.is_paused());
    assert_eq!(
        client.try_add_to_denylist(&admin, &target),
        Err(Ok(Error::ContractPaused))
    );

    client.unpause(&admin);
    assert!(!client.is_paused());
    client.add_to_denylist(&admin, &target);
    assert!(!client.check(&target));
}

#[test]
fn test_double_initialize_fails() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let result = client.try_initialize(&admin);
    assert_eq!(result, Err(Ok(Error::AlreadyInitialized)));
}

#[test]
fn test_multisig_initialize() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let signer1 = Address::generate(&env);
    let signer2 = Address::generate(&env);
    let signer3 = Address::generate(&env);

    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(&env, &contract_id);

    // Initialize single-admin first
    client.initialize(&admin);

    // Then convert to multisig (2-of-3)
    let signers = vec![&env, admin.clone(), signer1.clone(), signer2.clone()];
    let result = client.try_initialize_multisig(&admin, &signers, &3);
    assert!(result.is_ok());
}

#[test]
fn test_multisig_invalid_threshold() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let signer1 = Address::generate(&env);

    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(&env, &contract_id);

    client.initialize(&admin);

    // Try to set threshold higher than signer count
    let signers = vec![&env, admin.clone(), signer1.clone()];
    let result = client.try_initialize_multisig(&admin, &signers, &5);
    assert_eq!(result, Err(Ok(Error::InvalidThreshold)));
}

#[test]
fn test_multisig_empty_signers_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(&env, &contract_id);

    client.initialize(&admin);

    // Try to initialize with empty signer set
    let signers = vec![&env];
    let result = client.try_initialize_multisig(&admin, &signers, &1);
    assert_eq!(result, Err(Ok(Error::InvalidSignerSet)));
}

#[test]
fn test_multisig_add_signer() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let signer1 = Address::generate(&env);
    let signer2 = Address::generate(&env);
    let new_signer = Address::generate(&env);

    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(&env, &contract_id);

    client.initialize(&admin);

    // Initialize 2-of-2 multisig
    let signers = vec![&env, admin.clone(), signer1.clone()];
    client.initialize_multisig(&admin, &signers, &2);

    // Add a new signer (first of two required approvals)
    let result = client.try_add_signer(&admin, &new_signer);
    assert!(result.is_ok());
}

#[test]
fn test_multisig_remove_signer() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let signer1 = Address::generate(&env);
    let signer2 = Address::generate(&env);

    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(&env, &contract_id);

    client.initialize(&admin);

    // Initialize 2-of-3 multisig
    let signers = vec![&env, admin.clone(), signer1.clone(), signer2.clone()];
    client.initialize_multisig(&admin, &signers, &2);

    // Remove one signer (should still have 2)
    let result = client.try_remove_signer(&admin, &signer2);
    assert!(result.is_ok());
}

#[test]
fn test_multisig_remove_signer_fails_if_only_one() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);

    let contract_id = env.register(DenylistGate, ());
    let client = DenylistGateClient::new(&env, &contract_id);

    client.initialize(&admin);

    // Initialize 1-of-1 multisig
    let signers = vec![&env, admin.clone()];
    client.initialize_multisig(&admin, &signers, &1);

    // Try to remove the only signer (should fail)
    let result = client.try_remove_signer(&admin, &admin);
    assert_eq!(result, Err(Ok(Error::InvalidSignerSet)));
}

fn setup_multisig<'a>(
    env: &'a Env,
    signer_count: u32,
    threshold: u32,
) -> (Address, soroban_sdk::Vec<Address>, DenylistGateClient<'a>) {
    let (admin, _contract_id, client) = setup(env);
    let mut signers = vec![env, admin.clone()];
    for _ in 1..signer_count {
        signers.push_back(Address::generate(env));
    }
    client.initialize_multisig(&admin, &signers, &threshold);
    (admin, signers, client)
}

#[test]
fn test_multisig_non_signer_cannot_add_signer() {
    let env = Env::default();
    let (_admin, signers, client) = setup_multisig(&env, 2, 1);
    let outsider = Address::generate(&env);
    let new_signer = Address::generate(&env);

    let result = client.try_add_signer(&outsider, &new_signer);
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
    assert_eq!(client.signers(), signers);
}

#[test]
fn test_multisig_non_signer_cannot_remove_signer() {
    let env = Env::default();
    let (_admin, signers, client) = setup_multisig(&env, 2, 1);
    let outsider = Address::generate(&env);
    let target = signers.get_unchecked(1);

    let result = client.try_remove_signer(&outsider, &target);
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
    assert_eq!(client.signers(), signers);
}

#[test]
fn test_multisig_signer_can_add_and_remove_signer() {
    let env = Env::default();
    let (admin, signers, client) = setup_multisig(&env, 2, 1);
    let new_signer = Address::generate(&env);

    client.add_signer(&admin, &new_signer);
    assert_eq!(client.signers().len(), 3);
    assert!(client.signers().iter().any(|s| s == new_signer));

    // The newly added signer is a genuine signer and can act in turn.
    let original = signers.get_unchecked(1);
    client.remove_signer(&new_signer, &original);
    assert_eq!(client.signers().len(), 2);
    assert!(!client.signers().iter().any(|s| s == original));
}

#[test]
fn test_multisig_removed_signer_loses_authority() {
    let env = Env::default();
    let (admin, signers, client) = setup_multisig(&env, 3, 1);
    let removed = signers.get_unchecked(2);
    client.remove_signer(&admin, &removed);

    let result = client.try_add_signer(&removed, &Address::generate(&env));
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
}

#[test]
fn test_multisig_change_needs_threshold_distinct_approvals() {
    let env = Env::default();
    let (admin, signers, client) = setup_multisig(&env, 3, 2);
    let other = signers.get_unchecked(1);
    let new_signer = Address::generate(&env);

    // One signer approving, even repeatedly, never reaches a threshold of 2.
    client.add_signer(&admin, &new_signer);
    client.add_signer(&admin, &new_signer);
    assert_eq!(client.signers().len(), 3);

    // A second distinct signer's approval applies the change.
    client.add_signer(&other, &new_signer);
    assert_eq!(client.signers().len(), 4);
    assert!(client.signers().iter().any(|s| s == new_signer));
}

#[test]
fn test_multisig_add_existing_signer_rejected() {
    let env = Env::default();
    let (admin, signers, client) = setup_multisig(&env, 2, 1);
    let existing = signers.get_unchecked(1);

    let result = client.try_add_signer(&admin, &existing);
    assert_eq!(result, Err(Ok(Error::SignerAlreadyExists)));
}

#[test]
fn test_multisig_remove_unknown_signer_rejected() {
    let env = Env::default();
    let (admin, _signers, client) = setup_multisig(&env, 2, 1);

    let result = client.try_remove_signer(&admin, &Address::generate(&env));
    assert_eq!(result, Err(Ok(Error::SignerNotInSet)));
}

#[test]
fn test_multisig_remove_below_threshold_rejected() {
    let env = Env::default();
    let (admin, signers, client) = setup_multisig(&env, 2, 2);
    let other = signers.get_unchecked(1);

    let result = client.try_remove_signer(&admin, &other);
    assert_eq!(result, Err(Ok(Error::InvalidThreshold)));
}

#[test]
fn test_signer_changes_require_multisig_to_be_enabled() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);

    let result = client.try_add_signer(&admin, &Address::generate(&env));
    assert_eq!(result, Err(Ok(Error::MultisigNotEnabled)));
}

#[test]
fn test_multisig_initialize_twice_fails() {
    let env = Env::default();
    let (admin, signers, client) = setup_multisig(&env, 2, 1);

    let result = client.try_initialize_multisig(&admin, &signers, &1);
    assert_eq!(result, Err(Ok(Error::AlreadyInitialized)));
}

#[test]
fn test_multisig_initialize_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let signers = vec![&env, impostor.clone()];

    let result = client.try_initialize_multisig(&impostor, &signers, &1);
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
}

// ---------------------------------------------------------------------------
// Admin transfer (#19)
// ---------------------------------------------------------------------------

mod admin_transfer {
    use super::setup;
    use crate::{DenylistGate, DenylistGateClient, Error};
    use soroban_sdk::testutils::{Address as _, Events as _};
    use soroban_sdk::{vec, Address, Env, IntoVal, Map, Symbol, Val};

    #[test]
    fn test_transfer_admin_emits_event_and_hands_over_control() {
        let env = Env::default();
        let (admin, contract_id, client) = setup(&env);
        let new_admin = Address::generate(&env);

        assert_eq!(client.get_admin(), admin);
        client.transfer_admin(&admin, &new_admin);

        assert_eq!(
            env.events().all(),
            vec![
                &env,
                (
                    contract_id.clone(),
                    (
                        Symbol::new(&env, "admin_transferred"),
                        admin.clone(),
                        new_admin.clone(),
                    )
                        .into_val(&env),
                    Map::<Symbol, Val>::new(&env).into_val(&env),
                ),
            ]
        );
        assert_eq!(client.get_admin(), new_admin);

        let mallory = Address::generate(&env);
        client.add_to_denylist(&new_admin, &mallory);
        assert!(!client.check(&mallory));
    }

    #[test]
    fn test_transfer_admin_rejects_non_admin() {
        let env = Env::default();
        let (admin, _contract_id, client) = setup(&env);
        let impostor = Address::generate(&env);

        let result = client.try_transfer_admin(&impostor, &impostor);
        assert_eq!(result, Err(Ok(Error::NotAuthorized)));

        // The real admin is unchanged and still in control.
        let mallory = Address::generate(&env);
        client.add_to_denylist(&admin, &mallory);
        assert!(!client.check(&mallory));
        assert_eq!(
            client.try_add_to_denylist(&impostor, &mallory),
            Err(Ok(Error::NotAuthorized))
        );
    }

    #[test]
    fn test_transfer_admin_revokes_old_admin_immediately() {
        let env = Env::default();
        let (old_admin, _contract_id, client) = setup(&env);
        let new_admin = Address::generate(&env);
        let mallory = Address::generate(&env);

        client.transfer_admin(&old_admin, &new_admin);

        assert_eq!(
            client.try_add_to_denylist(&old_admin, &mallory),
            Err(Ok(Error::NotAuthorized))
        );
        assert_eq!(
            client.try_remove_from_denylist(&old_admin, &mallory),
            Err(Ok(Error::NotAuthorized))
        );
        assert_eq!(client.try_pause(&old_admin), Err(Ok(Error::NotAuthorized)));
        assert_eq!(
            client.try_transfer_admin(&old_admin, &old_admin),
            Err(Ok(Error::NotAuthorized))
        );
        assert!(client.check(&mallory));
    }

    #[test]
    fn test_transfer_admin_works_while_paused() {
        let env = Env::default();
        let (admin, _contract_id, client) = setup(&env);
        let new_admin = Address::generate(&env);

        client.pause(&admin);
        client.transfer_admin(&admin, &new_admin);
        client.unpause(&new_admin);

        let mallory = Address::generate(&env);
        client.add_to_denylist(&new_admin, &mallory);
        assert!(!client.check(&mallory));
    }

    #[test]
    fn test_transfer_admin_fails_before_initialize() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(DenylistGate, ());
        let client = DenylistGateClient::new(&env, &contract_id);
        let someone = Address::generate(&env);

        assert_eq!(client.try_get_admin(), Err(Ok(Error::NotInitialized)));
        assert_eq!(
            client.try_transfer_admin(&someone, &someone),
            Err(Ok(Error::NotInitialized))
        );
    }
}

#[test]
fn test_add_and_remove_without_audit_log_is_unchanged() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    assert!(client.check(&alice));

    client.add_to_denylist(&admin, &alice);
    assert!(!client.check(&alice));

    client.remove_from_denylist(&admin, &alice);
    assert!(client.check(&alice));
}

#[test]
fn test_remove_multiple_from_denylist_removes_all_without_audit_log_noise() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.add_to_denylist(&admin, &alice);
    client.add_to_denylist(&admin, &bob);

    client.remove_multiple_from_denylist(&admin, &vec![&env, alice.clone(), bob.clone()]);

    assert!(client.check(&alice));
    assert!(client.check(&bob));
}

#[test]
fn test_clear_audit_log_emits_audit_log_cleared_event() {
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let audit_log = Address::generate(&env);
    client.set_audit_log(&admin, &audit_log);

    client.clear_audit_log(&admin);

    let events = compliance_test_trace::decoded_events(&env);
    assert_eq!(client.get_audit_log(), None);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "audit_log_cleared"), admin.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [(Symbol::new(&env, "previous"), Some(audit_log).into_val(&env))],
        )
        .into_val(&env));
}

#[test]
fn test_clear_audit_log_without_audit_log_emits_none_previous() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);

    client.clear_audit_log(&admin);

    let events = compliance_test_trace::decoded_events(&env);
    let (_, topics, data) = events.last().unwrap();
    assert_eq!(
        topics,
        (Symbol::new(&env, "audit_log_cleared"), admin).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [(
                Symbol::new(&env, "previous"),
                Option::<Address>::None.into_val(&env),
            )],
        )
        .into_val(&env));
}

#[test]
fn test_propose_upgrade_rejects_delay_below_minimum() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let wasm_hash = soroban_sdk::BytesN::from_array(&env, &[0; 32]);

    assert_eq!(
        client.try_propose_upgrade(
            &admin,
            &wasm_hash,
            &(MIN_UPGRADE_DELAY_LEDGERS - 1),
        ),
        Err(Ok(Error::UpgradeDelayTooShort))
    );
}

#[test]
fn test_propose_upgrade_accepts_minimum_delay() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let wasm_hash = soroban_sdk::BytesN::from_array(&env, &[0; 32]);

    assert_eq!(
        client.try_propose_upgrade(&admin, &wasm_hash, &MIN_UPGRADE_DELAY_LEDGERS),
        Ok(Ok(()))
    );
}

#[test]
fn test_propose_upgrade_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let wasm_hash = soroban_sdk::BytesN::from_array(&env, &[0; 32]);

    assert_eq!(
        client.try_propose_upgrade(&impostor, &wasm_hash, &MIN_UPGRADE_DELAY_LEDGERS),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_cancel_upgrade_rejects_non_admin() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let wasm_hash = soroban_sdk::BytesN::from_array(&env, &[0; 32]);

    client.propose_upgrade(&admin, &wasm_hash, &MIN_UPGRADE_DELAY_LEDGERS);

    assert_eq!(
        client.try_cancel_upgrade(&impostor),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_execute_upgrade_rejects_non_admin() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let wasm_hash = soroban_sdk::BytesN::from_array(&env, &[0; 32]);

    client.propose_upgrade(&admin, &wasm_hash, &MIN_UPGRADE_DELAY_LEDGERS);
    let start = env.ledger().sequence();
    env.ledger()
        .set_sequence_number(start + MIN_UPGRADE_DELAY_LEDGERS);

    assert_eq!(
        client.try_execute_upgrade(&impostor),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_propose_admin_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let proposed_admin = Address::generate(&env);

    assert_eq!(
        client.try_propose_admin(&impostor, &proposed_admin),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_cancel_admin_proposal_rejects_non_admin() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let proposed_admin = Address::generate(&env);

    client.propose_admin(&admin, &proposed_admin);

    assert_eq!(
        client.try_cancel_admin_proposal(&impostor),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_accept_admin_rejects_non_admin() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let proposed_admin = Address::generate(&env);

    client.propose_admin(&admin, &proposed_admin);

    assert_eq!(
        client.try_accept_admin(&impostor),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_reinitialize_after_initialize_fails() {
    let env = Env::default();
    let (_admin, _contract_id, client) = setup(&env);
    let other_admin = Address::generate(&env);

    assert_eq!(
        client.try_initialize(&other_admin),
        Err(Ok(Error::AlreadyInitialized))
    );
}


// ---------------------------------------------------------------------------
// Pending signer approvals (#577) and instance TTL (#582)
// ---------------------------------------------------------------------------

fn setup_two_of_three(env: &Env) -> (Address, Address, Address, DenylistGateClient<'_>) {
    let (admin, _contract_id, client) = setup(env);
    let s1 = Address::generate(env);
    let s2 = Address::generate(env);
    let signers = vec![env, admin.clone(), s1.clone(), s2.clone()];
    client.initialize_multisig(&admin, &signers, &2);
    (admin, s1, s2, client)
}

#[test]
fn test_pending_approvals_not_in_instance_storage() {
    let env = Env::default();
    let (admin, _s1, _s2, client) = setup_two_of_three(&env);
    let new_signer = Address::generate(&env);
    let action = SignerAction::Add(new_signer.clone());

    client.add_signer(&admin, &new_signer);

    let key = DataKey::PendingSignerAction(action.clone());
    env.as_contract(&client.address, || {
        assert!(!env.storage().instance().has(&key));
        assert!(env.storage().persistent().has(&key));
    });
    assert_eq!(client.pending_approvals(&action), vec![&env, admin.clone()]);
}

#[test]
fn test_expired_approval_does_not_count_toward_threshold() {
    let env = Env::default();
    let (admin, s1, _s2, client) = setup_two_of_three(&env);
    let new_signer = Address::generate(&env);
    let action = SignerAction::Add(new_signer.clone());

    client.add_signer(&admin, &new_signer);
    let start = env.ledger().sequence();
    env.ledger().set_sequence_number(start + APPROVAL_TTL_LEDGERS + 1);

    assert_eq!(client.pending_approvals(&action).len(), 0);

    // The stale approval from `admin` is ignored, so this is only 1 of 2.
    client.add_signer(&s1, &new_signer);
    assert_eq!(client.signers().len(), 3);
    assert_eq!(client.pending_approvals(&action), vec![&env, s1.clone()]);

    // A fresh second approval applies the action.
    client.add_signer(&admin, &new_signer);
    assert_eq!(client.signers().len(), 4);
    assert_eq!(client.pending_approvals(&action).len(), 0);
}

#[test]
fn test_signer_can_revoke_own_approval() {
    let env = Env::default();
    let (admin, s1, _s2, client) = setup_two_of_three(&env);
    let new_signer = Address::generate(&env);
    let action = SignerAction::Add(new_signer.clone());

    client.add_signer(&admin, &new_signer);
    client.revoke_approval(&admin, &action);
    assert_eq!(client.pending_approvals(&action).len(), 0);

    // With the first approval revoked, a second signer only reaches 1 of 2.
    client.add_signer(&s1, &new_signer);
    assert_eq!(client.signers().len(), 3);
}

#[test]
fn test_revoke_approval_rejects_non_signer() {
    let env = Env::default();
    let (_admin, _s1, _s2, client) = setup_two_of_three(&env);
    let outsider = Address::generate(&env);
    let action = SignerAction::SetThreshold(1);
    assert_eq!(
        client.try_revoke_approval(&outsider, &action),
        Err(Ok(Error::NotAuthorized))
    );
}

// ---------------------------------------------------------------------------
// Multisig-gated denylist mutations (#386)
// ---------------------------------------------------------------------------

#[test]
fn test_multisig_threshold_met_applies_add_to_denylist() {
    let env = Env::default();
    let (admin, s1, _s2, client) = setup_two_of_three(&env);
    let target = Address::generate(&env);

    // First approval alone does not mutate the denylist.
    client.add_to_denylist(&admin, &target);
    assert!(client.check(&target));

    // Second distinct signer reaches the 2-of-3 threshold.
    client.add_to_denylist(&s1, &target);
    assert!(!client.check(&target));
}

#[test]
fn test_multisig_threshold_unmet_leaves_state_unchanged() {
    let env = Env::default();
    let (admin, _s1, _s2, client) = setup_two_of_three(&env);
    let target = Address::generate(&env);

    client.add_to_denylist(&admin, &target);
    assert!(client.check(&target));
    assert!(!client.is_denylisted(&target));

    // Repeated approvals from the same signer never reach the threshold.
    client.add_to_denylist(&admin, &target);
    assert!(client.check(&target));
}

#[test]
fn test_multisig_non_signer_cannot_mutate_denylist() {
    let env = Env::default();
    let (_admin, _s1, _s2, client) = setup_two_of_three(&env);
    let outsider = Address::generate(&env);
    let target = Address::generate(&env);

    assert_eq!(
        client.try_add_to_denylist(&outsider, &target),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        client.try_remove_from_denylist(&outsider, &target),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        client.try_remove_multiple_from_denylist(&outsider, &vec![&env, target.clone()]),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(client.check(&target));
}

#[test]
fn test_multisig_compliance_officer_cannot_bypass() {
    let env = Env::default();
    let (admin, _s1, _s2, client) = setup_two_of_three(&env);
    let officer = Address::generate(&env);
    let target = Address::generate(&env);

    client.set_compliance_officer(&admin, &officer);

    // The officer is not a signer, so multisig mode rejects the mutation.
    assert_eq!(
        client.try_add_to_denylist(&officer, &target),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(client.check(&target));
}

#[test]
fn test_multisig_threshold_met_applies_remove_from_denylist() {
    let env = Env::default();
    let (admin, s1, _s2, client) = setup_two_of_three(&env);
    let target = Address::generate(&env);

    client.add_to_denylist(&admin, &target);
    client.add_to_denylist(&s1, &target);
    assert!(!client.check(&target));

    // First removal approval does not clear the entry.
    client.remove_from_denylist(&admin, &target);
    assert!(!client.check(&target));

    client.remove_from_denylist(&s1, &target);
    assert!(client.check(&target));
}

#[test]
fn test_multisig_threshold_met_applies_batch_remove() {
    let env = Env::default();
    let (admin, s1, _s2, client) = setup_two_of_three(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let batch = vec![&env, alice.clone(), bob.clone()];

    client.add_to_denylist(&admin, &alice);
    client.add_to_denylist(&s1, &alice);
    client.add_to_denylist(&admin, &bob);
    client.add_to_denylist(&s1, &bob);
    assert!(!client.check(&alice));
    assert!(!client.check(&bob));

    // One approval is not enough for the batch removal.
    client.remove_multiple_from_denylist(&admin, &batch);
    assert!(!client.check(&alice));
    assert!(!client.check(&bob));

    client.remove_multiple_from_denylist(&s1, &batch);
    assert!(client.check(&alice));
    assert!(client.check(&bob));
}

#[test]
fn test_denylist_mutation_authority_before_and_after_multisig() {
    let env = Env::default();
    let (admin, _contract_id, client) = setup(&env);
    let officer = Address::generate(&env);
    let target = Address::generate(&env);

    // Before multisig mode, the admin alone can mutate the denylist.
    client.add_to_denylist(&admin, &target);
    assert!(!client.check(&target));
    client.remove_from_denylist(&admin, &target);
    assert!(client.check(&target));

    // Enable 2-of-3 multisig; the admin is now just one signer.
    let s1 = Address::generate(&env);
    let s2 = Address::generate(&env);
    let signers = vec![&env, admin.clone(), s1.clone(), s2.clone()];
    client.initialize_multisig(&admin, &signers, &2);

    // A single admin approval no longer mutates the denylist.
    client.add_to_denylist(&admin, &target);
    assert!(client.check(&target));

    // A second signer completes the threshold.
    client.add_to_denylist(&s1, &target);
    assert!(!client.check(&target));

    // The compliance officer still cannot bypass multisig mode.
    client.set_compliance_officer(&admin, &officer);
    assert_eq!(
        client.try_remove_from_denylist(&officer, &target),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(!client.check(&target));
}

#[test]
fn test_write_path_extends_instance_ttl() {
    use soroban_sdk::testutils::storage::Instance as _;
    let env = Env::default();
    let (admin, contract_id, client) = setup(&env);
    let ttl = || env.as_contract(&contract_id, || env.storage().instance().get_ttl());
    assert_eq!(ttl(), INSTANCE_TTL_EXTEND_TO);

    let start = env.ledger().sequence();
    env.ledger()
        .set_sequence_number(start + INSTANCE_TTL_EXTEND_TO - INSTANCE_TTL_THRESHOLD + 10);
    assert!(ttl() < INSTANCE_TTL_THRESHOLD);

    client.add_to_denylist(&admin, &Address::generate(&env));
    assert_eq!(ttl(), INSTANCE_TTL_EXTEND_TO);
}

#[test]
fn check_pair_reports_failing_side() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let a = Address::generate(&env);
    let b = Address::generate(&env);
    assert_eq!(client.try_check_pair(&a, &b), Ok(Ok(())));
    client.add_to_denylist(&admin, &b);
    assert_eq!(client.try_check_pair(&a, &b), Err(Ok(Error::ReceiverDenied)));
    client.add_to_denylist(&admin, &a);
    assert_eq!(client.try_check_pair(&a, &b), Err(Ok(Error::SenderDenied)));
    client.remove_from_denylist(&admin, &b);
    assert_eq!(client.try_check_pair(&b, &a), Err(Ok(Error::ReceiverDenied)));
}

#[test]
fn entries_record_source_list() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let tagged = Address::generate(&env);
    let plain = Address::generate(&env);
    let ofac = Symbol::new(&env, "OFAC");
    client.add_to_denylist_with_source(&admin, &tagged, &ofac);
    client.add_to_denylist(&admin, &plain);

    assert_eq!(
        client.get_entry(&tagged),
        Some(DenylistEntry { address: tagged.clone(), source: Some(ofac.clone()) })
    );
    assert_eq!(client.get_entry(&plain).unwrap().source, None);
    assert!(client.is_denylisted(&tagged));

    client.remove_from_denylist(&admin, &tagged);
    assert_eq!(client.get_entry(&tagged), None);
    client.add_to_denylist(&admin, &tagged);
    assert_eq!(client.get_entry(&tagged).unwrap().source, None);
}

#[test]
fn list_by_source_empty_for_unknown_source() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let ofac = Symbol::new(&env, "OFAC");
    let unknown = Symbol::new(&env, "UNKNOWN");

    client.add_to_denylist_with_source(&admin, &Address::generate(&env), &ofac);

    let page = client.list_by_source(&unknown, &None, &10);
    assert_eq!(page.entries.len(), 0);
    assert_eq!(page.next_cursor, None);
}

#[test]
fn list_by_source_single_page() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let ofac = Symbol::new(&env, "OFAC");
    let eu = Symbol::new(&env, "EU");

    let a = Address::generate(&env);
    let b = Address::generate(&env);
    let c = Address::generate(&env);
    client.add_to_denylist_with_source(&admin, &a, &ofac);
    client.add_to_denylist_with_source(&admin, &b, &ofac);
    client.add_to_denylist_with_source(&admin, &c, &eu);

    let page = client.list_by_source(&ofac, &None, &10);
    assert_eq!(page.entries.len(), 2);
    assert_eq!(page.next_cursor, None);
    assert!(page.entries.iter().any(|e| e.address == a));
    assert!(page.entries.iter().any(|e| e.address == b));
    assert!(!page.entries.iter().any(|e| e.address == c));
}

#[test]
fn list_by_source_paginates_with_cursor() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let ofac = Symbol::new(&env, "OFAC");

    let mut expected = Vec::new(&env);
    for _ in 0..5 {
        let addr = Address::generate(&env);
        client.add_to_denylist_with_source(&admin, &addr, &ofac);
        expected.push_back(addr);
    }

    let mut seen = Vec::new(&env);
    let mut cursor = None;
    let mut pages = 0u32;
    loop {
        let page = client.list_by_source(&ofac, &cursor, &2);
        assert!(page.entries.len() <= 2);
        for entry in page.entries.iter() {
            seen.push_back(entry.address.clone());
        }
        pages += 1;
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
        assert!(pages <= 10, "pagination did not terminate");
    }

    assert_eq!(pages, 3);
    assert_eq!(seen.len(), 5);
    for addr in expected.iter() {
        assert!(seen.iter().any(|s| s == addr));
    }
}

#[test]
fn list_by_source_clamps_limit_and_handles_zero_limit() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let ofac = Symbol::new(&env, "OFAC");

    for _ in 0..3 {
        client.add_to_denylist_with_source(&admin, &Address::generate(&env), &ofac);
    }

    // A zero limit must not panic and must not return entries.
    let zero_page = client.list_by_source(&ofac, &None, &0);
    assert_eq!(zero_page.entries.len(), 0);

    // An oversized limit is clamped to the maximum page size.
    let big_page = client.list_by_source(&ofac, &None, &u32::MAX);
    assert!(big_page.entries.len() <= MAX_PAGE_SIZE);
    assert_eq!(big_page.entries.len(), 3);
    assert_eq!(big_page.next_cursor, None);
}

#[test]
fn list_by_source_excludes_removed_entries() {
    let env = Env::default();
    let (admin, _, client) = setup(&env);
    let ofac = Symbol::new(&env, "OFAC");

    let kept = Address::generate(&env);
    let removed = Address::generate(&env);
    client.add_to_denylist_with_source(&admin, &kept, &ofac);
    client.add_to_denylist_with_source(&admin, &removed, &ofac);

    client.remove_from_denylist(&admin, &removed);

    let page = client.list_by_source(&ofac, &None, &10);
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries.get_unchecked(0).address, kept);
    assert!(!page.entries.iter().any(|e| e.address == removed));
}

mod check_pair_composition {
    use super::setup;
    use proptest::prelude::*;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::{Address, Env};

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn check_pair_equals_check_from_and_check_to(
            from_denied in any::<bool>(),
            to_denied in any::<bool>(),
        ) {
            let env = Env::default();
            let (admin, _, client) = setup(&env);
            let from = Address::generate(&env);
            let to = Address::generate(&env);

            if from_denied {
                client.add_to_denylist(&admin, &from);
            }
            if to_denied {
                client.add_to_denylist(&admin, &to);
            }

            let expected = client.check(&from) && client.check(&to);
            let actual = client.try_check_pair(&from, &to).is_ok();
            prop_assert_eq!(actual, expected);
        }
    }
}
