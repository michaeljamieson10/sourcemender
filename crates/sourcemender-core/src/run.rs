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

#![deny(missing_docs)]

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::CollectorId;
use crate::heal::{HealProposal, HealRequest};
use crate::opportunity::SourceUrl;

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

/// Where a run currently sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Configured, nothing executed yet.
    Prepared,
    /// A collector run returned bytes.
    Collected,
    /// Those bytes were deterministically rejected.
    ValidationFailed,
    /// A bounded repair was asked for.
    HealRequested,
    /// Bright Data answered with a proposal.
    HealProposed,
    /// Stopped, waiting for an explicit decision. The demo's judgment moment.
    AwaitingApproval,
    /// The proposal was approved.
    HealApproved,
    /// The proposal was rejected; the collector is unchanged.
    HealRejected,
    /// The repaired collector ran again.
    Recollected,
    /// Output satisfies the contract.
    Validated,
    /// The document was persisted as canonical.
    Accepted,
    /// The DGX produced its analysis.
    Analyzed,
    /// Narration and render completed.
    Produced,
    /// The heal budget ran out, or a repair failed. Terminal.
    Exhausted,
}

/// Stable lifecycle order for documentation, diagnostics, and exhaustive tests.
const ALL_RUN_STATES: [RunState; 14] = [
    RunState::Prepared,
    RunState::Collected,
    RunState::ValidationFailed,
    RunState::HealRequested,
    RunState::HealProposed,
    RunState::AwaitingApproval,
    RunState::HealApproved,
    RunState::HealRejected,
    RunState::Recollected,
    RunState::Validated,
    RunState::Accepted,
    RunState::Analyzed,
    RunState::Produced,
    RunState::Exhausted,
];

impl RunState {
    /// Every state in narrative order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &ALL_RUN_STATES
    }

    /// Stable spelling persisted in journals and JSON output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Collected => "collected",
            Self::ValidationFailed => "validation_failed",
            Self::HealRequested => "heal_requested",
            Self::HealProposed => "heal_proposed",
            Self::AwaitingApproval => "awaiting_approval",
            Self::HealApproved => "heal_approved",
            Self::HealRejected => "heal_rejected",
            Self::Recollected => "recollected",
            Self::Validated => "validated",
            Self::Accepted => "accepted",
            Self::Analyzed => "analyzed",
            Self::Produced => "produced",
            Self::Exhausted => "exhausted",
        }
    }

    /// Plain language for the demo progress view.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Prepared => "ready to collect",
            Self::Collected => "the scraper returned data",
            Self::ValidationFailed => "the data was rejected",
            Self::HealRequested => "a repair was requested",
            Self::HealProposed => "Bright Data proposed a repair",
            Self::AwaitingApproval => "waiting for your approval",
            Self::HealApproved => "the repair was approved",
            Self::HealRejected => "the repair was rejected",
            Self::Recollected => "the repaired scraper ran again",
            Self::Validated => "the data satisfies the contract",
            Self::Accepted => "the data was accepted as canonical",
            Self::Analyzed => "the DGX Spark analyzed the data",
            Self::Produced => "the briefing was rendered",
            Self::Exhausted => "the repair budget ran out",
        }
    }

    /// Whether the run has finished, successfully or not.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Produced | Self::Exhausted | Self::HealRejected)
    }

    /// Whether the run is paused for a human decision.
    #[must_use]
    pub const fn is_paused(self) -> bool {
        matches!(self, Self::AwaitingApproval)
    }

    /// The legal successors of this state.
    ///
    /// Written as an explicit table rather than derived, because this table is
    /// the security property: there is no path from `ValidationFailed` to
    /// `Recollected` that does not pass through `AwaitingApproval`.
    #[must_use]
    pub const fn allowed_next(self) -> &'static [Self] {
        match self {
            Self::Prepared => &[Self::Collected, Self::Exhausted],
            Self::Collected | Self::Recollected => {
                &[Self::Validated, Self::ValidationFailed, Self::Exhausted]
            }
            Self::ValidationFailed => &[Self::HealRequested, Self::Exhausted],
            Self::HealRequested => &[Self::HealProposed, Self::Exhausted],
            Self::HealProposed => &[Self::AwaitingApproval, Self::Exhausted],
            Self::AwaitingApproval => &[Self::HealApproved, Self::HealRejected],
            Self::HealApproved => &[Self::Recollected, Self::Exhausted],
            Self::Validated => &[Self::Accepted, Self::Exhausted],
            Self::Accepted => &[Self::Analyzed, Self::Exhausted],
            Self::Analyzed => &[Self::Produced, Self::Exhausted],
            Self::HealRejected | Self::Produced | Self::Exhausted => &[],
        }
    }

    /// Whether `next` is a legal direct successor in the lifecycle graph.
    #[must_use]
    pub fn allows(self, next: Self) -> bool {
        self.allowed_next().contains(&next)
    }
}

/// Why a state change was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    /// The lifecycle graph contains no direct edge between the states.
    #[error("cannot move from {from} to {to}")]
    InvalidTransition {
        /// Current state spelling.
        from: &'static str,
        /// Refused successor state spelling.
        to: &'static str,
    },
    /// The run has already consumed its configured repair budget.
    #[error("the repair budget of {max} round(s) is exhausted")]
    HealRoundsExhausted {
        /// Maximum repair rounds allowed for the run.
        max: u32,
    },
    /// Approval or rejection was attempted with no pending proposal.
    #[error("no repair is awaiting approval")]
    NoPendingApproval,
    /// The reviewed proposal fingerprint no longer matches the pending repair.
    #[error(
        "this approval was issued for a different proposal (expected {expected}, got {actual}); \
         the collector state changed since you reviewed it -- re-run the heal and review again"
    )]
    StaleApproval {
        /// Short fingerprint of the currently pending proposal.
        expected: String,
        /// Short fingerprint supplied with the decision.
        actual: String,
    },
    /// Another transition would exceed the bounded event log.
    #[error("the run journal reached its {MAX_JOURNAL_EVENTS} event limit")]
    JournalFull,
    /// A run identifier was unsafe to use as a directory name.
    #[error("run id {value:?} must be 8-64 characters of lowercase letters, digits, or dashes")]
    InvalidRunId {
        /// Refused identifier text.
        value: String,
    },
}

/// A validated run identifier, safe to use as a directory name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct RunId(String);

impl RunId {
    /// Admit a lowercase, path-safe run identifier.
    pub fn parse(value: &str) -> Result<Self, RunError> {
        let trimmed = value.trim();
        let valid_start = trimmed
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        if !valid_start
            || !(8..=64).contains(&trimmed.chars().count())
            || !trimmed
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(RunError::InvalidRunId {
                value: trimmed.to_owned(),
            });
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Borrow the validated identifier spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for RunId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(D::Error::custom)
    }
}

/// One durable step in the run's history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEvent {
    /// Zero-based append order within the journal.
    pub sequence: u32,
    /// State entered by this event.
    pub state: RunState,
    /// UTC time of the transition.
    pub at: UtcTimestamp,
    /// Bounded operator-facing reason for the transition.
    pub detail: String,
    /// Content identity associated with the transition, when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Fingerprint>,
}

/// A repair that has been proposed and is waiting for a decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    pub fn transition(
        &mut self,
        next: RunState,
        at: UtcTimestamp,
        detail: impl Into<String>,
        fingerprint: Option<Fingerprint>,
    ) -> Result<(), RunError> {
        if !self.state.allows(next) {
            return Err(RunError::InvalidTransition {
                from: self.state.as_str(),
                to: next.as_str(),
            });
        }
        if self.events.len() >= MAX_JOURNAL_EVENTS {
            return Err(RunError::JournalFull);
        }
        let sequence = u32::try_from(self.events.len()).unwrap_or(u32::MAX);
        self.events.push(RunEvent {
            sequence,
            state: next,
            at,
            detail: detail.into(),
            fingerprint,
        });
        self.state = next;
        self.updated_at = at;
        Ok(())
    }

    /// Record a bounded repair request, consuming one round of the budget.
    pub fn request_heal(
        &mut self,
        request: &HealRequest,
        at: UtcTimestamp,
    ) -> Result<(), RunError> {
        if self.heal_rounds >= self.max_heal_rounds {
            return Err(RunError::HealRoundsExhausted {
                max: self.max_heal_rounds,
            });
        }
        self.transition(
            RunState::HealRequested,
            at,
            format!(
                "requested repair of {} field(s)",
                request.failing_fields.len()
            ),
            Some(request.fingerprint()),
        )?;
        // The budget is spent at request time, not at approval time: a heal
        // that Bright Data accepted has already consumed work and credit even
        // if we later reject the proposal.
        self.heal_rounds += 1;
        self.collector_id = Some(request.collector_id.clone());
        Ok(())
    }

    /// Record the proposal and stop at the approval boundary.
    pub fn propose_heal(
        &mut self,
        proposal: &HealProposal,
        at: UtcTimestamp,
    ) -> Result<(), RunError> {
        self.transition(
            RunState::HealProposed,
            at,
            format!("Bright Data reported status {}", proposal.status),
            Some(proposal.fingerprint()),
        )?;
        self.transition(
            RunState::AwaitingApproval,
            at,
            "stopped for explicit approval",
            Some(proposal.fingerprint()),
        )?;
        self.pending_approval = Some(PendingApproval {
            collector_id: proposal.collector_id.clone(),
            request_fingerprint: proposal.request_fingerprint,
            proposal_fingerprint: proposal.fingerprint(),
            proposed_at: proposal.proposed_at,
        });
        Ok(())
    }

    /// Approve the pending repair.
    ///
    /// The caller must present the fingerprint of the proposal it reviewed. A
    /// mismatch means the collector state moved on since then, and the stale
    /// decision is refused rather than silently applied.
    pub fn approve(
        &mut self,
        reviewed: Fingerprint,
        at: UtcTimestamp,
    ) -> Result<PendingApproval, RunError> {
        let pending = self.check_pending(reviewed)?;
        self.transition(
            RunState::HealApproved,
            at,
            "operator approved the proposed repair",
            Some(pending.proposal_fingerprint),
        )?;
        self.pending_approval = None;
        Ok(pending)
    }

    /// Reject the pending repair. The collector is left unchanged.
    pub fn reject(
        &mut self,
        reviewed: Fingerprint,
        at: UtcTimestamp,
    ) -> Result<PendingApproval, RunError> {
        let pending = self.check_pending(reviewed)?;
        self.transition(
            RunState::HealRejected,
            at,
            "operator rejected the proposed repair",
            Some(pending.proposal_fingerprint),
        )?;
        self.pending_approval = None;
        Ok(pending)
    }

    fn check_pending(&self, reviewed: Fingerprint) -> Result<PendingApproval, RunError> {
        let pending = self
            .pending_approval
            .clone()
            .ok_or(RunError::NoPendingApproval)?;
        if pending.proposal_fingerprint != reviewed {
            return Err(RunError::StaleApproval {
                expected: pending.proposal_fingerprint.short(12),
                actual: reviewed.short(12),
            });
        }
        Ok(pending)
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
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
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

    /// Drive a journal to the point where a repair is awaiting approval.
    fn awaiting_approval() -> (RunJournal, HealProposal) {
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
        let proposal = proposal(&request, b"response-bytes");
        journal
            .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
            .unwrap();
        (journal, proposal)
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
    fn a_run_stops_at_the_approval_boundary_by_default() {
        let (journal, _) = awaiting_approval();
        assert_eq!(journal.state, RunState::AwaitingApproval);
        assert!(journal.state.is_paused());
        assert!(journal.pending_approval.is_some());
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

        journal
            .approve(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
            .unwrap();
        assert_eq!(journal.state, RunState::HealApproved);
        assert!(journal.pending_approval.is_none());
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
        assert!(RunId::parse("run-20260817-0001").is_ok());
        assert!(RunId::parse("../escape").is_err());
        assert!(RunId::parse("run/nested").is_err());
        assert!(RunId::parse("short").is_err());
        assert!(RunId::parse("-leading-dash-is-flag-shaped").is_err());
    }
}
