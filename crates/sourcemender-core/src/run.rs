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
        let proposal_fingerprint = self.pending_proposal_fingerprint(reviewed)?;
        self.transition(
            RunState::HealApproved,
            at,
            "operator approved the proposed repair",
            Some(proposal_fingerprint),
        )?;
        self.take_pending_after_decision()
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
        let proposal_fingerprint = self.pending_proposal_fingerprint(reviewed)?;
        self.transition(
            RunState::HealRejected,
            at,
            "operator rejected the proposed repair",
            Some(proposal_fingerprint),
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
mod tests {
    use super::*;
    use crate::brightdata::BoundedPrompt;
    use crate::contract::FieldName;
    use crate::issue::IssueCode;

    fn at(value: &str) -> UtcTimestamp {
        UtcTimestamp::parse(value).unwrap()
    }

    fn url() -> SourceUrl {
        SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap()
    }

    fn collector() -> CollectorId {
        CollectorId::parse("c_mpohus372o5tmid1jk").unwrap()
    }

    fn journal() -> RunJournal {
        RunJournal::new(
            RunId::parse("run-20260817-0001").unwrap(),
            "opportunity-hardware-grade",
            &url(),
            false,
            at("2026-08-17T12:00:00Z"),
        )
    }

    fn heal_request() -> HealRequest {
        HealRequest {
            collector_id: collector(),
            contract_id: "opportunity-hardware-grade".to_owned(),
            failing_fields: vec![FieldName::HardwarePrize],
            issue_codes: vec![IssueCode::ResearchFieldMissing],
            prompt: BoundedPrompt::heal_prompt("recover hardware_prize").unwrap(),
            verify_url: url(),
            requested_at: at("2026-08-17T12:01:00Z"),
        }
    }

    fn proposal(request: &HealRequest, response: &[u8]) -> HealProposal {
        HealProposal {
            collector_id: collector(),
            status: "awaiting_approval".to_owned(),
            next_step: None,
            response_fingerprint: Fingerprint::sha256(response),
            request_fingerprint: request.fingerprint(),
            proposed_at: at("2026-08-17T12:10:00Z"),
        }
    }

    /// Drive a journal to the point where a repair request awaits a proposal.
    fn awaiting_proposal() -> (RunJournal, HealRequest) {
        let mut journal = journal();
        journal
            .transition(RunState::Collected, at("2026-08-17T12:00:30Z"), "ran", None)
            .unwrap();
        journal
            .transition(
                RunState::ValidationFailed,
                at("2026-08-17T12:00:31Z"),
                "hardware_prize missing",
                None,
            )
            .unwrap();
        let request = heal_request();
        journal
            .request_heal(&request, at("2026-08-17T12:01:00Z"))
            .unwrap();
        (journal, request)
    }

    /// Drive a journal to the point where a repair is awaiting approval.
    fn awaiting_approval() -> (RunJournal, HealProposal) {
        let (mut journal, request) = awaiting_proposal();
        let proposal = proposal(&request, b"response-bytes");
        journal
            .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
            .unwrap();
        (journal, proposal)
    }

    /// Build a legal journal exactly at the event ceiling.
    fn full_journal() -> RunJournal {
        // Two collection events plus 85 six-event repair cycles = 512.
        let mut journal = journal();
        journal.max_heal_rounds = 85;
        journal
            .transition(RunState::Collected, at("2026-08-17T12:00:30Z"), "ran", None)
            .unwrap();
        journal
            .transition(
                RunState::ValidationFailed,
                at("2026-08-17T12:00:31Z"),
                "failed",
                None,
            )
            .unwrap();
        let request = heal_request();
        let proposal = proposal(&request, b"response-bytes");
        for _ in 0..85 {
            journal
                .request_heal(&request, at("2026-08-17T12:10:00Z"))
                .unwrap();
            journal
                .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
                .unwrap();
            journal
                .approve(proposal.fingerprint(), at("2026-08-17T12:10:00Z"))
                .unwrap();
            journal
                .transition(
                    RunState::Recollected,
                    at("2026-08-17T12:10:00Z"),
                    "reran",
                    None,
                )
                .unwrap();
            journal
                .transition(
                    RunState::ValidationFailed,
                    at("2026-08-17T12:10:00Z"),
                    "still failed",
                    None,
                )
                .unwrap();
        }
        assert_eq!(journal.events.len(), MAX_JOURNAL_EVENTS);
        journal
    }

    #[test]
    fn a_repair_can_never_be_applied_without_passing_through_approval() {
        // This is the load-bearing invariant of the whole feature.
        assert!(!RunState::ValidationFailed.allows(RunState::Recollected));
        assert!(!RunState::ValidationFailed.allows(RunState::HealApproved));
        assert!(!RunState::HealRequested.allows(RunState::HealApproved));
        assert!(!RunState::HealProposed.allows(RunState::HealApproved));
        assert!(RunState::AwaitingApproval.allows(RunState::HealApproved));
        assert!(RunState::HealApproved.allows(RunState::Recollected));
    }

    #[test]
    fn every_route_to_recollection_crosses_the_approval_boundary() {
        // Check the whole lifecycle graph, not just today's obvious direct
        // shortcuts. A future transition added anywhere in the table must not
        // create an indirect route around the operator decision.
        assert!(!path_exists_without(
            RunState::ValidationFailed,
            RunState::Recollected,
            RunState::AwaitingApproval,
        ));
        assert!(path_exists_without(
            RunState::ValidationFailed,
            RunState::Recollected,
            RunState::Exhausted,
        ));
    }

    fn path_exists_without(start: RunState, target: RunState, blocked: RunState) -> bool {
        let mut frontier = vec![start];
        let mut visited = Vec::new();

        while let Some(state) = frontier.pop() {
            if state == blocked || visited.contains(&state) {
                continue;
            }
            if state == target {
                return true;
            }
            visited.push(state);
            frontier.extend_from_slice(state.allowed_next());
        }
        false
    }

    #[test]
    fn the_happy_path_never_touches_the_repair_states() {
        let mut journal = journal();
        for (state, moment) in [
            (RunState::Collected, "2026-08-17T12:00:30Z"),
            (RunState::Validated, "2026-08-17T12:00:31Z"),
            (RunState::Accepted, "2026-08-17T12:00:32Z"),
            (RunState::Analyzed, "2026-08-17T12:02:00Z"),
            (RunState::Produced, "2026-08-17T12:09:00Z"),
        ] {
            journal.transition(state, at(moment), "step", None).unwrap();
        }
        assert_eq!(journal.state, RunState::Produced);
        assert!(journal.state.is_terminal());
        assert_eq!(journal.heal_rounds, 0);
        assert!(journal.pending_approval.is_none());
    }

    #[test]
    fn an_illegal_transition_is_refused_with_both_state_names() {
        let mut journal = journal();
        let error = journal
            .transition(RunState::Produced, at("2026-08-17T12:00:30Z"), "skip", None)
            .unwrap_err();
        assert_eq!(
            error,
            RunError::InvalidTransition {
                from: "prepared",
                to: "produced"
            }
        );
        assert_eq!(journal.state, RunState::Prepared);
    }

    #[test]
    fn a_transition_cannot_move_the_durable_timeline_backward() {
        let mut journal = journal();
        journal
            .transition(RunState::Collected, at("2026-08-17T12:00:30Z"), "ran", None)
            .unwrap();
        let before = journal.clone();

        let error = journal
            .transition(
                RunState::Validated,
                at("2026-08-17T12:00:29Z"),
                "backdated verdict",
                None,
            )
            .unwrap_err();

        assert_eq!(
            error,
            RunError::NonMonotonicTime {
                previous: at("2026-08-17T12:00:30Z"),
                next: at("2026-08-17T12:00:29Z"),
            }
        );
        assert_eq!(journal, before, "a refused timestamp must be atomic");

        journal
            .transition(
                RunState::Validated,
                at("2026-08-17T12:00:30Z"),
                "same-second verdict",
                None,
            )
            .unwrap();
    }

    #[test]
    fn event_detail_is_bounded_before_a_transition_mutates_the_journal() {
        let mut journal = journal();
        let before = journal.clone();
        let detail = "x".repeat(MAX_JOURNAL_EVENT_DETAIL_CHARS + 1);

        assert_eq!(
            journal
                .transition(
                    RunState::Collected,
                    at("2026-08-17T12:00:30Z"),
                    &detail,
                    None,
                )
                .unwrap_err(),
            RunError::EventDetailTooLong {
                actual: MAX_JOURNAL_EVENT_DETAIL_CHARS + 1,
                max: MAX_JOURNAL_EVENT_DETAIL_CHARS,
            }
        );
        assert_eq!(journal, before, "an oversized explanation must be atomic");
    }

    #[test]
    fn event_detail_cannot_persist_private_paths_or_credentials() {
        for (detail, expected) in [
            (
                "/home/operator/private/collector.json".to_owned(),
                RunError::EventDetailPrivatePath,
            ),
            (
                format!("worker returned {}{}", "sk-live", "A".repeat(16)),
                RunError::EventDetailSecret,
            ),
        ] {
            let mut journal = journal();
            let before = journal.clone();
            assert_eq!(
                journal
                    .transition(
                        RunState::Collected,
                        at("2026-08-17T12:00:30Z"),
                        &detail,
                        None,
                    )
                    .unwrap_err(),
                expected
            );
            assert_eq!(journal, before);
        }

        let public_slug = "source https://example.com/news/sk-group-and-nvidia";
        let mut journal = journal();
        journal
            .transition(
                RunState::Collected,
                at("2026-08-17T12:00:30Z"),
                public_slug,
                None,
            )
            .unwrap();
    }

    #[test]
    fn a_run_stops_at_the_approval_boundary_by_default() {
        let (journal, _) = awaiting_approval();
        assert_eq!(journal.state, RunState::AwaitingApproval);
        assert!(journal.state.is_paused());
        assert!(journal.pending_approval.is_some());
    }

    #[test]
    fn a_repair_request_must_belong_to_the_current_run() {
        let mut prepared = journal();
        prepared.collector_id = Some(collector());
        prepared
            .transition(RunState::Collected, at("2026-08-17T12:00:30Z"), "ran", None)
            .unwrap();
        prepared
            .transition(
                RunState::ValidationFailed,
                at("2026-08-17T12:00:31Z"),
                "failed",
                None,
            )
            .unwrap();

        let mut requests = Vec::new();
        let mut wrong_contract = heal_request();
        wrong_contract.contract_id = "opportunity-baseline".to_owned();
        requests.push(wrong_contract);

        let mut wrong_source = heal_request();
        wrong_source.verify_url = SourceUrl::parse("https://example.com/other").unwrap();
        requests.push(wrong_source);

        let mut wrong_collector = heal_request();
        wrong_collector.collector_id = CollectorId::parse("c_anothercollector01").unwrap();
        requests.push(wrong_collector);

        let mut future = heal_request();
        future.requested_at = at("2026-08-17T12:01:01Z");
        requests.push(future);

        for request in requests {
            let mut journal = prepared.clone();
            assert!(matches!(
                journal
                    .request_heal(&request, at("2026-08-17T12:01:00Z"))
                    .unwrap_err(),
                RunError::HealRequestMismatch { .. }
            ));
            assert_eq!(journal, prepared, "a refused request must be atomic");
        }
    }

    #[test]
    fn a_proposal_must_answer_the_recorded_request_and_collector() {
        let (mut journal, request) = awaiting_proposal();
        let before = journal.clone();

        let mut wrong_request = proposal(&request, b"response-bytes");
        wrong_request.request_fingerprint = Fingerprint::sha256(b"another request");
        assert!(matches!(
            journal
                .propose_heal(&wrong_request, at("2026-08-17T12:10:00Z"))
                .unwrap_err(),
            RunError::ProposalRequestMismatch { .. }
        ));
        assert_eq!(journal, before, "a refused proposal must be atomic");

        let mut wrong_collector = proposal(&request, b"response-bytes");
        wrong_collector.collector_id = CollectorId::parse("c_anothercollector01").unwrap();
        assert!(matches!(
            journal
                .propose_heal(&wrong_collector, at("2026-08-17T12:10:00Z"))
                .unwrap_err(),
            RunError::ProposalCollectorMismatch { .. }
        ));
        assert_eq!(journal, before, "a refused proposal must be atomic");
    }

    #[test]
    fn a_proposal_must_follow_its_request_and_precede_admission() {
        let (prepared, request) = awaiting_proposal();
        let mut proposals = Vec::new();

        let mut before_request = proposal(&request, b"response-bytes");
        before_request.proposed_at = at("2026-08-17T12:00:59Z");
        proposals.push(before_request);

        let mut after_admission = proposal(&request, b"response-bytes");
        after_admission.proposed_at = at("2026-08-17T12:10:01Z");
        proposals.push(after_admission);

        for proposal in proposals {
            let mut journal = prepared.clone();
            assert!(matches!(
                journal
                    .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
                    .unwrap_err(),
                RunError::ProposalTimeMismatch { .. }
            ));
            assert_eq!(journal, prepared, "a refused proposal must be atomic");
        }
    }

    #[test]
    fn a_proposal_with_unsafe_presentation_text_is_refused_atomically() {
        let (mut journal, request) = awaiting_proposal();
        let before = journal.clone();

        let mut unsafe_status = proposal(&request, b"response-bytes");
        unsafe_status.status = "awaiting\napproval".to_owned();
        assert_eq!(
            journal
                .propose_heal(&unsafe_status, at("2026-08-17T12:10:00Z"))
                .unwrap_err(),
            RunError::InvalidProposalText {
                field: "status",
                max: crate::heal::proposal::MAX_PROPOSAL_STATUS_CHARS,
            }
        );
        assert_eq!(journal, before);

        let mut long_hint = proposal(&request, b"response-bytes");
        long_hint.next_step =
            Some("x".repeat(crate::heal::proposal::MAX_PROPOSAL_NEXT_STEP_CHARS + 1));
        assert!(matches!(
            journal
                .propose_heal(&long_hint, at("2026-08-17T12:10:00Z"))
                .unwrap_err(),
            RunError::InvalidProposalText {
                field: "next_step",
                ..
            }
        ));
        assert_eq!(journal, before);
    }

    #[test]
    fn approval_must_match_the_proposal_that_was_reviewed() {
        let (mut journal, proposal) = awaiting_approval();
        let stale = Fingerprint::sha256(b"a proposal from an earlier run");
        let error = journal
            .approve(stale, at("2026-08-17T12:15:00Z"))
            .unwrap_err();
        assert!(matches!(error, RunError::StaleApproval { .. }));
        // The refusal must not have moved the run.
        assert_eq!(journal.state, RunState::AwaitingApproval);
        assert!(journal.pending_approval.is_some());

        let pending_collector_buffer = journal
            .pending_approval
            .as_ref()
            .unwrap()
            .collector_id
            .as_str()
            .as_ptr();
        let approved = journal
            .approve(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
            .unwrap();
        assert_eq!(journal.state, RunState::HealApproved);
        assert!(journal.pending_approval.is_none());
        assert_eq!(
            approved.collector_id.as_str().as_ptr(),
            pending_collector_buffer
        );
    }

    #[test]
    fn a_changed_collector_state_invalidates_a_pending_approval() {
        let (mut journal, _) = awaiting_approval();
        // Bright Data re-proposed against different response bytes.
        let replacement = proposal(&heal_request(), b"different-response-bytes");
        let error = journal
            .approve(replacement.fingerprint(), at("2026-08-17T12:16:00Z"))
            .unwrap_err();
        assert!(matches!(error, RunError::StaleApproval { .. }));
    }

    #[test]
    fn rejecting_a_repair_ends_the_run_without_changing_the_collector() {
        let (mut journal, proposal) = awaiting_approval();
        journal
            .reject(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
            .unwrap();
        assert_eq!(journal.state, RunState::HealRejected);
        assert!(journal.state.is_terminal());
        assert!(journal.pending_approval.is_none());
    }

    #[test]
    fn approving_when_nothing_is_pending_is_refused() {
        let mut journal = journal();
        let error = journal
            .approve(Fingerprint::sha256(b"x"), at("2026-08-17T12:15:00Z"))
            .unwrap_err();
        assert_eq!(error, RunError::NoPendingApproval);
    }

    #[test]
    fn the_repair_budget_is_one_round_by_default_and_is_enforced() {
        let (mut journal, proposal) = awaiting_approval();
        assert_eq!(journal.heal_rounds, 1);
        assert!(!journal.can_heal_again());

        journal
            .approve(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
            .unwrap();
        journal
            .transition(
                RunState::Recollected,
                at("2026-08-17T12:16:00Z"),
                "reran",
                None,
            )
            .unwrap();
        journal
            .transition(
                RunState::ValidationFailed,
                at("2026-08-17T12:16:01Z"),
                "still missing",
                None,
            )
            .unwrap();

        // A second repair must be refused rather than looping.
        let error = journal
            .request_heal(&heal_request(), at("2026-08-17T12:17:00Z"))
            .unwrap_err();
        assert_eq!(error, RunError::HealRoundsExhausted { max: 1 });
        assert_eq!(journal.heal_rounds, 1);
    }

    #[test]
    fn a_refused_repair_request_never_spends_a_round() {
        let request = heal_request();

        let mut wrong_state = journal();
        let before = wrong_state.clone();
        assert!(matches!(
            wrong_state
                .request_heal(&request, at("2026-08-17T12:01:00Z"))
                .unwrap_err(),
            RunError::InvalidTransition { .. }
        ));
        assert_eq!(wrong_state, before);

        let mut full = full_journal();
        full.max_heal_rounds += 1;
        let before = full.clone();
        assert_eq!(
            full.request_heal(&request, at("2026-08-17T12:10:00Z"))
                .unwrap_err(),
            RunError::JournalFull
        );
        assert_eq!(full, before);
    }

    #[test]
    fn a_raised_budget_permits_exactly_that_many_rounds() {
        let (mut journal, proposal) = awaiting_approval();
        journal.max_heal_rounds = 2;
        assert!(journal.can_heal_again());
        journal
            .approve(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
            .unwrap();
        journal
            .transition(
                RunState::Recollected,
                at("2026-08-17T12:16:00Z"),
                "reran",
                None,
            )
            .unwrap();
        journal
            .transition(
                RunState::ValidationFailed,
                at("2026-08-17T12:16:01Z"),
                "still missing",
                None,
            )
            .unwrap();
        journal
            .request_heal(&heal_request(), at("2026-08-17T12:17:00Z"))
            .unwrap();
        assert_eq!(journal.heal_rounds, 2);
        assert!(!journal.can_heal_again());
    }

    #[test]
    fn the_journal_survives_a_round_trip_so_a_run_can_resume() {
        let (journal, proposal) = awaiting_approval();
        let encoded = serde_json::to_vec(&journal).unwrap();
        let mut restored: RunJournal = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored, journal);
        assert_eq!(restored.state, RunState::AwaitingApproval);
        // The approval still matches after the interruption.
        restored
            .approve(proposal.fingerprint(), at("2026-08-17T13:00:00Z"))
            .unwrap();
        assert_eq!(restored.state, RunState::HealApproved);
    }

    #[test]
    fn resume_rejects_independently_edited_journal_fields() {
        let (journal, proposal) = awaiting_approval();
        let baseline = serde_json::to_value(&journal).unwrap();
        let mut cases = Vec::new();

        let mut schema = baseline.clone();
        schema["schema_version"] = serde_json::json!("sourcemender.research-run.v999");
        cases.push((schema, "schema version"));

        let mut over_budget = baseline.clone();
        over_budget["max_heal_rounds"] = serde_json::json!(0);
        cases.push((over_budget, "repair rounds exceed"));

        let mut sequence = baseline.clone();
        sequence["events"][0]["sequence"] = serde_json::json!(7);
        cases.push((sequence, "sequence numbers"));

        let mut illegal_transition = baseline.clone();
        illegal_transition["events"][0]["state"] = serde_json::json!("produced");
        cases.push((illegal_transition, "illegal state transition"));

        let mut state = baseline.clone();
        state["state"] = serde_json::json!("produced");
        cases.push((state, "final event"));

        let mut timestamp = baseline.clone();
        timestamp["events"][1]["at"] = serde_json::json!("2026-08-17T11:59:00Z");
        cases.push((timestamp, "timestamps move backward"));

        let mut updated_at = baseline.clone();
        updated_at["updated_at"] = serde_json::json!("2026-08-17T12:09:59Z");
        cases.push((updated_at, "updated_at"));

        let mut rounds = baseline.clone();
        rounds["heal_rounds"] = serde_json::json!(0);
        cases.push((rounds, "round count"));

        let mut missing_collector = baseline.clone();
        missing_collector["collector_id"] = serde_json::Value::Null;
        cases.push((missing_collector, "no collector identity"));

        let mut missing_identity = baseline.clone();
        missing_identity["events"][2]["fingerprint"] = serde_json::Value::Null;
        cases.push((missing_identity, "missing its content identity"));

        let mut pending = baseline.clone();
        pending["pending_approval"] = serde_json::Value::Null;
        cases.push((pending, "no pending proposal"));

        let mut other_collector = baseline.clone();
        other_collector["pending_approval"]["collector_id"] =
            serde_json::json!("c_sourcemenderdemo01");
        cases.push((other_collector, "different collector"));

        let mut proposal_outside_run = baseline.clone();
        proposal_outside_run["pending_approval"]["proposed_at"] =
            serde_json::json!("2026-08-17T11:59:59Z");
        cases.push((proposal_outside_run, "outside the journal"));

        let mut different_proposal = baseline.clone();
        different_proposal["pending_approval"]["proposal_fingerprint"] =
            serde_json::json!(Fingerprint::sha256(b"other proposal"));
        cases.push((different_proposal, "does not match the final event"));

        let mut different_request = baseline.clone();
        different_request["pending_approval"]["request_fingerprint"] =
            serde_json::json!(Fingerprint::sha256(b"other request"));
        cases.push((different_request, "does not match its repair request"));

        let mut early_proposal = baseline.clone();
        early_proposal["pending_approval"]["proposed_at"] =
            serde_json::json!("2026-08-17T12:00:59Z");
        cases.push((early_proposal, "predates its repair request"));

        let mut pending_outside_state = journal.clone();
        let pending_approval = pending_outside_state.pending_approval.clone();
        pending_outside_state
            .approve(proposal.fingerprint(), at("2026-08-17T12:10:00Z"))
            .unwrap();
        pending_outside_state.pending_approval = pending_approval;
        cases.push((
            serde_json::to_value(pending_outside_state).unwrap(),
            "pending outside the approval state",
        ));

        let mut private_detail = baseline.clone();
        private_detail["events"][0]["detail"] =
            serde_json::json!("read /home/operator/private/collector.json");
        cases.push((private_detail, "private absolute path"));

        let mut unknown = baseline;
        unknown["operator_note"] = serde_json::json!("not part of v1");
        cases.push((unknown, "unknown field"));

        let mut unknown_event = serde_json::to_value(&journal).unwrap();
        unknown_event["events"][0]["operator_note"] = serde_json::json!("not part of v1");
        cases.push((unknown_event, "unknown field"));

        let mut unknown_approval = serde_json::to_value(&journal).unwrap();
        unknown_approval["pending_approval"]["operator_note"] = serde_json::json!("not part of v1");
        cases.push((unknown_approval, "unknown field"));

        for (encoded, expected) in cases {
            let error = serde_json::from_value::<RunJournal>(encoded).unwrap_err();
            assert!(
                error.to_string().contains(expected),
                "expected {expected:?} in {error}"
            );
        }
    }

    #[test]
    fn the_journal_records_no_private_path_and_no_full_source_url() {
        let (journal, _) = awaiting_approval();
        let encoded = String::from_utf8(serde_json::to_vec(&journal).unwrap()).unwrap();
        assert!(!encoded.contains("/home/"));
        assert!(encoded.contains("wemakedevs.org/hackathons"));
        // The origin is kept for recognisability; the full URL is not.
        assert!(!encoded.contains("https://www.wemakedevs.org/hackathons/scrape-verse"));
    }

    #[test]
    fn the_event_log_is_bounded() {
        let mut journal = journal();
        journal
            .transition(RunState::Collected, at("2026-08-17T12:00:30Z"), "ran", None)
            .unwrap();
        // Fill the log with legal self-referential churn.
        journal.events.resize(
            MAX_JOURNAL_EVENTS,
            RunEvent {
                sequence: 0,
                state: RunState::Collected,
                at: at("2026-08-17T12:00:30Z"),
                detail: "filler".to_owned(),
                fingerprint: None,
            },
        );
        let error = journal
            .transition(RunState::Validated, at("2026-08-17T12:00:31Z"), "ok", None)
            .unwrap_err();
        assert_eq!(error, RunError::JournalFull);
    }

    #[test]
    fn an_oversized_persisted_event_log_is_refused_on_resume() {
        let mut journal = full_journal();
        journal.events.push(RunEvent {
            sequence: u32::try_from(MAX_JOURNAL_EVENTS).unwrap(),
            state: RunState::HealRequested,
            at: at("2026-08-17T12:10:00Z"),
            detail: "one event too many".to_owned(),
            fingerprint: Some(Fingerprint::sha256(b"request")),
        });

        let encoded = serde_json::to_vec(&journal).unwrap();
        let error = serde_json::from_slice::<RunJournal>(&encoded).unwrap_err();
        assert!(error.to_string().contains("512-event limit"));

        journal.events.pop();
        let encoded = serde_json::to_vec(&journal).unwrap();
        assert_eq!(
            serde_json::from_slice::<RunJournal>(&encoded)
                .unwrap()
                .events
                .len(),
            MAX_JOURNAL_EVENTS
        );
    }

    #[test]
    fn an_oversized_persisted_event_detail_is_refused_on_resume() {
        let mut journal = journal();
        journal
            .transition(
                RunState::Collected,
                at("2026-08-17T12:00:30Z"),
                "x".repeat(MAX_JOURNAL_EVENT_DETAIL_CHARS),
                None,
            )
            .unwrap();
        journal.events[0].detail.push('x');
        let encoded = serde_json::to_vec(&journal).unwrap();

        let error = serde_json::from_slice::<RunJournal>(&encoded).unwrap_err();
        assert!(error.to_string().contains("event detail"));

        journal.events[0]
            .detail
            .truncate(MAX_JOURNAL_EVENT_DETAIL_CHARS);
        let encoded = serde_json::to_vec(&journal).unwrap();
        assert!(serde_json::from_slice::<RunJournal>(&encoded).is_ok());
    }

    #[test]
    fn proposal_recording_is_atomic_at_the_event_limit() {
        let mut journal = journal();
        journal
            .transition(RunState::Collected, at("2026-08-17T12:00:30Z"), "ran", None)
            .unwrap();
        journal
            .transition(
                RunState::ValidationFailed,
                at("2026-08-17T12:00:31Z"),
                "hardware_prize missing",
                None,
            )
            .unwrap();
        let request = heal_request();
        journal
            .request_heal(&request, at("2026-08-17T12:01:00Z"))
            .unwrap();
        journal.events.resize(
            MAX_JOURNAL_EVENTS - 1,
            RunEvent {
                sequence: 0,
                state: RunState::HealRequested,
                at: at("2026-08-17T12:01:00Z"),
                detail: "filler".to_owned(),
                fingerprint: None,
            },
        );
        let before = journal.clone();

        let error = journal
            .propose_heal(
                &proposal(&request, b"response-bytes"),
                at("2026-08-17T12:10:00Z"),
            )
            .unwrap_err();

        assert_eq!(error, RunError::JournalFull);
        assert_eq!(journal, before, "a refused proposal must change no state");
    }

    #[test]
    fn terminal_states_have_no_successors() {
        for state in [
            RunState::Produced,
            RunState::Exhausted,
            RunState::HealRejected,
        ] {
            assert!(state.is_terminal());
            assert!(state.allowed_next().is_empty());
        }
    }

    #[test]
    fn every_state_reads_as_plain_language_for_the_demo() {
        let (journal, _) = awaiting_approval();
        let lines = journal.progress_lines();
        assert_eq!(lines.len(), journal.events.len());
        assert!(lines[0].starts_with("[1/"));
        assert!(lines
            .iter()
            .any(|line| line.contains("Waiting for your approval")));
    }

    #[test]
    fn progress_label_capitalization_handles_empty_and_unicode_text() {
        assert_eq!(capitalize(""), "");
        assert_eq!(capitalize("waiting for approval"), "Waiting for approval");
        assert_eq!(capitalize("ßeta"), "SSeta");
    }

    #[test]
    fn every_state_has_stable_wire_text_and_human_text() {
        assert_eq!(RunState::all().len(), 14);
        for state in RunState::all() {
            assert_eq!(
                serde_json::to_string(state).unwrap(),
                format!("\"{}\"", state.as_str())
            );
            assert!(!state.summary().trim().is_empty());
        }
    }

    #[test]
    fn run_ids_reject_path_shaped_text() {
        for value in [
            "run-20260817-0001",
            "  run-20260817-0001  ",
            "../escape",
            "  ../escape  ",
            "run/nested",
            "short",
            "-leading-dash-is-flag-shaped",
        ] {
            assert_eq!(
                RunId::text_is_admissible(value),
                RunId::parse(value).is_ok()
            );
        }
        assert!(RunId::parse("run-20260817-0001").is_ok());
        assert_eq!(
            RunId::parse("  run-20260817-0001  ").unwrap().as_str(),
            "run-20260817-0001"
        );
        assert!(RunId::parse("../escape").is_err());
        assert_eq!(
            RunId::parse("  ../escape  ").unwrap_err(),
            RunError::InvalidRunId {
                value: "../escape".to_owned()
            }
        );
        assert!(RunId::parse("run/nested").is_err());
        assert!(RunId::parse("short").is_err());
        assert!(RunId::parse("-leading-dash-is-flag-shaped").is_err());
    }

    #[test]
    fn run_ids_offer_standard_text_interfaces() {
        let run_id: RunId = "run-20260817-0001".parse().unwrap();
        let encoded = serde_json::to_string(&run_id).unwrap();
        let decoded: RunId = serde_json::from_str(&encoded).unwrap();

        assert_eq!(run_id.to_string(), run_id.as_ref());
        assert_eq!(decoded, run_id);
        assert_eq!(encoded, r#""run-20260817-0001""#);
    }
}
