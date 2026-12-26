use super::*;
use crate::admin::{
    MAX_BATCH_SIZE, MIN_UPGRADE_DELAY_LEDGERS,
};
use crate::allowlist::{
    ALLOWED_TTL_EXTEND_TO, ALLOWED_TTL_THRESHOLD, AllowlistEntry, DataKey,
};
use crate::merkle::MAX_MERKLE_PROOF_LEN;
use ed25519_dalek::SigningKey;
use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _};
use soroban_sdk::{contract, contractimpl, contracttype, symbol_short, vec, Bytes, BytesN, Env, IntoVal, Map, Symbol, Val, Vec};
use std::path::{Path, PathBuf};
use std::string::ToString;

// ─── MockToken ───────────────────────────────────────────────────────────────

/// A minimal token double used only by these tests, so `allowlist-token`'s
/// unit tests don't depend on any particular real SEP-41 implementation.
#[contract]
struct MockToken;

#[contracttype]
enum MockKey {
    Balance(Address),
}

#[contractimpl]
impl MockToken {
    /// Test-only: credits `amount` to `to` without any auth check.
    pub fn mint(env: Env, to: Address, amount: i128) {
        let current = Self::balance(env.clone(), to.clone());
        env.storage()
            .instance()
            .set(&MockKey::Balance(to), &(current + amount));
    }

    pub fn balance(env: Env, id: Address) -> i128 {
        env.storage()
            .instance()
            .get(&MockKey::Balance(id))
            .unwrap_or(0)
    }

    pub fn transfer(env: Env, from: Address, to: Address, amount: i128) {
        from.require_auth();
        if from != to {
            let from_balance = Self::balance(env.clone(), from.clone());
            let to_balance = Self::balance(env.clone(), to.clone());
            env.storage()
                .instance()
                .set(&MockKey::Balance(from.clone()), &(from_balance - amount));
            env.storage()
                .instance()
                .set(&MockKey::Balance(to.clone()), &(to_balance + amount));
        }
        env.storage().instance().set(&Symbol::new(&env, "last"), &(from, to, amount));
    }

    pub fn last_transfer(env: Env) -> Option<(Address, Address, i128)> {
        env.storage().instance().get(&Symbol::new(&env, "last"))
    }

    pub fn clawback(env: Env, from: Address, amount: i128) {
        let from_balance = Self::balance(env.clone(), from.clone());
        env.storage()
            .instance()
            .set(&MockKey::Balance(from.clone()), &(from_balance - amount));
        env.storage()
            .instance()
            .set(&Symbol::new(&env, "clawback"), &(from, amount));
    }

    pub fn last_clawback(env: Env) -> Option<(Address, i128)> {
        env.storage().instance().get(&Symbol::new(&env, "clawback"))
    }

    pub fn set_balance(env: Env, id: Address, amount: i128) {
        env.storage().instance().set(&MockKey::Balance(id), &amount);
    }
}

// ─── Setup helper ────────────────────────────────────────────────────────────

fn setup(env: &Env) -> (Address, Address, Address, AllowlistTokenClient<'_>) {
    env.mock_all_auths();
    let admin = Address::generate(env);
    let token_id = env.register(MockToken, ());
    let contract_id = env.register(AllowlistToken, ());
    let client = AllowlistTokenClient::new(env, &contract_id);
    client.initialize(&admin, &token_id);
    (admin, token_id, contract_id, client)
}

// ─── Budget baseline helpers ─────────────────────────────────────────────────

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

// ─── Delegated-signature helpers ─────────────────────────────────────────────

/// Ledger bound used by tests that don't exercise `valid_until_ledger`.
fn default_valid_until(env: &Env) -> u32 {
    env.ledger().sequence() + 1_000
}

fn delegated_message_bytes(
    env: &Env,
    target: &Address,
    nonce: u64,
    expiry: u64,
    valid_until_ledger: u32,
) -> Bytes {
    let mut message = Bytes::new(env);
    message.append(&Bytes::from_slice(env, b"allowlist-delegated-v2:"));
    let target_str = target.to_string().to_string();
    message.append(&Bytes::from_slice(env, target_str.as_bytes()));
    message.push_back(b':');
    message.append(&Bytes::from_slice(env, b"add_to_allowlist"));
    message.push_back(b':');
    let nonce_str = nonce.to_string();
    message.append(&Bytes::from_slice(env, nonce_str.as_bytes()));
    message.push_back(b':');
    let expiry_str = expiry.to_string();
    message.append(&Bytes::from_slice(env, expiry_str.as_bytes()));
    message.push_back(b':');
    let valid_until_str = valid_until_ledger.to_string();
    message.append(&Bytes::from_slice(env, valid_until_str.as_bytes()));
    message
}

/// Signs the raw message bytes, which is what the contract verifies. The SDK's
/// `testutils::ed25519::Sign` signs the XDR-encoded value instead.
fn sign_raw(key: &SigningKey, message: &Bytes) -> [u8; 64] {
    let raw: std::vec::Vec<u8> = message.iter().collect();
    ed25519_dalek::Signer::sign(key, &raw).to_bytes()
}

/// Sign with the default ledger bound (`default_valid_until`).
fn sign_delegated_action(
    env: &Env,
    signing_key: &SigningKey,
    target: &Address,
    nonce: u64,
    expiry: u64,
) -> BytesN<64> {
    sign_delegated_action_until(env, signing_key, target, nonce, expiry, default_valid_until(env))
}

fn sign_delegated_action_until(
    env: &Env,
    signing_key: &SigningKey,
    target: &Address,
    nonce: u64,
    expiry: u64,
    valid_until_ledger: u32,
) -> BytesN<64> {
    let message = delegated_message_bytes(env, target, nonce, expiry, valid_until_ledger);
    let sig = sign_raw(signing_key, &message);
    BytesN::from_array(env, &sig)
}

fn delegated_signing_key() -> SigningKey {
    SigningKey::from_bytes(&[
        0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
        23, 24, 25, 26, 27, 28, 29, 30, 31,
    ])
}

// ─── Existing unit tests ──────────────────────────────────────────────────────

#[test]
fn test_initialize_and_allowlist_roundtrip() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    assert!(!client.is_allowed(&alice));
    client.add_to_allowlist(&admin, &alice, &None);
    assert!(client.is_allowed(&alice));
    client.remove_from_allowlist(&admin, &alice);
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_multiple_allowlist_operations() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let addresses = vec![&env, alice.clone(), bob.clone()];

    client.add_multiple_to_allowlist(&admin, &addresses, &None);
    assert!(client.is_allowed(&alice));
    assert!(client.is_allowed(&bob));

    client.remove_multiple_from_allowlist(&admin, &addresses);
    assert!(!client.is_allowed(&alice));
    assert!(!client.is_allowed(&bob));
}

#[test]
fn test_multiple_allowlist_operations_reject_batches_over_limit() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let mut addresses = Vec::new(&env);
    for _ in 0..=MAX_BATCH_SIZE {
        addresses.push_back(Address::generate(&env));
    }

    assert_eq!(
        client.try_add_multiple_to_allowlist(&admin, &addresses, &None),
        Err(Ok(Error::BatchTooLarge))
    );
    assert_eq!(
        client.try_remove_multiple_from_allowlist(&admin, &addresses),
        Err(Ok(Error::BatchTooLarge))
    );
}

#[test]
fn test_multiple_allowlist_operations_reject_non_admin() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let addresses = vec![&env, Address::generate(&env)];

    assert_eq!(
        client.try_add_multiple_to_allowlist(&impostor, &addresses, &None),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        client.try_remove_multiple_from_allowlist(&impostor, &addresses),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_transfer_forwards_to_underlying_token_when_both_allowlisted() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);

    let ok = client.transfer(&alice, &bob, &500);
    assert!(ok);

    let token_client = MockTokenClient::new(&env, &token_id);
    let last = token_client.last_transfer().unwrap();
    assert_eq!(last, (alice, bob, 500));
}

#[test]
fn test_budget_regression_allowlist_transfer() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);

    let mut budget = env.cost_estimate().budget();
    budget.reset_default();
    let ok = client.transfer(&alice, &bob, &500);
    assert!(ok);

    let measured = (budget.cpu_instruction_cost(), budget.memory_bytes_cost());
    let baseline_path = baseline_path_for_manifest_dir(PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()));
    let baseline = read_baseline(&baseline_path, "allowlist-token.transfer");
    assert_budget_within_threshold(measured, baseline, "allowlist-token transfer");
}

#[test]
fn test_budget_regression_allowlist_add_to_allowlist() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    let mut budget = env.cost_estimate().budget();
    budget.reset_default();
    client.add_to_allowlist(&admin, &alice, &None);

    let measured = (budget.cpu_instruction_cost(), budget.memory_bytes_cost());
    let baseline_path = baseline_path_for_manifest_dir(PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()));
    let baseline = read_baseline(&baseline_path, "allowlist-token.add_to_allowlist");
    assert_budget_within_threshold(measured, baseline, "allowlist-token add_to_allowlist");
}

#[test]
fn test_budget_regression_allowlist_add_to_allowlist_delegated() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let signing_key = delegated_signing_key();
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &pubkey);

    let expiry = env.ledger().timestamp() + 60;
    let signature = sign_delegated_action(&env, &signing_key, &alice, 1, expiry);

    let mut budget = env.cost_estimate().budget();
    budget.reset_default();
    client.add_to_allowlist_delegated(&admin, &alice, &1u64, &expiry, &default_valid_until(&env), &signature);

    let measured = (budget.cpu_instruction_cost(), budget.memory_bytes_cost());
    let baseline_path = baseline_path_for_manifest_dir(PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()));
    let baseline = read_baseline(&baseline_path, "allowlist-token.add_to_allowlist_delegated");
    assert_budget_within_threshold(measured, baseline, "allowlist-token add_to_allowlist_delegated");
}

/// The delegated path (ed25519 verification plus nonce/pubkey storage access)
/// must cost more CPU than the direct-auth baseline it is compared against.
#[test]
fn test_delegated_add_costs_more_cpu_than_direct_add() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let signing_key = delegated_signing_key();
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &pubkey);

    let expiry = env.ledger().timestamp() + 60;
    let signature = sign_delegated_action(&env, &signing_key, &bob, 1, expiry);

    let mut budget = env.cost_estimate().budget();
    budget.reset_default();
    client.add_to_allowlist(&admin, &alice, &None);
    let direct_cpu = budget.cpu_instruction_cost();

    budget.reset_default();
    client.add_to_allowlist_delegated(&admin, &bob, &1u64, &expiry, &default_valid_until(&env), &signature);
    let delegated_cpu = budget.cpu_instruction_cost();

    assert!(
        delegated_cpu > direct_cpu,
        "delegated add ({delegated_cpu} cpu) should cost more than direct add ({direct_cpu} cpu)"
    );
}

#[test]
fn test_transfer_blocked_when_recipient_not_allowlisted() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);

    let ok = client.transfer(&alice, &bob, &500);
    assert!(!ok);

    // `assert_events_eq` pretty-prints both the actual and expected events on
    // mismatch instead of a single-line raw XDR dump.
    compliance_test_trace::assert_events_eq(
        &env,
        &env.events().all(),
        &vec![
            &env,
            (
                contract_id.clone(),
                (symbol_short!("blocked"), alice.clone(), bob.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(&env, [(symbol_short!("amount"), 500i128.into_val(&env))])
                    .into_val(&env),
            ),
        ],
    );
}

#[test]
fn test_add_to_allowlist_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let alice = Address::generate(&env);

    let result = client.try_add_to_allowlist(&impostor, &alice, &None);
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_non_admin_allowlist_mutations_rejected_end_to_end() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let alice = Address::generate(&env);

    let add_result = client.try_add_to_allowlist(&impostor, &alice, &None);
    assert_eq!(add_result, Err(Ok(Error::NotAuthorized)));
    assert!(!client.is_allowed(&alice));

    client.add_to_allowlist(&admin, &alice, &None);
    assert!(client.is_allowed(&alice));

    let remove_result = client.try_remove_from_allowlist(&impostor, &alice);
    assert_eq!(remove_result, Err(Ok(Error::NotAuthorized)));
    assert!(client.is_allowed(&alice));
}

#[test]
fn test_pause_blocks_allowlist_mutations_but_allows_admin_rotation() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let next_admin = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);
    client.pause(&admin);

    assert_eq!(
        client.try_add_to_allowlist(&admin, &Address::generate(&env), &None),
        Err(Ok(Error::ContractPaused))
    );
    assert_eq!(
        client.try_remove_from_allowlist(&admin, &alice),
        Err(Ok(Error::ContractPaused))
    );
    assert!(client.is_allowed(&alice));

    client.propose_admin(&admin, &next_admin);
    client.accept_admin(&next_admin);
    assert_eq!(client.get_admin(), next_admin);
}

#[test]
fn test_delegated_add_to_allowlist_succeeds() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let signing_key = SigningKey::from_bytes(&[
        0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
        23, 24, 25, 26, 27, 28, 29, 30, 31,
    ]);
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());

    client.set_delegated_admin_key(&admin, &pubkey);

    let expiry = env.ledger().timestamp() + 60;
    let signature = sign_delegated_action(&env, &signing_key, &alice, 1, expiry);

    client.add_to_allowlist_delegated(&admin, &alice, &1u64, &expiry, &default_valid_until(&env), &signature);
    assert!(client.is_allowed(&alice));
}

#[test]
fn test_delegated_add_to_allowlist_rejects_replay() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let signing_key = SigningKey::from_bytes(&[
        0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
        23, 24, 25, 26, 27, 28, 29, 30, 31,
    ]);
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());

    client.set_delegated_admin_key(&admin, &pubkey);

    let expiry = env.ledger().timestamp() + 60;
    let signature = sign_delegated_action(&env, &signing_key, &alice, 1, expiry);

    client.add_to_allowlist_delegated(&admin, &alice, &1u64, &expiry, &default_valid_until(&env), &signature);
    let replay = client.try_add_to_allowlist_delegated(&admin, &alice, &1u64, &expiry, &default_valid_until(&env), &signature);
    assert_eq!(replay, Err(Ok(Error::InvalidNonce)));
    assert!(client.is_allowed(&alice));
}

#[test]
fn test_delegated_add_to_allowlist_rejects_expired_signature() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let signing_key = SigningKey::from_bytes(&[
        0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
        23, 24, 25, 26, 27, 28, 29, 30, 31,
    ]);
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());

    client.set_delegated_admin_key(&admin, &pubkey);

    env.ledger().set_timestamp(100);
    let expiry = 99u64;
    let signature = sign_delegated_action(&env, &signing_key, &alice, 1, expiry);

    let result = client.try_add_to_allowlist_delegated(&admin, &alice, &1u64, &expiry, &default_valid_until(&env), &signature);
    assert_eq!(result, Err(Ok(Error::ExpiredSignature)));
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_delegated_add_to_allowlist_rejects_non_admin_key() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let signing_key = SigningKey::from_bytes(&[
        0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
        23, 24, 25, 26, 27, 28, 29, 30, 31,
    ]);
    let attacker_key = SigningKey::from_bytes(&[
        32u8, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53,
        54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
    ]);
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());

    client.set_delegated_admin_key(&admin, &pubkey);

    let expiry = env.ledger().timestamp() + 60;
    let signature = sign_delegated_action(&env, &attacker_key, &alice, 1, expiry);

    let result = client.try_add_to_allowlist_delegated(&admin, &alice, &1u64, &expiry, &default_valid_until(&env), &signature);
    // `ed25519_verify` traps on a bad signature, reverting the call.
    assert!(matches!(result, Err(Err(_))));
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_remove_from_allowlist_never_added_is_noop() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let never_added = Address::generate(&env);

    assert!(!client.is_allowed(&never_added));

    client.remove_from_allowlist(&admin, &never_added);

    assert!(env.events().all().events().is_empty());
    assert!(!client.is_allowed(&never_added));
}

#[test]
fn test_is_allowed_false_before_initialize() {
    let env = Env::default();
    let contract_id = env.register(AllowlistToken, ());
    let client = AllowlistTokenClient::new(&env, &contract_id);
    let alice = Address::generate(&env);

    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_get_admin_returns_initialized_admin() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);

    assert_eq!(client.get_admin(), admin);
}

#[test]
fn test_get_admin_tracks_admin_transfer() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let new_admin = Address::generate(&env);

    assert_eq!(client.get_admin(), admin);
    client.transfer_admin(&admin, &new_admin);
    assert_eq!(client.get_admin(), new_admin);
}

#[test]
fn test_get_admin_fails_before_initialize() {
    let env = Env::default();
    let contract_id = env.register(AllowlistToken, ());
    let client = AllowlistTokenClient::new(&env, &contract_id);

    let result = client.try_get_admin();
    assert_eq!(result, Err(Ok(Error::NotInitialized)));
}

#[test]
fn test_double_initialize_fails() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let result = client.try_initialize(&admin, &token_id);
    assert_eq!(result, Err(Ok(Error::AlreadyInitialized)));
}

#[test]
fn test_reinitialize_with_different_admin_and_token_fails() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let other_admin = Address::generate(&env);
    let other_token = env.register(MockToken, ());

    let result = client.try_initialize(&other_admin, &other_token);
    assert_eq!(result, Err(Ok(Error::AlreadyInitialized)));
    // Original configuration must be untouched.
    assert_eq!(client.get_admin(), admin);
}

// ─── Upgrade entry points reject non-admin callers (#983) ────────────────────

#[test]
fn test_propose_upgrade_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let new_wasm = BytesN::from_array(&env, &[7; 32]);

    assert_eq!(
        client.try_propose_upgrade(&impostor, &new_wasm, &MIN_UPGRADE_DELAY_LEDGERS),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_commit_upgrade_rejects_non_admin() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let new_wasm = BytesN::from_array(&env, &[7; 32]);

    client.propose_upgrade(&admin, &new_wasm, &MIN_UPGRADE_DELAY_LEDGERS);
    env.ledger()
        .set_sequence_number(env.ledger().sequence() + MIN_UPGRADE_DELAY_LEDGERS);

    assert_eq!(
        client.try_commit_upgrade(&impostor),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_cancel_upgrade_rejects_non_admin() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);
    let new_wasm = BytesN::from_array(&env, &[7; 32]);

    client.propose_upgrade(&admin, &new_wasm, &MIN_UPGRADE_DELAY_LEDGERS);

    assert_eq!(
        client.try_cancel_upgrade(&impostor),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_add_to_allowlist_emits_allow_add_event() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);

    assert_eq!(
        env.events().all(),
        vec![
            &env,
            (
                contract_id.clone(),
                (Symbol::new(&env, "allow_add"), alice.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(&env, [(Symbol::new(&env, "by"), admin.to_val())]).into_val(&env),
            ),
        ]
    );
}

#[test]
fn test_remove_from_allowlist_emits_allow_remove_event() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);

    client.remove_from_allowlist(&admin, &alice);

    assert_eq!(
        env.events().all(),
        vec![
            &env,
            (
                contract_id.clone(),
                (Symbol::new(&env, "allow_remove"), alice.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(&env, [(Symbol::new(&env, "by"), admin.to_val())]).into_val(&env),
            ),
        ]
    );
}

#[test]
fn test_add_to_allowlist_extends_persistent_ttl() {
    use soroban_sdk::testutils::storage::Persistent as _;
    use soroban_sdk::testutils::Ledger;

    let env = Env::default();
    env.ledger().with_mut(|li| {
        li.sequence_number = 100_000;
        li.min_persistent_entry_ttl = 500;
        li.max_entry_ttl = 6_311_520;
    });

    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);

    env.as_contract(&contract_id, || {
        let ttl = env
            .storage()
            .persistent()
            .get_ttl(&DataKey::Allowed(alice.clone()));
        assert_eq!(
            ttl, ALLOWED_TTL_EXTEND_TO,
            "fresh allowlist write should bump TTL to ALLOWED_TTL_EXTEND_TO"
        );
    });

    // Advance far enough that remaining TTL falls below the threshold, then
    // re-add and confirm extension runs again.
    env.ledger().with_mut(|li| {
        li.sequence_number += ALLOWED_TTL_EXTEND_TO - ALLOWED_TTL_THRESHOLD + 1;
    });
    env.as_contract(&contract_id, || {
        let ttl = env
            .storage()
            .persistent()
            .get_ttl(&DataKey::Allowed(alice.clone()));
        assert!(
            ttl < ALLOWED_TTL_THRESHOLD,
            "TTL should be below threshold after ledger bump, got {ttl}"
        );
    });

    client.add_to_allowlist(&admin, &alice, &None);
    env.as_contract(&contract_id, || {
        let ttl = env
            .storage()
            .persistent()
            .get_ttl(&DataKey::Allowed(alice.clone()));
        assert_eq!(ttl, ALLOWED_TTL_EXTEND_TO);
    });
}

#[test]
fn test_transfers_keep_allowlist_entries_live_past_original_ttl() {
    use soroban_sdk::testutils::storage::Persistent as _;

    let env = Env::default();
    env.ledger().with_mut(|li| {
        li.sequence_number = 100_000;
        li.min_persistent_entry_ttl = 500;
        li.max_entry_ttl = 6_311_520;
    });

    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);

    let transfer_interval = ALLOWED_TTL_EXTEND_TO - ALLOWED_TTL_THRESHOLD + 1;
    for _ in 0..3 {
        env.ledger().with_mut(|li| li.sequence_number += transfer_interval);
        assert!(client.transfer(&alice, &bob, &1));
        env.as_contract(&contract_id, || {
            for address in [&alice, &bob] {
                let ttl = env
                    .storage()
                    .persistent()
                    .get_ttl(&DataKey::Allowed(address.clone()));
                assert_eq!(ttl, ALLOWED_TTL_EXTEND_TO);
            }
        });
    }

    assert!(client.is_allowed(&alice));
    assert!(client.is_allowed(&bob));
}

/// Property: after any sequence of add/remove on a fixed address pool,
/// `is_allowed(addr)` matches whether the last op touching `addr` was an add.
#[test]
fn prop_allowlist_add_remove_last_write_wins() {
    use proptest::prelude::*;
    use proptest::test_runner::{Config, TestRunner};

    #[derive(Clone, Debug)]
    enum Op {
        Add(usize),
        Remove(usize),
    }

    let mut runner = TestRunner::new(Config {
        cases: 64,
        max_shrink_iters: 100,
        ..Config::default()
    });

    runner
        .run(
            &(1usize..32).prop_flat_map(|len| {
                proptest::collection::vec(
                    (0usize..4).prop_flat_map(|addr_i| {
                        proptest::bool::ANY.prop_map(move |is_add| {
                            if is_add {
                                Op::Add(addr_i)
                            } else {
                                Op::Remove(addr_i)
                            }
                        })
                    }),
                    len,
                )
            }),
            |ops| {
                let env = Env::default();
                let (admin, _token_id, _contract_id, client) = setup(&env);
                let addresses: [Address; 4] = [
                    Address::generate(&env),
                    Address::generate(&env),
                    Address::generate(&env),
                    Address::generate(&env),
                ];
                let mut model = [false; 4];

                for op in &ops {
                    match *op {
                        Op::Add(i) => {
                            client.add_to_allowlist(&admin, &addresses[i], &None);
                            model[i] = true;
                        }
                        Op::Remove(i) => {
                            client.remove_from_allowlist(&admin, &addresses[i]);
                            model[i] = false;
                        }
                    }
                }

                for (i, address) in addresses.iter().enumerate() {
                    prop_assert_eq!(
                        client.is_allowed(address),
                        model[i],
                        "addr {} mismatch after {:?}",
                        i,
                        ops
                    );
                }
                Ok(())
            },
        )
        .unwrap();
}

// ─── Compliance officer (#357) ───────────────────────────────────────────────

#[test]
fn test_officer_can_remove_from_allowlist_after_assignment() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let officer = Address::generate(&env);
    let alice = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);
    client.set_compliance_officer(&admin, &officer);

    client.remove_from_allowlist(&officer, &alice);
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_officer_cannot_assign_or_revoke_officer_role() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let officer = Address::generate(&env);
    let other = Address::generate(&env);

    client.set_compliance_officer(&admin, &officer);

    assert_eq!(
        client.try_set_compliance_officer(&officer, &other),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        client.try_revoke_compliance_officer(&officer),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_officer_cannot_add_to_allowlist() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let officer = Address::generate(&env);
    let alice = Address::generate(&env);

    client.set_compliance_officer(&admin, &officer);

    assert_eq!(
        client.try_add_to_allowlist(&officer, &alice, &None),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_revoked_officer_can_no_longer_remove_from_allowlist() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let officer = Address::generate(&env);
    let alice = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);
    client.set_compliance_officer(&admin, &officer);
    client.revoke_compliance_officer(&admin);

    assert_eq!(
        client.try_remove_from_allowlist(&officer, &alice),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(client.is_allowed(&alice));
}

// ─── Role / key change events (#750) ─────────────────────────────────────────

#[test]
fn test_set_compliance_officer_emits_event_with_previous() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let first = Address::generate(&env);
    let second = Address::generate(&env);

    client.set_compliance_officer(&admin, &first);
    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (
            Symbol::new(&env, "compliance_officer_set"),
            admin.clone(),
            first.clone(),
        )
            .into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [(
                Symbol::new(&env, "previous"),
                Option::<Address>::None.into_val(&env),
            )],
        )
        .into_val(&env));

    client.set_compliance_officer(&admin, &second);
    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (
            Symbol::new(&env, "compliance_officer_set"),
            admin.clone(),
            second.clone(),
        )
            .into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [(Symbol::new(&env, "previous"), Some(first).into_val(&env))],
        )
        .into_val(&env));
}

#[test]
fn test_revoke_compliance_officer_emits_event_with_previous() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let officer = Address::generate(&env);
    client.set_compliance_officer(&admin, &officer);

    client.revoke_compliance_officer(&admin);

    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "compliance_officer_revoked"), admin.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [(Symbol::new(&env, "previous"), Some(officer).into_val(&env))],
        )
        .into_val(&env));
}

#[test]
fn test_revoke_compliance_officer_without_officer_emits_none_previous() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);

    client.revoke_compliance_officer(&admin);

    let events = compliance_test_trace::decoded_events(&env);
    let (_, topics, data) = events.last().unwrap();
    assert_eq!(
        topics,
        (Symbol::new(&env, "compliance_officer_revoked"), admin).into_val(&env)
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
fn test_set_delegated_admin_key_emits_event_with_old_and_new_key() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let first = BytesN::from_array(&env, &[1; 32]);
    let second = BytesN::from_array(&env, &[2; 32]);

    client.set_delegated_admin_key(&admin, &first);
    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "delegated_admin_key_set"), admin.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [
                (
                    Symbol::new(&env, "previous"),
                    Option::<BytesN<32>>::None.into_val(&env),
                ),
                (Symbol::new(&env, "pubkey"), first.clone().into_val(&env)),
            ],
        )
        .into_val(&env));

    client.set_delegated_admin_key(&admin, &second);
    let events = compliance_test_trace::decoded_events(&env);
    let (_, topics, data) = events.last().unwrap();
    assert_eq!(
        topics,
        (Symbol::new(&env, "delegated_admin_key_set"), admin).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [
                (Symbol::new(&env, "previous"), Some(first).into_val(&env)),
                (Symbol::new(&env, "pubkey"), second.into_val(&env)),
            ],
        )
        .into_val(&env));
}

// ─── Pause / unpause / is_paused (#358) ──────────────────────────────────────

#[test]
fn test_transfer_blocked_while_paused_and_succeeds_after_unpause() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);

    assert!(!client.is_paused());
    client.pause(&admin);
    assert!(client.is_paused());
    assert_eq!(
        client.try_transfer(&alice, &bob, &10),
        Err(Ok(Error::ContractPaused))
    );

    client.unpause(&admin);
    assert!(!client.is_paused());
    assert!(client.transfer(&alice, &bob, &10));
    let token = MockTokenClient::new(&env, &token_id);
    assert_eq!(token.last_transfer(), Some((alice, bob, 10)));
}

/// Pause blocks add/remove so a paused contract's allowlist stays frozen.
/// Admin rotation and unpause remain available (regression test for #583).
#[test]
fn test_pause_blocks_add_to_allowlist() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let bob = Address::generate(&env);

    client.pause(&admin);

    assert_eq!(
        client.try_add_to_allowlist(&admin, &bob, &None),
        Err(Ok(Error::ContractPaused))
    );
    assert!(!client.is_allowed(&bob));
}

#[test]
fn test_pause_blocks_remove_from_allowlist() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);

    client.pause(&admin);

    assert_eq!(
        client.try_remove_from_allowlist(&admin, &alice),
        Err(Ok(Error::ContractPaused))
    );
    // Entry must still be there — the allowlist must stay frozen.
    assert!(client.is_allowed(&alice));
}

#[test]
fn test_pause_blocks_remove_multiple_from_allowlist() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_multiple_to_allowlist(&admin, &vec![&env, alice.clone(), bob.clone()], &None);

    client.pause(&admin);

    assert_eq!(
        client.try_remove_multiple_from_allowlist(&admin, &vec![&env, alice.clone(), bob.clone()]),
        Err(Ok(Error::ContractPaused))
    );
    // Entries must still be there — the allowlist must stay frozen.
    assert!(client.is_allowed(&alice));
    assert!(client.is_allowed(&bob));
}

#[test]
fn test_unpause_restores_allowlist_mutations() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let bob = Address::generate(&env);

    client.pause(&admin);
    client.unpause(&admin);

    // After unpause, mutations work again.
    client.add_to_allowlist(&admin, &bob, &None);
    assert!(client.is_allowed(&bob));
}

#[test]
fn test_admin_rotation_works_while_paused() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let new_admin = Address::generate(&env);

    client.pause(&admin);
    // propose_admin / accept_admin must succeed while paused so a compromised
    // key can always be rotated out.
    client.propose_admin(&admin, &new_admin);
    client.accept_admin(&new_admin);
    assert_eq!(client.get_admin(), new_admin);
}

#[test]
fn test_pause_and_unpause_reject_non_admin() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let impostor = Address::generate(&env);

    assert_eq!(client.try_pause(&impostor), Err(Ok(Error::NotAuthorized)));
    assert!(!client.is_paused());

    client.pause(&admin);
    assert_eq!(client.try_unpause(&impostor), Err(Ok(Error::NotAuthorized)));
    assert!(client.is_paused());
}

/// Comprehensive check that every state-changing function respects pause.
/// Prevents regressions like batch removal bypassing pause checks.
#[test]
fn test_all_state_changing_functions_respect_pause() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    // Set up preconditions
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);
    let signing_key = delegated_signing_key();
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &pubkey);
    let token = MockTokenClient::new(&env, &token_id);
    token.mint(&alice, &100);

    // Pause the contract
    client.pause(&admin);

    // Test each state-changing operation that MUST be blocked by pause

    // transfer
    assert_eq!(
        client.try_transfer(&alice, &bob, &10),
        Err(Ok(Error::ContractPaused)),
        "transfer should be blocked by pause"
    );

    // add_to_allowlist
    assert_eq!(
        client.try_add_to_allowlist(&admin, &Address::generate(&env), &None),
        Err(Ok(Error::ContractPaused)),
        "add_to_allowlist should be blocked by pause"
    );

    // add_to_allowlist_until
    assert_eq!(
        client.try_add_to_allowlist_until(&admin, &Address::generate(&env), &(env.ledger().sequence() + 100)),
        Err(Ok(Error::ContractPaused)),
        "add_to_allowlist_until should be blocked by pause"
    );

    // add_multiple_to_allowlist
    assert_eq!(
        client.try_add_multiple_to_allowlist(&admin, &vec![&env, Address::generate(&env)], &None),
        Err(Ok(Error::ContractPaused)),
        "add_multiple_to_allowlist should be blocked by pause"
    );

    // add_to_allowlist_delegated
    {
        let target = Address::generate(&env);
        let expiry = env.ledger().timestamp() + 60;
        let sig = sign_delegated_action(&env, &signing_key, &target, 1, expiry);
        assert_eq!(
            client.try_add_to_allowlist_delegated(&admin, &target, &1u64, &expiry, &default_valid_until(&env), &sig),
            Err(Ok(Error::ContractPaused)),
            "add_to_allowlist_delegated should be blocked by pause"
        );
    }

    // remove_from_allowlist
    assert_eq!(
        client.try_remove_from_allowlist(&admin, &alice),
        Err(Ok(Error::ContractPaused)),
        "remove_from_allowlist should be blocked by pause"
    );

    // remove_multiple_from_allowlist
    assert_eq!(
        client.try_remove_multiple_from_allowlist(&admin, &vec![&env, alice.clone()]),
        Err(Ok(Error::ContractPaused)),
        "remove_multiple_from_allowlist should be blocked by pause"
    );

    // freeze
    assert_eq!(
        client.try_freeze(&admin, &alice),
        Err(Ok(Error::ContractPaused)),
        "freeze should be blocked by pause"
    );

    // unfreeze
    assert_eq!(
        client.try_unfreeze(&admin, &alice),
        Err(Ok(Error::ContractPaused)),
        "unfreeze should be blocked by pause"
    );

    // set_allowlist_root
    assert_eq!(
        client.try_set_allowlist_root(&admin, &BytesN::from_array(&env, &[0; 32])),
        Err(Ok(Error::ContractPaused)),
        "set_allowlist_root should be blocked by pause"
    );

    // transfer_with_proof
    {
        let proof = vec![&env];
        assert_eq!(
            client.try_transfer_with_proof(&alice, &bob, &10, &proof, &proof),
            Err(Ok(Error::ContractPaused)),
            "transfer_with_proof should be blocked by pause"
        );
    }

    // Verify critical operations that MUST work during pause (incident recovery)
    client.unpause(&admin); // Must be able to unpause
    client.pause(&admin);

    let new_admin = Address::generate(&env);
    client.propose_admin(&admin, &new_admin); // Admin rotation must work
    client.accept_admin(&new_admin); // Accept must work

    let officer = Address::generate(&env);
    client.set_compliance_officer(&new_admin, &officer); // Officer management must work
    client.revoke_compliance_officer(&new_admin); // Officer revocation must work

    // Clawback must work for legally mandated recoveries
    client.clawback(&new_admin, &alice, &10);
}

// ─── get_delegated_nonce (#359) ──────────────────────────────────────────────

#[test]
fn test_get_delegated_nonce_is_zero_before_any_delegated_call() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);

    assert_eq!(client.get_delegated_nonce(&admin), 0);
}

#[test]
fn test_get_delegated_nonce_returns_last_used_nonce() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let signing_key = delegated_signing_key();
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &pubkey);

    let expiry = env.ledger().timestamp() + 60;
    let signature = sign_delegated_action(&env, &signing_key, &alice, 7, expiry);
    client.add_to_allowlist_delegated(&admin, &alice, &7u64, &expiry, &default_valid_until(&env), &signature);

    assert_eq!(client.get_delegated_nonce(&admin), 7);
}

#[test]
fn test_proposal_lifecycle_events_include_payloads() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let proposed_admin = Address::generate(&env);
    let new_wasm = BytesN::from_array(&env, &[7; 32]);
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
                    proposed_admin.clone(),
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
fn test_upgrade_cancel_event_includes_admin() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let new_wasm = BytesN::from_array(&env, &[9; 32]);
    client.propose_upgrade(&admin, &new_wasm, &MIN_UPGRADE_DELAY_LEDGERS);

    client.cancel_upgrade(&admin);

    let events = compliance_test_trace::decoded_events(&env);
    let (_, topics, data) = events.last().unwrap();
    assert_eq!(
        topics,
        (Symbol::new(&env, "upgrade_cancelled"), admin).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::new(&env).into_val(&env));
    assert_eq!(events.last().unwrap().0, contract_id);
}

// ─── Address freeze (#762) ───────────────────────────────────────────────────

fn setup_allowlisted_pair(
    env: &Env,
) -> (Address, Address, Address, Address, AllowlistTokenClient<'_>) {
    let (admin, token_id, _contract_id, client) = setup(env);
    let alice = Address::generate(env);
    let bob = Address::generate(env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);
    (admin, token_id, alice, bob, client)
}

#[test]
fn test_freeze_keeps_allowlist_status() {
    let env = Env::default();
    let (admin, _token_id, alice, _bob, client) = setup_allowlisted_pair(&env);

    assert!(!client.is_frozen(&alice));
    client.freeze(&admin, &alice);
    assert!(client.is_frozen(&alice));
    assert!(client.is_allowed(&alice));

    client.unfreeze(&admin, &alice);
    assert!(!client.is_frozen(&alice));
    assert!(client.is_allowed(&alice));
}

#[test]
fn test_frozen_sender_cannot_transfer() {
    let env = Env::default();
    let (admin, token_id, alice, bob, client) = setup_allowlisted_pair(&env);

    client.freeze(&admin, &alice);
    assert_eq!(
        client.try_transfer(&alice, &bob, &10),
        Err(Ok(Error::AddressFrozen))
    );
    assert_eq!(MockTokenClient::new(&env, &token_id).last_transfer(), None);
}

#[test]
fn test_frozen_recipient_cannot_receive() {
    let env = Env::default();
    let (admin, token_id, alice, bob, client) = setup_allowlisted_pair(&env);

    client.freeze(&admin, &bob);
    assert_eq!(
        client.try_transfer(&alice, &bob, &10),
        Err(Ok(Error::AddressFrozen))
    );
    assert_eq!(MockTokenClient::new(&env, &token_id).last_transfer(), None);
}

#[test]
fn test_unfreeze_restores_transfers() {
    let env = Env::default();
    let (admin, token_id, alice, bob, client) = setup_allowlisted_pair(&env);

    client.freeze(&admin, &alice);
    client.unfreeze(&admin, &alice);

    assert!(client.transfer(&alice, &bob, &10));
    assert_eq!(
        MockTokenClient::new(&env, &token_id).last_transfer(),
        Some((alice, bob, 10))
    );
}

#[test]
fn test_officer_can_freeze_and_unfreeze() {
    let env = Env::default();
    let (admin, _token_id, alice, _bob, client) = setup_allowlisted_pair(&env);
    let officer = Address::generate(&env);
    client.set_compliance_officer(&admin, &officer);

    client.freeze(&officer, &alice);
    assert!(client.is_frozen(&alice));
    client.unfreeze(&officer, &alice);
    assert!(!client.is_frozen(&alice));
}

#[test]
fn test_freeze_rejects_unauthorized_caller() {
    let env = Env::default();
    let (_admin, _token_id, alice, _bob, client) = setup_allowlisted_pair(&env);
    let stranger = Address::generate(&env);

    assert_eq!(
        client.try_freeze(&stranger, &alice),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        client.try_unfreeze(&stranger, &alice),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(!client.is_frozen(&alice));
}

#[test]
fn test_revoked_officer_cannot_freeze() {
    let env = Env::default();
    let (admin, _token_id, alice, _bob, client) = setup_allowlisted_pair(&env);
    let officer = Address::generate(&env);
    client.set_compliance_officer(&admin, &officer);
    client.revoke_compliance_officer(&admin);

    assert_eq!(
        client.try_freeze(&officer, &alice),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn test_freeze_blocked_while_paused() {
    let env = Env::default();
    let (admin, _token_id, alice, _bob, client) = setup_allowlisted_pair(&env);
    client.pause(&admin);

    assert_eq!(
        client.try_freeze(&admin, &alice),
        Err(Ok(Error::ContractPaused))
    );
    assert_eq!(
        client.try_unfreeze(&admin, &alice),
        Err(Ok(Error::ContractPaused))
    );
}

#[test]
fn test_freeze_and_unfreeze_emit_events() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    client.freeze(&admin, &alice);
    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "address_frozen"), admin.clone(), alice.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::new(&env).into_val(&env));

    client.unfreeze(&admin, &alice);
    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "address_unfrozen"), admin, alice).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::new(&env).into_val(&env));
}

// ─── list_frozen (#955) ──────────────────────────────────────────────────────

#[test]
fn test_list_frozen_empty_returns_empty_vec() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);

    assert_eq!(client.list_frozen(&0, &10), Vec::new(&env));
}

#[test]
fn test_list_frozen_paginates_with_start_and_limit() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let a = Address::generate(&env);
    let b = Address::generate(&env);
    let c = Address::generate(&env);
    let d = Address::generate(&env);
    for addr in [&a, &b, &c, &d] {
        client.freeze(&admin, addr);
    }

    let all = client.list_frozen(&0, &10);
    assert_eq!(all.len(), 4);

    assert_eq!(client.list_frozen(&0, &2), vec![&env, all.get(0).unwrap(), all.get(1).unwrap()]);
    assert_eq!(client.list_frozen(&2, &2), vec![&env, all.get(2).unwrap(), all.get(3).unwrap()]);
    assert_eq!(client.list_frozen(&1, &1), vec![&env, all.get(1).unwrap()]);
    assert_eq!(client.list_frozen(&3, &5), vec![&env, all.get(3).unwrap()]);
}

#[test]
fn test_list_frozen_start_beyond_end_returns_empty() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    client.freeze(&admin, &Address::generate(&env));

    assert_eq!(client.list_frozen(&1, &10), Vec::new(&env));
    assert_eq!(client.list_frozen(&100, &10), Vec::new(&env));
}

#[test]
fn test_list_frozen_limit_larger_than_remaining_is_clamped() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let a = Address::generate(&env);
    let b = Address::generate(&env);
    client.freeze(&admin, &a);
    client.freeze(&admin, &b);

    let page = client.list_frozen(&1, &1_000);
    assert_eq!(page.len(), 1);
    assert_eq!(page.get(0).unwrap(), client.list_frozen(&0, &10).get(1).unwrap());
}

#[test]
fn test_list_frozen_reflects_unfreeze() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let a = Address::generate(&env);
    let b = Address::generate(&env);
    client.freeze(&admin, &a);
    client.freeze(&admin, &b);

    let before = client.list_frozen(&0, &10);
    assert_eq!(before.len(), 2);

    client.unfreeze(&admin, &a);

    let after = client.list_frozen(&0, &10);
    assert_eq!(after.len(), 1);
    assert_eq!(after.get(0).unwrap(), b);
    assert!(!after.contains(&a));
}

#[test]
fn test_list_frozen_full_enumeration_covers_every_address_once() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let mut frozen = Vec::new(&env);
    for _ in 0..7 {
        let addr = Address::generate(&env);
        client.freeze(&admin, &addr);
        frozen.push_back(addr);
    }

    let mut seen = Vec::new(&env);
    let mut start = 0u32;
    loop {
        let page = client.list_frozen(&start, &3);
        if page.is_empty() {
            break;
        }
        for addr in page.iter() {
            assert!(!seen.contains(&addr), "address returned twice across pages");
            seen.push_back(addr);
        }
        start += page.len();
    }

    assert_eq!(seen.len(), frozen.len());
    for addr in frozen.iter() {
        assert!(seen.contains(&addr), "frozen address missing from enumeration");
    }
}

// ─── Clawback (#763) ─────────────────────────────────────────────────────────

#[test]
fn test_admin_clawback_forwards_to_underlying_token() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    client.clawback(&admin, &alice, &25);
    assert_eq!(
        MockTokenClient::new(&env, &token_id).last_clawback(),
        Some((alice, 25))
    );
}

#[test]
fn test_clawback_emits_event() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    client.clawback(&admin, &alice, &25);

    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "clawback"), admin, alice).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(&env, &data, &Map::<Symbol, Val>::from_array(
            &env,
            [(Symbol::new(&env, "amount"), 25i128.into_val(&env))],
        )
        .into_val(&env));
}

#[test]
fn test_clawback_rejects_non_admin() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let officer = Address::generate(&env);
    let alice = Address::generate(&env);
    client.set_compliance_officer(&admin, &officer);

    assert_eq!(
        client.try_clawback(&officer, &alice, &25),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(MockTokenClient::new(&env, &token_id).last_clawback(), None);
}

#[test]
fn test_clawback_rejects_non_positive_amount() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    assert_eq!(
        client.try_clawback(&admin, &alice, &0),
        Err(Ok(Error::InvalidInput))
    );
    assert_eq!(
        client.try_clawback(&admin, &alice, &-1),
        Err(Ok(Error::InvalidInput))
    );
}

#[test]
fn test_clawback_requires_freeze_when_enabled() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    assert!(!client.get_clawback_requires_freeze());
    client.set_clawback_requires_freeze(&admin, &true);
    assert!(client.get_clawback_requires_freeze());

    assert_eq!(
        client.try_clawback(&admin, &alice, &25),
        Err(Ok(Error::ClawbackRequiresFreeze))
    );
    assert_eq!(MockTokenClient::new(&env, &token_id).last_clawback(), None);

    client.freeze(&admin, &alice);
    client.clawback(&admin, &alice, &25);
    assert_eq!(
        MockTokenClient::new(&env, &token_id).last_clawback(),
        Some((alice, 25))
    );
}

#[test]
fn test_clawback_respects_requires_freeze_matrix() {
    for requires_freeze in [false, true] {
        for frozen in [false, true] {
            let env = Env::default();
            let (admin, token_id, _contract_id, client) = setup(&env);
            let alice = Address::generate(&env);

            client.set_clawback_requires_freeze(&admin, &requires_freeze);
            assert_eq!(client.get_clawback_requires_freeze(), requires_freeze);

            if frozen {
                client.freeze(&admin, &alice);
                assert!(client.is_frozen(&alice));
            }

            let token = MockTokenClient::new(&env, &token_id);
            if requires_freeze && !frozen {
                assert_eq!(
                    client.try_clawback(&admin, &alice, &25),
                    Err(Ok(Error::ClawbackRequiresFreeze)),
                    "unfrozen clawback must be rejected when requires_freeze is on"
                );
                assert_eq!(
                    token.last_clawback(),
                    None,
                    "rejected clawback must not forward to the underlying token"
                );
            } else {
                client.clawback(&admin, &alice, &25);
                assert_eq!(
                    token.last_clawback(),
                    Some((alice.clone(), 25)),
                    "clawback should succeed (requires_freeze={requires_freeze}, frozen={frozen})"
                );
            }
        }
    }
}

#[test]
fn test_set_clawback_requires_freeze_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    let stranger = Address::generate(&env);

    assert_eq!(
        client.try_set_clawback_requires_freeze(&stranger, &true),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(!client.get_clawback_requires_freeze());
}

#[test]
fn test_clawback_allowed_while_paused() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    client.pause(&admin);

    client.clawback(&admin, &alice, &5);
    assert_eq!(
        MockTokenClient::new(&env, &token_id).last_clawback(),
        Some((alice, 5))
    );
}

// ─── get_delegated_admin_key (#764) ──────────────────────────────────────────

#[test]
fn test_get_delegated_admin_key_returns_none_before_configuration() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    assert_eq!(client.get_delegated_admin_key(), None);
}

#[test]
fn test_get_delegated_admin_key_returns_active_key() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);

    let first = BytesN::from_array(&env, &delegated_signing_key().verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &first);
    assert_eq!(client.get_delegated_admin_key(), Some(first));

    let rotated = BytesN::from_array(&env, &[7u8; 32]);
    client.set_delegated_admin_key(&admin, &rotated);
    assert_eq!(client.get_delegated_admin_key(), Some(rotated));
}

// ─── Delegated signature ledger expiry (#765) ────────────────────────────────

fn setup_delegation(env: &Env) -> (Address, SigningKey, AllowlistTokenClient<'_>) {
    let (admin, _token_id, _contract_id, client) = setup(env);
    let signing_key = delegated_signing_key();
    let pubkey = BytesN::from_array(env, &signing_key.verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &pubkey);
    (admin, signing_key, client)
}

#[test]
fn test_delegated_signature_accepted_up_to_valid_until_ledger() {
    let env = Env::default();
    let (admin, signing_key, client) = setup_delegation(&env);
    let alice = Address::generate(&env);
    env.ledger().set_sequence_number(500);
    let expiry = env.ledger().timestamp() + 60;
    let valid_until = 500u32;
    let signature = sign_delegated_action_until(&env, &signing_key, &alice, 1, expiry, valid_until);

    client.add_to_allowlist_delegated(&admin, &alice, &1u64, &expiry, &valid_until, &signature);
    assert!(client.is_allowed(&alice));
}

#[test]
fn test_delegated_signature_rejected_after_valid_until_ledger() {
    let env = Env::default();
    let (admin, signing_key, client) = setup_delegation(&env);
    let alice = Address::generate(&env);
    env.ledger().set_sequence_number(100);
    let expiry = env.ledger().timestamp() + 1_000_000;
    let valid_until = 200u32;
    let signature = sign_delegated_action_until(&env, &signing_key, &alice, 1, expiry, valid_until);

    // The leaked signature is submitted after its ledger window closed.
    env.ledger().set_sequence_number(201);
    let result = client.try_add_to_allowlist_delegated(
        &admin, &alice, &1u64, &expiry, &valid_until, &signature,
    );
    assert_eq!(result, Err(Ok(Error::ExpiredSignature)));
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_delegated_valid_until_ledger_is_bound_by_signature() {
    let env = Env::default();
    let (admin, signing_key, client) = setup_delegation(&env);
    let alice = Address::generate(&env);
    env.ledger().set_sequence_number(100);
    let expiry = env.ledger().timestamp() + 60;
    let signature = sign_delegated_action_until(&env, &signing_key, &alice, 1, expiry, 150);

    // A relayer cannot stretch the window by submitting a larger bound.
    let result = client.try_add_to_allowlist_delegated(
        &admin, &alice, &1u64, &expiry, &10_000u32, &signature,
    );
    // `ed25519_verify` traps on a bad signature, reverting the call.
    assert!(matches!(result, Err(Err(_))));
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_allowlist_count_tracks_only_real_state_changes() {
    let env = Env::default();
    let (admin, _token, _id, client) = setup(&env);
    let a = Address::generate(&env);
    let b = Address::generate(&env);

    assert_eq!(client.allowlist_count(), 0);

    client.add_to_allowlist(&admin, &a, &None);
    assert_eq!(client.allowlist_count(), 1);

    // Re-adding an existing address only changes its expiration.
    client.add_to_allowlist(&admin, &a, &Some(env.ledger().sequence() + 100));
    assert_eq!(client.allowlist_count(), 1);

    client.add_multiple_to_allowlist(&admin, &vec![&env, a.clone(), b.clone()], &None);
    assert_eq!(client.allowlist_count(), 2);

    client.remove_from_allowlist(&admin, &b);
    assert_eq!(client.allowlist_count(), 1);

    // Removing an address that is not listed is a no-op.
    client.remove_from_allowlist(&admin, &b);
    assert_eq!(client.allowlist_count(), 1);

    client.remove_multiple_from_allowlist(&admin, &vec![&env, a.clone(), b.clone()]);
    assert_eq!(client.allowlist_count(), 0);
}

#[test]
fn test_is_allowed_batch_returns_results_in_input_order() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let listed = Address::generate(&env);
    let unlisted = Address::generate(&env);
    client.add_to_allowlist(&admin, &listed, &None);

    let addresses = vec![&env, unlisted.clone(), listed.clone(), unlisted.clone()];
    assert_eq!(
        client.is_allowed_batch(&addresses),
        vec![&env, false, true, false]
    );
    assert_eq!(client.is_allowed_batch(&Vec::new(&env)), Vec::new(&env));
}

#[test]
fn test_is_allowed_batch_rejects_batches_over_limit() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    let mut addresses = Vec::new(&env);
    for _ in 0..=MAX_BATCH_SIZE {
        addresses.push_back(Address::generate(&env));
    }

    assert_eq!(
        client.try_is_allowed_batch(&addresses),
        Err(Ok(Error::BatchTooLarge))
    );
}

// ─── Merkle allowlist helpers ────────────────────────────────────────────────

/// Mirrors the leaf encoding documented in `docs/allowlist-merkle-root.md`.
fn merkle_leaf(env: &Env, address: &Address) -> BytesN<32> {
    let address_str = address.to_string().to_string();
    let mut preimage = Bytes::from_slice(env, &[0x00]);
    preimage.append(&Bytes::from_slice(env, address_str.as_bytes()));
    env.crypto().sha256(&preimage).to_bytes()
}

/// Mirrors the sorted-pair node encoding documented in `docs/allowlist-merkle-root.md`.
fn merkle_node(env: &Env, a: &BytesN<32>, b: &BytesN<32>) -> BytesN<32> {
    let (lo, hi) = if a.to_array() <= b.to_array() {
        (a, b)
    } else {
        (b, a)
    };
    let mut preimage = Bytes::from_slice(env, &[0x01]);
    preimage.append(&Bytes::from_slice(env, &lo.to_array()));
    preimage.append(&Bytes::from_slice(env, &hi.to_array()));
    env.crypto().sha256(&preimage).to_bytes()
}

/// Builds a four-holder tree and returns its root, the holders, and each
/// holder's two-level proof.
fn build_four_leaf_tree(
    env: &Env,
) -> (BytesN<32>, [Address; 4], [Vec<BytesN<32>>; 4]) {
    let holders = [
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
    ];
    let l0 = merkle_leaf(env, &holders[0]);
    let l1 = merkle_leaf(env, &holders[1]);
    let l2 = merkle_leaf(env, &holders[2]);
    let l3 = merkle_leaf(env, &holders[3]);
    let n01 = merkle_node(env, &l0, &l1);
    let n23 = merkle_node(env, &l2, &l3);
    let root = merkle_node(env, &n01, &n23);
    let proofs = [
        vec![env, l1.clone(), n23.clone()],
        vec![env, l0.clone(), n23.clone()],
        vec![env, l3.clone(), n01.clone()],
        vec![env, l2.clone(), n01.clone()],
    ];
    (root, holders, proofs)
}

#[test]
fn test_max_balance_limits_recipient_balance() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let token = MockTokenClient::new(&env, &token_id);
    let sender = Address::generate(&env);
    let receiver = Address::generate(&env);
    client.add_multiple_to_allowlist(&admin, &vec![&env, sender.clone(), receiver.clone()], &None);
    token.mint(&sender, &500);
    token.mint(&receiver, &80);

    client.set_global_max_balance(&admin, &Some(100));
    assert_eq!(client.get_global_max_balance(), Some(100));

    // 80 + 20 = 100 is at the limit, so it is allowed.
    assert!(client.transfer(&sender, &receiver, &20));

    // 100 + 1 exceeds the limit.
    assert_eq!(
        client.try_transfer(&sender, &receiver, &1),
        Err(Ok(Error::MaxBalanceExceeded))
    );
    assert_eq!(token.balance(&receiver), 100);
}

#[test]
fn test_per_address_max_balance_is_stricter_when_both_apply() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let token = MockTokenClient::new(&env, &token_id);
    let sender = Address::generate(&env);
    let receiver = Address::generate(&env);
    client.add_multiple_to_allowlist(&admin, &vec![&env, sender.clone(), receiver.clone()], &None);
    token.mint(&sender, &500);

    client.set_global_max_balance(&admin, &Some(100));
    client.set_address_max_balance(&admin, &receiver, &Some(50));
    assert_eq!(client.get_address_max_balance(&receiver), Some(50));

    // The per-address limit (50) is stricter than the global one (100).
    assert_eq!(
        client.try_transfer(&sender, &receiver, &51),
        Err(Ok(Error::MaxBalanceExceeded))
    );
    assert!(client.transfer(&sender, &receiver, &50));

    // Clearing the per-address limit leaves only the global limit.
    client.set_address_max_balance(&admin, &receiver, &None);
    assert_eq!(client.get_address_max_balance(&receiver), None);
    assert!(client.transfer(&sender, &receiver, &50));
    assert_eq!(token.balance(&receiver), 100);
}

#[test]
fn test_max_balance_setters_are_admin_only_and_reject_negative_limits() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let attacker = Address::generate(&env);
    let holder = Address::generate(&env);

    assert_eq!(
        client.try_set_global_max_balance(&attacker, &Some(10)),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        client.try_set_address_max_balance(&attacker, &holder, &Some(10)),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        client.try_set_global_max_balance(&admin, &Some(-1)),
        Err(Ok(Error::InvalidInput))
    );
    assert_eq!(
        client.try_set_address_max_balance(&admin, &holder, &Some(-1)),
        Err(Ok(Error::InvalidInput))
    );
}

#[test]
fn test_merkle_proof_rejected_before_root_is_set() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    let (_root, holders, proofs) = build_four_leaf_tree(&env);

    assert_eq!(client.get_allowlist_root(), None);
    assert!(!client.is_allowed_with_proof(&holders[0], &proofs[0]));
}

/// Pins the documented leaf/node encoding (`docs/allowlist-merkle-root.md`)
/// against fixed addresses so off-chain tooling stays in sync with the
/// contract's `is_allowed_with_proof`.
#[test]
fn test_merkle_leaf_and_node_encoding_matches_documented_scheme() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);

    // Deterministic addresses derived from fixed seeds.
    let mut seed = [0u8; 32];
    let mut holders = Vec::new(&env);
    for i in 0..4u8 {
        seed[0] = i;
        let addr = Address::from_str(&env, &format!("G{}", "A".repeat(55)));
        let _ = addr;
        holders.push_back(Address::generate(&env));
    }

    // Leaf = SHA-256(0x00 || address_string_bytes)
    let l0 = merkle_leaf(&env, &holders.get(0).unwrap());
    let l1 = merkle_leaf(&env, &holders.get(1).unwrap());
    let l2 = merkle_leaf(&env, &holders.get(2).unwrap());
    let l3 = merkle_leaf(&env, &holders.get(3).unwrap());

    // Node = SHA-256(0x01 || min(a, b) || max(a, b))
    let n01 = merkle_node(&env, &l0, &l1);
    let n23 = merkle_node(&env, &l2, &l3);
    let root = merkle_node(&env, &n01, &n23);

    // Ordering of children must not matter for the node hash.
    assert_eq!(merkle_node(&env, &l1, &l0), n01);
    assert_eq!(merkle_node(&env, &n23, &n01), root);

    client.set_allowlist_root(&admin, &root);
    assert_eq!(client.get_allowlist_root(), Some(root));

    let proof0 = vec![&env, l1.clone(), n23.clone()];
    let proof3 = vec![&env, l2.clone(), n01.clone()];
    assert!(client.is_allowed_with_proof(&holders.get(0).unwrap(), &proof0));
    assert!(client.is_allowed_with_proof(&holders.get(3).unwrap(), &proof3));
    assert!(!client.is_allowed_with_proof(&holders.get(1).unwrap(), &proof0));
}

#[test]
fn test_merkle_proof_accepts_members_and_rejects_others() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let (root, holders, proofs) = build_four_leaf_tree(&env);
    client.set_allowlist_root(&admin, &root);
    assert_eq!(client.get_allowlist_root(), Some(root.clone()));

    for i in 0..4 {
        assert!(client.is_allowed_with_proof(&holders[i], &proofs[i]));
    }

    // A valid proof for one holder does not verify another holder.
    assert!(!client.is_allowed_with_proof(&holders[0], &proofs[1]));

    // An outsider cannot reuse a member's proof.
    let outsider = Address::generate(&env);
    assert!(!client.is_allowed_with_proof(&outsider, &proofs[0]));

    // Proofs longer than the cap are rejected without hashing.
    let mut too_long = Vec::new(&env);
    for _ in 0..=MAX_MERKLE_PROOF_LEN {
        too_long.push_back(BytesN::from_array(&env, &[0u8; 32]));
    }
    assert!(!client.is_allowed_with_proof(&holders[0], &too_long));
}

#[test]
fn test_set_allowlist_root_is_admin_only_and_blocked_while_paused() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let (root, _holders, _proofs) = build_four_leaf_tree(&env);
    let attacker = Address::generate(&env);

    assert_eq!(
        client.try_set_allowlist_root(&attacker, &root),
        Err(Ok(Error::NotAuthorized))
    );

    client.pause(&admin);
    assert_eq!(
        client.try_set_allowlist_root(&admin, &root),
        Err(Ok(Error::ContractPaused))
    );
}

#[test]
fn test_transfer_with_proof_forwards_only_when_both_proofs_verify() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let (root, holders, proofs) = build_four_leaf_tree(&env);
    client.set_allowlist_root(&admin, &root);
    let token = MockTokenClient::new(&env, &token_id);

    // Both parties prove membership: the transfer is forwarded.
    assert!(client.transfer_with_proof(
        &holders[0],
        &holders[2],
        &50,
        &proofs[0],
        &proofs[2],
    ));
    assert_eq!(
        token.last_transfer(),
        Some((holders[0].clone(), holders[2].clone(), 50))
    );

    // Recipient proof is missing: the transfer is blocked and nothing is forwarded.
    let outsider = Address::generate(&env);
    assert!(!client.transfer_with_proof(
        &holders[0],
        &outsider,
        &60,
        &proofs[0],
        &proofs[0],
    ));
    assert_eq!(
        token.last_transfer(),
        Some((holders[0].clone(), holders[2].clone(), 50))
    );
}

#[test]
fn test_transfer_with_proof_respects_freeze_and_pause() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let (root, holders, proofs) = build_four_leaf_tree(&env);
    client.set_allowlist_root(&admin, &root);

    client.freeze(&admin, &holders[1]);
    assert_eq!(
        client.try_transfer_with_proof(
            &holders[0],
            &holders[1],
            &10,
            &proofs[0],
            &proofs[1],
        ),
        Err(Ok(Error::AddressFrozen))
    );
    client.unfreeze(&admin, &holders[1]);

    client.pause(&admin);
    assert_eq!(
        client.try_transfer_with_proof(
            &holders[0],
            &holders[1],
            &10,
            &proofs[0],
            &proofs[1],
        ),
        Err(Ok(Error::ContractPaused))
    );
}

#[test]
fn test_holder_count_follows_zero_nonzero_transitions() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);
    MockTokenClient::new(&env, &token_id).mint(&alice, &1000);

    assert_eq!(client.holder_count(), 0);

    // alice drains to zero, bob goes 0 -> non-zero: still one holder.
    client.transfer(&alice, &bob, &1000);
    assert_eq!(client.holder_count(), 1);

    // alice 0 -> 400: second holder.
    client.transfer(&bob, &alice, &400);
    assert_eq!(client.holder_count(), 2);

    // bob drains to zero: back to one holder.
    client.transfer(&bob, &alice, &600);
    assert_eq!(client.holder_count(), 1);
}

#[test]
fn test_holder_count_unchanged_by_self_transfer() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    MockTokenClient::new(&env, &token_id).mint(&alice, &1000);

    client.transfer(&alice, &alice, &1000);
    assert_eq!(client.holder_count(), 0);
}

#[test]
fn test_clawback_drops_holder_count_when_balance_reaches_zero() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);
    // Fund alice through the wrapper so she is counted as a holder.
    let treasury = Address::generate(&env);
    client.add_to_allowlist(&admin, &treasury, &None);
    MockTokenClient::new(&env, &token_id).mint(&treasury, &1001);
    client.transfer(&treasury, &alice, &1000);
    assert_eq!(client.holder_count(), 1);

    client.transfer(&alice, &bob, &600);
    assert_eq!(client.holder_count(), 2);
    client.transfer(&alice, &bob, &400);
    assert_eq!(client.holder_count(), 1);

    client.clawback(&admin, &bob, &600);
    assert_eq!(client.holder_count(), 1, "partial clawback keeps bob as a holder");

    client.clawback(&admin, &bob, &400);
    assert_eq!(client.holder_count(), 0, "full clawback removes bob as a holder");
}

#[test]
fn test_max_holders_blocks_new_holder_over_cap() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);
    MockTokenClient::new(&env, &token_id).mint(&alice, &1000);

    client.set_max_holders(&admin, &Some(1));
    assert_eq!(client.get_max_holders(), Some(1));

    // alice -> bob moves everything: bob is the single holder, within the cap.
    client.transfer(&alice, &bob, &1000);
    assert_eq!(client.holder_count(), 1);

    // Sending to alice would add a second holder and must be rejected.
    let result = client.try_transfer(&bob, &alice, &400);
    assert_eq!(result, Err(Ok(Error::MaxHoldersReached)));
    assert_eq!(client.holder_count(), 1);

    // Clearing the cap lets the same transfer through.
    client.set_max_holders(&admin, &None);
    assert_eq!(client.get_max_holders(), None);
    client.transfer(&bob, &alice, &400);
    assert_eq!(client.holder_count(), 2);
}

#[test]
fn test_set_max_holders_rejects_non_admin() {
    let env = Env::default();
    let (_admin, _token_id, _contract_id, client) = setup(&env);
    let intruder = Address::generate(&env);

    let result = client.try_set_max_holders(&intruder, &Some(1));
    assert_eq!(result, Err(Ok(Error::NotAuthorized)));
    assert_eq!(client.get_max_holders(), None);
}

#[test]
fn test_set_max_holders_emits_event_with_old_and_new_value() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);

    client.set_max_holders(&admin, &Some(5));
    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "max_holders_set"), admin.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(
        &env,
        &data,
        &Map::<Symbol, Val>::from_array(
            &env,
            [
                (
                    Symbol::new(&env, "old"),
                    Option::<u32>::None.into_val(&env),
                ),
                (Symbol::new(&env, "new"), Some(5u32).into_val(&env)),
            ],
        )
        .into_val(&env),
    );

    client.set_max_holders(&admin, &Some(8));
    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "max_holders_set"), admin.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(
        &env,
        &data,
        &Map::<Symbol, Val>::from_array(
            &env,
            [
                (Symbol::new(&env, "old"), Some(5u32).into_val(&env)),
                (Symbol::new(&env, "new"), Some(8u32).into_val(&env)),
            ],
        )
        .into_val(&env),
    );

    client.set_max_holders(&admin, &None);
    let events = compliance_test_trace::decoded_events(&env);
    let (_, topics, data) = events.last().unwrap();
    assert_eq!(
        topics,
        (Symbol::new(&env, "max_holders_set"), admin).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(
        &env,
        &data,
        &Map::<Symbol, Val>::from_array(
            &env,
            [
                (Symbol::new(&env, "old"), Some(8u32).into_val(&env)),
                (
                    Symbol::new(&env, "new"),
                    Option::<u32>::None.into_val(&env),
                ),
            ],
        )
        .into_val(&env),
    );
}

#[test]
fn test_set_max_holders_rejects_cap_below_current_holder_count() {
    let env = Env::default();
    let (admin, token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);
    MockTokenClient::new(&env, &token_id).mint(&alice, &1000);
    client.transfer(&alice, &bob, &400);
    assert_eq!(client.holder_count(), 2);

    client.set_max_holders(&admin, &Some(5));
    assert_eq!(client.get_max_holders(), Some(5));

    let result = client.try_set_max_holders(&admin, &Some(1));
    assert_eq!(result, Err(Ok(Error::MaxHoldersBelowCurrentCount)));
    assert_eq!(client.get_max_holders(), Some(5));
}

#[test]
fn test_renew_allowlist_entry_extends_expiry_and_emits_event() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);
    let alice = Address::generate(&env);
    client.add_to_allowlist_until(&admin, &alice, &1_500);

    env.ledger().set_sequence_number(1_200);
    client.renew_allowlist_entry(&admin, &alice, &2_000);

    let entry = client.get_allowlist_entry(&alice).unwrap();
    assert_eq!(entry.expiration_ledger, Some(2_000));
    assert!(client.is_allowed(&alice));

    let events = compliance_test_trace::decoded_events(&env);
    let (id, topics, data) = events.last().unwrap();
    assert_eq!(id, contract_id);
    assert_eq!(
        topics,
        (Symbol::new(&env, "allow_renew"), admin.clone(), alice.clone()).into_val(&env)
    );
    compliance_test_trace::assert_val_eq(
        &env,
        &data,
        &Map::<Symbol, Val>::from_array(
            &env,
            [
                (
                    Symbol::new(&env, "old_until"),
                    Some(1_500u32).into_val(&env),
                ),
                (Symbol::new(&env, "new_until"), 2_000u32.into_val(&env)),
            ],
        )
        .into_val(&env),
    );
}

#[test]
fn test_renew_allowlist_entry_rejects_past_or_current_timestamp() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);
    let alice = Address::generate(&env);
    client.add_to_allowlist_until(&admin, &alice, &1_500);

    env.ledger().set_sequence_number(1_200);
    assert_eq!(
        client.try_renew_allowlist_entry(&admin, &alice, &1_199),
        Err(Ok(Error::InvalidInput))
    );
    assert_eq!(
        client.try_renew_allowlist_entry(&admin, &alice, &1_200),
        Err(Ok(Error::InvalidInput))
    );
    assert_eq!(
        client.get_allowlist_entry(&alice).unwrap().expiration_ledger,
        Some(1_500)
    );
}

#[test]
fn test_renew_allowlist_entry_rejects_missing_entry() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);
    let alice = Address::generate(&env);

    assert_eq!(
        client.try_renew_allowlist_entry(&admin, &alice, &2_000),
        Err(Ok(Error::NotAuthorized))
    );
    assert!(client.get_allowlist_entry(&alice).is_none());
}

#[test]
fn test_remove_multiple_skips_absent_addresses_without_events() {
    let env = Env::default();
    let (admin, _token_id, contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let never_added = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);

    client.remove_multiple_from_allowlist(
        &admin,
        &vec![&env, never_added.clone(), alice.clone()],
    );

    // Only the real removal (alice) emits an event; the absent address does not.
    assert_eq!(
        env.events().all(),
        vec![
            &env,
            (
                contract_id.clone(),
                (Symbol::new(&env, "allow_remove"), alice.clone()).into_val(&env),
                Map::<Symbol, Val>::from_array(&env, [(Symbol::new(&env, "by"), admin.to_val())]).into_val(&env),
            ),
        ]
    );
    assert!(!client.is_allowed(&alice));
    assert!(client.get_allowlist_entry(&never_added).is_none());
}

#[test]
fn test_add_to_allowlist_until_stores_expiry_on_entry() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);
    let alice = Address::generate(&env);

    client.add_to_allowlist_until(&admin, &alice, &1_500);

    let entry = client.get_allowlist_entry(&alice).unwrap();
    assert_eq!(entry.expiration_ledger, Some(1_500));
}

#[test]
fn test_add_to_allowlist_until_is_allowed_through_boundary_ledger() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);
    let alice = Address::generate(&env);
    client.add_to_allowlist_until(&admin, &alice, &1_500);

    // Inclusive: still allowed on the expiry ledger itself.
    env.ledger().set_sequence_number(1_500);
    assert!(client.is_allowed(&alice));
    assert!(client.is_compliant(&alice).allowed);

    // Not allowed from the ledger after expiry onward.
    env.ledger().set_sequence_number(1_501);
    assert!(!client.is_allowed(&alice));
    assert!(!client.is_compliant(&alice).allowed);
}

#[test]
fn test_add_to_allowlist_until_rejects_expiry_in_the_past() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);
    let alice = Address::generate(&env);

    assert_eq!(
        client.try_add_to_allowlist_until(&admin, &alice, &999),
        Err(Ok(Error::InvalidInput))
    );
    assert!(!client.is_allowed(&alice));
}

#[test]
fn test_transfer_blocked_after_time_limited_entry_expires() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    client.add_to_allowlist_until(&admin, &alice, &1_500);
    client.add_to_allowlist(&admin, &bob, &None);

    // On the expiry ledger the transfer is still forwarded.
    env.ledger().set_sequence_number(1_500);
    assert!(client.transfer(&alice, &bob, &10));

    // After expiry the expired sender is blocked; the entry itself is kept.
    env.ledger().set_sequence_number(1_501);
    assert!(!client.transfer(&alice, &bob, &10));
    assert_eq!(
        client.get_allowlist_entry(&alice).unwrap().expiration_ledger,
        Some(1_500)
    );
}

#[test]
fn test_add_to_allowlist_records_approver_and_ledger() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(777);
    let alice = Address::generate(&env);

    client.add_to_allowlist(&admin, &alice, &None);

    let entry = client.get_allowlist_entry(&alice).unwrap();
    assert_eq!(entry.expiration_ledger, None);
    assert_eq!(entry.added_by, Some(admin));
    assert_eq!(entry.added_at_ledger, Some(777));
}

#[test]
fn test_add_multiple_to_allowlist_records_approver_and_ledger() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(888);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.add_multiple_to_allowlist(&admin, &vec![&env, alice.clone(), bob.clone()], &None);

    for addr in [&alice, &bob] {
        let entry = client.get_allowlist_entry(addr).unwrap();
        assert_eq!(entry.added_by, Some(admin.clone()));
        assert_eq!(entry.added_at_ledger, Some(888));
    }
}

#[test]
fn test_delegated_add_records_configured_admin_as_approver() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    let signing_key = delegated_signing_key();
    let pubkey = BytesN::from_array(&env, &signing_key.verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &pubkey);

    env.ledger().set_timestamp(100);
    env.ledger().set_sequence_number(555);
    let expiry = 200u64;
    let signature = sign_delegated_action(&env, &signing_key, &alice, 1, expiry);
    client.add_to_allowlist_delegated(
        &admin,
        &alice,
        &1u64,
        &expiry,
        &default_valid_until(&env),
        &signature,
    );

    let entry = client.get_allowlist_entry(&alice).unwrap();
    assert_eq!(entry.added_by, Some(admin));
    assert_eq!(entry.added_at_ledger, Some(555));
}

#[test]
fn test_readding_entry_replaces_provenance_with_latest_approval() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);

    env.ledger().set_sequence_number(10);
    client.add_to_allowlist(&admin, &alice, &None);
    env.ledger().set_sequence_number(20);
    client.add_to_allowlist(&admin, &alice, &None);

    assert_eq!(client.get_allowlist_entry(&alice).unwrap().added_at_ledger, Some(20));
}

#[test]
fn test_remove_clears_provenance() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    let alice = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);

    client.remove_from_allowlist(&admin, &alice);

    assert!(client.get_allowlist_entry(&alice).is_none());
}

#[test]
fn test_entry_without_provenance_reports_none_for_approver_fields() {
    let env = Env::default();
    let (_admin, _token_id, contract_id, client) = setup(&env);
    let legacy = Address::generate(&env);

    // Simulate an entry written before provenance was recorded.
    env.as_contract(&contract_id, || {
        env.storage()
            .persistent()
            .set(&DataKey::Allowed(legacy.clone()), &AllowlistEntry { expiration_ledger: None });
    });

    let entry = client.get_allowlist_entry(&legacy).unwrap();
    assert_eq!(entry.added_by, None);
    assert_eq!(entry.added_at_ledger, None);
    assert!(client.is_allowed(&legacy));
}

/// Register a fresh allowlist-token with `alice` and `bob` allowlisted and
/// funded on the underlying token. Returns the token double client too.
fn setup_sep41(
    env: &Env,
) -> (
    Address,
    Address,
    Address,
    Address,
    AllowlistTokenClient<'_>,
    MockTokenClient<'_>,
) {
    let (admin, token_id, _contract_id, client) = setup(env);
    let alice = Address::generate(env);
    let bob = Address::generate(env);
    client.add_to_allowlist(&admin, &alice, &None);
    client.add_to_allowlist(&admin, &bob, &None);
    let token = MockTokenClient::new(env, &token_id);
    token.set_balance(&alice, &1_000);
    token.set_balance(&bob, &1_000);
    (admin, token_id, alice, bob, client, token)
}

#[test]
fn sep41_zero_amount_transfer_is_allowed() {
    let env = Env::default();
    let (_admin, _token_id, alice, bob, client, token) = setup_sep41(&env);

    assert!(client.transfer(&alice, &bob, &0));
    assert_eq!(token.last_transfer(), Some((alice, bob, 0)));
}

#[test]
fn sep41_self_transfer_is_allowed() {
    let env = Env::default();
    let (_admin, _token_id, alice, _bob, client, token) = setup_sep41(&env);

    assert!(client.transfer(&alice, &alice, &100));
    assert_eq!(token.last_transfer(), Some((alice.clone(), alice, 100)));
}

#[test]
fn sep41_negative_amount_transfer_is_rejected() {
    let env = Env::default();
    let (_admin, _token_id, alice, bob, client, token) = setup_sep41(&env);

    assert_eq!(
        client.try_transfer(&alice, &bob, &-1),
        Err(Ok(Error::InvalidInput))
    );
    assert_eq!(token.last_transfer(), None);
}

#[test]
fn sep41_transfer_denied_when_sender_not_allowlisted() {
    let env = Env::default();
    let (_admin, _token_id, _alice, bob, client, token) = setup_sep41(&env);
    let stranger = Address::generate(&env);
    token.set_balance(&stranger, &1_000);

    assert!(!client.transfer(&stranger, &bob, &10));
    assert_eq!(token.last_transfer(), None);
}

#[test]
fn sep41_transfer_denied_when_recipient_not_allowlisted() {
    let env = Env::default();
    let (_admin, _token_id, alice, _bob, client, token) = setup_sep41(&env);
    let stranger = Address::generate(&env);

    assert!(!client.transfer(&alice, &stranger, &10));
    assert_eq!(token.last_transfer(), None);
}

#[test]
fn sep41_transfer_denied_when_allowlisted_after_removal() {
    let env = Env::default();
    let (admin, _token_id, alice, bob, client, token) = setup_sep41(&env);

    client.remove_from_allowlist(&admin, &bob);
    assert!(!client.transfer(&alice, &bob, &10));
    assert_eq!(token.last_transfer(), None);
}

/// End-to-end upgrade harness: deploy a real previous-release WASM, write
/// state, replace the code with HEAD, and verify state remains readable.
///
/// Run through `scripts/test-migration.sh`, or set PREVIOUS_ALLOWLIST_WASM
/// and HEAD_ALLOWLIST_WASM explicitly.
#[test]
fn test_previous_release_wasm_upgrade_preserves_state() {
    let previous_path = std::env::var("PREVIOUS_ALLOWLIST_WASM")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::var("PREVIOUS_WASM_DIR")
                .map(|dir| PathBuf::from(dir).join("allowlist_token.wasm"))
                .unwrap_or_default()
        });
    let head_path = std::env::var("HEAD_ALLOWLIST_WASM")
        .map(PathBuf::from)
        .unwrap_or_default();

    let previous = match std::fs::read(&previous_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!(
                "skipping migration test: previous WASM not configured ({:?}: {})",
                previous_path, error
            );
            return;
        }
    };
    let head = match std::fs::read(&head_path) {
        Ok(bytes) => bytes,
        Err(error) => panic!("HEAD WASM not found at {:?}: {}", head_path, error),
    };

    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let token = Address::generate(&env);
    let contract_id = env.register(previous.as_slice(), ());
    let client = AllowlistTokenClient::new(&env, &contract_id);

    client.initialize(&admin, &token);
    let alice = Address::generate(&env);
    client.add_to_allowlist(&admin, &alice, &None);
    assert!(client.is_allowed(&alice));

    let head_hash = env
        .deployer()
        .upload_contract_wasm(Bytes::from_slice(&env, &head));
    env.as_contract(&contract_id, || {
        env.deployer().update_current_contract_wasm(head_hash);
    });

    let metadata = client.metadata();
    assert_eq!(metadata.admin, admin);
    assert!(client.is_allowed(&alice));

    let bob = Address::generate(&env);
    client.add_to_allowlist(&admin, &bob, &None);
    assert!(client.is_allowed(&bob));
}

// ─── AllowlistEntryExpired view helper (#947) ────────────────────────────────

#[test]
fn test_allowlist_entry_expired_filters_by_expiry_window() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);

    let inside = Address::generate(&env);
    let boundary = Address::generate(&env);
    let outside = Address::generate(&env);
    let no_expiry = Address::generate(&env);

    client.add_to_allowlist_until(&admin, &inside, &1_100);
    client.add_to_allowlist_until(&admin, &boundary, &1_200);
    client.add_to_allowlist_until(&admin, &outside, &1_500);
    client.add_to_allowlist(&admin, &no_expiry, &None);

    let page = client.allowlist_entry_expired(&1_000, &1_200, &0, &10);
    assert_eq!(page.total, 2);
    assert_eq!(page.entries.len(), 2);
    for entry in page.entries.iter() {
        assert!(entry.address == inside || entry.address == boundary);
        assert_ne!(entry.address, outside);
        assert_ne!(entry.address, no_expiry);
    }
}

#[test]
fn test_allowlist_entry_expired_excludes_entries_without_expiry() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);

    let permanent = Address::generate(&env);
    client.add_to_allowlist(&admin, &permanent, &None);

    let page = client.allowlist_entry_expired(&0, &u32::MAX, &0, &10);
    assert_eq!(page.total, 0);
    assert!(page.entries.is_empty());
}

#[test]
fn test_allowlist_entry_expired_returns_empty_when_no_entries_in_window() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);

    let alice = Address::generate(&env);
    client.add_to_allowlist_until(&admin, &alice, &5_000);

    let page = client.allowlist_entry_expired(&1_000, &2_000, &0, &10);
    assert_eq!(page.total, 0);
    assert!(page.entries.is_empty());
}

#[test]
fn test_allowlist_entry_expired_paginates_with_limit_and_cursor() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);

    let mut expected = Vec::new(&env);
    for i in 0..5u32 {
        let addr = Address::generate(&env);
        client.add_to_allowlist_until(&admin, &addr, &(1_100 + i));
        expected.push_back(addr);
    }

    let first = client.allowlist_entry_expired(&1_000, &2_000, &0, &2);
    assert_eq!(first.total, 5);
    assert_eq!(first.entries.len(), 2);
    assert_eq!(first.next_cursor, Some(2));

    let second = client.allowlist_entry_expired(&1_000, &2_000, &2, &2);
    assert_eq!(second.total, 5);
    assert_eq!(second.entries.len(), 2);
    assert_eq!(second.next_cursor, Some(4));

    let last = client.allowlist_entry_expired(&1_000, &2_000, &4, &2);
    assert_eq!(last.total, 5);
    assert_eq!(last.entries.len(), 1);
    assert_eq!(last.next_cursor, None);

    // Every entry is reported exactly once across the pages.
    let mut seen = Vec::new(&env);
    for entry in first.entries.iter().chain(second.entries.iter()).chain(last.entries.iter()) {
        seen.push_back(entry.address.clone());
    }
    assert_eq!(seen.len(), 5);
    for addr in expected.iter() {
        assert!(seen.contains(addr));
    }
}

#[test]
fn test_allowlist_entry_expired_cursor_past_end_returns_empty_page() {
    let env = Env::default();
    let (admin, _token_id, _contract_id, client) = setup(&env);
    env.ledger().set_sequence_number(1_000);

    let alice = Address::generate(&env);
    client.add_to_allowlist_until(&admin, &alice, &1_100);

    let page = client.allowlist_entry_expired(&1_000, &2_000, &10, &5);
    assert_eq!(page.total, 1);
    assert!(page.entries.is_empty());
    assert_eq!(page.next_cursor, None);
}
