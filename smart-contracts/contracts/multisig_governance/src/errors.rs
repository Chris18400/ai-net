//! # Multisig Governance Error Codes
//!
//! Every variant maps to a stable `u32` status code so off-chain callers can
//! branch on the numeric code without coupling to a specific SDK build.
//!
//! **Never renumber an existing variant** once the contract is deployed.

use soroban_sdk::contracterror;

/// Errors surfaced by the `multisig-governance` contract.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    /// The contract must be initialised before this operation.
    NotInitialized = 1,
    /// `initialize` has already been called.
    AlreadyInitialized = 2,
    /// The caller is not among the configured signers.
    Unauthorized = 3,
    /// The referenced proposal does not exist.
    NotFound = 4,
    /// The proposal has already been executed.
    AlreadyExecuted = 5,
    /// Execution attempted outside the 48–96 h window after proposal creation.
    ExecutionWindow = 6,
    /// The proposal has not yet collected enough signer approvals.
    ThresholdNotMet = 7,
    /// A signer has already approved this proposal.
    AlreadyApproved = 8,
    /// The signer list is empty or the threshold is invalid (0 or > signers).
    InvalidConfig = 9,
    /// Proposal action payload is invalid (e.g. fee_bps > 10 000).
    InvalidAction = 10,
}
