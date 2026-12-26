//! `circuit-breaker` is a `#![no_std]` Soroban contract that holds a single,
//! deployment-wide **emergency freeze flag**. Consumer contracts read the
//! flag with `is_frozen()` and refuse to proceed while it is set.
//!
//! ## Purpose
//!
//! During an incident (an exploited bug, a sanctions designation that needs
//! immediate effect, a compromised issuer key) an operator needs to stop
//! compliance-gated activity everywhere at once. Pausing each primitive
//! separately is slow and error-prone, so this contract provides one switch:
//! `freeze` once, and every consumer that checks the flag fails closed.
//! Unlike the per-contract `pausable` mechanism, the freeze is global to the
//! deployment, not scoped to one contract.
//!
//! ## Who calls it
//!
//! - **The admin** calls `initialize` once and manages guardians. The admin or
//!   any guardian can `freeze`; only the admin can `unfreeze`. In production
//!   the admin should be a `multisig-admin` contract address rather than a
//!   single key (see `docs/emergency-freeze-design.md`).
//! - **Admin transfer** is two-step: the current admin calls `propose_admin`,
//!   and the proposed address calls `accept_admin`. The current admin keeps
//!   control until the transfer is accepted, which avoids a mistyped address
//!   locking the contract.
//! - **Config pause**: the admin can `pause` guardian and admin-transfer calls
//!   during incident triage. This never affects freezing or `is_frozen()`.
//! - **Consumer contracts** (token and transfer contracts, policy evaluators)
//!   call `is_frozen()` before running their own checks. The call is
//!   permissionless and requires no auth.
//! - **Off-chain tooling and monitors** read `is_frozen()`, `freeze_history()`
//!   and `metadata()`, and follow the `Frozen` / `Unfrozen` events to alert on
//!   state changes.
//!
//! ## How it composes with the other contracts
//!
//! | Contract | Relationship to `circuit-breaker` |
//! |---|---|
//! | `policy-engine` | Optional. Configured with `set_circuit_breaker`; when the flag is set, `evaluate` denies without running any check. |
//! | `denylist-gate`, `allowlist-token`, `jurisdiction-flag` | Not wired to it directly. A token or wrapper that uses these primitives should call `is_frozen()` first, so the freeze stops transfers before any per-primitive check runs. |
//! | `multisig-admin` | Recommended value for the `admin` address, so freezing and unfreezing require M-of-N approval. |
//! | `pausable` | Complementary. Local, per-contract pause for routine maintenance; this contract is the incident-wide stop. |
//! | `audit-log` | Complementary. Integrators that need a contract-readable trail of freeze events record them there; this contract only emits events. |
//!
//! ## Limits
//!
//! `is_frozen()` is advisory. This contract cannot force a consumer to check
//! it, so a consumer that omits the check gets no protection. Freezing also
//! does not modify any state in the other contracts: existing balances,
//! allowlist entries, and denylist entries are left as they are.
//!
//! See `SPEC.md` (section 5) for the full security assumptions and
//! `EVENTS.md` for the event schema.
//!
//! ## Storage and TTL policy
//!
//! All state (admin, pending admin, guardians, freeze history and the frozen
//! flag) lives in **instance** storage, which shares a single TTL with the
//! contract instance itself. Every write path (`initialize`, `freeze`,
//! `unfreeze`, `propose_admin`,
//! `accept_admin`) finishes by extending that TTL: whenever the remaining TTL
//! has dropped below [`INSTANCE_TTL_THRESHOLD`] (~7 days) it is bumped back up
//! to [`INSTANCE_TTL_EXTEND_TO`] (~90 days). This keeps the breaker from being
//! archived by Soroban state expiration — an archived breaker would make
//! `is_frozen` read as its default and leave the freeze unenforceable until a
//! manual restore.
#![no_std]

//! ## Upgradeability
//!
//! Upgrades are timelocked, matching `denylist-gate` and `allowlist-token`.
//! The admin calls `propose_upgrade(admin, new_wasm, delay_ledgers)` with a
//! delay of at least [`MIN_UPGRADE_DELAY_LEDGERS`], then `commit_upgrade` once
//! the delay has elapsed. `cancel_upgrade` drops the proposal, and
//! `get_pending_upgrade` exposes it for review. There is no single-step
//! upgrade, so the review window cannot be bypassed. Storage is untouched by
//! the WASM swap, so the freeze state survives it.
//!
//! If a new version changes the storage layout, ship a migration entrypoint
//! alongside it and call it after `commit_upgrade`. See `STORAGE_VERSIONING.md`.

use soroban_sdk::{
    contract, contractclient, contracterror, contractevent, contractimpl, contractmeta,
    contracttype, Address, BytesN, Env, String, Symbol, Vec,
};

contractmeta!(key = "version", val = env!("CARGO_PKG_VERSION"));
contractmeta!(key = "source", val = env!("CARGO_PKG_REPOSITORY"));

/// Extend the contract's instance storage when its remaining TTL drops below
/// this many ledgers (~7 days at ~5s/ledger).
pub const INSTANCE_TTL_THRESHOLD: u32 = ttl_policy::TTL_THRESHOLD;

/// Target remaining TTL, in ledgers, after an extension (~90 days at
/// ~5s/ledger).
pub const INSTANCE_TTL_EXTEND_TO: u32 = ttl_policy::TTL_EXTEND_TO;

/// Maximum number of guardians that may be configured. Bounds the cost of
/// `remove_guardian` and `is_guardian`, which iterate the guardian list.
pub const MAX_GUARDIANS: u32 = 10;

/// Minimum upgrade review window, approximately one day at five seconds per ledger.
pub const MIN_UPGRADE_DELAY_LEDGERS: u32 = 17_280;

/// Maximum number of freeze incidents retained in instance storage.
pub const MAX_FREEZE_HISTORY: u32 = 10;

#[contracttype]
#[derive(Clone)]
enum DataKey {
    Admin,
    Frozen,
    FrozenSince,
    PendingAdmin,
    Guardians,
    AuditLog,
    FreezeHistory,
    /// Ledger sequence until which a timed freeze (`freeze_for`) is active.
    FrozenUntil,
    /// Per-operation freeze flag set by `freeze_scope`.
    FrozenScope(Symbol),
    /// Index of the scopes with a `FrozenScope` flag, in freeze order.
    FrozenScopes,
    /// Upgrade proposal awaiting its timelock.
    PendingUpgrade,
}

/// Delayed upgrade proposal state.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeState {
    pub new_wasm: BytesN<32>,
    /// First ledger sequence at which the upgrade can be committed.
    pub activated_at: u64,
}

/// One freeze incident. `until` is `None` while the breaker remains frozen
/// and is filled with the unfreeze timestamp when the incident ends.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FreezeRecord {
    pub by: Address,
    pub at: u64,
    pub until: Option<u64>,
    pub reason: Option<String>,
}

/// Version + admin metadata about this contract instance, for tooling that
/// introspects deployed contracts.
#[contracttype]
#[derive(Clone)]
pub struct Metadata {
    pub version: String,
    pub admin: Address,
}

#[contractevent]
pub struct Frozen {
    #[topic]
    pub caller: Address,
}

/// Emitted when a timed freeze is set via `freeze_for`. `until_ledger` is the
/// first ledger sequence at which the freeze is no longer in effect.
#[contractevent]
pub struct TimedFrozen {
    #[topic]
    pub caller: Address,
    pub until_ledger: u32,
}

/// Emitted when a single operation scope is frozen via `freeze_scope`.
#[contractevent]
pub struct ScopeFrozen {
    #[topic]
    pub caller: Address,
    #[topic]
    pub scope: Symbol,
}

/// Emitted when a single operation scope is unfrozen via `unfreeze_scope`.
#[contractevent]
pub struct ScopeUnfrozen {
    #[topic]
    pub admin: Address,
    #[topic]
    pub scope: Symbol,
}

#[contractevent]
pub struct Unfrozen {
    #[topic]
    pub admin: Address,
}

/// Emitted when a new admin is proposed via `propose_admin`.
/// The current admin is in the topic, the proposed new admin in `data`.
#[contractevent]
pub struct AdminProposed {
    #[topic]
    pub current: Address,
    #[topic]
    pub proposed: Address,
}

#[contractevent]
pub struct AdminProposalCancelled {
    #[topic]
    pub current: Address,
}

/// Emitted when a proposed admin accepts the transfer via `accept_admin`.
/// The new (now current) admin is in the topic; the previous admin is in
/// `data` so monitoring can trace the full rotation.
#[contractevent]
pub struct AdminTransferred {
    #[topic]
    pub new_admin: Address,
    pub old_admin: Address,
}

#[contractclient(name = "AuditLogClient")]
pub trait AuditLogInterface {
    fn record(env: Env, source: Address, kind: Symbol, subject: Address, detail: String);
}

/// Emitted when `guardian` is added to the freeze-only set via `add_guardian`.
#[contractevent]
pub struct GuardianAdded {
    #[topic]
    pub admin: Address,
    pub guardian: Address,
}

/// Emitted when `guardian` is removed from the freeze-only set via `remove_guardian`.
#[contractevent]
pub struct GuardianRemoved {
    #[topic]
    pub admin: Address,
    pub guardian: Address,
}

/// Emitted when an upgrade is proposed via `propose_upgrade`.
#[contractevent]
pub struct UpgradeProposed {
    #[topic]
    pub admin: Address,
    pub new_wasm: BytesN<32>,
    pub activated_at: u64,
}

/// Emitted when a pending upgrade is dropped via `cancel_upgrade`.
#[contractevent]
pub struct UpgradeCancelled {
    #[topic]
    pub admin: Address,
}

/// Emitted when a pending upgrade is installed via `commit_upgrade`.
#[contractevent]
pub struct UpgradeCommitted {
    #[topic]
    pub admin: Address,
    pub new_wasm: BytesN<32>,
}

/// Emitted when config writes are paused via `pause`.
#[contractevent]
pub struct Paused {
    #[topic]
    pub admin: Address,
}

/// Emitted when config writes are resumed via `unpause`.
#[contractevent]
pub struct Unpaused {
    #[topic]
    pub admin: Address,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    NotAuthorized = 3,
    NoPendingAdmin = 4,
    PendingAdminMismatch = 5,
    TooManyGuardians = 6,
    /// `freeze_for` was called with a duration of zero ledgers.
    ZeroDuration = 8,
    /// No upgrade is pending, or its timelock has not elapsed.
    UpgradeNotReady = 9,
    /// The proposed delay is below `MIN_UPGRADE_DELAY_LEDGERS`.
    UpgradeDelayTooShort = 10,
}

#[contract]
pub struct CircuitBreaker;

#[contractimpl]
impl CircuitBreaker {
    pub fn initialize(env: Env, admin: Address) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage().instance().set(&DataKey::Frozen, &false);
        Self::extend_instance_ttl(&env);
        Ok(())
    }

    /// Freeze the breaker. Callable by the admin or any configured guardian.
    /// A reason is optional and is retained in the bounded incident history.
    pub fn freeze(env: Env, caller: Address, reason: Option<String>) -> Result<(), Error> {
        Self::require_admin_or_guardian(&env, &caller)?;
        let currently_frozen: bool = env.storage().instance().get(&DataKey::Frozen).unwrap_or(false);
        if currently_frozen {
            return Ok(());
        }
        env.storage().instance().set(&DataKey::Frozen, &true);
        env.storage().instance().set(&DataKey::FrozenSince, &env.ledger().sequence());
        Self::record_freeze(&env, caller.clone(), reason);
        Self::extend_instance_ttl(&env);
        Frozen { caller: caller.clone() }.publish(&env);
        Self::record_audit(&env, Symbol::new(&env, "freeze"), &caller, "circuit breaker frozen");
        Ok(())
    }

    /// Freeze the breaker for `ledgers` ledgers. Callable by the admin or any
    /// guardian. The freeze lifts automatically once the current ledger
    /// sequence reaches `current + ledgers`, unless extended by another
    /// `freeze_for` call or made permanent with `freeze`. A later
    /// `freeze_for` never shortens an existing timed freeze. Fails with
    /// `Error::ZeroDuration` if `ledgers` is zero.
    pub fn freeze_for(env: Env, caller: Address, ledgers: u32) -> Result<u32, Error> {
        Self::require_admin_or_guardian(&env, &caller)?;
        if ledgers == 0 {
            return Err(Error::ZeroDuration);
        }
        let requested = env.ledger().sequence().saturating_add(ledgers);
        let existing: u32 = env
            .storage()
            .instance()
            .get(&DataKey::FrozenUntil)
            .unwrap_or(0);
        let until_ledger = requested.max(existing);
        env.storage()
            .instance()
            .set(&DataKey::FrozenUntil, &until_ledger);
        Self::extend_instance_ttl(&env);
        TimedFrozen {
            caller: caller.clone(),
            until_ledger,
        }
        .publish(&env);
        Ok(until_ledger)
    }

    /// Freeze a single operation `scope` (e.g. `mint`, `transfer`). Callable
    /// by the admin or any guardian. Consumers check it with
    /// `is_frozen_scope`; the global freeze still overrides every scope.
    pub fn freeze_scope(env: Env, caller: Address, scope: Symbol) -> Result<(), Error> {
        Self::require_admin_or_guardian(&env, &caller)?;
        env.storage()
            .instance()
            .set(&DataKey::FrozenScope(scope.clone()), &true);
        let mut scopes = Self::frozen_scopes(&env);
        if !scopes.contains(&scope) {
            scopes.push_back(scope.clone());
            env.storage().instance().set(&DataKey::FrozenScopes, &scopes);
        }
        Self::extend_instance_ttl(&env);
        ScopeFrozen { caller, scope }.publish(&env);
        Ok(())
    }

    /// Unfreeze a single operation `scope`. Admin-only, mirroring `unfreeze`.
    /// Unfreezing a scope that is not frozen is a no-op.
    pub fn unfreeze_scope(env: Env, admin: Address, scope: Symbol) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let key = DataKey::FrozenScope(scope.clone());
        if !env.storage().instance().has(&key) {
            return Ok(());
        }
        env.storage().instance().remove(&key);
        let mut scopes = Self::frozen_scopes(&env);
        if let Some(index) = scopes.first_index_of(&scope) {
            scopes.remove(index);
            env.storage().instance().set(&DataKey::FrozenScopes, &scopes);
        }
        Self::extend_instance_ttl(&env);
        ScopeUnfrozen { admin, scope }.publish(&env);
        Ok(())
    }

    /// Returns `Ok(true)` if `scope` is frozen, either directly via
    /// `freeze_scope` or because the global freeze (permanent or timed) is
    /// active. Returns `Err(Error::NotInitialized)` before `initialize`.
    #[must_use]
    pub fn is_frozen_scope(env: Env, scope: Symbol) -> Result<bool, Error> {
        if Self::is_frozen(env.clone())? {
            return Ok(true);
        }
        Ok(env
            .storage()
            .instance()
            .get(&DataKey::FrozenScope(scope))
            .unwrap_or(false))
    }

    /// Returns every scope frozen via `freeze_scope`, in the order they were
    /// frozen. A global freeze covers all scopes but is not reflected here;
    /// check `is_frozen` for that.
    #[must_use]
    pub fn list_frozen_scopes(env: Env) -> Vec<Symbol> {
        Self::frozen_scopes(&env)
    }

    /// Unfreeze is admin-only: resuming flows is deliberately harder than
    /// halting them, so a guardian cannot reopen a frozen system.
    pub fn unfreeze(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        // Idempotency: if already unfrozen, skip the write and event so that
        // duplicate calls from retrying scripts don't produce spurious events.
        let currently_frozen: bool = env.storage().instance().get(&DataKey::Frozen).unwrap_or(false);
        if !currently_frozen && !Self::timed_freeze_active(&env) {
            return Ok(());
        }
        env.storage().instance().set(&DataKey::Frozen, &false);
        env.storage().instance().remove(&DataKey::FrozenSince);
        env.storage().instance().remove(&DataKey::FrozenUntil);
        if currently_frozen {
            Self::close_freeze_record(&env);
        }
        Self::extend_instance_ttl(&env);
        Unfrozen { admin: admin.clone() }.publish(&env);
        Self::record_audit(&env, Symbol::new(&env, "unfreeze"), &admin, "circuit breaker unfrozen");
        Ok(())
    }

    /// Returns `Ok(true)` if the breaker is frozen, `Ok(false)` if it is
    /// unfrozen.
    ///
    /// Returns `Err(Error::NotInitialized)` if the contract has never been
    /// initialized — i.e. `initialize` was never called.  Callers **must**
    /// treat this error as a hard failure (deny the transfer / flag a
    /// misconfiguration) rather than assuming the breaker is open.  This
    /// prevents the silent fail-open behaviour that occurred when
    /// `unwrap_or(false)` was used: a consumer pointing at a freshly-deployed
    /// but uninitialized contract would see `is_frozen == false` and happily
    /// allow all transfers even though no legitimate admin had ever set the
    /// breaker up.
    #[must_use]
    pub fn is_frozen(env: Env) -> Result<bool, Error> {
        if !env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::NotInitialized);
        }
        let frozen: bool = env.storage().instance().get(&DataKey::Frozen).unwrap_or(false);
        Ok(frozen || Self::timed_freeze_active(&env))
    }

    /// Returns the ledger sequence number when the breaker was frozen, or
    /// `None` if the breaker is not currently frozen.
    ///
    /// Returns `Err(Error::NotInitialized)` if the contract has never been
    /// initialized.
    #[must_use]
    pub fn frozen_since(env: Env) -> Result<Option<u32>, Error> {
        if !env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::NotInitialized);
        }
        let currently_frozen: bool = env
            .storage()
            .instance()
            .get(&DataKey::Frozen)
            .unwrap_or(false);
        if !currently_frozen {
            return Ok(None);
        }
        Ok(env
            .storage()
            .instance()
            .get(&DataKey::FrozenSince))
    }

    /// Returns the ledger sequence at which the active timed freeze lapses
    /// (the first ledger at which it is no longer in effect).
    ///
    /// Returns `None` if the breaker is not frozen, if the timed freeze has
    /// already lapsed, or if an untimed `freeze` is active, since that one
    /// only ends with `unfreeze`. Returns `Err(Error::NotInitialized)` before
    /// `initialize`.
    #[must_use]
    pub fn frozen_until(env: Env) -> Result<Option<u64>, Error> {
        if !env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::NotInitialized);
        }
        let untimed: bool = env.storage().instance().get(&DataKey::Frozen).unwrap_or(false);
        if untimed || !Self::timed_freeze_active(&env) {
            return Ok(None);
        }
        let until: Option<u32> = env.storage().instance().get(&DataKey::FrozenUntil);
        Ok(until.map(u64::from))
    }

    /// Returns the current admin address, or `Err(Error::NotInitialized)` if
    /// the contract has not yet been initialized.
    #[must_use]
    pub fn get_admin(env: Env) -> Result<Address, Error> {
        env.storage().instance().get(&DataKey::Admin).ok_or(Error::NotInitialized)
    }

    /// Pause config writes: guardian changes and the admin transfer flow
    /// (`propose_admin`, `accept_admin`, `cancel_admin_proposal`). Admin-only.
    ///
    /// Freezing, unfreezing, `is_frozen` and `upgrade` keep working, so the
    /// breaker stays usable during an incident.
    pub fn pause(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        compliance_pausable::pause(&env);
        Self::extend_instance_ttl(&env);
        Paused { admin }.publish(&env);
        Ok(())
    }

    /// Resume config writes after a `pause`. Admin-only.
    pub fn unpause(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        compliance_pausable::unpause(&env);
        Self::extend_instance_ttl(&env);
        Unpaused { admin }.publish(&env);
        Ok(())
    }

    /// Returns `true` while config writes are paused. Unrelated to `is_frozen`.
    #[must_use]
    pub fn is_paused(env: Env) -> bool {
        compliance_pausable::is_paused(&env)
    }

    /// Add `guardian` to the freeze-only set. Admin-only. Adding an existing
    /// guardian is a no-op. Fails with `Error::TooManyGuardians` once
    /// [`MAX_GUARDIANS`] guardians are configured.
    pub fn add_guardian(env: Env, admin: Address, guardian: Address) -> Result<(), Error> {
        compliance_pausable::require_not_paused_or(&env, Error::ContractPaused)?;
        Self::require_admin(&env, &admin)?;
        let mut guardians = Self::guardians(&env);
        if !Self::contains(&guardians, &guardian) {
            if guardians.len() >= MAX_GUARDIANS {
                return Err(Error::TooManyGuardians);
            }
            guardians.push_back(guardian.clone());
            env.storage().instance().set(&DataKey::Guardians, &guardians);
            GuardianAdded {
                admin: admin.clone(),
                guardian,
            }
            .publish(&env);
        }
        Ok(())
    }

    /// Remove `guardian` from the freeze-only set. Admin-only. Removing a
    /// non-guardian is a no-op.
    pub fn remove_guardian(env: Env, admin: Address, guardian: Address) -> Result<(), Error> {
        compliance_pausable::require_not_paused_or(&env, Error::ContractPaused)?;
        Self::require_admin(&env, &admin)?;
        let guardians = Self::guardians(&env);
        if Self::contains(&guardians, &guardian) {
            let mut kept = Vec::new(&env);
            for g in guardians.iter() {
                if g != guardian {
                    kept.push_back(g);
                }
            }
            env.storage().instance().set(&DataKey::Guardians, &kept);
            GuardianRemoved {
                admin: admin.clone(),
                guardian,
            }
            .publish(&env);
        }
        Ok(())
    }

    /// Returns `true` if `address` is a configured guardian.
    #[must_use]
    pub fn is_guardian(env: Env, address: Address) -> bool {
        Self::contains(&Self::guardians(&env), &address)
    }

    /// Returns every configured guardian, in insertion order.
    #[must_use]
    pub fn list_guardians(env: Env) -> Vec<Address> {
        Self::guardians(&env)
    }

    /// Return the most recent freeze records, ordered from oldest to newest.
    /// At most `MAX_FREEZE_HISTORY` records are retained; `limit` selects the
    /// newest records from that bounded history.
    #[must_use]
    pub fn freeze_history(env: Env, limit: u32) -> Vec<FreezeRecord> {
        let history: Vec<FreezeRecord> =
            env.storage().instance().get(&DataKey::FreezeHistory).unwrap_or_else(|| Vec::new(&env));
        let start = history.len().saturating_sub(limit);
        let mut result = Vec::new(&env);
        for index in start..history.len() {
            if let Some(record) = history.get(index) {
                result.push_back(record);
            }
        }
        result
    }

    /// Propose a new admin. The current admin remains fully in control
    /// until the proposed admin calls `accept_admin`; this avoids a
    /// single-typo lockout from a direct admin overwrite.
    pub fn propose_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), Error> {
        compliance_pausable::require_not_paused_or(&env, Error::ContractPaused)?;
        Self::require_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::PendingAdmin, &new_admin);
        AdminProposed { current: admin, proposed: new_admin }.publish(&env);
        Self::extend_instance_ttl(&env);
        Ok(())
    }

    /// Accept a pending admin transfer. Must be called by the proposed
    /// admin itself.
    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        compliance_pausable::require_not_paused_or(&env, Error::ContractPaused)?;
        new_admin.require_auth();
        let pending_admin: Address =
            env.storage().instance().get(&DataKey::PendingAdmin).ok_or(Error::NoPendingAdmin)?;
        if pending_admin != new_admin {
            return Err(Error::PendingAdminMismatch);
        }
        let old_admin: Address = env.storage().instance().get(&DataKey::Admin).ok_or(Error::NotInitialized)?;
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        env.storage().instance().remove(&DataKey::PendingAdmin);
        AdminTransferred { new_admin: new_admin.clone(), old_admin }.publish(&env);
        Self::extend_instance_ttl(&env);
        Ok(())
    }

    /// Propose an upgrade to `new_wasm`, the hash of already-uploaded WASM.
    /// Admin-only. It can be committed once `delay_ledgers` (at least
    /// [`MIN_UPGRADE_DELAY_LEDGERS`]) have passed. A new proposal replaces any
    /// pending one and restarts the delay.
    pub fn propose_upgrade(
        env: Env,
        admin: Address,
        new_wasm: BytesN<32>,
        delay_ledgers: u32,
    ) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        if delay_ledgers < MIN_UPGRADE_DELAY_LEDGERS {
            return Err(Error::UpgradeDelayTooShort);
        }
        let activated_at =
            u64::from(env.ledger().sequence()).saturating_add(u64::from(delay_ledgers));
        env.storage().instance().set(
            &DataKey::PendingUpgrade,
            &UpgradeState { new_wasm: new_wasm.clone(), activated_at },
        );
        Self::extend_instance_ttl(&env);
        UpgradeProposed { admin, new_wasm, activated_at }.publish(&env);
        Ok(())
    }

    /// Install the pending upgrade. Admin-only. Fails with
    /// `Error::UpgradeNotReady` if none is pending or its delay has not
    /// elapsed.
    pub fn commit_upgrade(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let state: UpgradeState = env
            .storage()
            .instance()
            .get(&DataKey::PendingUpgrade)
            .ok_or(Error::UpgradeNotReady)?;
        if u64::from(env.ledger().sequence()) < state.activated_at {
            return Err(Error::UpgradeNotReady);
        }
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        Self::extend_instance_ttl(&env);
        env.deployer().update_current_contract_wasm(state.new_wasm.clone());
        UpgradeCommitted { admin, new_wasm: state.new_wasm }.publish(&env);
        Ok(())
    }

    /// Cancel the pending upgrade. Admin-only. Fails with
    /// `Error::UpgradeNotReady` if none is pending.
    pub fn cancel_upgrade(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        if !env.storage().instance().has(&DataKey::PendingUpgrade) {
            return Err(Error::UpgradeNotReady);
        }
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        Self::extend_instance_ttl(&env);
        UpgradeCancelled { admin }.publish(&env);
        Ok(())
    }

    /// Return the pending upgrade and its activation ledger, if one exists.
    #[must_use]
    pub fn get_pending_upgrade(env: Env) -> Option<UpgradeState> {
        env.storage().instance().get(&DataKey::PendingUpgrade)
    }

    /// Cancel a pending admin proposal. Only the current admin can cancel.
    pub fn cancel_admin_proposal(env: Env, admin: Address) -> Result<(), Error> {
        compliance_pausable::require_not_paused_or(&env, Error::ContractPaused)?;
        Self::require_admin(&env, &admin)?;
        if !env.storage().instance().has(&DataKey::PendingAdmin) {
            return Err(Error::NoPendingAdmin);
        }
        env.storage().instance().remove(&DataKey::PendingAdmin);
        AdminProposalCancelled { current: admin }.publish(&env);
        Ok(())
    }

    /// Returns the pending admin address if one has been proposed and
    /// not yet cancelled or accepted.
    #[must_use]
    pub fn get_pending_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    /// Returns metadata about this contract instance, including version and
    /// admin address.
    #[must_use]
    pub fn metadata(env: Env) -> Result<Metadata, Error> {
        let admin: Address = env.storage().instance().get(&DataKey::Admin).ok_or(Error::NotInitialized)?;
        Ok(Metadata { version: String::from_str(&env, env!("CARGO_PKG_VERSION")), admin })
    }

    #[must_use]
    fn timed_freeze_active(env: &Env) -> bool {
        let until: u32 = env
            .storage()
            .instance()
            .get(&DataKey::FrozenUntil)
            .unwrap_or(0);
        env.ledger().sequence() < until
    }

    #[must_use]
    fn frozen_scopes(env: &Env) -> Vec<Symbol> {
        env.storage().instance().get(&DataKey::FrozenScopes).unwrap_or_else(|| Vec::new(env))
    }

    #[must_use]
    fn guardians(env: &Env) -> Vec<Address> {
        env.storage().instance().get(&DataKey::Guardians).unwrap_or_else(|| Vec::new(env))
    }

    #[must_use]
    fn contains(guardians: &Vec<Address>, address: &Address) -> bool {
        guardians.iter().any(|g| g == *address)
    }

    fn record_freeze(env: &Env, by: Address, reason: Option<String>) {
        let mut history: Vec<FreezeRecord> =
            env.storage().instance().get(&DataKey::FreezeHistory).unwrap_or_else(|| Vec::new(env));
        if history.len() >= MAX_FREEZE_HISTORY {
            history.pop_front();
        }
        history.push_back(FreezeRecord { by, at: env.ledger().timestamp(), until: None, reason });
        env.storage().instance().set(&DataKey::FreezeHistory, &history);
    }

    fn close_freeze_record(env: &Env) {
        let mut history: Vec<FreezeRecord> =
            env.storage().instance().get(&DataKey::FreezeHistory).unwrap_or_else(|| Vec::new(env));
        if let Some(mut latest) = history.pop_back() {
            latest.until = Some(env.ledger().timestamp());
            history.push_back(latest);
            env.storage().instance().set(&DataKey::FreezeHistory, &history);
        }
    }

    /// Requires `caller`'s authorization and that it is either the admin or a
    /// configured guardian.
    fn require_admin_or_guardian(env: &Env, caller: &Address) -> Result<(), Error> {
        caller.require_auth();
        let stored_admin: Address = env.storage().instance().get(&DataKey::Admin).ok_or(Error::NotInitialized)?;
        if stored_admin == *caller || Self::contains(&Self::guardians(env), caller) {
            return Ok(());
        }
        Err(Error::NotAuthorized)
    }

    fn require_admin(env: &Env, admin: &Address) -> Result<(), Error> {
        admin.require_auth();
        let stored_admin: Address = env.storage().instance().get(&DataKey::Admin).ok_or(Error::NotInitialized)?;
        if stored_admin != *admin {
            return Err(Error::NotAuthorized);
        }
        Ok(())
    }

    fn record_audit(env: &Env, kind: Symbol, subject: &Address, detail: &str) {
        if let Some(audit_log) = env.storage().instance().get::<DataKey, Address>(&DataKey::AuditLog) {
            AuditLogClient::new(env, &audit_log).record(
                &env.current_contract_address(),
                &kind,
                subject,
                &String::from_str(env, detail),
            );
        }
    }

    fn extend_instance_ttl(env: &Env) {
        env.storage()
            .instance()
            .extend_ttl(INSTANCE_TTL_THRESHOLD, INSTANCE_TTL_EXTEND_TO);
    }
}

#[cfg(test)]
mod test;

