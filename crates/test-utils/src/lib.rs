#![cfg(not(target_family = "wasm"))]

//! Shared test utilities for Soroban contracts.
//!
//! This crate is dev-only and provides common setup helpers used across the
//! contract test suites: environment creation, admin registration, a mock
//! token contract double, and a generic deploy-and-initialize helper.

use soroban_sdk::testutils::Address as _;
use soroban_sdk::{Address, Env};

/// Create a fresh test [`Env`] with all authorization checks mocked out.
///
/// This is the standard entry point for contract tests. It returns an `Env`
/// with `mock_all_auths()` enabled so that tests do not need to manually
/// authorize every invocation.
pub fn setup_env() -> Env {
    let env = Env::default();
    env.mock_all_auths();
    env
}

/// Register and return a new admin [`Address`] for the given environment.
///
/// The address is generated deterministically by the test environment and is
/// intended to be used as the admin/owner of a contract under test.
pub fn register_admin(env: &Env) -> Address {
    Address::generate(env)
}

/// A lightweight mock token contract double.
///
/// Tracks balances in memory so tests can exercise token flows without
/// deploying a full token contract. Supports minting, balance queries, and
/// transfers.
#[derive(Clone)]
pub struct MockToken {
    env: Env,
    balances: soroban_sdk::Map<Address, i128>,
}

impl MockToken {
    /// Create a new mock token bound to the given environment.
    pub fn new(env: &Env) -> Self {
        Self {
            env: env.clone(),
            balances: soroban_sdk::Map::new(env),
        }
    }

    /// Mint `amount` tokens to `to`, returning the new balance.
    pub fn mint(&mut self, to: &Address, amount: i128) -> i128 {
        let current = self.balance(to);
        let updated = current + amount;
        self.balances.set(to.clone(), updated);
        updated
    }

    /// Return the current balance of `owner`.
    pub fn balance(&self, owner: &Address) -> i128 {
        self.balances.get(owner.clone()).unwrap_or(0)
    }

    /// Transfer `amount` tokens from `from` to `to`.
    ///
    /// Panics if `from` has insufficient balance.
    pub fn transfer(&mut self, from: &Address, to: &Address, amount: i128) {
        let from_balance = self.balance(from);
        assert!(
            from_balance >= amount,
            "insufficient balance for transfer"
        );
        self.balances.set(from.clone(), from_balance - amount);
        let to_balance = self.balance(to);
        self.balances.set(to.clone(), to_balance + amount);
    }

    /// Return the environment this mock token is bound to.
    pub fn env(&self) -> &Env {
        &self.env
    }
}

/// Create a new [`MockToken`] bound to the given environment.
pub fn mock_token(env: &Env) -> MockToken {
    MockToken::new(env)
}

/// Deploy a contract and initialize it with a freshly registered admin.
///
/// `deploy` is a closure that deploys the contract and returns its client.
/// The client must expose an `initialize(&Address)` method. The admin address
/// is generated via [`register_admin`] and returned alongside the client.
///
/// # Example
///
/// ```ignore
/// let env = setup_env();
/// let (client, admin) = deploy_and_initialize(&env, |e| MyContractClient::new(e, &id));
/// ```
pub fn deploy_and_initialize<C, F>(env: &Env, deploy: F) -> (C, Address)
where
    F: FnOnce(&Env) -> C,
    C: Initialize,
{
    let admin = register_admin(env);
    let client = deploy(env);
    client.initialize(&admin);
    (client, admin)
}

/// Trait implemented by contract clients that expose an `initialize(&admin)`
/// entry point.
pub trait Initialize {
    /// Initialize the contract with the given admin address.
    fn initialize(&self, admin: &Address);
}