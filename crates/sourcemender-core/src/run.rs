//! The resumable run state machine.
//!
//! Self-healing is only trustworthy if the sequence is explicit. Scattered
//! booleans cannot answer "was this repair approved, by whom, against which
//! proposal, and how many rounds have we already burned?" — a state machine
//! with a durable journal can, and can answer it again after a Ctrl-C.
//!
//! Two invariants matter most:
//!
//! 1. A validation failure can never reach a repaired state without passing
//!    through an explicit approval.
//! 2. An approval is bound to the exact proposal fingerprint it was issued
//!    for, so a stale decision cannot be replayed against different collector
//!    state.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::CollectorId;
use crate::heal::{HealProposal, HealRequest};
use crate::opportunity::SourceUrl;

mod error;
mod id;
mod persistence;
mod state;

pub use error::RunError;
pub use id::RunId;
pub use state::RunState;

/// Schema identifier written into each durable run journal.
pub const JOURNAL_SCHEMA_VERSION: &str = "sourcemender.research-run.v1";

/// Repairs allowed per run before the workflow stops and asks for a human.
///
/// One by default: if a single targeted repair did not fix it, retrying the
/// same automated loop is how you burn credits and end up trusting a scraper
/// that was never actually fixed.
pub const DEFAULT_MAX_HEAL_ROUNDS: u32 = 1;

/// A hostile or looping run must not grow the journal without bound.
pub const MAX_JOURNAL_EVENTS: usize = 512;
/// One event should explain a transition, not embed an unbounded worker log.
pub const MAX_JOURNAL_EVENT_DETAIL_CHARS: usize = 4_096;

/// One durable step in the run's history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunEvent {
    /// Zero-based append order within the journal.
    pub sequence: u32,
    /// State entered by this event.
    pub state: RunState,
    /// UTC time of the transition.
    pub at: UtcTimestamp,
    /// Bounded operator-facing reason for the transition.
    #[serde(deserialize_with = "persistence::deserialize_event_detail")]
    pub detail: String,
    /// Content identity associated with the transition, when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Fingerprint>,
}

/// A repair that has been proposed and is waiting for a decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingApproval {
    /// Collector whose repair awaits a decision.
    pub collector_id: CollectorId,
    /// Request the proposal claims to answer.
    pub request_fingerprint: Fingerprint,
    /// Exact proposal identity the decision must present.
    pub proposal_fingerprint: Fingerprint,
    /// UTC time at which Bright Data proposed the repair.
    pub proposed_at: UtcTimestamp,
}

/// The durable record of one collect → validate → (heal → approve) → produce run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunJournal {
    /// Version of the persisted journal shape.
    pub schema_version: String,
    /// Path-safe identity of this run.
    pub run_id: RunId,
    /// Extraction contract used throughout the run.
    pub contract_id: String,
    /// Custom collector assigned to the run, once known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collector_id: Option<CollectorId>,
    /// Privacy-safe stand-in for the source URL.
    pub source_url_fingerprint: Fingerprint,
    /// `host/first-path-segment` — recognisable on screen, no query string.
    pub source_origin: String,
    /// Current lifecycle state.
    pub state: RunState,
    /// Repair rounds already requested and charged to the budget.
    pub heal_rounds: u32,
    /// Maximum repair rounds allowed for this run.
    pub max_heal_rounds: u32,
    /// True when this run replayed fixtures instead of calling Bright Data.
    pub fixture_mode: bool,
    /// Content-bound repair proposal waiting for a decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_approval: Option<PendingApproval>,
    /// Bounded append-only transition history.
    pub events: Vec<RunEvent>,
    /// UTC time at which the journal was created.
    pub created_at: UtcTimestamp,
    /// UTC time of the most recent transition.
    pub updated_at: UtcTimestamp,
}

impl RunJournal {
    /// Create a prepared journal bound to one contract and source identity.
    #[must_use]
    pub fn new(
        run_id: RunId,
        contract_id: impl Into<String>,
        source_url: &SourceUrl,
        fixture_mode: bool,
        at: UtcTimestamp,
    ) -> Self {
        Self {
            schema_version: JOURNAL_SCHEMA_VERSION.to_owned(),
            run_id,
            contract_id: contract_id.into(),
            collector_id: None,
            source_url_fingerprint: source_url.fingerprint(),
            source_origin: source_url.display_origin(),
            state: RunState::Prepared,
            heal_rounds: 0,
            max_heal_rounds: DEFAULT_MAX_HEAL_ROUNDS,
            fixture_mode,
            pending_approval: None,
            events: Vec::new(),
            created_at: at,
            updated_at: at,
        }
    }

    /// Move to `next`, recording why.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::InvalidTransition`] when the lifecycle graph has no
    /// edge to `next`, [`RunError::JournalFull`] at the event ceiling, or
    /// [`RunError::NonMonotonicTime`] when `at` moves the timeline backward,
    /// or a detail error when the explanation is unbounded or unsafe to
    /// persist.
    pub fn transition(
        &mut self,
        next: RunState,
        at: UtcTimestamp,
        detail: impl AsRef<str>,
        fingerprint: Option<Fingerprint>,
    ) -> Result<(), RunError> {
        self.transition_detail(next, at, Cow::Borrowed(detail.as_ref()), fingerprint)
    }

    /// Record an internally assembled explanation without copying it again.
    fn transition_owned(
        &mut self,
        next: RunState,
        at: UtcTimestamp,
        detail: String,
        fingerprint: Option<Fingerprint>,
    ) -> Result<(), RunError> {
        self.transition_detail(next, at, Cow::Owned(detail), fingerprint)
    }

    /// One admission-and-mutation path for borrowed and already owned detail.
    fn transition_detail(
        &mut self,
        next: RunState,
        at: UtcTimestamp,
        detail: Cow<'_, str>,
        fingerprint: Option<Fingerprint>,
    ) -> Result<(), RunError> {
        self.ensure_transition(next)?;
        self.ensure_event_capacity(1)?;
        if at < self.updated_at {
            return Err(RunError::NonMonotonicTime {
                previous: self.updated_at,
                next: at,
            });
        }
        persistence::validate_event_detail(&detail)?;
        let sequence = u32::try_from(self.events.len()).map_err(|_| RunError::JournalFull)?;
        self.events.push(RunEvent {
            sequence,
            state: next,
            at,
            detail: detail.into_owned(),
            fingerprint,
        });
        self.state = next;
        self.updated_at = at;
        Ok(())
    }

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
        self.transition_owned(
            RunState::HealRequested,
            at,
            format!(
                "requested repair of {} field(s)",
                request.failing_fields.len()
            ),
            Some(request.fingerprint()),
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
        self.transition_owned(
            RunState::HealProposed,
            at,
            format!("Bright Data reported status {}", proposal.status),
            Some(proposal_fingerprint),
        )?;
        self.transition(
            RunState::AwaitingApproval,
            at,
            "stopped for explicit approval",
            Some(proposal_fingerprint),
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

    fn ensure_transition(&self, next: RunState) -> Result<(), RunError> {
        if self.state.allows(next) {
            Ok(())
        } else {
            Err(RunError::InvalidTransition {
                from: self.state.as_str(),
                to: next.as_str(),
            })
        }
    }

    fn ensure_event_capacity(&self, additional: usize) -> Result<(), RunError> {
        if self.events.len().saturating_add(additional) <= MAX_JOURNAL_EVENTS {
            Ok(())
        } else {
            Err(RunError::JournalFull)
        }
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
        self.record_decision(
            reviewed,
            at,
            RunState::HealApproved,
            "operator approved the proposed repair",
        )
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
        self.record_decision(
            reviewed,
            at,
            RunState::HealRejected,
            "operator rejected the proposed repair",
        )
    }

    /// Bind either operator decision to the proposal before recording it.
    fn record_decision(
        &mut self,
        reviewed: Fingerprint,
        at: UtcTimestamp,
        next: RunState,
        detail: &'static str,
    ) -> Result<PendingApproval, RunError> {
        let proposal_fingerprint = self.pending_proposal_fingerprint(reviewed)?;
        self.transition(next, at, detail, Some(proposal_fingerprint))?;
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

    /// Whether another repair round is still available.
    #[must_use]
    pub const fn can_heal_again(&self) -> bool {
        self.heal_rounds < self.max_heal_rounds
    }

    /// A numbered progress view for the demo, one line per step taken.
    #[must_use]
    pub fn progress_lines(&self) -> Vec<String> {
        let total = self.events.len();
        self.events
            .iter()
            .enumerate()
            .map(|(index, event)| {
                format!(
                    "[{}/{}] {}",
                    index + 1,
                    total,
                    capitalize(event.state.summary())
                )
            })
            .collect()
    }
}

fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut capitalized = String::with_capacity(value.len());
    capitalized.extend(first.to_uppercase());
    capitalized.push_str(chars.as_str());
    capitalized
}

#[cfg(test)]
mod tests;
