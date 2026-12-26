# Security Policy

## Scope

These contracts are compliance-critical primitives meant for real issuers.
In scope for a security report:

- Anything that lets a transfer go through despite the sender or recipient
  being denylisted, not allowlisted, or in a disallowed jurisdiction.
- Anything that lets a non-admin/non-issuer bypass `require_auth()` and
  mutate allowlist, denylist, or jurisdiction state.
- Anything that causes incorrect or missing compliance events, in a way
  that would hide a compliance-relevant state change from off-chain
  monitoring.

Out of scope: issues in the example contracts under `/examples` that don't
affect the primitives themselves, and purely cosmetic/documentation issues
(please file those as a regular GitHub issue instead).

## Contract upgradeability

The following contracts expose an upgrade path:

- `allowlist-token` and `denylist-gate`: the admin must propose an upgrade,
  then wait until its configured ledger delay has elapsed before committing
  it. A pending upgrade can be cancelled by the admin during the delay.
- `jurisdiction-flag`: the issuer must call `propose_upgrade`, wait at least
  17,280 ledgers (~1 day), then call `commit_upgrade`. The issuer can cancel a
  pending proposal during the delay.

Soroban keeps the contract ID and its instance and persistent storage when
the Wasm is replaced. This includes the admin or issuer and compliance state
stored under compatible keys. An upgrade does not migrate, reinterpret, or
repair storage: the new code must remain compatible with existing key and
value types, or provide and invoke an explicit migration. In
`allowlist-token`, `denylist-gate`, and `jurisdiction-flag`, the
pending-upgrade record is removed when an upgrade is committed; it is not
carried forward as a pending action.
The previous Wasm is not retained as an automatic rollback target, and a
failed migration or incompatible schema requires a separately deployed
corrective upgrade.

Other contracts in this repository do not currently expose an upgrade
entrypoint. Review a contract's authorization and storage compatibility
before relying on an upgrade path for production deployments.

## Timelocked upgrades

### Why upgrade delays exist

A timelock turns an upgrade from a single irreversible action into a
two-step process: propose, then commit after a delay. The delay is not
meant to stop a determined admin; it exists so that everyone who depends
on the contract has time to notice and react. Specifically, it provides:

- **A review window for admins and users.** The pending proposal is
  visible on-chain before it takes effect, so operators, integrators, and
  holders can inspect the new Wasm, diff its behaviour, and confirm it
  matches what was announced.
- **Detection of malicious or mistaken upgrades.** A compromised or
  careless admin key produces a visible pending proposal rather than an
  immediate change. Monitoring can alert on any `propose_upgrade` call,
  and the admin can cancel during the delay if the proposal was not
  authorized.
- **Emergency response and a user exit window.** If a proposal is
  harmful, users and integrators have time to pause integrations, move
  balances, or prepare a response before the new code is live. The
  previous Wasm is not retained as an automatic rollback target, so this
  window is the main opportunity to act before an incompatible or
  hostile upgrade lands.
- **Coordination with audits.** A delay gives auditors and reviewers time
  to examine the new code and for findings to be addressed before the
  upgrade is committed, instead of after.

### Recommended minimum delays

The contracts enforce a configured ledger delay; the values below are
recommended minimums for operators choosing that configuration. Ledger
time is approximate (about 5 seconds per ledger on Stellar mainnet), so
size delays in ledgers with margin.

| Deployment tier | Recommended minimum delay | Rationale |
| --- | --- | --- |
| Local / unit tests | Any value (often 0–10 ledgers) | Fast iteration only; never use for shared environments. |
| Testnet / staging | 17,280 ledgers (~1 day) | Enough for a full review cycle and to exercise the propose/cancel/commit flow. |
| Mainnet, low value | 17,280 ledgers (~1 day) | Matches the `jurisdiction-flag` default; a minimum for any production deployment. |
| Mainnet, high value | 7 days or more (e.g. 120,960 ledgers) | Gives integrators and holders a realistic exit and response window. |
| Mainnet, systemically important | 14 days or more, with published notice | Allows external audit, coordinated disclosure, and staged rollout. |

Higher-value deployments should use higher minimums. A delay shorter
than the time it takes your monitoring to page a human and that human to
investigate is effectively no delay at all.

### Interaction with admin and multisig controls

The timelock complements, and does not replace, key management:

- The delay only helps if `propose_upgrade` and `cancel_upgrade` are
  themselves protected. Use a multisig or threshold signer for the admin
  or issuer role so no single key can both propose and commit.
- A multisig that can propose and commit within the delay window offers
  little protection. Require a separate approval (or a second signer
  quorum) at commit time, after the delay has elapsed.
- Monitor `propose_upgrade` events independently of the admin team. The
  value of the window depends on someone other than the proposer seeing
  the proposal.
- Remember that the pending-upgrade record is cleared on commit and is
  not carried forward; a cancelled or committed proposal must be
  re-proposed from scratch.

### Reviewer checklist for the review window

When a pending upgrade appears, reviewers should confirm:

- [ ] The proposal was expected and matches a published changelog or
      announcement.
- [ ] The new Wasm hash matches the reviewed build artifact.
- [ ] Storage keys and value types remain compatible, or an explicit
      migration is included and tested.
- [ ] Authorization checks (`require_auth()`, admin/issuer gating) are
      unchanged or strengthened.
- [ ] Compliance events are still emitted for every relevant state
      change.
- [ ] The delay configured on the contract meets the minimum for the
      deployment tier above.
- [ ] Integrators and users have been notified and have time to act
      before the commit ledger.
- [ ] A rollback or corrective-upgrade plan exists, since the previous
      Wasm is not retained.

See [docs/upgrade-safety-checklist.md](docs/upgrade-safety-checklist.md)
for the full upgrade review procedure and
[docs/pre-mainnet-checklist.md](docs/pre-mainnet-checklist.md) for the
pre-launch checks that cover upgrade configuration.

## Reporting a vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Report privately via [GitHub Security Advisories](https://github.com/stellar-compliance-kit/compliance-primitives/security/advisories/new)
for this repository. Include the affected contract(s), a description of
the issue, and steps to reproduce if possible.

## What to expect

Our targets, measured in business days from when we receive a report:

- **Acknowledgement:** within 3 business days.
- **Triage and severity assessment:** within 7 business days. We will tell
  you whether we consider the report valid and its severity.
- **Fix or mitigation:** critical issues within 30 days, high-severity issues
  within 60 days, other valid issues within 90 days. Complex fixes that
  need more time are communicated to you with a revised date.
- **Status updates:** at least every 14 days until the issue is resolved.

We will coordinate disclosure timing with you before publishing anything.
By default, public disclosure happens once a fix is released, or 90 days
after the report if no fix is available, whichever comes first. We will
credit reporters in the advisory unless you ask us not to.
