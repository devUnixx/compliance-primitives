#![allow(dead_code)]

use soroban_sdk::{
    contracttype, symbol_short, Address, BytesN, Env, String, Symbol, Vec,
};

use crate::{
    AllowlistTokenError, AllowlistTokenKey, ComplianceOfficer, DelegatedAdminKey, Metadata,
    UpgradeProposal,
};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum length of a metadata value string.
pub(crate) const MAX_METADATA_VALUE_LEN: u32 = 256;

/// Maximum number of delegated admin keys that can be registered.
pub(crate) const MAX_DELEGATED_ADMIN_KEYS: u32 = 16;

/// Maximum length of a delegated admin key label.
pub(crate) const MAX_DELEGATED_KEY_LABEL_LEN: u32 = 64;

/// Maximum number of compliance officers.
pub(crate) const MAX_COMPLIANCE_OFFICERS: u32 = 32;

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminInitializedEvent {
    pub admin: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminTransferProposedEvent {
    pub current_admin: Address,
    pub proposed_admin: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminTransferAcceptedEvent {
    pub previous_admin: Address,
    pub new_admin: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminTransferCancelledEvent {
    pub admin: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComplianceOfficerSetEvent {
    pub officer: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComplianceOfficerRevokedEvent {
    pub officer: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DelegatedAdminKeyRegisteredEvent {
    pub key: BytesN<32>,
    pub label: String,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DelegatedAdminKeyRevokedEvent {
    pub key: BytesN<32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PausedEvent {
    pub admin: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnpausedEvent {
    pub admin: Address,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeProposedEvent {
    pub wasm_hash: BytesN<32>,
    pub proposal_id: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeCancelledEvent {
    pub proposal_id: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeCommittedEvent {
    pub wasm_hash: BytesN<32>,
    pub proposal_id: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MetadataUpdatedEvent {
    pub key: Symbol,
    pub value: String,
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Returns the current admin, panicking if the contract has not been initialized.
pub(crate) fn get_admin(env: &Env) -> Address {
    env.storage()
        .instance()
        .get(&AllowlistTokenKey::Admin)
        .expect("contract not initialized")
}

/// Requires that `caller` is the current admin.
pub(crate) fn require_admin(env: &Env, caller: &Address) {
    caller.require_auth();
    let admin = get_admin(env);
    if caller != &admin {
        panic!("caller is not admin");
    }
}

/// Returns true if the contract is currently paused.
pub(crate) fn is_paused_internal(env: &Env) -> bool {
    env.storage()
        .instance()
        .get(&AllowlistTokenKey::Paused)
        .unwrap_or(false)
}

/// Requires that the contract is not paused.
pub(crate) fn require_not_paused(env: &Env) {
    if is_paused_internal(env) {
        panic!("contract is paused");
    }
}

/// Returns the current delegated nonce for a delegated admin key.
pub(crate) fn get_delegated_nonce(env: &Env, key: &BytesN<32>) -> u64 {
    env.storage()
        .persistent()
        .get(&AllowlistTokenKey::DelegatedNonce(key.clone()))
        .unwrap_or(0)
}

/// Increments and returns the next delegated nonce for a delegated admin key.
pub(crate) fn bump_delegated_nonce(env: &Env, key: &BytesN<32>) -> u64 {
    let next = get_delegated_nonce(env, key) + 1;
    env.storage()
        .persistent()
        .set(&AllowlistTokenKey::DelegatedNonce(key.clone()), &next);
    next
}

/// Returns true if the given key is a registered delegated admin key.
pub(crate) fn is_delegated_admin_key(env: &Env, key: &BytesN<32>) -> bool {
    env.storage()
        .persistent()
        .get(&AllowlistTokenKey::DelegatedAdminKey(key.clone()))
        .is_some()
}

/// Returns the list of registered delegated admin keys.
pub(crate) fn get_delegated_admin_keys(env: &Env) -> Vec<BytesN<32>> {
    env.storage()
        .persistent()
        .get(&AllowlistTokenKey::DelegatedAdminKeys)
        .unwrap_or_else(|| Vec::new(env))
}

/// Returns the list of compliance officers.
pub(crate) fn get_compliance_officers(env: &Env) -> Vec<Address> {
    env.storage()
        .persistent()
        .get(&AllowlistTokenKey::ComplianceOfficers)
        .unwrap_or_else(|| Vec::new(env))
}

/// Returns true if the given address is a compliance officer.
pub(crate) fn is_compliance_officer(env: &Env, officer: &Address) -> bool {
    get_compliance_officers(env).contains(officer)
}

/// Requires that `caller` is either the admin or a compliance officer.
pub(crate) fn require_admin_or_compliance_officer(env: &Env, caller: &Address) {
    caller.require_auth();
    let admin = get_admin(env);
    if caller == &admin || is_compliance_officer(env, caller) {
        return;
    }
    panic!("caller is not admin or compliance officer");
}

// ---------------------------------------------------------------------------
// Initialization
// ---------------------------------------------------------------------------

/// Initializes the contract with the given admin and metadata.
pub(crate) fn initialize(
    env: &Env,
    admin: Address,
    name: String,
    symbol: String,
    decimals: u32,
) {
    if env.storage().instance().has(&AllowlistTokenKey::Admin) {
        panic!("contract already initialized");
    }

    admin.require_auth();

    env.storage().instance().set(&AllowlistTokenKey::Admin, &admin);
    env.storage().instance().set(&AllowlistTokenKey::Paused, &false);

    let metadata = Metadata {
        name,
        symbol,
        decimals,
    };
    env.storage()
        .instance()
        .set(&AllowlistTokenKey::Metadata, &metadata);

    env.events()
        .publish((symbol_short!("init"),), AdminInitializedEvent { admin });
}

// ---------------------------------------------------------------------------
// Admin transfer
// ---------------------------------------------------------------------------

/// Proposes a transfer of admin rights to `new_admin`.
pub(crate) fn propose_admin_transfer(env: &Env, current_admin: Address, new_admin: Address) {
    require_admin(env, &current_admin);

    env.storage()
        .instance()
        .set(&AllowlistTokenKey::ProposedAdmin, &new_admin);

    env.events().publish(
        (symbol_short!("adm_prop"),),
        AdminTransferProposedEvent {
            current_admin,
            proposed_admin: new_admin,
        },
    );
}

/// Accepts a pending admin transfer. Must be called by the proposed admin.
pub(crate) fn accept_admin_transfer(env: &Env, new_admin: Address) {
    new_admin.require_auth();

    let proposed: Address = env
        .storage()
        .instance()
        .get(&AllowlistTokenKey::ProposedAdmin)
        .expect("no pending admin transfer");

    if proposed != new_admin {
        panic!("caller is not the proposed admin");
    }

    let previous_admin = get_admin(env);

    env.storage().instance().set(&AllowlistTokenKey::Admin, &new_admin);
    env.storage()
        .instance()
        .remove(&AllowlistTokenKey::ProposedAdmin);

    env.events().publish(
        (symbol_short!("adm_acc"),),
        AdminTransferAcceptedEvent {
            previous_admin,
            new_admin,
        },
    );
}

/// Cancels a pending admin transfer. Must be called by the current admin.
pub(crate) fn cancel_admin_transfer(env: &Env, admin: Address) {
    require_admin(env, &admin);

    if !env.storage().instance().has(&AllowlistTokenKey::ProposedAdmin) {
        panic!("no pending admin transfer");
    }

    env.storage()
        .instance()
        .remove(&AllowlistTokenKey::ProposedAdmin);

    env.events()
        .publish((symbol_short!("adm_can"),), AdminTransferCancelledEvent { admin });
}

/// Returns the pending proposed admin, if any.
pub(crate) fn get_proposed_admin(env: &Env) -> Option<Address> {
    env.storage().instance().get(&AllowlistTokenKey::ProposedAdmin)
}

// ---------------------------------------------------------------------------
// Compliance officers
// ---------------------------------------------------------------------------

/// Sets (adds) a compliance officer. Must be called by the admin.
pub(crate) fn set_compliance_officer(env: &Env, admin: Address, officer: Address) {
    require_admin(env, &admin);

    let mut officers = get_compliance_officers(env);
    if officers.contains(&officer) {
        return;
    }

    if officers.len() >= MAX_COMPLIANCE_OFFICERS {
        panic!("too many compliance officers");
    }

    officers.push_back(officer.clone());
    env.storage()
        .persistent()
        .set(&AllowlistTokenKey::ComplianceOfficers, &officers);

    env.events()
        .publish((symbol_short!("co_set"),), ComplianceOfficerSetEvent { officer });
}

/// Revokes a compliance officer. Must be called by the admin.
pub(crate) fn revoke_compliance_officer(env: &Env, admin: Address, officer: Address) {
    require_admin(env, &admin);

    let officers = get_compliance_officers(env);
    let mut updated = Vec::new(env);
    let mut found = false;
    for o in officers.iter() {
        if o == officer {
            found = true;
        } else {
            updated.push_back(o);
        }
    }

    if !found {
        panic!("compliance officer not found");
    }

    env.storage()
        .persistent()
        .set(&AllowlistTokenKey::ComplianceOfficers, &updated);

    env.events().publish(
        (symbol_short!("co_rev"),),
        ComplianceOfficerRevokedEvent { officer },
    );
}

// ---------------------------------------------------------------------------
// Delegated admin keys
// ---------------------------------------------------------------------------

/// Registers a delegated admin key with an optional label.
pub(crate) fn register_delegated_admin_key(
    env: &Env,
    admin: Address,
    key: BytesN<32>,
    label: String,
) {
    require_admin(env, &admin);

    if label.len() > MAX_DELEGATED_KEY_LABEL_LEN {
        panic!("label too long");
    }

    if is_delegated_admin_key(env, &key) {
        panic!("delegated admin key already registered");
    }

    let mut keys = get_delegated_admin_keys(env);
    if keys.len() >= MAX_DELEGATED_ADMIN_KEYS {
        panic!("too many delegated admin keys");
    }

    keys.push_back(key.clone());
    env.storage()
        .persistent()
        .set(&AllowlistTokenKey::DelegatedAdminKeys, &keys);

    let delegated = DelegatedAdminKey {
        key: key.clone(),
        label: label.clone(),
    };
    env.storage()
        .persistent()
        .set(&AllowlistTokenKey::DelegatedAdminKey(key.clone()), &delegated);

    env.events().publish(
        (symbol_short!("dak_reg"),),
        DelegatedAdminKeyRegisteredEvent { key, label },
    );
}

/// Revokes a delegated admin key.
pub(crate) fn revoke_delegated_admin_key(env: &Env, admin: Address, key: BytesN<32>) {
    require_admin(env, &admin);

    if !is_delegated_admin_key(env, &key) {
        panic!("delegated admin key not found");
    }

    let keys = get_delegated_admin_keys(env);
    let mut updated = Vec::new(env);
    for k in keys.iter() {
        if k != key {
            updated.push_back(k);
        }
    }

    env.storage()
        .persistent()
        .set(&AllowlistTokenKey::DelegatedAdminKeys, &updated);
    env.storage()
        .persistent()
        .remove(&AllowlistTokenKey::DelegatedAdminKey(key.clone()));

    env.events().publish(
        (symbol_short!("dak_rev"),),
        DelegatedAdminKeyRevokedEvent { key },
    );
}

/// Returns the delegated admin key record for the given key, if registered.
pub(crate) fn get_delegated_admin_key(
    env: &Env,
    key: &BytesN<32>,
) -> Option<DelegatedAdminKey> {
    env.storage()
        .persistent()
        .get(&AllowlistTokenKey::DelegatedAdminKey(key.clone()))
}

// ---------------------------------------------------------------------------
// Pause / unpause
// ---------------------------------------------------------------------------

/// Pauses the contract. Must be called by the admin.
pub(crate) fn pause(env: &Env, admin: Address) {
    require_admin(env, &admin);

    if is_paused_internal(env) {
        panic!("contract already paused");
    }

    env.storage().instance().set(&AllowlistTokenKey::Paused, &true);

    env.events().publish((symbol_short!("paused"),), PausedEvent { admin });
}

/// Unpauses the contract. Must be called by the admin.
pub(crate) fn unpause(env: &Env, admin: Address) {
    require_admin(env, &admin);

    if !is_paused_internal(env) {
        panic!("contract not paused");
    }

    env.storage().instance().set(&AllowlistTokenKey::Paused, &false);

    env.events()
        .publish((symbol_short!("unpaused"),), UnpausedEvent { admin });
}

/// Returns whether the contract is paused.
pub(crate) fn is_paused(env: &Env) -> bool {
    is_paused_internal(env)
}

// ---------------------------------------------------------------------------
// Upgrade proposals
// ---------------------------------------------------------------------------

/// Proposes a contract upgrade to the given WASM hash.
pub(crate) fn propose_upgrade(env: &Env, admin: Address, wasm_hash: BytesN<32>) -> u32 {
    require_admin(env, &admin);

    let proposal_id: u32 = env
        .storage()
        .instance()
        .get(&AllowlistTokenKey::UpgradeProposalCounter)
        .unwrap_or(0)
        + 1;

    let proposal = UpgradeProposal {
        id: proposal_id,
        wasm_hash: wasm_hash.clone(),
        proposer: admin,
    };

    env.storage()
        .instance()
        .set(&AllowlistTokenKey::UpgradeProposalCounter, &proposal_id);
    env.storage()
        .persistent()
        .set(&AllowlistTokenKey::UpgradeProposal(proposal_id), &proposal);

    env.events().publish(
        (symbol_short!("upg_prop"),),
        UpgradeProposedEvent {
            wasm_hash,
            proposal_id,
        },
    );

    proposal_id
}

/// Cancels a pending upgrade proposal.
pub(crate) fn cancel_upgrade(env: &Env, admin: Address, proposal_id: u32) {
    require_admin(env, &admin);

    if !env
        .storage()
        .persistent()
        .has(&AllowlistTokenKey::UpgradeProposal(proposal_id))
    {
        panic!("upgrade proposal not found");
    }

    env.storage()
        .persistent()
        .remove(&AllowlistTokenKey::UpgradeProposal(proposal_id));

    env.events()
        .publish((symbol_short!("upg_can"),), UpgradeCancelledEvent { proposal_id });
}

/// Commits a pending upgrade proposal, performing the actual WASM upgrade.
pub(crate) fn commit_upgrade(env: &Env, admin: Address, proposal_id: u32) {
    require_admin(env, &admin);

    let proposal: UpgradeProposal = env
        .storage()
        .persistent()
        .get(&AllowlistTokenKey::UpgradeProposal(proposal_id))
        .expect("upgrade proposal not found");

    env.storage()
        .persistent()
        .remove(&AllowlistTokenKey::UpgradeProposal(proposal_id));

    env.deployer()
        .update_current_contract_wasm(proposal.wasm_hash.clone());

    env.events().publish(
        (symbol_short!("upg_cmt"),),
        UpgradeCommittedEvent {
            wasm_hash: proposal.wasm_hash,
            proposal_id,
        },
    );
}

/// Returns a pending upgrade proposal by id, if it exists.
pub(crate) fn get_upgrade_proposal(env: &Env, proposal_id: u32) -> Option<UpgradeProposal> {
    env.storage()
        .persistent()
        .get(&AllowlistTokenKey::UpgradeProposal(proposal_id))
}

// ---------------------------------------------------------------------------
// Metadata
// ---------------------------------------------------------------------------

/// Returns the token metadata.
pub(crate) fn get_metadata(env: &Env) -> Metadata {
    env.storage()
        .instance()
        .get(&AllowlistTokenKey::Metadata)
        .expect("metadata not set")
}

/// Updates a metadata key/value pair. Must be called by the admin.
pub(crate) fn set_metadata(env: &Env, admin: Address, key: Symbol, value: String) {
    require_admin(env, &admin);

    if value.len() > MAX_METADATA_VALUE_LEN {
        panic!("metadata value too long");
    }

    let mut metadata = get_metadata(env);
    match key {
        k if k == symbol_short!("name") => metadata.name = value.clone(),
        k if k == symbol_short!("symbol") => metadata.symbol = value.clone(),
        _ => panic!("unsupported metadata key"),
    }

    env.storage()
        .instance()
        .set(&AllowlistTokenKey::Metadata, &metadata);

    env.events()
        .publish((symbol_short!("meta_set"),), MetadataUpdatedEvent { key, value });
}

// ---------------------------------------------------------------------------
// Error helpers
// ---------------------------------------------------------------------------

/// Converts an internal condition into a contract error.
pub(crate) fn admin_error(err: AllowlistTokenError) -> AllowlistTokenError {
    err
}