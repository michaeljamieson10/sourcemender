//! Content-bound repair proposal and decision transitions.

use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use super::{PendingApproval, RunError, RunJournal, RunState};
use crate::heal::{HealProposal, HealRequest};

/// One operator decision and the durable event meaning it must produce.
#[derive(Clone, Copy)]
enum RepairDecisionTransition {
    Approve,
    Reject,
}

impl RepairDecisionTransition {
    const fn state(self) -> RunState {
        match self {
            Self::Approve => RunState::HealApproved,
            Self::Reject => RunState::HealRejected,
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Self::Approve => "operator approved the proposed repair",
            Self::Reject => "operator rejected the proposed repair",
        }
    }
}

impl RunJournal {
    /// Durably reserve one repair round before the remote request can run.
    ///
    /// Spending at journal admission makes crash-and-resume fail closed: once
    /// intent to call Bright Data is recorded, a restart cannot unknowingly
    /// issue the same repair again under the same round.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::HealRequestMismatch`] when the request names another
    /// contract, source, collector, or run-time window,
    /// [`RunError::HealRoundsExhausted`] when no repair remains, or a transition
    /// error if the journal cannot enter the requested state.
    pub fn request_heal(
        &mut self,
        request: &HealRequest,
        at: UtcTimestamp,
    ) -> Result<(), RunError> {
        self.ensure_heal_request_lineage(request, at)?;
        if self.heal_rounds >= self.max_heal_rounds {
            return Err(RunError::HealRoundsExhausted {
                max: self.max_heal_rounds,
            });
        }
        self.transition_content_owned(
            RunState::HealRequested,
            at,
            format!(
                "requested repair of {} field(s)",
                request.failing_fields.len()
            ),
            request.fingerprint(),
        )?;
        // The round is reserved when intent becomes durable, before the effect
        // layer runs. A transport failure therefore also remains spent; an
        // operator must make any recovery deliberate instead of a resume
        // silently duplicating paid remote work.
        self.heal_rounds += 1;
        self.collector_id = Some(request.collector_id.clone());
        Ok(())
    }

    /// Refuse a repair assembled from another run before spending its budget.
    fn ensure_heal_request_lineage(
        &self,
        request: &HealRequest,
        at: UtcTimestamp,
    ) -> Result<(), RunError> {
        let mismatch = |reason| RunError::HealRequestMismatch { reason };
        if request.contract_id != self.contract_id {
            return Err(mismatch("contract identity differs"));
        }
        if request.verify_url.fingerprint() != self.source_url_fingerprint {
            return Err(mismatch("verification URL differs"));
        }
        if self
            .collector_id
            .as_ref()
            .is_some_and(|collector| collector != &request.collector_id)
        {
            return Err(mismatch("collector identity differs"));
        }
        if request.requested_at < self.created_at || request.requested_at > at {
            return Err(mismatch("request time falls outside the run"));
        }
        Ok(())
    }

    /// Record the proposal and stop at the approval boundary.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::ProposalRequestMismatch`] or
    /// [`RunError::ProposalCollectorMismatch`] when the proposal does not answer
    /// the repair this journal requested, [`RunError::HealRequestIdentityMissing`]
    /// when that request has no recorded identity, [`RunError::ProposalTimeMismatch`]
    /// when proposal time violates the run timeline, or
    /// [`RunError::InvalidProposalText`] when status or next-step text is not
    /// bounded and terminal-safe. Returns a transition or capacity error if
    /// the journal cannot atomically enter both
    /// [`RunState::HealProposed`] and [`RunState::AwaitingApproval`].
    pub fn propose_heal(
        &mut self,
        proposal: &HealProposal,
        at: UtcTimestamp,
    ) -> Result<(), RunError> {
        // Proposal recording is one logical boundary expressed as two events.
        // Reserve both slots before changing state so a nearly full journal can
        // never stop at `HealProposed` without its matching approval boundary.
        self.ensure_transition(RunState::HealProposed)?;
        self.ensure_event_capacity(2)?;
        if let Some(violation) = proposal.text_violation() {
            return Err(RunError::InvalidProposalText {
                field: violation.field,
                max: violation.max_chars,
            });
        }
        self.check_proposal_lineage(proposal, at)?;
        let proposal_fingerprint = proposal.fingerprint();
        self.transition_content_owned(
            RunState::HealProposed,
            at,
            format!("Bright Data reported status {}", proposal.status),
            proposal_fingerprint,
        )?;
        self.transition_content(
            RunState::AwaitingApproval,
            at,
            "stopped for explicit approval",
            proposal_fingerprint,
        )?;
        self.pending_approval = Some(PendingApproval {
            collector_id: proposal.collector_id.clone(),
            request_fingerprint: proposal.request_fingerprint,
            proposal_fingerprint,
            proposed_at: proposal.proposed_at,
        });
        Ok(())
    }

    /// Refuse a remote proposal that is not bound to this run's pending repair.
    fn check_proposal_lineage(
        &self,
        proposal: &HealProposal,
        at: UtcTimestamp,
    ) -> Result<(), RunError> {
        let request_event = self
            .events
            .last()
            .filter(|event| event.state == RunState::HealRequested)
            .ok_or(RunError::HealRequestIdentityMissing)?;
        let expected_request = request_event
            .fingerprint
            .ok_or(RunError::HealRequestIdentityMissing)?;
        if proposal.request_fingerprint != expected_request {
            return Err(RunError::ProposalRequestMismatch {
                expected: expected_request.short(12),
                actual: proposal.request_fingerprint.short(12),
            });
        }

        let Some(expected_collector) = self.collector_id.as_ref() else {
            return Err(RunError::HealRequestIdentityMissing);
        };
        if proposal.collector_id != *expected_collector {
            return Err(RunError::ProposalCollectorMismatch {
                expected: expected_collector.as_str().to_owned(),
                actual: proposal.collector_id.as_str().to_owned(),
            });
        }
        if proposal.proposed_at < request_event.at {
            return Err(RunError::ProposalTimeMismatch {
                reason: "proposal predates its request",
            });
        }
        if proposal.proposed_at > at {
            return Err(RunError::ProposalTimeMismatch {
                reason: "proposal postdates its admission",
            });
        }
        Ok(())
    }

    /// Approve the pending repair.
    ///
    /// The caller must present the fingerprint of the proposal it reviewed. A
    /// mismatch means the collector state moved on since then, and the stale
    /// decision is refused rather than silently applied.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::NoPendingApproval`] when no proposal is pending,
    /// [`RunError::StaleApproval`] when `reviewed` does not match it, or a
    /// transition error when approval cannot be recorded.
    pub fn approve(
        &mut self,
        reviewed: Fingerprint,
        at: UtcTimestamp,
    ) -> Result<PendingApproval, RunError> {
        self.record_decision(reviewed, at, RepairDecisionTransition::Approve)
    }

    /// Reject the pending repair. The collector is left unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::NoPendingApproval`] when no proposal is pending,
    /// [`RunError::StaleApproval`] when `reviewed` does not match it, or a
    /// transition error when rejection cannot be recorded.
    pub fn reject(
        &mut self,
        reviewed: Fingerprint,
        at: UtcTimestamp,
    ) -> Result<PendingApproval, RunError> {
        self.record_decision(reviewed, at, RepairDecisionTransition::Reject)
    }

    /// Bind either operator decision to the proposal before recording it.
    fn record_decision(
        &mut self,
        reviewed: Fingerprint,
        at: UtcTimestamp,
        decision: RepairDecisionTransition,
    ) -> Result<PendingApproval, RunError> {
        let proposal_fingerprint = self.pending_proposal_fingerprint(reviewed)?;
        self.transition_content(
            decision.state(),
            at,
            decision.detail(),
            proposal_fingerprint,
        )?;
        self.take_pending_after_decision()
    }

    /// Validate a decision before mutating the journal, borrowing the pending
    /// record until the transition succeeds.
    fn pending_proposal_fingerprint(&self, reviewed: Fingerprint) -> Result<Fingerprint, RunError> {
        let pending = self
            .pending_approval
            .as_ref()
            .ok_or(RunError::NoPendingApproval)?;
        if pending.proposal_fingerprint != reviewed {
            return Err(RunError::StaleApproval {
                expected: pending.proposal_fingerprint.short(12),
                actual: reviewed.short(12),
            });
        }
        Ok(pending.proposal_fingerprint)
    }

    /// Move the approved/rejected record to the caller after its transition.
    ///
    /// The decision path established that this value exists, and
    /// [`Self::transition`] never changes it. Moving it here keeps the journal
    /// atomic on transition failure without cloning collector identity text.
    fn take_pending_after_decision(&mut self) -> Result<PendingApproval, RunError> {
        self.pending_approval
            .take()
            .ok_or(RunError::NoPendingApproval)
    }
}
