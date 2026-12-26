use soroban_sdk::{contractevent, Address, BytesN, Env, Vec};

use crate::{AllowlistToken, DataKey, Error};

/// Maximum length of a Merkle proof accepted by the contract.
pub(crate) const MAX_MERKLE_PROOF_LEN: u32 = 32;

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllowlistRootSet {
    #[topic]
    pub root: BytesN<32>,
}

/// Hash a leaf value together with its address.
pub(crate) fn hash_leaf(env: &Env, address: &Address, amount: i128) -> BytesN<32> {
    let mut data = soroban_sdk::Bytes::new(env);
    data.append(&address.to_xdr(env));
    data.append(&amount.to_xdr(env));
    env.crypto().sha256(&data).into()
}

/// Hash two child nodes together, sorting them so the tree is order-independent.
pub(crate) fn hash_node(env: &Env, left: &BytesN<32>, right: &BytesN<32>) -> BytesN<32> {
    let mut data = soroban_sdk::Bytes::new(env);
    if left <= right {
        data.append(&left.to_xdr(env));
        data.append(&right.to_xdr(env));
    } else {
        data.append(&right.to_xdr(env));
        data.append(&left.to_xdr(env));
    }
    env.crypto().sha256(&data).into()
}

/// Verify that `leaf` is included in the tree with the given `root` using `proof`.
pub(crate) fn verify_proof(
    env: &Env,
    root: &BytesN<32>,
    leaf: &BytesN<32>,
    proof: &Vec<BytesN<32>>,
) -> bool {
    if proof.len() > MAX_MERKLE_PROOF_LEN {
        return false;
    }
    let mut computed = leaf.clone();
    for sibling in proof.iter() {
        computed = hash_node(env, &computed, &sibling);
    }
    &computed == root
}

/// Set the Merkle allowlist root. Only the admin may call this.
pub(crate) fn set_allowlist_root(env: &Env, admin: &Address, root: BytesN<32>) {
    admin.require_auth();
    let stored_admin: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .expect("admin not set");
    if &stored_admin != admin {
        panic!("not admin");
    }
    env.storage().instance().set(&DataKey::AllowlistRoot, &root);
    AllowlistRootSet { root }.publish(env);
}

/// Get the current Merkle allowlist root, if set.
pub(crate) fn get_allowlist_root(env: &Env) -> Option<BytesN<32>> {
    env.storage().instance().get(&DataKey::AllowlistRoot)
}

/// Check whether `address` is allowed to receive `amount` using a Merkle proof.
pub(crate) fn is_allowed_with_proof(
    env: &Env,
    address: &Address,
    amount: i128,
    proof: &Vec<BytesN<32>>,
) -> bool {
    let root: BytesN<32> = match env.storage().instance().get(&DataKey::AllowlistRoot) {
        Some(r) => r,
        None => return false,
    };
    let leaf = hash_leaf(env, address, amount);
    verify_proof(env, &root, &leaf, proof)
}

/// Transfer tokens to `to` if `to` is allowed via the provided Merkle proof.
pub(crate) fn transfer_with_proof(
    env: &Env,
    from: &Address,
    to: &Address,
    amount: i128,
    proof: &Vec<BytesN<32>>,
) -> Result<(), Error> {
    from.require_auth();
    if !is_allowed_with_proof(env, to, amount, proof) {
        return Err(Error::NotAllowed);
    }
    crate::transfer_internal(env, from, to, amount)
}

/// Re-export the contract client methods for the Merkle allowlist functionality.
impl AllowlistToken {
    pub fn set_allowlist_root(env: Env, admin: Address, root: BytesN<32>) {
        set_allowlist_root(&env, &admin, root);
    }

    pub fn get_allowlist_root(env: Env) -> Option<BytesN<32>> {
        get_allowlist_root(&env)
    }

    pub fn is_allowed_with_proof(
        env: Env,
        address: Address,
        amount: i128,
        proof: Vec<BytesN<32>>,
    ) -> bool {
        is_allowed_with_proof(&env, &address, amount, &proof)
    }

    pub fn transfer_with_proof(
        env: Env,
        from: Address,
        to: Address,
        amount: i128,
        proof: Vec<BytesN<32>>,
    ) -> Result<(), Error> {
        transfer_with_proof(&env, &from, &to, amount, &proof)
    }
}