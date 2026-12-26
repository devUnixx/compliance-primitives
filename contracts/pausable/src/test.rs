use crate::{
    is_paused, pause, pause_with_reason, paused_since, pause_reason, require_not_paused,
    require_paused, unpause, PauserChanged, PAUSER_CHANGED,
};
use compliance_test_utils::{new_env, new_env_with_auths};
use soroban_sdk::testutils::{Address as _, Events as _, Ledger};
use soroban_sdk::{contract, contractimpl, vec, Address, Env, IntoVal, String, Symbol};

/// Minimal harness contract so we can exercise the pausable helpers inside a
/// real Soroban `Env`. All calls go through `env.register(Harness, ())`,
/// which gives each helper a proper contract context with instance storage.
#[contract]
struct Harness;

#[contractimpl]
impl Harness {
    pub fn is_paused(env: Env) -> bool {
        crate::is_paused(&env)
    }

    pub fn pause(env: Env) {
        crate::pause(&env);
    }

    pub fn pause_with_reason(env: Env, reason: Option<String>) {
        crate::pause_with_reason(&env, reason);
    }

    pub fn unpause(env: Env) {
        crate::unpause(&env);
    }

    pub fn pause_until(env: Env, until: u64) {
        crate::pause_until(&env, until);
    }

    pub fn pause_until_at(env: Env) -> Option<u64> {
        crate::pause_until_at(&env)
    }

    pub fn paused_since(env: Env) -> Option<u64> {
        crate::paused_since(&env)
    }

    pub fn pause_reason(env: Env) -> Option<String> {
        crate::pause_reason(&env)
    }

    pub fn pause_scope(env: Env, scope: crate::PauseScope) {
        crate::pause_scope(&env, scope);
    }

    pub fn unpause_scope(env: Env, scope: crate::PauseScope) {
        crate::unpause_scope(&env, scope);
    }

    pub fn is_paused_scope(env: Env, scope: crate::PauseScope) -> bool {
        crate::is_paused_scope(&env, scope)
    }

    pub fn check_not_paused_scope(env: Env, scope: crate::PauseScope) -> bool {
        crate::require_not_paused_scope(&env, scope);
        true
    }

    /// Calls `require_not_paused` and returns `true` if the call succeeds
    /// (i.e. the contract is not paused). Used to verify the happy path
    /// without a separate entry point.
    pub fn check_not_paused(env: Env) -> bool {
        crate::require_not_paused(&env);
        true
    }

    /// Calls `require_paused` and returns `true` if the call succeeds
    /// (i.e. the contract is currently paused).
    pub fn check_paused(env: Env) -> bool {
        crate::require_paused(&env);
        true
    }

    // ─── pauser role ────────────────────────────────────────────────────────

    pub fn set_pauser(env: Env, admin: Address, pauser: Address) {
        Self::require_admin(&env, &admin);
        crate::set_pauser(&env, &pauser);
    }

    pub fn clear_pauser(env: Env, admin: Address) {
        Self::require_admin(&env, &admin);
        crate::clear_pauser(&env);
    }

    pub fn get_pauser(env: Env) -> Option<Address> {
        crate::get_pauser(&env)
    }

    pub fn pause_as_pauser(env: Env, pauser: Address) {
        pauser.require_auth();
        let admin = Self::stored_admin(&env).unwrap();
        assert!(crate::pause_authorized(&env, &pauser, &admin));
    }

    /// `unpause` is admin-only, so the harness gates it on the admin.
    pub fn unpause_as_pauser(env: Env, pauser: Address) {
        Self::require_admin(&env, &pauser);
        crate::unpause(&env);
    }

    // ─── upgrade / initialize entry points ──────────────────────────────────

    /// One-time initialization. A second call must fail.
    pub fn initialize(env: Env, admin: Address) {
        if env.storage().instance().has(&Symbol::new(&env, "initialized")) {
            panic!("AlreadyInitialized");
        }
        env.storage()
            .instance()
            .set(&Symbol::new(&env, "initialized"), &true);
        env.storage().instance().set(&Symbol::new(&env, "admin"), &admin);
    }

    /// Admin-only upgrade entry point.
    pub fn upgrade(env: Env, admin: Address, new_wasm_hash: soroban_sdk::BytesN<32>) {
        Self::require_admin(&env, &admin);
        env.deployer().update_current_contract_wasm(new_wasm_hash);
    }
}

impl Harness {
    fn stored_admin(env: &Env) -> Option<Address> {
        env.storage().instance().get(&Symbol::new(env, "admin"))
    }

    /// The crate leaves admin checks to its consumer. The first caller becomes
    /// the harness admin; every later call must come from that address.
    fn require_admin(env: &Env, admin: &Address) {
        admin.require_auth();
        match Self::stored_admin(env) {
            Some(stored) => assert_eq!(stored, *admin),
            None => env.storage().instance().set(&Symbol::new(env, "admin"), admin),
        }
    }
}

// ─── is_paused default ──────────────────────────────────────────────────────

#[test]
fn test_is_paused_default_is_false() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);
    assert!(!client.is_paused());
}

// ─── pause ──────────────────────────────────────────────────────────────────

#[test]
fn test_pause_sets_flag() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    assert!(!client.is_paused());
    client.pause();
    assert!(client.is_paused());
}

#[test]
fn test_pause_is_idempotent() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    client.pause(); // second call must not panic or corrupt state
    assert!(client.is_paused());
}

// ─── unpause ────────────────────────────────────────────────────────────────

#[test]
fn test_unpause_clears_flag() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    assert!(client.is_paused());

    client.unpause();
    assert!(!client.is_paused());
}

#[test]
fn test_unpause_when_not_paused_is_noop() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    // Never paused — unpause must not panic
    client.unpause();
    assert!(!client.is_paused());
}

#[test]
fn test_pause_unpause_roundtrip() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    assert!(client.is_paused());
    client.unpause();
    assert!(!client.is_paused());
    client.pause();
    assert!(client.is_paused());
}

// ─── require_not_paused ─────────────────────────────────────────────────────

#[test]
fn test_require_not_paused_succeeds_when_active() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    // Not paused — must not panic
    assert!(client.check_not_paused());
}

#[test]
#[should_panic]
fn test_require_not_paused_panics_when_paused() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    // This call must panic because the contract is paused
    client.check_not_paused();
}

// ─── require_paused ─────────────────────────────────────────────────────────

/// `require_paused` should succeed (not panic) when the contract IS paused.
#[test]
fn test_require_paused_succeeds_when_paused() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    // check_paused calls require_paused — must not panic
    assert!(client.check_paused());
}

/// `require_paused` must panic when the contract is NOT paused.
#[test]
#[should_panic]
fn test_require_paused_panics_when_not_paused() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    // Not paused — require_paused must panic
    client.check_paused();
}

/// Verify symmetry: require_not_paused and require_paused are strict inverses.
#[test]
fn test_require_paused_and_require_not_paused_are_symmetric() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    // Initially not paused — only check_not_paused must succeed.
    assert!(client.check_not_paused());

    // After pause — only check_paused must succeed.
    client.pause();
    assert!(client.check_paused());

    // After unpause — only check_not_paused must succeed again.
    client.unpause();
    assert!(client.check_not_paused());
}

// ─── paused_since ───────────────────────────────────────────────────────────

#[test]
fn test_paused_since_none_when_not_paused() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    assert!(client.paused_since().is_none());
}

#[test]
fn test_paused_since_set_on_pause() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    // paused_since should be set to the ledger timestamp
    let ts = client.paused_since();
    assert!(ts.is_some());
    // The default test env timestamp is 0; just verify it is Some.
    assert_eq!(ts, Some(env.ledger().timestamp()));
}

#[test]
fn test_paused_since_cleared_on_unpause() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    assert!(client.paused_since().is_some());

    client.unpause();
    assert!(client.paused_since().is_none());
}

#[test]
fn test_paused_since_preserved_on_idempotent_pause() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause();
    let ts_first = client.paused_since();

    // Second pause call must not overwrite the original timestamp
    client.pause();
    let ts_second = client.paused_since();
    assert_eq!(ts_first, ts_second);
}

// ─── pause_reason ───────────────────────────────────────────────────────────

#[test]
fn test_pause_reason_none_when_not_paused() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    assert!(client.pause_reason().is_none());
}

#[test]
fn test_pause_with_reason_stores_reason() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let reason = String::from_str(&env, "emergency maintenance");
    client.pause_with_reason(&Some(reason.clone()));

    assert!(client.is_paused());
    assert_eq!(client.pause_reason(), Some(reason));
}

#[test]
fn test_pause_reason_cleared_on_unpause() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let reason = String::from_str(&env, "security incident");
    client.pause_with_reason(&Some(reason));
    assert!(client.pause_reason().is_some());

    client.unpause();
    assert!(client.pause_reason().is_none());
}

#[test]
fn test_pause_no_reason_leaves_reason_none() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause(); // no reason supplied
    assert!(client.is_paused());
    assert!(client.pause_reason().is_none());
}

// ─── Issue #804: automatic pause expiry ────────────────────────────────────

#[test]
fn test_pause_until_expires_automatically() {
    let env = new_env();
    env.ledger().set_timestamp(1_700_000_000);
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause_until(&1_700_000_600);
    assert!(client.is_paused());
    assert_eq!(client.pause_until_at(), Some(1_700_000_600));
    assert_eq!(client.paused_since(), Some(1_700_000_000));
    assert!(client.check_paused());

    // Half a second before expiry it is still paused; exactly at expiry it
    // resumes without an explicit unpause.
    env.ledger().set_timestamp(1_700_000_599);
    assert!(client.is_paused());
    env.ledger().set_timestamp(1_700_000_600);
    assert!(!client.is_paused());
    assert!(client.check_not_paused());
    assert!(client.paused_since().is_none());
}

#[test]
fn test_pause_until_expiry_boundary_timestamp() {
    let env = Env::default();
    let t = 1_700_000_000u64;
    env.ledger().set_timestamp(t);
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause_until(&(t + 600));

    // One second before the boundary the contract is still paused.
    env.ledger().set_timestamp(t + 599);
    assert!(client.is_paused());
    assert!(client.check_paused());

    // Exactly at the boundary timestamp the pause must have expired.
    env.ledger().set_timestamp(t + 600);
    assert!(!client.is_paused());
    assert!(client.check_not_paused());
}

#[test]
fn test_pause_until_in_the_past_is_a_noop() {
    let env = new_env();
    env.ledger().set_timestamp(1_700_000_000);
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause_until(&1_699_999_999);
    assert!(!client.is_paused());
    assert!(client.pause_until_at().is_none());
}

#[test]
fn test_unpause_clears_expiry() {
    let env = new_env();
    env.ledger().set_timestamp(1_700_000_000);
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    client.pause_until(&1_700_001_000);
    client.unpause();
    assert!(!client.is_paused());
    assert!(client.pause_until_at().is_none());
}

// ─── Issue #805: feature-scoped pauses ─────────────────────────────────────

#[test]
fn test_scoped_pause_isolates_other_features() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);
    use crate::PauseScope;

    assert!(!client.is_paused());
    client.pause_scope(&PauseScope::Mint);
    assert!(!client.is_paused());
    assert!(client.is_paused_scope(&PauseScope::Mint));
    assert!(!client.is_paused_scope(&PauseScope::Redeem));
    assert!(client.check_not_paused_scope(&PauseScope::Redeem));
}

#[test]
fn test_global_pause_overrides_every_scope() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);
    use crate::PauseScope;

    client.pause();
    for scope in [
        PauseScope::Mint,
        PauseScope::Redeem,
        PauseScope::Transfer,
        PauseScope::Admin,
    ] {
        assert!(client.is_paused_scope(&scope));
    }
}

#[test]
fn test_unpause_scope_and_global_unpause() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);
    use crate::PauseScope;

    client.pause_scope(&PauseScope::Mint);
    client.pause_scope(&PauseScope::Redeem);
    client.unpause_scope(&PauseScope::Mint);
    assert!(!client.is_paused_scope(&PauseScope::Mint));
    assert!(client.is_paused_scope(&PauseScope::Redeem));

    client.unpause();
    assert!(!client.is_paused_scope(&PauseScope::Redeem));
}

#[test]
fn test_get_pauser_default_is_none() {
    let env = new_env();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    assert!(client.get_pauser().is_none());
}

#[test]
fn test_admin_can_set_pauser() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);

    client.set_pauser(&admin, &pauser);
    assert_eq!(client.get_pauser(), Some(pauser));
}

#[test]
fn test_pauser_can_pause() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.set_pauser(&admin, &pauser);

    assert!(!client.is_paused());
    client.pause_as_pauser(&pauser);
    assert!(client.is_paused());
}

#[test]
#[should_panic]
fn test_non_pauser_cannot_pause() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.set_pauser(&admin, &pauser);

    let stranger = Address::generate(&env);
    client.pause_as_pauser(&stranger);
}

#[test]
#[should_panic]
fn test_pauser_cannot_unpause() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.set_pauser(&admin, &pauser);

    client.pause_as_pauser(&pauser);
    assert!(client.is_paused());

    // Pauser must not be able to unpause.
    client.unpause_as_pauser(&pauser);
}

#[test]
#[should_panic]
fn test_non_admin_cannot_set_pauser() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.set_pauser(&admin, &pauser);

    // The pauser is not the admin and must not be able to rotate itself.
    let other = Address::generate(&env);
    client.set_pauser(&pauser, &other);
}

#[test]
#[should_panic]
fn test_non_admin_cannot_clear_pauser() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.set_pauser(&admin, &pauser);

    client.clear_pauser(&pauser);
}

#[test]
fn test_admin_can_clear_pauser() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.set_pauser(&admin, &pauser);
    assert_eq!(client.get_pauser(), Some(pauser));

    client.clear_pauser(&admin);
    assert!(client.get_pauser().is_none());
}

#[test]
fn test_clear_pauser_revokes_role() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);

    client.set_pauser(&admin, &pauser);
    assert_eq!(client.get_pauser(), Some(pauser.clone()));

    client.clear_pauser(&admin);
    assert!(client.get_pauser().is_none());

    // The revoked address must no longer be able to pause.
    let result = client.try_pause_as_pauser(&pauser);
    assert!(result.is_err());
}

#[test]
#[should_panic]
fn test_cleared_pauser_loses_pause_authority() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.set_pauser(&admin, &pauser);
    client.clear_pauser(&admin);

    // The previously authorized pauser must no longer be able to pause.
    client.pause_as_pauser(&pauser);
}

// ─── Issue #983: upgrade entry points reject non-admin callers ──────────────

#[test]
#[should_panic]
fn test_upgrade_rejects_non_admin_caller() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let stranger = Address::generate(&env);
    client.initialize(&admin);

    let wasm_hash = soroban_sdk::BytesN::from_array(&env, &[0u8; 32]);
    client.upgrade(&stranger, &wasm_hash);
}

#[test]
#[should_panic]
fn test_upgrade_rejects_pauser_caller() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);
    client.initialize(&admin);
    client.set_pauser(&admin, &pauser);

    let wasm_hash = soroban_sdk::BytesN::from_array(&env, &[0u8; 32]);
    client.upgrade(&pauser, &wasm_hash);
}

// ─── Issue #985: re-initialization must fail ────────────────────────────────

#[test]
#[should_panic(expected = "AlreadyInitialized")]
fn test_initialize_rejects_reinitialization() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    client.initialize(&admin);

    // A second initialize call must fail.
    let other = Address::generate(&env);
    client.initialize(&other);
}

#[test]
fn test_pauser_change_events_emitted() {
    let env = new_env_with_auths();
    let id = env.register(Harness, ());
    let client = HarnessClient::new(&env, &id);

    let admin = Address::generate(&env);
    let pauser = Address::generate(&env);

    let expected = |pauser: Option<Address>| {
        vec![
            &env,
            (
                id.clone(),
                (PAUSER_CHANGED,).into_val(&env),
                PauserChanged { pauser }.into_val(&env),
            ),
        ]
    };

    client.set_pauser(&admin, &pauser);
    assert_eq!(env.events().all(), expected(Some(pauser.clone())));

    client.clear_pauser(&admin);
    assert_eq!(env.events().all(), expected(None));
}