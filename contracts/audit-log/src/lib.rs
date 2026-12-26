//! `audit-log` is a `#![no_std]` Soroban contract that provides an
//! **on-chain, append-only audit trail** for compliance events emitted by
//! other primitives in this workspace (and any caller that integrates it).
//!
//! ## Why on-chain instead of off-chain indexing?
//!
//! Off-chain indexers (Horizon, Mercury, custom event pipelines) are the
//! right tool for analytics and dashboards, but they have a gap: another
//! contract cannot read their state at transaction time. An on-chain audit
//! log fills that gap:
//!
//! - **Single queryable address** — any contract or client that knows the
//!   log's contract ID can call `get_entry(index)` or `get_entry_count()` at
//!   invocation time, enabling on-chain proof-of-audit patterns (e.g. a
//!   settlement contract that verifies a prior compliance event exists).
//! - **Immutable trail** — entries are written with persistent storage and
//!   never deleted; the append-only counter guarantees ordering.
//! - **No indexer dependency** — the log is readable even before an indexer
//!   has caught up, and remains correct if the indexer is unavailable.
//! - **Tradeoff** — every `record` call costs ledger storage (one
//!   persistent entry per event). This is appropriate for lower-frequency
//!   compliance events (denylist mutations, jurisdiction overrides) rather
//!   than high-throughput transfer events; for the latter, rely on the
//!   standard Soroban event stream.
//!
//! ## Write volume and storage growth
//!
//! Each `record` call does two storage writes: one new persistent entry at
//! `DataKey::Entry(index)` and an update to the `EntryCount` counter in
//! instance storage. Both are unmeasured estimates here; re-measure with the
//! method in `BENCHMARKS.md` before relying on any number.
//!
//! - **Per-entry footprint** — roughly 150–300 bytes for typical entries
//!   (two `Address` values, a `Symbol`, a `detail` string of up to a few
//!   dozen bytes, and a `u32` ledger). Rent scales with bytes × retained
//!   ledgers, so total storage cost grows linearly with event count and
//!   retention period.
//! - **Throughput ceiling** — every `record` on one instance reads and
//!   writes the same `EntryCount` key, so calls serialize. A single audit
//!   log cannot absorb more than roughly one `record` per ledger (about one
//!   every ~5 seconds), and bursts of concurrent submissions should be
//!   expected to fail and need retry.
//! - **Volume guidance** (indicative, not benchmarked):
//!   - up to ~1,000 events/day: direct on-chain logging is comfortable;
//!   - ~1,000–10,000 events/day: viable, but budget for rent and retry
//!     handling, and keep `detail` short;
//!   - above ~10,000 events/day: keep the on-chain log for the events that
//!     must be provable on-chain, rely on the Soroban event stream and an
//!     off-chain indexer for the rest, and consider committing a periodic
//!     hash or Merkle root of a batch on-chain instead of every event.
//! - **TTL** — `record` extends each new entry's TTL (see "Storage and TTL
//!   policy" below), but entries that are never touched again still expire
//!   once that window lapses. Issuers relying on retention beyond ~90 days
//!   must run an external restore/extend process; until then, do not treat
//!   `get_entry` as a durable record past that window.
//!
//! ## Callers
//!
//! - **Writers (`record`)** — contracts registered as an audit-log source.
//!   The caller passes its own address as `source`, and that address must
//!   authorize the invocation (`source.require_auth()`), so one primitive
//!   cannot write entries attributed to another. The ledger sequence is
//!   stamped on each entry by the log itself.
//! - **Admin (`initialize`, `pause`, `unpause`)** — the address passed to
//!   `initialize` (exactly once) can pause and resume writes. The admin is
//!   *not* checked on `record`: any authorized `source` may write while the
//!   log is unpaused.
//! - **Readers (`get_entry`, `get_entry_count`, `list_entries`, `is_paused`)** —
//!   unauthenticated. Any contract, client, or script can read. `list_entries`
//!   returns at most [`MAX_PAGE_SIZE`] entries per call and fails with
//!   `PageTooLarge` above that, so larger reads page through `start`.
//! - **Indexers** — subscribe to the `ComplianceEvent` contract event
//!   (topics: `kind`, `subject`) rather than polling storage.
//!
//! ## Composition with the other primitives
//!
//! `audit-log` has no dependency on the other compliance contracts; its only
//! workspace dependency is the shared `compliance-pausable` crate, which
//! provides the pause storage and the write guard used by `pause`,
//! `unpause`, and `record`.
//!
//! - **`denylist-gate`** is the reference integration. It depends on this
//!   crate and exposes `set_audit_log(admin, audit_log_id)`. Once set, each
//!   denylist add and remove calls `record` through the generated
//!   `AuditLogClient`, with `deny_add` / `deny_remove` as the kind and the
//!   denylisted address as the subject.
//! - **`AuditLogInterface`** (below) is the trait to copy or depend on when a
//!   caller wants to invoke `record` without linking this contract's binary.
//! - Other primitives do not write to the log today. Wiring one in follows
//!   the same opt-in pattern.
//!
//! ## Opt-in integration pattern
//!
//! This contract is **not** called automatically by the other primitives.
//! A deployer wires it in by:
//!
//! 1. Deploying an `audit-log` instance and noting its contract ID.
//! 2. Calling `set_audit_log(admin, audit_log_id)` on the primitive (e.g.
//!    `denylist-gate`) to register the log address.
//! 3. From that point on, every state-mutating call on the primitive will
//!    additionally call `audit-log.record(...)` via cross-contract
//!    invocation — the primitive acts as the `source` address in the entry.
//!
//! If `set_audit_log` is never called, the primitive behaves exactly as
//! before: the audit log path is guarded by an `if let Some(...)` check on
//! the stored audit-log address, so it adds no cross-contract call when the
//! feature is not configured.
//!
//! ## Storage and TTL policy
//!
//! Each log entry lives in **persistent** storage under its own key. Every
//! write path (`record`) extends that entry's TTL: whenever the remaining TTL
//! has dropped below [`ENTRY_TTL_THRESHOLD`] (~7 days) it is bumped back up to
//! [`ENTRY_TTL_EXTEND_TO`] (~90 days). This keeps recorded events from being
//! archived by Soroban state expiration — an archived entry would make
//! `get_entry` and `list_entries` return nothing until a manual restore.
//!
//! ## Upgradeability
//!
//! Upgrades are timelocked, using the same flow as `allowlist-token` and
//! `denylist-gate`: `propose_upgrade(admin, new_wasm, delay_ledgers)` records
//! the new WASM hash, and `commit_upgrade(admin)` installs it once at least
//! [`MIN_UPGRADE_DELAY_LEDGERS`] ledgers have passed. `cancel_upgrade(admin)`
//! withdraws a pending proposal and `get_pending_upgrade()` exposes it. Only
//! the stored admin may propose, commit or cancel, and each step emits an event.
//!
//! ## View function naming
//!
//! Per the workspace convention documented in `CONTRIBUTING.md`, every
//! read-only accessor is named `get_<thing>` (e.g. `get_admin`,
//! `get_entry_count`, `get_pending_upgrade`). Bare accessors such as
//! `entry_count()` were renamed to `get_entry_count()`; see the follow-up
//! rename list in `CONTRIBUTING.md`.
//!
//! The WASM swap does not touch storage: the admin key and the entry counter
//! live in instance storage, and every `Entry(index)` lives in persistent
//! storage under the same `DataKey` variants, so the log is intact and
//! callable immediately after the upgrade. See `UPGRADE.md` in this crate for
//! the full procedure and the storage rules a new version must follow.
#![no_std]

use soroban_sdk::{
    contractmeta,
    xdr::ToXdr,
    contract, contractclient, contracterror, contractevent, contractimpl, contracttype, Address,
    Bytes, BytesN, Env, String, Symbol, Vec,
};

contractmeta!(key = "version", val = env!("CARGO_PKG_VERSION"));
contractmeta!(key = "source", val = env!("CARGO_PKG_REPOSITORY"));

/// Maximum number of entries `list_entries` will return in a single call.
/// Bounds the resources consumed by a single invocation regardless of how
/// large `limit` is requested.
pub const MAX_PAGE_SIZE: u32 = 100;

/// Maximum byte length of the `detail` string passed to `record`.
///
/// Keeping entries small limits per-entry storage cost and prevents a caller
/// from hitting Soroban's per-entry size cap mid-integration. Callers should
/// check against this constant before constructing a `record` call.
pub const MAX_DETAIL_LEN: u32 = 256;

/// Maximum number of authorized writers. Writers live in instance storage,
/// which is loaded on every invocation, so the set must stay small.
pub const MAX_WRITERS: u32 = 50;

/// Minimum upgrade review window, approximately one day at five seconds per ledger.
pub const MIN_UPGRADE_DELAY_LEDGERS: u32 = 17_280;

/// Extend a persistent log entry when its remaining TTL drops below this many
/// ledgers (~7 days at ~5s/ledger).
pub const ENTRY_TTL_THRESHOLD: u32 = ttl_policy::TTL_THRESHOLD;
/// Target remaining TTL, in ledgers, after an entry is extended (~90 days at
/// ~5s/ledger).
pub const ENTRY_TTL_EXTEND_TO: u32 = ttl_policy::TTL_EXTEND_TO;

// ---------------------------------------------------------------------------
// Storage types
// ---------------------------------------------------------------------------

/// A single compliance event stored on-chain.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogEntry {
    /// The contract (or EOA) that called `record` — typically one of the
    /// compliance-primitive contracts acting as the recording source.
    pub source: Address,
    /// A short, human-readable event kind, e.g. `"deny_add"`, `"deny_remove"`,
    /// `"jurisdiction_set"`. Uses `Symbol` so it is compact on-chain.
    pub kind: Symbol,
    /// The address the event is *about* (the address being denied, flagged, etc.).
    pub subject: Address,
    /// Free-form detail string for additional context. Length is capped at
    /// [`MAX_DETAIL_LEN`] bytes to limit per-entry storage cost.
    pub detail: String,
    /// The ledger sequence number at the time of recording.
    pub ledger: u32,
    /// The SHA-256 hash of the preceding entry in the audit log (zeros for entry 0).
    pub prev_hash: BytesN<32>,
    /// The SHA-256 hash of this entry.
    pub hash: BytesN<32>,
}

/// Delayed upgrade proposal state.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeState {
    /// Hash of the uploaded WASM to install.
    pub new_wasm: BytesN<32>,
    /// First ledger sequence at which the upgrade can be committed.
    pub activated_at: u64,
}

#[contracttype]
#[derive(Clone)]
enum DataKey {
    /// The admin address allowed to call `initialize`.
    Admin,
    /// Running count of entries; used as the next index.
    EntryCount,
    /// Individual log entry keyed by its zero-based index.
    Entry(u64),
    /// Hash of the most recent log entry (head of the chain).
    HeadHash,
    /// Authorized writer allowlist indicator.
    Writer(Address),
    /// Total count of entries associated with an actor (source or subject).
    ActorCount(Address),
    /// Index mapping for an actor: (actor, actor_seq) -> entry index.
    ActorEntry(Address, u64),
    /// Total count of entries associated with an action (kind).
    ActionCount(Symbol),
    /// Index mapping for an action: (action, action_seq) -> entry index.
    ActionEntry(Symbol, u64),
    /// Enumerable list of authorized writers, capped at [`MAX_WRITERS`].
    WriterList,
    /// Ledger close timestamp of an entry. Stored beside `Entry` rather than
    /// in [`LogEntry`] so entries recorded by older versions still decode.
    EntryTimestamp(u64),
    /// Pending timelocked upgrade.
    PendingUpgrade,
    /// Proposed admin awaiting `accept_admin`.
    PendingAdmin,
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// Emitted on every successful `record` call so off-chain indexers can track
/// events without having to read persistent storage.
#[contractevent]
pub struct ComplianceEvent {
    #[topic]
    pub kind: Symbol,
    #[topic]
    pub subject: Address,
    pub source: Address,
    pub detail: String,
}

/// Emitted when an upgrade is proposed.
#[contractevent]
pub struct UpgradeProposed {
    #[topic]
    pub admin: Address,
    pub new_wasm: BytesN<32>,
    pub activated_at: u64,
}

/// Emitted when a pending upgrade is cancelled.
#[contractevent]
pub struct UpgradeCancelled {
    #[topic]
    pub admin: Address,
}

/// Emitted when a pending upgrade is committed.
#[contractevent]
pub struct UpgradeCommitted {
    #[topic]
    pub admin: Address,
    pub new_wasm: BytesN<32>,
}

#[contractevent]
pub struct Paused {
    #[topic]
    pub admin: Address,
}

#[contractevent]
pub struct Unpaused {
    #[topic]
    pub admin: Address,
}

/// Emitted when a new admin is proposed via `propose_admin`.
#[contractevent]
pub struct AdminProposed {
    #[topic]
    pub current: Address,
    pub proposed: Address,
}

/// Emitted when a pending proposal is cancelled via `cancel_admin_proposal`.
#[contractevent]
pub struct AdminProposalCancelled {
    #[topic]
    pub current: Address,
}

/// Emitted when the proposed admin accepts via `accept_admin`.
#[contractevent]
pub struct AdminTransferred {
    #[topic]
    pub new_admin: Address,
    pub old_admin: Address,
}

/// Emitted when a writer is added to the allowlist.
#[contractevent]
pub struct WriterAdded {
    #[topic]
    pub admin: Address,
    #[topic]
    pub writer: Address,
}

/// Emitted when a writer is removed from the allowlist.
#[contractevent]
pub struct WriterRemoved {
    #[topic]
    pub admin: Address,
    #[topic]
    pub writer: Address,
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    NotAuthorized = 3,
    /// `limit` passed to `list_entries` exceeds [`MAX_PAGE_SIZE`].
    PageTooLarge = 4,
    /// `record` was called while the contract is paused.
    ContractPaused = 5,
    /// `detail` string passed to `record` exceeds [`MAX_DETAIL_LEN`] bytes.
    DetailTooLong = 6,
    /// The caller is not an authorized writer in the allowlist.
    NotWriter = 7,
    /// `add_writer` would exceed [`MAX_WRITERS`] authorized writers.
    TooManyWriters = 8,
    /// No upgrade is pending, or its timelock has not elapsed.
    UpgradeNotReady = 9,
    /// `propose_upgrade` was called with a delay below [`MIN_UPGRADE_DELAY_LEDGERS`].
    UpgradeDelayTooShort = 10,
    /// No admin transfer is pending.
    NoPendingAdmin = 11,
    /// The caller is not the proposed admin.
    PendingAdminMismatch = 12,
}

// ---------------------------------------------------------------------------
// Cross-contract client trait (for callers of this contract)
// ---------------------------------------------------------------------------

/// Trait that generates `AuditLogInterfaceClient` via `#[contractclient]`. Other
/// contracts that want to cross-call `audit-log.record(...)` should define
/// this same trait locally (or depend on this crate's `rlib`) and use the
/// generated client rather than linking the full contract binary.
#[contractclient(name = "AuditLogInterfaceClient")]
pub trait AuditLogInterface {
    fn record(
        env: Env,
        source: Address,
        kind: Symbol,
        subject: Address,
        detail: String,
    );
}

// ---------------------------------------------------------------------------
// Contract
// ---------------------------------------------------------------------------

#[contract]
pub struct AuditLog;

#[contractimpl]
impl AuditLog {
    /// One-time setup. `admin` is stored as the contract owner.
    ///
    /// The admin is not currently used for access control on `record` (any
    /// authenticated `source` may record); it is stored for future
    /// governance operations (e.g. migrating the log or pausing it).
    pub fn initialize(env: Env, admin: Address) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        // Seed the counter at zero.
        env.storage()
            .instance()
            .set(&DataKey::EntryCount, &0u64);
        Ok(())
    }

    /// Return the stored admin address.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotInitialized`] if the contract has not been
    /// initialized.
    pub fn get_admin(env: Env) -> Result<Address, Error> {
        env.storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(Error::NotInitialized)
    }

    /// Propose a new admin. Admin-only. The current admin keeps control until
    /// `new_admin` calls `accept_admin`. Replaces any earlier proposal.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotInitialized`] if the contract is not initialized, or
    /// [`Error::NotAuthorized`] if `admin` is not the stored admin.
    pub fn propose_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::PendingAdmin, &new_admin);
        AdminProposed { current: admin, proposed: new_admin }.publish(&env);
        Ok(())
    }

    /// Accept a pending admin transfer. Must be called by the proposed admin.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoPendingAdmin`] if no transfer is pending,
    /// [`Error::PendingAdminMismatch`] if `new_admin` is not the proposed admin,
    /// or [`Error::NotInitialized`] if the contract is not initialized.
    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        new_admin.require_auth();
        let pending = Self::get_pending_admin(env.clone()).ok_or(Error::NoPendingAdmin)?;
        if pending != new_admin {
            return Err(Error::PendingAdminMismatch);
        }
        let old_admin = Self::get_admin(env.clone())?;
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        env.storage().instance().remove(&DataKey::PendingAdmin);
        AdminTransferred { new_admin, old_admin }.publish(&env);
        Ok(())
    }

    /// Cancel a pending admin proposal. Only the current admin can cancel.
    pub fn cancel_admin_proposal(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        if !env.storage().instance().has(&DataKey::PendingAdmin) {
            return Err(Error::NoPendingAdmin);
        }
        env.storage().instance().remove(&DataKey::PendingAdmin);
        AdminProposalCancelled { current: admin }.publish(&env);
        Ok(())
    }

    /// Return the proposed admin, or `None` if no transfer is pending.
    pub fn get_pending_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    /// Pause all write operations. Admin-only.
    pub fn pause(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        compliance_pausable::pause(&env);
        Paused {
            admin: admin.clone(),
        }
        .publish(&env);
        Ok(())
    }

    /// Resume write operations after a pause. Admin-only.
    pub fn unpause(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        compliance_pausable::unpause(&env);
        Unpaused {
            admin: admin.clone(),
        }
        .publish(&env);
        Ok(())
    }

    /// Add an address to the writer allowlist. Admin-only.
    ///
    /// Fails with `TooManyWriters` once [`MAX_WRITERS`] writers are listed.
    /// Re-adding a listed writer always succeeds. Writers authorized before
    /// `list_writers` existed keep their access but are only listed (and
    /// counted towards the cap) after being re-added.
    pub fn add_writer(env: Env, admin: Address, writer: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let mut writers = Self::list_writers(env.clone());
        if !writers.contains(&writer) {
            if writers.len() >= MAX_WRITERS {
                return Err(Error::TooManyWriters);
            }
            writers.push_back(writer.clone());
            env.storage().instance().set(&DataKey::WriterList, &writers);
        }
        env.storage()
            .instance()
            .set(&DataKey::Writer(writer.clone()), &true);
        WriterAdded { admin, writer }.publish(&env);
        Ok(())
    }

    /// Remove an address from the writer allowlist. Admin-only.
    pub fn remove_writer(env: Env, admin: Address, writer: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage()
            .instance()
            .remove(&DataKey::Writer(writer.clone()));
        let mut writers = Self::list_writers(env.clone());
        if let Some(index) = writers.first_index_of(&writer) {
            writers.remove(index);
            env.storage().instance().set(&DataKey::WriterList, &writers);
        }
        WriterRemoved { admin, writer }.publish(&env);
        Ok(())
    }

    /// Return every listed writer, in the order added. Bounded by [`MAX_WRITERS`].
    ///
    /// Writers authorized by a version without this view are absent until
    /// re-added with `add_writer`.
    pub fn list_writers(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&DataKey::WriterList)
            .unwrap_or_else(|| Vec::new(&env))
    }

    /// Check if an address is on the writer allowlist.
    pub fn is_writer(env: Env, writer: Address) -> bool {
        env.storage()
            .instance()
            .get::<DataKey, bool>(&DataKey::Writer(writer))
            .unwrap_or(false)
    }

    /// Return the head hash of the audit log chain (hash of the latest entry,
    /// or 32 zero bytes if no entries have been recorded).
    pub fn head_hash(env: Env) -> BytesN<32> {
        env.storage()
            .instance()
            .get(&DataKey::HeadHash)
            .unwrap_or_else(|| BytesN::from_array(&env, &[0u8; 32]))
    }

    /// Deterministically compute the SHA-256 hash for a log entry from its components.
    ///
    /// The preimage byte layout, with a worked example, is specified in
    /// `docs/audit-log-hash-chain.md`. Changing it breaks existing chains.
    pub fn compute_hash(
        env: Env,
        prev_hash: BytesN<32>,
        source: Address,
        kind: Symbol,
        subject: Address,
        detail: String,
        ledger: u32,
    ) -> BytesN<32> {
        let mut data = Bytes::new(&env);
        data.extend_from_array(&prev_hash.to_array());
        data.append(&source.to_string().to_bytes());
        data.push_back(b':');
        data.append(&Self::kind_bytes(&env, &kind));
        data.push_back(b':');
        data.append(&subject.to_string().to_bytes());
        data.push_back(b':');
        data.append(&detail.to_bytes());
        data.push_back(b':');
        data.extend_from_array(&ledger.to_be_bytes());
        env.crypto().sha256(&data).to_bytes()
    }

    /// Check if the contract is currently paused.
    pub fn is_paused(env: Env) -> bool {
        compliance_pausable::is_paused(&env)
    }

    /// Propose an upgrade to `new_wasm`, the hash of an already uploaded WASM.
    /// Admin-only.
    ///
    /// The upgrade can be committed once `delay_ledgers` ledgers have passed;
    /// the delay must be at least [`MIN_UPGRADE_DELAY_LEDGERS`]. A new proposal
    /// replaces any pending one and restarts the timelock.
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
        let state = UpgradeState {
            new_wasm: new_wasm.clone(),
            activated_at: u64::from(env.ledger().sequence())
                .saturating_add(u64::from(delay_ledgers)),
        };
        env.storage()
            .instance()
            .set(&DataKey::PendingUpgrade, &state);
        UpgradeProposed {
            admin,
            new_wasm,
            activated_at: state.activated_at,
        }
        .publish(&env);
        Ok(())
    }

    /// Install the pending upgrade. Admin-only.
    ///
    /// Fails with `UpgradeNotReady` if no upgrade is pending or the timelock
    /// has not elapsed. Recorded entries and configuration are preserved.
    pub fn commit_upgrade(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let state = Self::get_pending_upgrade(env.clone()).ok_or(Error::UpgradeNotReady)?;
        if u64::from(env.ledger().sequence()) < state.activated_at {
            return Err(Error::UpgradeNotReady);
        }
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        env.deployer()
            .update_current_contract_wasm(state.new_wasm.clone());
        UpgradeCommitted {
            admin,
            new_wasm: state.new_wasm,
        }
        .publish(&env);
        Ok(())
    }

    /// Cancel a pending upgrade. Admin-only.
    pub fn cancel_upgrade(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        UpgradeCancelled { admin }.publish(&env);
        Ok(())
    }

    /// Return the pending upgrade and its activation ledger, if any.
    pub fn get_pending_upgrade(env: Env) -> Option<UpgradeState> {
        env.storage().instance().get(&DataKey::PendingUpgrade)
    }

    /// Append a compliance event to the log.
    ///
    /// `source` must authorize this call (i.e. the calling contract must
    /// pass its own address as `source` and Soroban's auth framework will
    /// verify the invocation). This ensures entries cannot be forged by an
    /// address other than the one claiming to be the source. `source` must
    /// also be in the admin-managed writer allowlist.
    ///
    /// # Example
    ///
    /// ```ignore
    /// // Called by a consumer contract, which passes its own address as `source`.
    /// audit_log.record(
    ///     &consumer,
    ///     &symbol_short!("freeze"),
    ///     &subject,
    ///     &String::from_str(&env, "breaker tripped"),
    /// );
    /// ```
    pub fn record(
        env: Env,
        source: Address,
        kind: Symbol,
        subject: Address,
        detail: String,
    ) -> Result<(), Error> {
        compliance_pausable::require_not_paused_or(&env, Error::ContractPaused)?;

        // Contract must be initialized before accepting entries.
        if !env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::NotInitialized);
        }

        // Only allowlisted writers may record entries.
        if !Self::is_writer(env.clone(), source.clone()) {
            return Err(Error::NotWriter);
        }

        // Reject oversized detail strings to cap per-entry storage cost.
        if detail.len() > MAX_DETAIL_LEN {
            return Err(Error::DetailTooLong);
        }

        // The source must authorize this invocation.
        source.require_auth();

        let index: u64 = env
            .storage()
            .instance()
            .get(&DataKey::EntryCount)
            .unwrap_or(0u64);

        let ledger = env.ledger().sequence();
        let prev_hash = Self::head_hash(env.clone());
        let hash = Self::compute_hash(
            env.clone(),
            prev_hash.clone(),
            source.clone(),
            kind.clone(),
            subject.clone(),
            detail.clone(),
            ledger,
        );

        let entry = LogEntry {
            source: source.clone(),
            kind: kind.clone(),
            subject: subject.clone(),
            detail: detail.clone(),
            ledger,
            prev_hash,
            hash: hash.clone(),
        };

        let entry_key = DataKey::Entry(index);
        env.storage().persistent().set(&entry_key, &entry);
        env.storage()
            .persistent()
            .extend_ttl(&entry_key, ENTRY_TTL_THRESHOLD, ENTRY_TTL_EXTEND_TO);

        let timestamp_key = DataKey::EntryTimestamp(index);
        env.storage()
            .persistent()
            .set(&timestamp_key, &env.ledger().timestamp());
        env.storage().persistent().extend_ttl(
            &timestamp_key,
            ENTRY_TTL_THRESHOLD,
            ENTRY_TTL_EXTEND_TO,
        );

        env.storage()
            .instance()
            .set(&DataKey::EntryCount, &(index + 1));
        env.storage().instance().set(&DataKey::HeadHash, &hash);

        // Maintain secondary index by action (kind).
        let action_count: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::ActionCount(kind.clone()))
            .unwrap_or(0);
        let action_entry_key = DataKey::ActionEntry(kind.clone(), action_count);
        env.storage().persistent().set(&action_entry_key, &index);
        env.storage().persistent().extend_ttl(
            &action_entry_key,
            ENTRY_TTL_THRESHOLD,
            ENTRY_TTL_EXTEND_TO,
        );
        let action_count_key = DataKey::ActionCount(kind.clone());
        env.storage()
            .persistent()
            .set(&action_count_key, &(action_count + 1));
        env.storage().persistent().extend_ttl(
            &action_count_key,
            ENTRY_TTL_THRESHOLD,
            ENTRY_TTL_EXTEND_TO,
        );

        // Maintain secondary index by actor (source).
        let source_count: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::ActorCount(source.clone()))
            .unwrap_or(0);
        let source_entry_key = DataKey::ActorEntry(source.clone(), source_count);
        env.storage().persistent().set(&source_entry_key, &index);
        env.storage().persistent().extend_ttl(
            &source_entry_key,
            ENTRY_TTL_THRESHOLD,
            ENTRY_TTL_EXTEND_TO,
        );
        let source_count_key = DataKey::ActorCount(source.clone());
        env.storage()
            .persistent()
            .set(&source_count_key, &(source_count + 1));
        env.storage().persistent().extend_ttl(
            &source_count_key,
            ENTRY_TTL_THRESHOLD,
            ENTRY_TTL_EXTEND_TO,
        );

        // If subject is different from source, also index subject under actor.
        if subject != source {
            let subject_count: u64 = env
                .storage()
                .persistent()
                .get(&DataKey::ActorCount(subject.clone()))
                .unwrap_or(0);
            let subject_entry_key = DataKey::ActorEntry(subject.clone(), subject_count);
            env.storage().persistent().set(&subject_entry_key, &index);
            env.storage().persistent().extend_ttl(
                &subject_entry_key,
                ENTRY_TTL_THRESHOLD,
                ENTRY_TTL_EXTEND_TO,
            );
            let subject_count_key = DataKey::ActorCount(subject.clone());
            env.storage()
                .persistent()
                .set(&subject_count_key, &(subject_count + 1));
            env.storage().persistent().extend_ttl(
                &subject_count_key,
                ENTRY_TTL_THRESHOLD,
                ENTRY_TTL_EXTEND_TO,
            );
        }

        ComplianceEvent {
            kind,
            subject,
            source,
            detail,
        }
        .publish(&env);

        Ok(())
    }

    /// Return the log entry at `index`, or `None` if the index is out of
    /// range.
    pub fn get_entry(env: Env, index: u64) -> Option<LogEntry> {
        env.storage()
            .persistent()
            .get(&DataKey::Entry(index))
    }

    /// Return up to `count` log entries starting at zero-based index `start`.
    ///
    /// Deprecated: use [`AuditLog::list_entries`] instead for consistent pagination
    /// and error handling.
    #[deprecated(note = "use list_entries instead")]
    pub fn get_entries(env: Env, start: u64, count: u32) -> Vec<LogEntry> {
        let limit = count.min(MAX_PAGE_SIZE);
        Self::list_entries(env.clone(), start, limit).unwrap_or(Vec::new(&env))
    }

    /// Return up to `n` of the most recent log entries, **newest first**.
    ///
    /// `n` is clamped to [`MAX_PAGE_SIZE`]. Fewer entries are returned when
    /// the log holds fewer than `n`; an empty log yields an empty vector.
    /// Lets dashboards read the tail of the log without computing offsets
    /// from `entry_count()`.
    pub fn latest_entries(env: Env, n: u32) -> Vec<LogEntry> {
        let count = Self::entry_count(env.clone());
        let take = (n.min(MAX_PAGE_SIZE) as u64).min(count);

        let mut entries = Vec::new(&env);
        let mut offset: u64 = 0;
        while offset < take {
            let index = count - 1 - offset;
            if let Some(entry) = env
                .storage()
                .persistent()
                .get::<DataKey, LogEntry>(&DataKey::Entry(index))
            {
                entries.push_back(entry);
            }
            offset += 1;
        }
        entries
    }

    /// Return the total number of entries recorded so far.
    pub fn entry_count(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::EntryCount)
            .unwrap_or(0u64)
    }

    /// Return a bounded page of log entries, starting at zero-based index
    /// `start` and containing at most `limit` entries.
    ///
    /// Stops early (returning fewer than `limit` entries) once `start`
    /// reaches the current entry count. `limit` must not exceed
    /// [`MAX_PAGE_SIZE`] — callers that need more entries should page
    /// through with successive calls.
    #[must_use]
    pub fn list_entries(env: Env, start: u64, limit: u32) -> Result<Vec<LogEntry>, Error> {
        if limit > MAX_PAGE_SIZE {
            return Err(Error::PageTooLarge);
        }

        let count: u64 = env
            .storage()
            .instance()
            .get(&DataKey::EntryCount)
            .unwrap_or(0u64);

        let mut entries = Vec::new(&env);
        let mut index = start;
        let mut collected: u32 = 0;
        while collected < limit && index < count {
            if let Some(entry) = env
                .storage()
                .persistent()
                .get::<DataKey, LogEntry>(&DataKey::Entry(index))
            {
                entries.push_back(entry);
            }
            index += 1;
            collected += 1;
        }

        Ok(entries)
    }

    /// Return the ledger close timestamp (Unix seconds) of the entry at
    /// `index`, or `None` if the index is out of range or the entry predates
    /// timestamp tracking.
    pub fn get_entry_timestamp(env: Env, index: u64) -> Option<u64> {
        env.storage()
            .persistent()
            .get(&DataKey::EntryTimestamp(index))
    }

    /// Return up to `limit` entries recorded between `from_ts` and `to_ts`
    /// (Unix seconds, both inclusive), oldest first.
    ///
    /// `limit` must not exceed [`MAX_PAGE_SIZE`]. An inverted or non-matching
    /// range yields an empty vector. Entries recorded before timestamp
    /// tracking was added are never returned. When a range holds more than
    /// `limit` entries, locate its first index with `get_entry_timestamp` and
    /// page through `list_entries`.
    #[must_use]
    pub fn list_entries_in_range(
        env: Env,
        from_ts: u64,
        to_ts: u64,
        limit: u32,
    ) -> Result<Vec<LogEntry>, Error> {
        if limit > MAX_PAGE_SIZE {
            return Err(Error::PageTooLarge);
        }
        if limit == 0 || from_ts > to_ts {
            return Ok(Vec::new(&env));
        }

        // Timestamps never decrease with the index, so both ends of the range
        // can be found by binary search instead of scanning the log.
        let count = Self::entry_count(env.clone());
        let start = Self::partition_by_timestamp(&env, 0, count, |ts| ts < from_ts);
        let page_end = start.saturating_add(u64::from(limit)).min(count);
        let end = Self::partition_by_timestamp(&env, start, page_end, |ts| ts <= to_ts);

        Self::list_entries(env, start, (end - start) as u32)
    }

    /// Return the first index in `[low, high)` whose timestamp fails `before`,
    /// or `high` if none does. Entries without a timestamp are a prefix of the
    /// log (recorded by older versions) and always count as before.
    fn partition_by_timestamp(
        env: &Env,
        mut low: u64,
        mut high: u64,
        before: impl Fn(u64) -> bool,
    ) -> u64 {
        while low < high {
            let mid = low + (high - low) / 2;
            if Self::get_entry_timestamp(env.clone(), mid).map_or(true, &before) {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        low
    }

    /// Return the number of entries associated with `actor`, as source or
    /// subject. An entry where `actor` is both counts once, so the result
    /// matches the entries `list_entries_by_actor` pages through.
    pub fn count_entries_by_actor(env: Env, actor: Address) -> u64 {
        env.storage()
            .persistent()
            .get(&DataKey::ActorCount(actor))
            .unwrap_or(0)
    }

    /// Return a paginated list of entries associated with `actor` (as source or subject).
    #[must_use]
    pub fn list_entries_by_actor(
        env: Env,
        actor: Address,
        start: u64,
        limit: u32,
    ) -> Result<Vec<LogEntry>, Error> {
        if limit > MAX_PAGE_SIZE {
            return Err(Error::PageTooLarge);
        }

        let total = Self::count_entries_by_actor(env.clone(), actor.clone());

        let mut entries = Vec::new(&env);
        let mut index = start;
        let mut collected: u32 = 0;
        while collected < limit && index < total {
            if let Some(entry_idx) = env
                .storage()
                .persistent()
                .get::<DataKey, u64>(&DataKey::ActorEntry(actor.clone(), index))
            {
                if let Some(entry) = Self::get_entry(env.clone(), entry_idx) {
                    entries.push_back(entry);
                }
            }
            index += 1;
            collected += 1;
        }

        Ok(entries)
    }

    /// Return a paginated list of entries associated with `action` (kind).
    #[must_use]
    pub fn list_entries_by_action(
        env: Env,
        action: Symbol,
        start: u64,
        limit: u32,
    ) -> Result<Vec<LogEntry>, Error> {
        if limit > MAX_PAGE_SIZE {
            return Err(Error::PageTooLarge);
        }

        let total: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::ActionCount(action.clone()))
            .unwrap_or(0);

        let mut entries = Vec::new(&env);
        let mut index = start;
        let mut collected: u32 = 0;
        while collected < limit && index < total {
            if let Some(entry_idx) = env
                .storage()
                .persistent()
                .get::<DataKey, u64>(&DataKey::ActionEntry(action.clone(), index))
            {
                if let Some(entry) = Self::get_entry(env.clone(), entry_idx) {
                    entries.push_back(entry);
                }
            }
            index += 1;
            collected += 1;
        }

        Ok(entries)
    }

    /// Verifies the cryptographic integrity of the log hash chain starting at `start`
    /// for up to `limit` entries. Returns true if all checked hashes and prev_hashes match.
    #[must_use]
    pub fn verify_chain(env: Env, start: u64, limit: u32) -> Result<bool, Error> {
        if limit > MAX_PAGE_SIZE {
            return Err(Error::PageTooLarge);
        }

        let count = Self::entry_count(env.clone());
        let mut index = start;
        let mut checked: u32 = 0;

        while checked < limit && index < count {
            let entry = match Self::get_entry(env.clone(), index) {
                Some(e) => e,
                None => return Ok(false),
            };

            // Expected prev_hash
            let expected_prev_hash = if index == 0 {
                BytesN::from_array(&env, &[0u8; 32])
            } else {
                match Self::get_entry(env.clone(), index - 1) {
                    Some(prev) => prev.hash,
                    None => return Ok(false),
                }
            };

            if entry.prev_hash != expected_prev_hash {
                return Ok(false);
            }

            let computed = Self::compute_hash(
                env.clone(),
                entry.prev_hash.clone(),
                entry.source.clone(),
                entry.kind.clone(),
                entry.subject.clone(),
                entry.detail.clone(),
                entry.ledger,
            );

            if entry.hash != computed {
                return Ok(false);
            }

            index += 1;
            checked += 1;
        }

        Ok(true)
    }

    /// Encode `kind` for the hash preimage.
    ///
    /// Symbols of up to 9 characters are packed into the value itself, so the
    /// payload is stable. The payload of a longer symbol is a host object
    /// handle that differs between invocations, so its XDR is used instead.
    fn kind_bytes(env: &Env, kind: &Symbol) -> Bytes {
        const SYMBOL_SMALL_TAG: u64 = 14;
        let payload = kind.to_val().get_payload();
        if payload & 0xff == SYMBOL_SMALL_TAG {
            Bytes::from_array(env, &payload.to_be_bytes())
        } else {
            kind.clone().to_xdr(env)
        }
    }

    /// Require `admin` to authorize the call and to match the stored admin.
    fn require_admin(env: &Env, admin: &Address) -> Result<(), Error> {
        admin.require_auth();
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(Error::NotInitialized)?;
        if stored_admin != *admin {
            return Err(Error::NotAuthorized);
        }
        Ok(())
    }
}

#[cfg(test)]
mod hash_chain_proptest;
#[cfg(test)]
mod test;
