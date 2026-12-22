# Governance Guide

This document describes how the **Multisig Governance** contract (`multisig_governance`) works, how to deploy and configure it, and how to execute an on-chain governance action end-to-end.

---

## 1. Overview

The `multisig_governance` contract implements M-of-N multisig governance for the AI-Net protocol. A configurable set of signers can propose, approve, and execute on-chain administrative actions once a quorum threshold is reached — subject to a mandatory time window that prevents hasty or stale execution.

---

## 2. Supported Actions

| Action             | Description                                                |
|--------------------|------------------------------------------------------------|
| `UpgradeContract`  | Replace the WASM hash of a target contract.                |
| `SetAdmin`         | Transfer admin authority on a target contract.             |
| `PauseContract`    | Pause or unpause a target contract.                        |
| `SetFeeBps`        | Update a fee (basis points, max 10 000) on a target contract. |

---

## 3. Execution Window

A proposal is executable **only within the following window** after the ledger timestamp at creation time:

| Boundary         | Offset        | Constant                      |
|------------------|---------------|-------------------------------|
| Earliest (open)  | +48 hours     | `EXECUTION_WINDOW_START_SECS` |
| Latest (close)   | +96 hours     | `EXECUTION_WINDOW_END_SECS`   |

Calling `execute_proposal` before 48 h or at / after 96 h returns `Error::ExecutionWindow`.

---

## 4. Proposal Lifecycle

```
propose()   →  approve() (M-of-N signers)  →  execute_proposal()
    ↓                                               ↓
[Pending] ──────────────────────────────→  [Executed]
```

1. **`initialize(signers, threshold)`** — one-time setup. The first signer in the list must authorise the call.
2. **`propose(proposer, action)`** — a signer submits a `ProposalAction`. The proposer's approval is recorded implicitly.
3. **`approve(signer, proposal_id)`** — additional signers add approvals. Each signer may approve at most once.
4. **`execute_proposal(executor, proposal_id)`** — any signer executes once the approval count reaches `threshold` and the execution window is open. Reverts with `Error::AlreadyExecuted` on a second call.

---

## 5. Events

| Event topic[1]  | Topic[2]    | Data type               | Trigger                   |
|-----------------|-------------|-------------------------|---------------------------|
| `msig`          | `proposed`  | `ProposalCreatedEvent`  | `propose()`               |
| `msig`          | `approved`  | `ProposalApprovedEvent` | `approve()`               |
| `msig`          | `executed`  | `ProposalExecutedEvent` | `execute_proposal()`      |

### `ProposalExecutedEvent` fields

| Field      | Type              | Description                                    |
|------------|-------------------|------------------------------------------------|
| `id`       | `u64`             | Proposal identifier.                           |
| `action`   | `ProposalAction`  | The action that was executed.                  |
| `executor` | `Address`         | The signer that called `execute_proposal`.     |

---

## 6. Error Reference

| Error              | Code | Description                                                   |
|--------------------|------|---------------------------------------------------------------|
| `NotInitialized`   | 1    | Contract has not been initialised yet.                        |
| `AlreadyInitialized` | 2  | `initialize` was already called.                              |
| `Unauthorized`     | 3    | Caller is not a configured signer.                            |
| `NotFound`         | 4    | Proposal id does not exist.                                   |
| `AlreadyExecuted`  | 5    | Proposal has already been executed.                           |
| `ExecutionWindow`  | 6    | Execution is outside the 48–96 h window.                      |
| `ThresholdNotMet`  | 7    | Insufficient approvals collected.                             |
| `AlreadyApproved`  | 8    | This signer already approved the proposal.                    |
| `InvalidConfig`    | 9    | Signer list is empty, or threshold is 0 or exceeds signers.   |
| `InvalidAction`    | 10   | Action payload is invalid (e.g. `fee_bps > 10 000`).          |

---

## 7. Quickstart

```rust
// 1. Deploy and initialise (3-of-5 multisig)
client.initialize(&signers_vec, &3);

// 2. Signer A proposes a fee change
let proposal_id = client.propose(
    &signer_a,
    &ProposalAction::SetFeeBps { target, fee_bps: 250 },
);

// 3. Signers B and C approve
client.approve(&signer_b, &proposal_id);
client.approve(&signer_c, &proposal_id);

// 4. Wait 48+ hours, then any signer executes
client.execute_proposal(&signer_a, &proposal_id);
```

---

## 8. Security Notes

- **Re-entrancy**: the proposal status is set to `Executed` before the `ProposalExecuted` event is emitted, preventing re-entrancy via event listeners.
- **Loose coupling**: the governance contract emits a `ProposalExecuted` event rather than directly calling target contracts. Downstream contracts (or an off-chain router) listen for this event and apply the action. This avoids hard-coding target contract interfaces and limits the blast radius of a governance bug.
- **Signer set changes**: to rotate signers or change the threshold, deploy a new governance contract and migrate. There is no upgrade path within a single instance by design.
