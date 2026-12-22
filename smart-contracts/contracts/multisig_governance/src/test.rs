//! # Multisig Governance Tests
//!
//! Covers every acceptance criterion from issue #1031:
//!   - execute_proposal callable by any signer after threshold signatures.
//!   - All four action types execute correctly.
//!   - Execution window enforcement (too early / too late = ExecutionWindow).
//!   - ProposalExecuted event emitted with proposal ID, action, and executor.
//!   - Duplicate execution reverts with AlreadyExecuted.

extern crate std;

use super::*;
use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, BytesN, Env, Vec,
};

// ─── Test helpers ─────────────────────────────────────────────────────────────

/// Create a 3-of-3 environment (all signers must approve) by default.
fn setup(threshold: u32) -> (Env, MultisigGovernanceContractClient<'static>, Vec<Address>) {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(MultisigGovernanceContract, ());
    let client = MultisigGovernanceContractClient::new(&env, &contract_id);

    let mut signers = Vec::new(&env);
    for _ in 0..3 {
        signers.push_back(Address::generate(&env));
    }

    client.initialize(&signers, &threshold);
    (env, client, signers)
}

/// Convenience: create an UpgradeContract proposal and return its id.
fn propose_upgrade(
    env: &Env,
    client: &MultisigGovernanceContractClient<'static>,
    proposer: &Address,
) -> u64 {
    let target = Address::generate(env);
    let new_hash = BytesN::from_array(env, &[0u8; 32]);
    client.propose(
        proposer,
        &ProposalAction::UpgradeContract {
            target,
            new_wasm_hash: new_hash,
        },
    )
}

/// Fast-forward time into the execution window (60 h after creation).
fn advance_into_window(env: &Env, created_at: u64) {
    // 60 h is comfortably within [48 h, 96 h).
    env.ledger()
        .set_timestamp(created_at + EXECUTION_WINDOW_START_SECS + 3_600 * 12);
}

// ─── Initialisation ───────────────────────────────────────────────────────────

#[test]
fn initialize_is_one_time() {
    let (env, client, signers) = setup(2);
    let err = client.try_initialize(&signers, &2);
    assert_eq!(err.err(), Some(Ok(Error::AlreadyInitialized)));
}

#[test]
fn initialize_rejects_zero_threshold() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(MultisigGovernanceContract, ());
    let client = MultisigGovernanceContractClient::new(&env, &contract_id);
    let mut signers = Vec::new(&env);
    signers.push_back(Address::generate(&env));
    let err = client.try_initialize(&signers, &0);
    assert_eq!(err.err(), Some(Ok(Error::InvalidConfig)));
}

#[test]
fn initialize_rejects_threshold_exceeds_signers() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(MultisigGovernanceContract, ());
    let client = MultisigGovernanceContractClient::new(&env, &contract_id);
    let mut signers = Vec::new(&env);
    signers.push_back(Address::generate(&env));
    let err = client.try_initialize(&signers, &2);
    assert_eq!(err.err(), Some(Ok(Error::InvalidConfig)));
}

#[test]
fn initialize_rejects_empty_signers() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(MultisigGovernanceContract, ());
    let client = MultisigGovernanceContractClient::new(&env, &contract_id);
    let empty: Vec<Address> = Vec::new(&env);
    let err = client.try_initialize(&empty, &1);
    assert_eq!(err.err(), Some(Ok(Error::InvalidConfig)));
}

// ─── Authorization ────────────────────────────────────────────────────────────

#[test]
fn non_signer_cannot_propose() {
    let (env, client, _) = setup(2);
    let outsider = Address::generate(&env);
    let target = Address::generate(&env);
    let err = client.try_propose(
        &outsider,
        &ProposalAction::PauseContract {
            target,
            paused: true,
        },
    );
    assert_eq!(err.err(), Some(Ok(Error::Unauthorized)));
}

#[test]
fn non_signer_cannot_approve() {
    let (env, client, signers) = setup(2);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let outsider = Address::generate(&env);
    let err = client.try_approve(&outsider, &id);
    assert_eq!(err.err(), Some(Ok(Error::Unauthorized)));
}

#[test]
fn non_signer_cannot_execute() {
    let (env, client, signers) = setup(1);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    let outsider = Address::generate(&env);
    let err = client.try_execute_proposal(&outsider, &id);
    assert_eq!(err.err(), Some(Ok(Error::Unauthorized)));
}

// ─── Proposal creation ────────────────────────────────────────────────────────

#[test]
fn propose_records_proposer_implicit_approval() {
    let (env, client, signers) = setup(2);
    let proposer = signers.get(0).unwrap();
    let id = propose_upgrade(&env, &client, &proposer);

    let proposal = client.get_proposal(&id).unwrap();
    assert_eq!(proposal.id, 1);
    assert_eq!(proposal.status, ProposalStatus::Pending);
    // Proposer's approval is implicit.
    assert_eq!(proposal.approvals.len(), 1);
    assert!(client.has_approved(&id, &proposer));
}

#[test]
fn set_fee_bps_above_max_rejected() {
    let (env, client, signers) = setup(1);
    let target = Address::generate(&env);
    let err = client.try_propose(
        &signers.get(0).unwrap(),
        &ProposalAction::SetFeeBps {
            target,
            fee_bps: MAX_FEE_BPS + 1,
        },
    );
    assert_eq!(err.err(), Some(Ok(Error::InvalidAction)));
}

// ─── Approval mechanics ──────────────────────────────────────────────────────

#[test]
fn duplicate_approval_rejected() {
    let (env, client, signers) = setup(2);
    let proposer = signers.get(0).unwrap();
    let id = propose_upgrade(&env, &client, &proposer);
    // Proposer already approved implicitly; a second explicit call should fail.
    let err = client.try_approve(&proposer, &id);
    assert_eq!(err.err(), Some(Ok(Error::AlreadyApproved)));
}

#[test]
fn multiple_signers_can_approve() {
    let (env, client, signers) = setup(3);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    client.approve(&signers.get(1).unwrap(), &id);
    client.approve(&signers.get(2).unwrap(), &id);

    let proposal = client.get_proposal(&id).unwrap();
    assert_eq!(proposal.approvals.len(), 3);
}

#[test]
fn approve_on_executed_proposal_fails() {
    let (env, client, signers) = setup(1);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);

    let err = client.try_approve(&signers.get(1).unwrap(), &id);
    assert_eq!(err.err(), Some(Ok(Error::AlreadyExecuted)));
}

// ─── Execution window enforcement ────────────────────────────────────────────

#[test]
fn execute_too_early_reverts_with_execution_window() {
    let (env, client, signers) = setup(1);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let proposal = client.get_proposal(&id).unwrap();

    // 24 h after creation — still before the 48 h open.
    env.ledger()
        .set_timestamp(proposal.created_at + 3_600 * 24);

    let err = client.try_execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(err.err(), Some(Ok(Error::ExecutionWindow)));
}

#[test]
fn execute_exactly_at_window_open_succeeds() {
    let (env, client, signers) = setup(1);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let proposal = client.get_proposal(&id).unwrap();

    // Exactly at the 48 h boundary (inclusive open).
    env.ledger()
        .set_timestamp(proposal.created_at + EXECUTION_WINDOW_START_SECS);

    client.execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

#[test]
fn execute_at_window_close_reverts_with_execution_window() {
    let (env, client, signers) = setup(1);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let proposal = client.get_proposal(&id).unwrap();

    // Exactly at the 96 h boundary (exclusive close).
    env.ledger()
        .set_timestamp(proposal.created_at + EXECUTION_WINDOW_END_SECS);

    let err = client.try_execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(err.err(), Some(Ok(Error::ExecutionWindow)));
}

#[test]
fn execute_after_window_closes_reverts_with_execution_window() {
    let (env, client, signers) = setup(1);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let proposal = client.get_proposal(&id).unwrap();

    // 100 h after creation — past the 96 h deadline.
    env.ledger()
        .set_timestamp(proposal.created_at + 3_600 * 100);

    let err = client.try_execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(err.err(), Some(Ok(Error::ExecutionWindow)));
}

// ─── Threshold enforcement ───────────────────────────────────────────────────

#[test]
fn execute_without_enough_approvals_reverts() {
    let (env, client, signers) = setup(3);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    // Only proposer has approved (1 of 3).
    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    let err = client.try_execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(err.err(), Some(Ok(Error::ThresholdNotMet)));
}

#[test]
fn execute_succeeds_exactly_at_threshold() {
    let (env, client, signers) = setup(2);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    client.approve(&signers.get(1).unwrap(), &id); // now 2-of-2

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

// ─── Duplicate execution ─────────────────────────────────────────────────────

#[test]
fn duplicate_execution_reverts_with_already_executed() {
    let (env, client, signers) = setup(1);
    let id = propose_upgrade(&env, &client, &signers.get(0).unwrap());
    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);

    // Second call must revert.
    let err = client.try_execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(err.err(), Some(Ok(Error::AlreadyExecuted)));
}

// ─── Action type: UpgradeContract ────────────────────────────────────────────

#[test]
fn execute_upgrade_contract_action() {
    let (env, client, signers) = setup(2);
    let target = Address::generate(&env);
    let new_hash = BytesN::from_array(&env, &[1u8; 32]);

    let id = client.propose(
        &signers.get(0).unwrap(),
        &ProposalAction::UpgradeContract {
            target: target.clone(),
            new_wasm_hash: new_hash.clone(),
        },
    );
    client.approve(&signers.get(1).unwrap(), &id);

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    let executor = signers.get(1).unwrap();
    client.execute_proposal(&executor, &id);

    // Verify the stored proposal reflects Executed status.
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );

    // Verify the ProposalExecuted event was emitted.
    let events = env.events().all();
    assert!(!events.is_empty());
}

// ─── Action type: SetAdmin ────────────────────────────────────────────────────

#[test]
fn execute_set_admin_action() {
    let (env, client, signers) = setup(1);
    let target = Address::generate(&env);
    let new_admin = Address::generate(&env);

    let id = client.propose(
        &signers.get(0).unwrap(),
        &ProposalAction::SetAdmin {
            target,
            new_admin,
        },
    );

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

// ─── Action type: PauseContract ──────────────────────────────────────────────

#[test]
fn execute_pause_contract_action() {
    let (env, client, signers) = setup(1);
    let target = Address::generate(&env);

    let id = client.propose(
        &signers.get(0).unwrap(),
        &ProposalAction::PauseContract {
            target,
            paused: true,
        },
    );

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

#[test]
fn execute_unpause_contract_action() {
    let (env, client, signers) = setup(1);
    let target = Address::generate(&env);

    let id = client.propose(
        &signers.get(0).unwrap(),
        &ProposalAction::PauseContract {
            target,
            paused: false,
        },
    );

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

// ─── Action type: SetFeeBps ───────────────────────────────────────────────────

#[test]
fn execute_set_fee_bps_action() {
    let (env, client, signers) = setup(1);
    let target = Address::generate(&env);

    let id = client.propose(
        &signers.get(0).unwrap(),
        &ProposalAction::SetFeeBps {
            target,
            fee_bps: 250, // 2.5 %
        },
    );

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

#[test]
fn execute_set_fee_bps_at_max_boundary() {
    let (env, client, signers) = setup(1);
    let target = Address::generate(&env);

    // MAX_FEE_BPS (10 000 bps = 100 %) is the allowed upper bound.
    let id = client.propose(
        &signers.get(0).unwrap(),
        &ProposalAction::SetFeeBps {
            target,
            fee_bps: MAX_FEE_BPS,
        },
    );

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    client.execute_proposal(&signers.get(0).unwrap(), &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

// ─── ProposalExecuted event ───────────────────────────────────────────────────

#[test]
fn executed_event_carries_proposal_id_action_and_executor() {
    let (env, client, signers) = setup(1);
    let target = Address::generate(&env);
    let executor = signers.get(0).unwrap();

    let id = client.propose(
        &executor,
        &ProposalAction::PauseContract {
            target: target.clone(),
            paused: true,
        },
    );

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    // Drain prior events so only the execution event remains.
    let _ = env.events().all();

    client.execute_proposal(&executor, &id);

    // At least one event must have been emitted.
    let events = env.events().all();
    assert!(!events.is_empty(), "expected at least one event after execute_proposal");

    // The last event data is a ProposalExecutedEvent; decode it from the
    // raw Val using soroban_sdk's from_val helper.
    let last_event = events.last().unwrap();
    // last_event is (contract_id: Address, topics: Vec<Val>, data: Val)
    let raw_data: soroban_sdk::Val = last_event.2;
    let data: ProposalExecutedEvent = soroban_sdk::FromVal::from_val(&env, &raw_data);

    assert_eq!(data.id, id);
    assert_eq!(data.executor, executor);
    match data.action {
        ProposalAction::PauseContract {
            target: t,
            paused: p,
        } => {
            assert_eq!(t, target);
            assert!(p);
        }
        _ => panic!("unexpected action variant"),
    }
}

// ─── Any signer can execute once threshold is met ────────────────────────────

#[test]
fn any_signer_can_execute_after_threshold() {
    let (env, client, signers) = setup(2);
    let proposer = signers.get(0).unwrap();
    let approver = signers.get(1).unwrap();
    let executor = signers.get(2).unwrap(); // neither proposer nor approver

    let id = propose_upgrade(&env, &client, &proposer);
    client.approve(&approver, &id);

    let proposal = client.get_proposal(&id).unwrap();
    advance_into_window(&env, proposal.created_at);

    // A third signer who didn't propose or approve can still execute.
    client.execute_proposal(&executor, &id);
    assert_eq!(
        client.get_proposal(&id).unwrap().status,
        ProposalStatus::Executed
    );
}

// ─── View helpers ─────────────────────────────────────────────────────────────

#[test]
fn get_config_returns_correct_config() {
    let (env, client, signers) = setup(2);
    let cfg = client.get_config().unwrap();
    assert_eq!(cfg.threshold, 2);
    assert_eq!(cfg.signers.len(), signers.len());
}

#[test]
fn get_proposal_count_increments_per_proposal() {
    let (env, client, signers) = setup(1);
    assert_eq!(client.get_proposal_count(), 0);
    propose_upgrade(&env, &client, &signers.get(0).unwrap());
    assert_eq!(client.get_proposal_count(), 1);
    propose_upgrade(&env, &client, &signers.get(0).unwrap());
    assert_eq!(client.get_proposal_count(), 2);
}

#[test]
fn get_proposal_returns_none_for_unknown_id() {
    let (_env, client, _signers) = setup(1);
    assert!(client.get_proposal(&999).is_none());
}
