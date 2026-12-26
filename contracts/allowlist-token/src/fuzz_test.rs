//! Fuzz harness for the delegated-signature path of `add_to_allowlist_delegated`.
//!
//! # Approach
//!
//! Like `denylist-gate`'s `fuzz_test.rs`, this is an in-process harness (plain
//! `#[test]` plus a seeded xorshift PRNG) rather than `cargo-fuzz`: a
//! `#![no_std]` Soroban contract crate cannot easily host a libFuzzer target.
//!
//! # Invariant
//!
//! After a valid `set_delegated_admin_key`, feeding arbitrary `nonce`, `expiry`
//! and `signature` values into `add_to_allowlist_delegated` must only ever
//! produce success, an intended contract [`Error`], or the host trap raised
//! by `ed25519_verify` for an invalid signature — and:
//! - an arbitrary (unsigned) signature never allowlists the target;
//! - a correctly signed request succeeds iff `expiry > now` and
//!   `nonce > last accepted nonce`, otherwise it fails with `ExpiredSignature`
//!   or `InvalidNonce` respectively;
//! - a correctly signed request with any single flipped signature bit traps
//!   (once expiry and nonce checks pass) and changes no state.
//!
//! # Running
//!
//! ```sh
//! cargo test -p allowlist-token fuzz_delegated
//! ```

use super::*;
use crate::admin::AllowlistToken;
use crate::allowlist::AllowlistTokenClient;
use crate::Error;
use ed25519_dalek::SigningKey;
use proptest::prelude::*;
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{Address, BytesN, Env};

const DEFAULT_ITERATIONS: u32 = 200;
const SEQUENCE_LEN: usize = 16;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    fn bytes64(&mut self) -> [u8; 64] {
        let mut out = [0u8; 64];
        for chunk in out.chunks_mut(8) {
            chunk.copy_from_slice(&self.next_u64().to_le_bytes());
        }
        out
    }

    /// A random `u64`, biased towards boundary values.
    fn boundary_u64(&mut self, now: u64) -> u64 {
        match self.below(10) {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => u64::MAX - 1,
            4 => i64::MAX as u64,
            5 => now,
            6 => now.saturating_add(1),
            7 => now.saturating_sub(1),
            _ => self.next_u64(),
        }
    }
}

fn signing_key(seed: u8) -> SigningKey {
    let mut bytes = [0u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = seed.wrapping_add(i as u8);
    }
    SigningKey::from_bytes(&bytes)
}

fn setup<'a>(env: &'a Env, key: &SigningKey) -> (Address, AllowlistTokenClient<'a>) {
    env.mock_all_auths();
    let admin = Address::generate(env);
    let token = Address::generate(env);
    let contract_id = env.register(AllowlistToken, ());
    let client = AllowlistTokenClient::new(env, &contract_id);
    client.initialize(&admin, &token);
    let pubkey = BytesN::from_array(env, &key.verifying_key().to_bytes());
    client.set_delegated_admin_key(&admin, &pubkey);
    (admin, client)
}

/// Ledger-sequence bound signed into every fuzzed payload. The fuzz cases
/// don't advance the ledger sequence, so this never trips `ExpiredSignature`
/// on its own; ledger expiry is covered by the unit tests.
const VALID_UNTIL: u32 = u32::MAX;

/// Signs the raw message bytes, which is what the contract verifies. The SDK's
/// `testutils::ed25519::Sign` signs the XDR-encoded value instead.
fn sign_raw(key: &SigningKey, message: &Bytes) -> [u8; 64] {
    let raw: std::vec::Vec<u8> = message.iter().collect();
    ed25519_dalek::Signer::sign(key, &raw).to_bytes()
}

fn sign(env: &Env, key: &SigningKey, target: &Address, nonce: u64, expiry: u64) -> [u8; 64] {
    let message = AllowlistToken::delegated_action_message(
        env,
        target,
        b"add_to_allowlist",
        nonce,
        expiry,
        VALID_UNTIL,
    );
    sign_raw(key, &message)
}

/// Intended failures of `add_to_allowlist_delegated` after key configuration.
fn is_intended_error(e: Error) -> bool {
    matches!(
        e,
        Error::NotAuthorized | Error::InvalidNonce | Error::ExpiredSignature
    )
}

#[test]
fn fuzz_delegated_arbitrary_signature_never_authorizes() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let key = signing_key(0);

    for _ in 0..DEFAULT_ITERATIONS {
        let env = Env::default();
        let now = rng.below(1_000);
        env.ledger().set_timestamp(now);
        let (admin, client) = setup(&env, &key);
        let target = Address::generate(&env);

        let nonce = rng.boundary_u64(now);
        let expiry = rng.boundary_u64(now);
        let signature = BytesN::from_array(&env, &rng.bytes64());

        match client.try_add_to_allowlist_delegated(&admin, &target, &nonce, &expiry, &VALID_UNTIL, &signature) {
            Ok(Ok(())) => panic!("arbitrary signature accepted (nonce={nonce}, expiry={expiry})"),
            Ok(Err(e)) => panic!("unexpected conversion error: {e:?}"),
            Err(Ok(e)) => assert!(is_intended_error(e), "unexpected contract error {e:?}"),
            // `ed25519_verify` traps on a bad signature, reverting the call.
            Err(Err(_)) => {}
        }
        assert!(!client.is_allowed(&target));
    }
}

#[test]
fn fuzz_delegated_signed_requests_follow_expiry_and_nonce_rules() {
    let mut rng = Rng::new(0xD1B5_4A32_D192_ED03);
    let key = signing_key(7);

    for _ in 0..DEFAULT_ITERATIONS {
        let env = Env::default();
        let now = rng.below(1_000);
        env.ledger().set_timestamp(now);
        let (admin, client) = setup(&env, &key);
        let mut last_nonce = 0u64;

        for _ in 0..SEQUENCE_LEN {
            let target = Address::generate(&env);
            let nonce = rng.boundary_u64(now);
            let expiry = rng.boundary_u64(now);
            let signature = BytesN::from_array(&env, &sign(&env, &key, &target, nonce, expiry));

            let result =
                client.try_add_to_allowlist_delegated(&admin, &target, &nonce, &expiry, &VALID_UNTIL, &signature);

            if expiry <= now {
                assert_eq!(result, Err(Ok(Error::ExpiredSignature)));
                assert!(!client.is_allowed(&target));
            } else if nonce <= last_nonce {
                assert_eq!(result, Err(Ok(Error::InvalidNonce)));
                assert!(!client.is_allowed(&target));
            } else {
                assert_eq!(result, Ok(Ok(())), "nonce={nonce}, expiry={expiry}, now={now}");
                assert!(client.is_allowed(&target));
                last_nonce = nonce;
            }
        }
    }
}

#[test]
fn fuzz_delegated_tampered_signature_is_rejected_without_state_change() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF1);
    let key = signing_key(21);

    for _ in 0..DEFAULT_ITERATIONS {
        let env = Env::default();
        let now = rng.below(1_000);
        env.ledger().set_timestamp(now);
        let (admin, client) = setup(&env, &key);
        let target = Address::generate(&env);

        let nonce = 1 + rng.below(1_000_000);
        let expiry = now + 1 + rng.below(1_000_000);
        let mut raw = sign(&env, &key, &target, nonce, expiry);
        let bit = rng.below(64 * 8) as usize;
        raw[bit / 8] ^= 1 << (bit % 8);
        let signature = BytesN::from_array(&env, &raw);

        let result =
            client.try_add_to_allowlist_delegated(&admin, &target, &nonce, &expiry, &VALID_UNTIL, &signature);
        assert!(matches!(result, Err(Err(_))), "flipped bit {bit}");
        assert!(!client.is_allowed(&target));

        // The rejected attempt must not have consumed the nonce: the untampered
        // signature for the same nonce still works.
        let good = BytesN::from_array(&env, &sign(&env, &key, &target, nonce, expiry));
        client.add_to_allowlist_delegated(&admin, &target, &nonce, &expiry, &VALID_UNTIL, &good);
        assert!(client.is_allowed(&target));
    }
}

// ---------------------------------------------------------------------------
// Property tests: random sequences of state transitions.
// ---------------------------------------------------------------------------

/// A single state-transition operation applied to the allowlist token.
#[derive(Clone, Copy, Debug)]
enum Op {
    Add(u8),
    Remove(u8),
    Pause,
    Unpause,
    /// Attempt an admin-only mutation from a non-admin caller.
    NonAdminAdd(u8),
    NonAdminRemove(u8),
    NonAdminPause,
    NonAdminUnpause,
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (0u8..8).prop_map(Op::Add),
        4 => (0u8..8).prop_map(Op::Remove),
        1 => Just(Op::Pause),
        1 => Just(Op::Unpause),
        1 => (0u8..8).prop_map(Op::NonAdminAdd),
        1 => (0u8..8).prop_map(Op::NonAdminRemove),
        1 => Just(Op::NonAdminPause),
        1 => Just(Op::NonAdminUnpause),
    ]
}

fn ops_strategy() -> impl Strategy<Value = std::vec::Vec<Op>> {
    prop::collection::vec(op_strategy(), 0..48)
}

/// Deterministic pool of addresses indexed by the `u8` carried in each `Op`.
fn address_pool(env: &Env) -> [Address; 8] {
    [
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
        Address::generate(env),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        .. ProptestConfig::default()
    })]

    /// Random add/remove/pause/unpause/admin sequences must keep the tracked
    /// allowlist count consistent with the set of allowed addresses, and pause
    /// must block writes while admin-only paths reject non-admin callers.
    #[test]
    fn prop_allowlist_state_transitions(ops in ops_strategy()) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let token = Address::generate(&env);
        let contract_id = env.register(AllowlistToken, ());
        let client = AllowlistTokenClient::new(&env, &contract_id);
        client.initialize(&admin, &token);

        let pool = address_pool(&env);
        let mut expected: [bool; 8] = [false; 8];
        let mut paused = false;

        for op in ops {
            match op {
                Op::Add(i) => {
                    let addr = &pool[i as usize];
                    let result = client.try_add_to_allowlist(&admin, addr, &None);
                    if paused {
                        prop_assert_eq!(result, Err(Ok(Error::ContractPaused)));
                        prop_assert_eq!(client.is_allowed(addr), expected[i as usize]);
                    } else {
                        prop_assert_eq!(result, Ok(Ok(())));
                        expected[i as usize] = true;
                        prop_assert!(client.is_allowed(addr));
                    }
                }
                Op::Remove(i) => {
                    let addr = &pool[i as usize];
                    let result = client.try_remove_from_allowlist(&admin, addr);
                    if paused {
                        prop_assert_eq!(result, Err(Ok(Error::ContractPaused)));
                    } else {
                        prop_assert_eq!(result, Ok(Ok(())));
                        expected[i as usize] = false;
                        prop_assert!(!client.is_allowed(addr));
                    }
                }
                Op::Pause => {
                    let result = client.try_pause(&admin);
                    prop_assert_eq!(result, Ok(Ok(())));
                    paused = true;
                }
                Op::Unpause => {
                    let result = client.try_unpause(&admin);
                    prop_assert_eq!(result, Ok(Ok(())));
                    paused = false;
                }
                Op::NonAdminAdd(i) => {
                    let addr = &pool[i as usize];
                    let intruder = Address::generate(&env);
                    let result = client.try_add_to_allowlist(&intruder, addr, &None);
                    prop_assert!(result.is_err(), "non-admin add must be rejected");
                    prop_assert_eq!(client.is_allowed(addr), expected[i as usize]);
                }
                Op::NonAdminRemove(i) => {
                    let addr = &pool[i as usize];
                    let intruder = Address::generate(&env);
                    let result = client.try_remove_from_allowlist(&intruder, addr);
                    prop_assert!(result.is_err(), "non-admin remove must be rejected");
                    prop_assert_eq!(client.is_allowed(addr), expected[i as usize]);
                }
                Op::NonAdminPause => {
                    let intruder = Address::generate(&env);
                    let result = client.try_pause(&intruder);
                    prop_assert!(result.is_err(), "non-admin pause must be rejected");
                }
                Op::NonAdminUnpause => {
                    let intruder = Address::generate(&env);
                    let result = client.try_unpause(&intruder);
                    prop_assert!(result.is_err(), "non-admin unpause must be rejected");
                }
            }

            // Count consistency: the number of allowed addresses in the pool
            // always matches the tracked expectation.
            let allowed = pool.iter().filter(|a| client.is_allowed(a)).count();
            let expected_count = expected.iter().filter(|b| **b).count();
            prop_assert_eq!(allowed, expected_count);
        }
    }

    /// `add_to_allowlist` and `remove_from_allowlist` are idempotent: applying
    /// the same operation twice yields the same state as applying it once.
    #[test]
    fn prop_add_remove_idempotent(ops in prop::collection::vec((any::<bool>(), 0u8..8), 0..32)) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let token = Address::generate(&env);
        let contract_id = env.register(AllowlistToken, ());
        let client = AllowlistTokenClient::new(&env, &contract_id);
        client.initialize(&admin, &token);

        let pool = address_pool(&env);

        for (is_add, i) in ops {
            let addr = &pool[i as usize];
            if is_add {
                client.add_to_allowlist(&admin, addr, &None);
                let after_first = client.is_allowed(addr);
                client.add_to_allowlist(&admin, addr, &None);
                prop_assert_eq!(client.is_allowed(addr), after_first);
                prop_assert!(after_first);
            } else {
                client.remove_from_allowlist(&admin, addr);
                let after_first = client.is_allowed(addr);
                client.remove_from_allowlist(&admin, addr);
                prop_assert_eq!(client.is_allowed(addr), after_first);
                prop_assert!(!after_first);
            }
        }
    }
}
