// Copyright (c) 2026 Stellar Compliance Kit contributors
// SPDX-License-Identifier: MIT
// See the LICENSE file in the repository root for the full license text.

//! Reference example: a minimal token contract that composes
//! `circuit-breaker` via cross-contract call. This crate is not meant to be
//! deployed as-is — it exists to show the calling pattern other issuers'
//! token contracts should follow: call `is_frozen()` on the breaker before
//! mutating any balances, and abort the transfer if the breaker is tripped.
//!
//! Note this deliberately does NOT depend on the `circuit-breaker` crate
//! directly: linking another contract's crate pulls its `#[contractimpl]`
//! wasm exports into this binary too and the two export sets collide at
//! link time. Instead, `BreakerClient` below is generated from a trait that
//! only describes the shape of the call — the standard pattern for calling
//! a contract you don't own the source of in the same build.
#![no_std]

use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, contracttype, Address, Env,
};

#[contractclient(name = "BreakerClient")]
pub trait CircuitBreakerInterface {
    fn is_frozen(env: Env) -> bool;
    fn is_scope_frozen(env: Env, scope: soroban_sdk::Symbol) -> bool;
}

#[contracttype]
#[derive(Clone)]
enum DataKey {
    Breaker,
    Balance(Address),
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    InsufficientBalance = 3,
    FrozenByBreaker = 4,
}

#[contract]
pub struct ExampleToken;

#[contractimpl]
impl ExampleToken {
    /// `breaker` is the address of a deployed `circuit-breaker` contract.
    pub fn initialize(env: Env, breaker: Address) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::Breaker) {
            return Err(Error::AlreadyInitialized);
        }
        env.storage().instance().set(&DataKey::Breaker, &breaker);
        Ok(())
    }

    /// Test/demo helper to fund an address with an initial balance.
    pub fn mint(env: Env, to: Address, amount: i128) {
        let balance = Self::balance(env.clone(), to.clone());
        env.storage().persistent().set(&DataKey::Balance(to), &(balance + amount));
    }

    pub fn balance(env: Env, address: Address) -> i128 {
        env.storage().persistent().get(&DataKey::Balance(address)).unwrap_or(0)
    }

    /// Transfer `amount` from `from` to `to`, gated by `circuit-breaker`.
    ///
    /// This is the pattern to copy when wiring an emergency stop into your
    /// own token contract:
    ///
    /// 1. Resolve the breaker's address from this contract's own storage
    ///    (set once at `initialize`) rather than hardcoding it, so the same
    ///    contract code can point at different breaker deployments.
    /// 2. Build a `BreakerClient` for that address. `BreakerClient` is
    ///    generated from the `CircuitBreakerInterface` trait above, not from
    ///    the `circuit-breaker` crate itself (see the module docs for why).
    /// 3. Call `is_frozen()` before touching any balances. While the breaker
    ///    is tripped, every transfer is rejected regardless of sender,
    ///    recipient, or amount.
    /// 4. Abort before mutating any balances if the breaker is frozen.
    pub fn transfer(env: Env, from: Address, to: Address, amount: i128) -> Result<(), Error> {
        from.require_auth();

        // Step 1: resolve the breaker's address from storage.
        let breaker_address: Address = env
            .storage()
            .instance()
            .get(&DataKey::Breaker)
            .ok_or(Error::NotInitialized)?;
        // Step 2: build a client for the deployed breaker contract.
        let breaker = BreakerClient::new(&env, &breaker_address);

        // Step 3: check the emergency stop before anything else.
        if breaker.is_frozen() {
            return Err(Error::FrozenByBreaker);
        }

        let from_balance = Self::balance(env.clone(), from.clone());
        if from_balance < amount {
            return Err(Error::InsufficientBalance);
        }
        let to_balance = Self::balance(env.clone(), to.clone());

        env.storage().persistent().set(&DataKey::Balance(from.clone()), &(from_balance - amount));
        env.storage().persistent().set(&DataKey::Balance(to.clone()), &(to_balance + amount));
        Ok(())
    }

    /// Transfer `amount` from `from` to `to`, gated by a *scoped* freeze.
    ///
    /// Unlike `transfer`, which is blocked whenever the breaker's global
    /// emergency stop is tripped, this operation only consults the breaker's
    /// `is_scope_frozen` check for the `scope` symbol (for example `Symbol::new(&env, "transfer")`).
    /// A scoped freeze therefore blocks only the operation it names while
    /// leaving every other operation — including the plain `transfer` above —
    /// unaffected.
    pub fn scoped_transfer(
        env: Env,
        scope: soroban_sdk::Symbol,
        from: Address,
        to: Address,
        amount: i128,
    ) -> Result<(), Error> {
        from.require_auth();

        let breaker_address: Address = env
            .storage()
            .instance()
            .get(&DataKey::Breaker)
            .ok_or(Error::NotInitialized)?;
        let breaker = BreakerClient::new(&env, &breaker_address);

        // Only the named scope is checked here; a global freeze does not
        // apply to this path, and a scoped freeze does not apply to `transfer`.
        if breaker.is_scope_frozen(&scope) {
            return Err(Error::FrozenByBreaker);
        }

        let from_balance = Self::balance(env.clone(), from.clone());
        if from_balance < amount {
            return Err(Error::InsufficientBalance);
        }
        let to_balance = Self::balance(env.clone(), to.clone());

        env.storage().persistent().set(&DataKey::Balance(from.clone()), &(from_balance - amount));
        env.storage().persistent().set(&DataKey::Balance(to.clone()), &(to_balance + amount));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{testutils::Address as _, Symbol};

    /// Minimal in-test breaker that supports both a global freeze and a
    /// per-scope freeze, so the example's client calls can be exercised
    /// without linking the real `circuit-breaker` crate.
    #[contract]
    pub struct MockBreaker;

    #[contractimpl]
    impl MockBreaker {
        pub fn is_frozen(env: Env) -> bool {
            env.storage().instance().get(&Symbol::new(&env, "global")).unwrap_or(false)
        }

        pub fn is_scope_frozen(env: Env, scope: Symbol) -> bool {
            env.storage().instance().get(&scope).unwrap_or(false)
        }

        pub fn freeze_scope(env: Env, scope: Symbol) {
            env.storage().instance().set(&scope, &true);
        }
    }

    #[test]
    fn scoped_freeze_blocks_only_named_operation() {
        let env = Env::default();
        env.mock_all_auths();

        let breaker_id = env.register(MockBreaker, ());
        let token_id = env.register(ExampleToken, ());
        let token = ExampleTokenClient::new(&env, &token_id);
        let breaker = MockBreakerClient::new(&env, &breaker_id);

        token.initialize(&breaker_id);

        let alice = Address::generate(&env);
        let bob = Address::generate(&env);
        token.mint(&alice, &100);

        let scope = Symbol::new(&env, "scoped_transfer");
        breaker.freeze_scope(&scope);

        // The scoped operation is blocked.
        assert_eq!(
            token.try_scoped_transfer(&scope, &alice, &bob, &10),
            Err(Ok(Error::FrozenByBreaker))
        );
        assert_eq!(token.balance(&alice), 100);
        assert_eq!(token.balance(&bob), 0);

        // Other operations remain allowed.
        token.transfer(&alice, &bob, &10);
        assert_eq!(token.balance(&alice), 90);
        assert_eq!(token.balance(&bob), 10);
    }
}
