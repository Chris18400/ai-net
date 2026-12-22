//! # Multisig Governance Types
//!
//! Data structures, constants, storage keys, and event payloads for the
//! Multisig Governance contract.
//!
//! ## Proposal Lifecycle
//!
//! ```text
//! propose()  →  approve() (M-of-N signers)  →  execute_proposal()
//!     ↓                                               ↓
//! [Pending] ──────────────────────────────→  [Executed]
//! ```
//!
//! ## Execution Window
//!
//! A proposal is executable only within:
//!   `[created_at + EXECUTION_WINDOW_START_SECS, created_at + EXECUTION_WINDOW_END_SECS)`
//!
//! That is 48 h after creation (earliest) through 96 h after creation (latest).
//! Attempts outside this window revert with [`Error::ExecutionWindow`].
//!
//! ## Supported Actions
//!
//! | Variant            | Description                                   |
//! |--------------------|-----------------------------------------------|
//! | `UpgradeContract`  | Replace the WASM hash of a target contract    |
//! | `SetAdmin`         | Transfer admin authority to a new address     |
//! | `PauseContract`    | Toggle the paused flag on a target contract   |
//! | `SetFeeBps`        | Update a fee expressed in basis points        |

use soroban_sdk::{contracttype, Address, BytesN, Vec};

// ─── Execution window constants ───────────────────────────────────────────────

/// Earliest moment a proposal may be executed (48 h in seconds).
pub const EXECUTION_WINDOW_START_SECS: u64 = 48 * 3_600; // 172_800

/// Latest moment a proposal may be executed (96 h in seconds).
pub const EXECUTION_WINDOW_END_SECS: u64 = 96 * 3_600; // 345_600

/// Maximum valid fee in basis points (100 %).
pub const MAX_FEE_BPS: u32 = 10_000;

// ─── Actions ─────────────────────────────────────────────────────────────────

/// The on-chain action that will be carried out when a proposal is executed.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProposalAction {
    /// Upgrade the WASM of `target` to the supplied hash.
    UpgradeContract {
        target: Address,
        new_wasm_hash: BytesN<32>,
    },
    /// Set `target`'s administrator to `new_admin`.
    SetAdmin {
        target: Address,
        new_admin: Address,
    },
    /// Pause or unpause `target`.
    PauseContract { target: Address, paused: bool },
    /// Update the fee (in basis points) on `target`.
    SetFeeBps { target: Address, fee_bps: u32 },
}

// ─── Proposal ────────────────────────────────────────────────────────────────

/// Lifecycle state of a multisig proposal.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ProposalStatus {
    /// Collecting signer approvals; not yet executed.
    Pending = 0,
    /// Threshold met and `execute_proposal` succeeded.
    Executed = 1,
}

/// On-chain multisig governance proposal record.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Proposal {
    /// Monotonic proposal identifier (starts at 1).
    pub id: u64,
    /// Address that submitted the proposal (must be a signer).
    pub proposer: Address,
    /// The action to execute when the proposal passes.
    pub action: ProposalAction,
    /// Ledger timestamp when the proposal was created.
    pub created_at: u64,
    /// Addresses that have approved this proposal so far.
    pub approvals: Vec<Address>,
    /// Current lifecycle state.
    pub status: ProposalStatus,
}

// ─── Configuration ───────────────────────────────────────────────────────────

/// Governance configuration: signer set and approval threshold.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MultisigConfig {
    /// Ordered list of authorised signer addresses (no duplicates).
    pub signers: Vec<Address>,
    /// Minimum number of distinct signer approvals required to execute.
    pub threshold: u32,
}

// ─── Storage keys ────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    /// Singleton governance configuration (`MultisigConfig`).
    Config,
    /// Monotonic proposal counter (`u64`).
    ProposalCount,
    /// [`Proposal`] record keyed by proposal id.
    Proposal(u64),
}

// ─── Event payloads ──────────────────────────────────────────────────────────

/// Emitted by `propose` when a new proposal is recorded.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProposalCreatedEvent {
    pub id: u64,
    pub proposer: Address,
    pub action: ProposalAction,
    pub created_at: u64,
    /// Earliest timestamp at which execution is allowed.
    pub executable_after: u64,
    /// Latest timestamp at which execution is allowed.
    pub executable_until: u64,
}

/// Emitted by `approve` when a signer adds their approval.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProposalApprovedEvent {
    pub id: u64,
    pub signer: Address,
    /// Number of approvals collected so far.
    pub approval_count: u32,
    /// Threshold required for execution.
    pub threshold: u32,
}

/// Emitted by `execute_proposal` on successful execution.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProposalExecutedEvent {
    pub id: u64,
    pub action: ProposalAction,
    pub executor: Address,
}
