//! # Allowlist Token Usage
//!
//! Drives `allowlist-token` end-to-end through a client generated from a trait:
//! initialize, add and remove allowlist entries, read `is_allowed`, and transfer.
//! The steps mirror `run.sh`, but run in-process from Rust.
//!
//! The client is declared as a trait rather than depending on the
//! `allowlist-token` crate, so this example has no binary coupling to it. This
//! is the same pattern used by `examples/denylist-gate-sep41`.
#![no_std]

use soroban_sdk::{contractclient, Address, BytesN, Env, Vec};

// ---------------------------------------------------------------------------
// Cross-contract client for allowlist-token (trait-only, no binary coupling).
// ---------------------------------------------------------------------------

#[contractclient(name = "AllowlistClient")]
pub trait AllowlistTokenInterface {
    fn initialize(env: Env, admin: Address, token: Address);
    fn add_to_allowlist(env: Env, admin: Address, address: Address);
    fn remove_from_allowlist(env: Env, admin: Address, address: Address);
    fn is_allowed(env: Env, address: Address) -> bool;
    fn transfer(env: Env, from: Address, to: Address, amount: i128) -> bool;
    fn set_merkle_root(env: Env, admin: Address, root: BytesN<32>);
    fn is_allowed_with_proof(env: Env, address: Address, proof: Vec<BytesN<32>>) -> bool;
}

// ---------------------------------------------------------------------------
// Walkthrough
// ---------------------------------------------------------------------------

/// Results observed while driving the allowlist lifecycle.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Transfer before Bob is allowlisted: expected `false` (blocked).
    pub blocked_transfer: bool,
    /// Transfer after both parties are allowlisted: expected `true`.
    pub allowed_transfer: bool,
    /// `is_allowed(bob)` after removal: expected `false`.
    pub bob_allowed_after_removal: bool,
}

/// Deploys nothing itself: it expects `allowlist` to be a deployed
/// `allowlist-token` and `token` to be its underlying SEP-41 token.
///
/// Initializes the allowlist, allowlists `alice`, attempts a transfer to `bob`
/// (blocked), allowlists `bob`, transfers `amount` from `alice` to `bob`
/// (succeeds), then removes `bob` from the allowlist.
pub fn walkthrough(
    env: &Env,
    allowlist: &Address,
    token: &Address,
    admin: &Address,
    alice: &Address,
    bob: &Address,
    amount: i128,
) -> Outcome {
    let client = AllowlistClient::new(env, allowlist);

    client.initialize(admin, token);
    client.add_to_allowlist(admin, alice);

    let blocked_transfer = client.transfer(alice, bob, &amount);

    client.add_to_allowlist(admin, bob);
    let allowed_transfer = client.transfer(alice, bob, &amount);

    client.remove_from_allowlist(admin, bob);
    let bob_allowed_after_removal = client.is_allowed(bob);

    Outcome {
        blocked_transfer,
        allowed_transfer,
        bob_allowed_after_removal,
    }
}

// ---------------------------------------------------------------------------
// Merkle-root mode
// ---------------------------------------------------------------------------

/// Results observed while driving the Merkle-root allowlist mode.
#[derive(Debug, PartialEq, Eq)]
pub struct MerkleOutcome {
    /// `is_allowed_with_proof(alice, alice_proof)`: expected `true`.
    pub alice_allowed_with_proof: bool,
    /// `is_allowed_with_proof(bob, bob_proof)`: expected `true`.
    pub bob_allowed_with_proof: bool,
    /// `is_allowed_with_proof(carol, carol_proof)`: expected `false` (not in tree).
    pub carol_allowed_with_proof: bool,
    /// Transfer from `alice` to `bob` with valid proofs: expected `true`.
    pub allowed_transfer: bool,
    /// Transfer from `alice` to `carol` (not in tree): expected `false`.
    pub blocked_transfer: bool,
}

/// Computes the leaf hash for an address: `sha256(address)`.
pub fn leaf_hash(env: &Env, address: &Address) -> BytesN<32> {
    let mut buf = [0u8; 32];
    address.to_string().copy_into_slice(&mut buf);
    env.crypto().sha256(&soroban_sdk::Bytes::from_slice(env, &buf)).into()
}

/// Computes the parent hash of two child hashes: `sha256(left || right)`.
pub fn node_hash(env: &Env, left: &BytesN<32>, right: &BytesN<32>) -> BytesN<32> {
    let mut buf = [0u8; 64];
    buf[..32].copy_from_slice(&left.to_array());
    buf[32..].copy_from_slice(&right.to_array());
    env.crypto().sha256(&soroban_sdk::Bytes::from_slice(env, &buf)).into()
}

/// Builds a Merkle tree over `leaves` (already hashed) and returns the root.
///
/// Uses a simple pairwise reduction; an odd node is promoted unchanged.
pub fn merkle_root(env: &Env, leaves: &Vec<BytesN<32>>) -> BytesN<32> {
    let mut level = leaves.clone();
    while level.len() > 1 {
        let mut next = Vec::new(env);
        let mut i = 0;
        while i < level.len() {
            if i + 1 < level.len() {
                next.push_back(node_hash(env, &level.get(i).unwrap(), &level.get(i + 1).unwrap()));
            } else {
                next.push_back(level.get(i).unwrap());
            }
            i += 2;
        }
        level = next;
    }
    level.get(0).unwrap()
}

/// Generates a membership proof for the leaf at `index` in `leaves`.
pub fn merkle_proof(env: &Env, leaves: &Vec<BytesN<32>>, index: u32) -> Vec<BytesN<32>> {
    let mut proof = Vec::new(env);
    let mut level = leaves.clone();
    let mut idx = index;
    while level.len() > 1 {
        let sibling_idx = if idx % 2 == 0 { idx + 1 } else { idx - 1 };
        if sibling_idx < level.len() {
            proof.push_back(level.get(sibling_idx).unwrap());
        }
        let mut next = Vec::new(env);
        let mut i = 0;
        while i < level.len() {
            if i + 1 < level.len() {
                next.push_back(node_hash(env, &level.get(i).unwrap(), &level.get(i + 1).unwrap()));
            } else {
                next.push_back(level.get(i).unwrap());
            }
            i += 2;
        }
        level = next;
        idx /= 2;
    }
    proof
}

/// Verifies a membership proof against `root` for `leaf`.
pub fn verify_proof(env: &Env, root: &BytesN<32>, leaf: &BytesN<32>, proof: &Vec<BytesN<32>>) -> bool {
    let mut computed = leaf.clone();
    for i in 0..proof.len() {
        let sibling = proof.get(i).unwrap();
        computed = node_hash(env, &computed, &sibling);
    }
    &computed == root
}

/// Drives the Merkle-root allowlist mode end-to-end.
///
/// Builds a tree over `alice` and `bob`, configures the root on the allowlist
/// contract, then verifies membership proofs and transfers. `carol` is not in
/// the tree and must be blocked.
pub fn merkle_walkthrough(
    env: &Env,
    allowlist: &Address,
    token: &Address,
    admin: &Address,
    alice: &Address,
    bob: &Address,
    carol: &Address,
    amount: i128,
) -> MerkleOutcome {
    let client = AllowlistClient::new(env, allowlist);

    let alice_leaf = leaf_hash(env, alice);
    let bob_leaf = leaf_hash(env, bob);
    let carol_leaf = leaf_hash(env, carol);

    let mut leaves = Vec::new(env);
    leaves.push_back(alice_leaf.clone());
    leaves.push_back(bob_leaf.clone());

    let root = merkle_root(env, &leaves);
    let alice_proof = merkle_proof(env, &leaves, 0);
    let bob_proof = merkle_proof(env, &leaves, 1);
    let carol_proof = merkle_proof(env, &leaves, 0);

    client.initialize(admin, token);
    client.set_merkle_root(admin, &root);

    let alice_allowed_with_proof = client.is_allowed_with_proof(alice, &alice_proof);
    let bob_allowed_with_proof = client.is_allowed_with_proof(bob, &bob_proof);
    let carol_allowed_with_proof = client.is_allowed_with_proof(carol, &carol_proof);

    let allowed_transfer = client.transfer(alice, bob, &amount);
    let blocked_transfer = client.transfer(alice, carol, &amount);

    MerkleOutcome {
        alice_allowed_with_proof,
        bob_allowed_with_proof,
        carol_allowed_with_proof,
        allowed_transfer,
        blocked_transfer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;

    #[test]
    fn proof_verification_accepts_members_and_rejects_outsiders() {
        let env = Env::default();
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);
        let carol = Address::generate(&env);

        let alice_leaf = leaf_hash(&env, &alice);
        let bob_leaf = leaf_hash(&env, &bob);
        let carol_leaf = leaf_hash(&env, &carol);

        let mut leaves = Vec::new(&env);
        leaves.push_back(alice_leaf.clone());
        leaves.push_back(bob_leaf.clone());

        let root = merkle_root(&env, &leaves);
        let alice_proof = merkle_proof(&env, &leaves, 0);
        let bob_proof = merkle_proof(&env, &leaves, 1);

        assert!(verify_proof(&env, &root, &alice_leaf, &alice_proof));
        assert!(verify_proof(&env, &root, &bob_leaf, &bob_proof));
        assert!(!verify_proof(&env, &root, &carol_leaf, &alice_proof));
    }

    #[test]
    fn merkle_root_is_deterministic() {
        let env = Env::default();
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);

        let mut leaves = Vec::new(&env);
        leaves.push_back(leaf_hash(&env, &alice));
        leaves.push_back(leaf_hash(&env, &bob));

        assert_eq!(merkle_root(&env, &leaves), merkle_root(&env, &leaves));
    }
}
