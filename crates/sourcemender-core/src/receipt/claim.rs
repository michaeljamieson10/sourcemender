//! Conservative pre-verification claims derived from one receipt.
//!
//! A receipt can describe a coherent recovery before independent replay, but
//! it cannot make that recovery verified. These predicates intentionally stay
//! narrower than the complete proof in [`crate::verify_run`].

use super::{RunReceipt, RECEIPT_SCHEMA_VERSION};
use crate::brightdata::ApprovalDecision;
use crate::run::RunState;

impl RunReceipt {
    /// Whether this receipt carries an internally consistent live self-heal claim.
    ///
    /// The claim requires live mode, a failed first verdict, a bounded repair,
    /// the request/proposal identities, an approval bound to that exact
    /// proposal, and a passing verdict against the unchanged contract. This is
    /// deliberately stricter than merely seeing a successful final status.
    /// Independent evidence still has to pass [`crate::verify_run`] before a
    /// presentation can call the claim verified.
    #[must_use]
    pub fn proves_live_self_heal(&self) -> bool {
        self.has_live_recovery_envelope()
            && self.repair_claim_fits_v1()
            && self.has_consistent_approval()
            && self.validation_chain_proves_recovery()
    }

    /// Whether the outer receipt identifies one completed live collector run.
    fn has_live_recovery_envelope(&self) -> bool {
        self.schema_version == RECEIPT_SCHEMA_VERSION
            && matches!(self.mode, super::RunMode::Live)
            && matches!(
                self.final_state,
                RunState::Accepted | RunState::Analyzed | RunState::Produced
            )
            && self.collector_id.is_some()
            && self.started_at <= self.completed_at
    }

    /// Whether v1 can represent every repair round and its request identity.
    const fn repair_claim_fits_v1(&self) -> bool {
        self.heal_rounds > 0
            && self.heal_rounds <= super::MAX_RECEIPT_HEAL_ROUNDS
            && self.heal_rounds <= self.max_heal_rounds
            && self.max_heal_rounds <= super::MAX_RECEIPT_HEAL_ROUNDS
            && self.heal_request_fingerprint.is_some()
    }

    /// Whether the recorded approval belongs to this run and exact proposal.
    fn has_consistent_approval(&self) -> bool {
        self.approval.as_ref().is_some_and(|approval| {
            matches!(approval.decision, ApprovalDecision::Approve)
                && self.heal_proposal_fingerprint == Some(approval.proposal_fingerprint)
                && approval.decided_at >= self.started_at
                && approval.decided_at <= self.completed_at
        })
    }

    /// Whether the compact before/after summaries describe a real recovery.
    fn validation_chain_proves_recovery(&self) -> bool {
        self.initial_validation
            .as_ref()
            .zip(self.final_validation.as_ref())
            .is_some_and(|(initial, final_validation)| {
                !initial.status.passed()
                    && !initial.issue_codes.is_empty()
                    && final_validation.status.passed()
                    && final_validation.record_count > 0
                    && final_validation.issue_codes.is_empty()
                    && final_validation.failing_fields.is_empty()
                    && initial.payload_fingerprint != final_validation.payload_fingerprint
                    && self.schema_remained_stable()
            })
    }

    /// Whether the repaired output kept the same contract as the failed one.
    ///
    /// Schema stability is the promise that lets downstream stages stay
    /// oblivious to the repair, so it is asserted rather than assumed.
    #[must_use]
    pub fn schema_remained_stable(&self) -> bool {
        match (&self.initial_validation, &self.final_validation) {
            (Some(initial), Some(final_validation)) => {
                initial.contract_id == self.contract_id
                    && final_validation.contract_id == self.contract_id
            }
            _ => false,
        }
    }
}
