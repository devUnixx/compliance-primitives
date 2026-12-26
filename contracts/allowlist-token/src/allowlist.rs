#![allow(dead_code)]

use soroban_sdk::{contracttype, panic_with_error, Address, Env, Vec};

use crate::{
    AllowlistEntry, AllowlistError, DataKey, DelegatedAllowlistEntry, ProvenanceRecord,
};

/// Maximum number of addresses that can be added in a single batch call.
pub(crate) const MAX_BATCH_SIZE: u32 = 100;

/// Event emitted when an address is added to the allowlist.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AllowlistAdded {
    pub address: Address,
    pub added_by: Address,
    pub timestamp: u64,
}

/// Event emitted when an address is removed from the allowlist.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AllowlistRemoved {
    pub address: Address,
    pub removed_by: Address,
    pub timestamp: u64,
}

/// Event emitted when an address is added to the allowlist via delegation.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DelegatedAllowlistAdded {
    pub address: Address,
    pub delegate: Address,
    pub delegator: Address,
    pub timestamp: u64,
}

/// Returns the current allowlist count.
pub(crate) fn get_allowlist_count(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::AllowlistCount)
        .unwrap_or(0)
}

/// Sets the allowlist count.
fn set_allowlist_count(env: &Env, count: u32) {
    env.storage().instance().set(&DataKey::AllowlistCount, &count);
}

/// Increments the allowlist count.
fn increment_allowlist_count(env: &Env) {
    let count = get_allowlist_count(env);
    set_allowlist_count(env, count.saturating_add(1));
}

/// Decrements the allowlist count.
fn decrement_allowlist_count(env: &Env) {
    let count = get_allowlist_count(env);
    set_allowlist_count(env, count.saturating_sub(1));
}

/// Records provenance information for an allowlist entry.
fn record_provenance(
    env: &Env,
    address: &Address,
    added_by: &Address,
    timestamp: u64,
) {
    let record = ProvenanceRecord {
        address: address.clone(),
        added_by: added_by.clone(),
        timestamp,
    };
    env.storage()
        .persistent()
        .set(&DataKey::Provenance(address.clone()), &record);
}

/// Returns the provenance record for an address, if any.
pub(crate) fn get_provenance(env: &Env, address: &Address) -> Option<ProvenanceRecord> {
    env.storage()
        .persistent()
        .get(&DataKey::Provenance(address.clone()))
}

/// Adds a single address to the allowlist.
pub(crate) fn add_to_allowlist(env: &Env, address: Address, added_by: Address) {
    if is_allowed(env, &address) {
        panic_with_error!(env, AllowlistError::AlreadyAllowed);
    }

    let timestamp = env.ledger().timestamp();
    let entry = AllowlistEntry {
        address: address.clone(),
        added_at: timestamp,
        added_by: added_by.clone(),
    };

    env.storage()
        .persistent()
        .set(&DataKey::Allowlist(address.clone()), &entry);
    increment_allowlist_count(env);
    record_provenance(env, &address, &added_by, timestamp);

    env.events().publish(
        (soroban_sdk::symbol_short!("al_add"), address.clone()),
        AllowlistAdded {
            address,
            added_by,
            timestamp,
        },
    );
}

/// Adds an address to the allowlist on behalf of a delegator.
pub(crate) fn add_to_allowlist_delegated(
    env: &Env,
    address: Address,
    delegate: Address,
    delegator: Address,
) {
    if is_allowed(env, &address) {
        panic_with_error!(env, AllowlistError::AlreadyAllowed);
    }

    let timestamp = env.ledger().timestamp();
    let entry = DelegatedAllowlistEntry {
        address: address.clone(),
        delegate: delegate.clone(),
        delegator: delegator.clone(),
        added_at: timestamp,
    };

    env.storage()
        .persistent()
        .set(&DataKey::DelegatedAllowlist(address.clone()), &entry);
    increment_allowlist_count(env);
    record_provenance(env, &address, &delegate, timestamp);

    env.events().publish(
        (soroban_sdk::symbol_short!("al_del"), address.clone()),
        DelegatedAllowlistAdded {
            address,
            delegate,
            delegator,
            timestamp,
        },
    );
}

/// Adds multiple addresses to the allowlist in a single call.
pub(crate) fn add_multiple_to_allowlist(
    env: &Env,
    addresses: Vec<Address>,
    added_by: Address,
) {
    let len = addresses.len();
    if len > MAX_BATCH_SIZE {
        panic_with_error!(env, AllowlistError::BatchTooLarge);
    }

    for address in addresses.iter() {
        add_to_allowlist(env, address, added_by.clone());
    }
}

/// Removes an address from the allowlist.
pub(crate) fn remove_from_allowlist(env: &Env, address: Address, removed_by: Address) {
    if !is_allowed(env, &address) {
        panic_with_error!(env, AllowlistError::NotAllowed);
    }

    env.storage()
        .persistent()
        .remove(&DataKey::Allowlist(address.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::DelegatedAllowlist(address.clone()));
    decrement_allowlist_count(env);

    let timestamp = env.ledger().timestamp();
    env.events().publish(
        (soroban_sdk::symbol_short!("al_rem"), address.clone()),
        AllowlistRemoved {
            address,
            removed_by,
            timestamp,
        },
    );
}

/// Returns true if the address is on the allowlist.
pub(crate) fn is_allowed(env: &Env, address: &Address) -> bool {
    env.storage()
        .persistent()
        .has(&DataKey::Allowlist(address.clone()))
        || env
            .storage()
            .persistent()
            .has(&DataKey::DelegatedAllowlist(address.clone()))
}

/// Returns a vector of booleans indicating allowlist membership for each address.
pub(crate) fn is_allowed_batch(env: &Env, addresses: Vec<Address>) -> Vec<bool> {
    let mut results = Vec::new(env);
    for address in addresses.iter() {
        results.push_back(is_allowed(env, &address));
    }
    results
}

/// Returns the allowlist entry for an address, if any.
pub(crate) fn get_allowlist_entry(env: &Env, address: &Address) -> Option<AllowlistEntry> {
    env.storage()
        .persistent()
        .get(&DataKey::Allowlist(address.clone()))
}

/// Returns the delegated allowlist entry for an address, if any.
pub(crate) fn get_delegated_allowlist_entry(
    env: &Env,
    address: &Address,
) -> Option<DelegatedAllowlistEntry> {
    env.storage()
        .persistent()
        .get(&DataKey::DelegatedAllowlist(address.clone()))
}