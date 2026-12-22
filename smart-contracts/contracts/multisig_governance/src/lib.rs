#![no_std]

//! # Multisig Governance Contract
//!
//! Implements M-of-N multisig governance for the AI-Net protocol. Authorised
//! signers propose on-chain actions, collect approvals, and execute once the
//! approval threshold is reached — provided execution falls within the
//! **48 h → 96 h** window after the proposal was created.
//!
//! ## Flow
//!
//! 1. **`initialize`** — configure the signer set and approval threshold
//!    (one-time, callable by any of the initial signers).
//! 2. **`propose`** — a signer submits a [`ProposalAction`]. The proposal
//!    starts with the proposer's implicit approval.
//! 3. **`approve`** — other signers add their approvals. Each signer may
//!    approve at most once per proposal.
//! 4. **`execute_proposal`** — any signer may execute once:
//!    - the threshold count of approvals has been collected, **and**
//!    - the current time is within
//!      `[created_at + 48 h, created_at + 96 h)`.
//!
//! ## Supported Actions
//!
//! * `UpgradeContract` — replace a target contract's WASM hash.
//! * `SetAdmin`        — transfer admin authority on a target contract.
//! * `PauseContract`   — pause or unpause a target contract.
//! * `SetFeeBps`       — update a fee (in basis points) on a target contract.
//!
//! ## Execution Window
//!
//! | Boundary        | Value   | Constant                       |
//! |-----------------|---------|-------------------------------|
//! | Earliest (open) | +48 h   | `EXECUTION_WINDOW_START_SECS`  |
//! | Latest (close)  | +96 h   | `EXECUTION_WINDOW_END_SECS`    |
//!
//! Calls to `execute_proposal` before the window opens **or** after it closes
//! revert with [`Error::ExecutionWindow`]. Calling on an already-executed
//! proposal reverts with [`Error::AlreadyExecuted`].

mod errors;
mod types;

pub use errors::Error;
pub use types::{
    DataKey, MultisigConfig, Proposal, ProposalAction, ProposalApprovedEvent,
    ProposalCreatedEvent, ProposalExecutedEvent, ProposalStatus, EXECUTION_WINDOW_END_SECS,
    EXECUTION_WINDOW_START_SECS, MAX_FEE_BPS,
};

use soroban_sdk::{contract, contractimpl, symbol_short, Address, Env};

// ─── TTL constants ────────────────────────────────────────────────────────────

/// Ledgers remaining below which we bump the TTL.
const TTL_THRESHOLD: u32 = 100_000;
/// Target TTL after extension (~31 days at 5 s/ledger).
const TTL_EXTEND_TO: u32 = 535_680;

// ─── Internal helpers ────────────────────────────────────────────────────────

fn extend_proposal_ttl(env: &Env, id: u64) {
    let key = DataKey::Proposal(id);
    if env.storage().persistent().has(&key) {
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
    }
}

fn load_config(env: &Env) -> Result<MultisigConfig, Error> {
    env.storage()
        .instance()
        .get(&DataKey::Config)
        .ok_or(Error::NotInitialized)
}

fn require_signer(config: &MultisigConfig, caller: &Address) -> Result<(), Error> {
    for signer in config.signers.iter() {
        if signer == *caller {
            return Ok(());
        }
    }
    Err(Error::Unauthorized)
}

fn load_proposal(env: &Env, id: u64) -> Result<Proposal, Error> {
    env.storage()
        .persistent()
        .get(&DataKey::Proposal(id))
        .ok_or(Error::NotFound)
}

fn save_proposal(env: &Env, proposal: &Proposal) {
    env.storage()
        .persistent()
        .set(&DataKey::Proposal(proposal.id), proposal);
    extend_proposal_ttl(env, proposal.id);
}

fn next_proposal_id(env: &Env) -> u64 {
    let count: u64 = env
        .storage()
        .instance()
        .get(&DataKey::ProposalCount)
        .unwrap_or(0)
        + 1;
    env.storage()
        .instance()
        .set(&DataKey::ProposalCount, &count);
    count
}

/// Validate a [`ProposalAction`] before recording it.
fn validate_action(action: &ProposalAction) -> Result<(), Error> {
    if let ProposalAction::SetFeeBps { fee_bps, .. } = action {
        if *fee_bps > MAX_FEE_BPS {
            return Err(Error::InvalidAction);
        }
    }
    Ok(())
}

// ─── Contract ────────────────────────────────────────────────────────────────

#[contract]
pub struct MultisigGovernanceContract;

#[contractimpl]
impl MultisigGovernanceContract {
    // ── Initialisation ───────────────────────────────────────────────────

    /// Configure the signer set and approval threshold. Callable exactly once.
    ///
    /// * `signers`   — non-empty list of authorised signer addresses.
    /// * `threshold` — number of approvals needed; must be in `[1, len(signers)]`.
    ///
    /// One of the signers must authorise the call so an external actor cannot
    /// initialize the contract without the participation of a legitimate signer.
    pub fn initialize(
        env: Env,
        signers: soroban_sdk::Vec<Address>,
        threshold: u32,
    ) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::Config) {
            return Err(Error::AlreadyInitialized);
        }

        if signers.is_empty() || threshold == 0 || threshold > signers.len() {
            return Err(Error::InvalidConfig);
        }

        // At least one signer must authorise the initialisation.
        let first = signers.get(0).unwrap();
        first.require_auth();

        let config = MultisigConfig { signers, threshold };
        env.storage().instance().set(&DataKey::Config, &config);
        env.storage()
            .instance()
            .set(&DataKey::ProposalCount, &0u64);

        Ok(())
    }

    // ── Proposal submission ──────────────────────────────────────────────

    /// Submit a new governance proposal. The `proposer` must be a configured
    /// signer and must authorise the call. The proposer's approval is recorded
    /// implicitly at proposal creation time.
    ///
    /// Returns the new proposal id. Emits `(msig, proposed)`.
    pub fn propose(
        env: Env,
        proposer: Address,
        action: ProposalAction,
    ) -> Result<u64, Error> {
        let config = load_config(&env)?;
        require_signer(&config, &proposer)?;
        proposer.require_auth();
        validate_action(&action)?;

        let id = next_proposal_id(&env);
        let now = env.ledger().timestamp();

        // Proposer's approval is implicit — record it immediately.
        let mut approvals = soroban_sdk::Vec::new(&env);
        approvals.push_back(proposer.clone());

        let proposal = Proposal {
            id,
            proposer: proposer.clone(),
            action: action.clone(),
            created_at: now,
            approvals,
            status: ProposalStatus::Pending,
        };
        save_proposal(&env, &proposal);

        env.events().publish(
            (symbol_short!("msig"), symbol_short!("proposed")),
            ProposalCreatedEvent {
                id,
                proposer,
                action,
                created_at: now,
                executable_after: now.saturating_add(EXECUTION_WINDOW_START_SECS),
                executable_until: now.saturating_add(EXECUTION_WINDOW_END_SECS),
            },
        );

        Ok(id)
    }

    // ── Approval ─────────────────────────────────────────────────────────

    /// Add a signer's approval to a pending proposal. Each signer may approve
    /// at most once. Emits `(msig, approved)`.
    pub fn approve(env: Env, signer: Address, proposal_id: u64) -> Result<(), Error> {
        let config = load_config(&env)?;
        require_signer(&config, &signer)?;
        signer.require_auth();

        let mut proposal = load_proposal(&env, proposal_id)?;

        if proposal.status != ProposalStatus::Pending {
            return Err(Error::AlreadyExecuted);
        }

        // Guard against duplicate approvals.
        for existing in proposal.approvals.iter() {
            if existing == signer {
                return Err(Error::AlreadyApproved);
            }
        }

        proposal.approvals.push_back(signer.clone());
        let approval_count = proposal.approvals.len();
        save_proposal(&env, &proposal);

        env.events().publish(
            (symbol_short!("msig"), symbol_short!("approved")),
            ProposalApprovedEvent {
                id: proposal_id,
                signer,
                approval_count,
                threshold: config.threshold,
            },
        );

        Ok(())
    }

    // ── Execution ────────────────────────────────────────────────────────

    /// Execute an approved proposal. Callable by any configured signer once:
    ///
    /// 1. At least `threshold` distinct signers have approved, **and**
    /// 2. The current ledger timestamp is within the execution window:
    ///    `[created_at + 48 h, created_at + 96 h)`.
    ///
    /// Reverts with [`Error::AlreadyExecuted`] if the proposal has already
    /// been executed, or [`Error::ExecutionWindow`] if timing constraints are
    /// not met.
    ///
    /// Emits `(msig, executed)` on success.
    pub fn execute_proposal(env: Env, executor: Address, proposal_id: u64) -> Result<(), Error> {
        let config = load_config(&env)?;
        require_signer(&config, &executor)?;
        executor.require_auth();

        let mut proposal = load_proposal(&env, proposal_id)?;

        // Duplicate execution guard.
        if proposal.status == ProposalStatus::Executed {
            return Err(Error::AlreadyExecuted);
        }

        // Threshold check.
        if proposal.approvals.len() < config.threshold {
            return Err(Error::ThresholdNotMet);
        }

        // Execution window check.
        let now = env.ledger().timestamp();
        let window_open = proposal.created_at.saturating_add(EXECUTION_WINDOW_START_SECS);
        let window_close = proposal.created_at.saturating_add(EXECUTION_WINDOW_END_SECS);
        if now < window_open || now >= window_close {
            return Err(Error::ExecutionWindow);
        }

        // Mark executed before dispatching to prevent re-entrancy.
        proposal.status = ProposalStatus::Executed;
        save_proposal(&env, &proposal);

        // Dispatch the action. In a production deployment each branch would
        // issue a cross-contract call. Here we emit the execution event which
        // serves as the authoritative on-chain record; callers (a router or
        // the target contracts themselves) listen for `(msig, executed)` and
        // apply the action. This keeps the governance contract stateless with
        // respect to the downstream contracts it governs and avoids tight
        // coupling that would require all target interfaces to be known at
        // compile time.
        env.events().publish(
            (symbol_short!("msig"), symbol_short!("executed")),
            ProposalExecutedEvent {
                id: proposal_id,
                action: proposal.action.clone(),
                executor,
            },
        );

        Ok(())
    }

    // ── View functions ──────────────────────────────────────────────────

    /// Return the current governance configuration.
    pub fn get_config(env: Env) -> Option<MultisigConfig> {
        env.storage().instance().get(&DataKey::Config)
    }

    /// Return the proposal record for `id`, if it exists.
    pub fn get_proposal(env: Env, id: u64) -> Option<Proposal> {
        env.storage().persistent().get(&DataKey::Proposal(id))
    }

    /// Return the total number of proposals submitted so far.
    pub fn get_proposal_count(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::ProposalCount)
            .unwrap_or(0)
    }

    /// Return whether `signer` has approved proposal `id`.
    pub fn has_approved(env: Env, proposal_id: u64, signer: Address) -> bool {
        let proposal: Option<Proposal> = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id));
        match proposal {
            None => false,
            Some(p) => p.approvals.iter().any(|a| a == signer),
        }
    }
}

#[cfg(test)]
mod test;
