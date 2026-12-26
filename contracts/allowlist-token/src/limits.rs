//! Balance-limit logic for the allowlist token contract.
//!
//! This module contains the global and per-address balance limits, holder
//! counting, and the limit checks used during transfers. All items are
//! `pub(crate)` and re-exported from `lib.rs` so that the public contract
//! surface is unchanged.

use soroban_sdk::{contracttype, Address, Env};

use crate::storage::{
    bump_instance, bump_persistent, get_instance_data, get_persistent_data, set_instance_data,
    set_persistent_data,
};

/// Storage keys used by the balance-limit logic.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LimitDataKey {
    /// Maximum balance allowed for any single address (0 = unlimited).
    GlobalMaxBalance,
    /// Maximum balance allowed for a specific address.
    AddressMaxBalance(Address),
    /// Current number of addresses holding a non-zero balance.
    HolderCount,
    /// Maximum number of holders allowed (0 = unlimited).
    MaxHolders,
}

/// Events emitted by the balance-limit logic.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LimitEvent {
    /// Emitted when the global max balance is updated.
    GlobalMaxBalanceSet { max_balance: i128 },
    /// Emitted when a per-address max balance is updated.
    AddressMaxBalanceSet { address: Address, max_balance: i128 },
    /// Emitted when the max holder count is updated.
    MaxHoldersSet { max_holders: u32 },
    /// Emitted when the holder count changes.
    HolderCountChanged { holder_count: u32 },
}

/// Returns the global maximum balance (0 means unlimited).
pub(crate) fn get_global_max_balance(env: &Env) -> i128 {
    get_instance_data(env, &LimitDataKey::GlobalMaxBalance).unwrap_or(0)
}

/// Sets the global maximum balance. `0` disables the limit.
pub(crate) fn set_global_max_balance(env: &Env, max_balance: i128) {
    set_instance_data(env, &LimitDataKey::GlobalMaxBalance, &max_balance);
    bump_instance(env);
    env.events()
        .publish((LimitEvent::GlobalMaxBalanceSet,), max_balance);
}

/// Returns the per-address maximum balance, if one is configured.
pub(crate) fn get_address_max_balance(env: &Env, address: &Address) -> Option<i128> {
    get_persistent_data(env, &LimitDataKey::AddressMaxBalance(address.clone()))
}

/// Sets the per-address maximum balance. `0` disables the limit for the address.
pub(crate) fn set_address_max_balance(env: &Env, address: &Address, max_balance: i128) {
    set_persistent_data(
        env,
        &LimitDataKey::AddressMaxBalance(address.clone()),
        &max_balance,
    );
    bump_persistent(env, &LimitDataKey::AddressMaxBalance(address.clone()));
    env.events().publish(
        (LimitEvent::AddressMaxBalanceSet, address.clone()),
        max_balance,
    );
}

/// Returns the current number of holders.
pub(crate) fn get_holder_count(env: &Env) -> u32 {
    get_instance_data(env, &LimitDataKey::HolderCount).unwrap_or(0)
}

/// Returns the maximum number of holders (0 means unlimited).
pub(crate) fn get_max_holders(env: &Env) -> u32 {
    get_instance_data(env, &LimitDataKey::MaxHolders).unwrap_or(0)
}

/// Sets the maximum number of holders. `0` disables the limit.
pub(crate) fn set_max_holders(env: &Env, max_holders: u32) {
    set_instance_data(env, &LimitDataKey::MaxHolders, &max_holders);
    bump_instance(env);
    env.events()
        .publish((LimitEvent::MaxHoldersSet,), max_holders);
}

/// Updates the holder count when an address transitions between zero and
/// non-zero balance. Returns the new holder count.
pub(crate) fn update_holder_count(env: &Env, was_zero: bool, is_zero: bool) -> u32 {
    let mut count = get_holder_count(env);
    if was_zero && !is_zero {
        count = count.saturating_add(1);
    } else if !was_zero && is_zero {
        count = count.saturating_sub(1);
    } else {
        return count;
    }
    set_instance_data(env, &LimitDataKey::HolderCount, &count);
    bump_instance(env);
    env.events()
        .publish((LimitEvent::HolderCountChanged,), count);
    count
}

/// Checks that adding `amount` to `address`'s balance (currently `current`)
/// does not violate the global or per-address balance limits.
///
/// Panics with a descriptive message if a limit would be exceeded.
pub(crate) fn check_balance_limits(env: &Env, address: &Address, current: i128, amount: i128) {
    let new_balance = current.saturating_add(amount);

    let global_max = get_global_max_balance(env);
    if global_max > 0 && new_balance > global_max {
        panic!("balance exceeds global max balance");
    }

    if let Some(address_max) = get_address_max_balance(env, address) {
        if address_max > 0 && new_balance > address_max {
            panic!("balance exceeds address max balance");
        }
    }
}

/// Checks that a new holder can be added without exceeding the max-holder
/// limit. Should be called when an address transitions from zero to non-zero.
pub(crate) fn check_holder_limit(env: &Env) {
    let max_holders = get_max_holders(env);
    if max_holders > 0 {
        let holder_count = get_holder_count(env);
        if holder_count >= max_holders {
            panic!("max holders exceeded");
        }
    }
}