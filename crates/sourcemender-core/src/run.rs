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

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{contains_private_path, Fingerprint, UtcTimestamp};

use crate::brightdata::CollectorId;
use crate::heal::{HealProposal, HealRequest};
use crate::opportunity::SourceUrl;

mod state;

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
    /// A repair proposal answers a different request than the journal recorded.
    #[error("the proposal answers a different repair request (expected {expected}, got {actual})")]
    ProposalRequestMismatch {
        /// Short fingerprint of the recorded repair request.
        expected: String,
        /// Short fingerprint named by the proposal.
        actual: String,
    },
    /// A repair proposal names a different collector than the request.
    #[error("the proposal names collector {actual}, but the repair requested {expected}")]
    ProposalCollectorMismatch {
        /// Collector recorded when the repair was requested.
        expected: String,
        /// Collector named by the proposal.
        actual: String,
    },
    /// A malformed journal reached `heal_requested` without its request identity.
    #[error("the journal has no fingerprint for its pending repair request")]
    HealRequestIdentityMissing,
    /// Another transition would exceed the bounded event log.
    #[error("the run journal reached its {MAX_JOURNAL_EVENTS} event limit")]
    JournalFull,
    /// A transition attempted to move the durable timeline backward.
    #[error("transition time {next} is earlier than the journal's last update at {previous}")]
    NonMonotonicTime {
        /// Most recent timestamp already committed to the journal.
        previous: UtcTimestamp,
        /// Refused timestamp supplied for the next transition.
        next: UtcTimestamp,
    },
    /// Operator-facing transition detail exceeded its persisted field bound.
    #[error("run event detail is {actual} characters; the limit is {max}")]
    EventDetailTooLong {
        /// Character count supplied by the caller.
        actual: usize,
        /// Maximum character count retained in one event.
        max: usize,
    },
    /// A transition explanation contained a private absolute path.
    #[error("run event detail contains a private absolute path")]
    EventDetailPrivatePath,
    /// A transition explanation contained credential-shaped text.
    #[error("run event detail contains credential-shaped text")]
    EventDetailSecret,
    /// Persisted journal fields did not describe one coherent timeline.
    #[error("run journal is inconsistent: {detail}")]
    InvalidJournal {
        /// Stable explanation of the first violated invariant.
        detail: &'static str,
    },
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
    ///
    /// # Errors
    ///
    /// Returns [`RunError::InvalidRunId`] when `value` is not 8–64 characters
    /// from the lowercase, digit, and dash allowlist.
    pub fn parse(value: &str) -> Result<Self, RunError> {
        let trimmed = value.trim();
        let valid_start = trimmed
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
        if !valid_start
            || !(8..=64).contains(&trimmed.len())
            || !trimmed
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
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

impl AsRef<str> for RunId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for RunId {
    type Err = RunError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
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
    #[serde(deserialize_with = "deserialize_event_detail")]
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

/// Raw serde shape kept private so resuming always crosses integrity checks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedRunJournal {
    schema_version: String,
    run_id: RunId,
    contract_id: String,
    collector_id: Option<CollectorId>,
    source_url_fingerprint: Fingerprint,
    source_origin: String,
    state: RunState,
    heal_rounds: u32,
    max_heal_rounds: u32,
    fixture_mode: bool,
    pending_approval: Option<PendingApproval>,
    #[serde(deserialize_with = "deserialize_events")]
    events: Vec<RunEvent>,
    created_at: UtcTimestamp,
    updated_at: UtcTimestamp,
}

impl<'de> Deserialize<'de> for RunJournal {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedRunJournal::deserialize(deserializer)?;
        let journal = Self {
            schema_version: unchecked.schema_version,
            run_id: unchecked.run_id,
            contract_id: unchecked.contract_id,
            collector_id: unchecked.collector_id,
            source_url_fingerprint: unchecked.source_url_fingerprint,
            source_origin: unchecked.source_origin,
            state: unchecked.state,
            heal_rounds: unchecked.heal_rounds,
            max_heal_rounds: unchecked.max_heal_rounds,
            fixture_mode: unchecked.fixture_mode,
            pending_approval: unchecked.pending_approval,
            events: unchecked.events,
            created_at: unchecked.created_at,
            updated_at: unchecked.updated_at,
        };
        journal.validate_integrity().map_err(D::Error::custom)?;
        Ok(journal)
    }
}

/// Deserialize the append-only log without ever retaining more than its cap.
fn deserialize_events<'de, D>(deserializer: D) -> Result<Vec<RunEvent>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedEvents;

    impl<'de> serde::de::Visitor<'de> for BoundedEvents {
        type Value = Vec<RunEvent>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(formatter, "at most {MAX_JOURNAL_EVENTS} run events")
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let capacity = sequence.size_hint().unwrap_or(0).min(MAX_JOURNAL_EVENTS);
            let mut events = Vec::with_capacity(capacity);
            while let Some(event) = sequence.next_element()? {
                if events.len() == MAX_JOURNAL_EVENTS {
                    return Err(A::Error::custom(format_args!(
                        "run journal exceeds its {MAX_JOURNAL_EVENTS}-event limit"
                    )));
                }
                events.push(event);
            }
            Ok(events)
        }
    }

    deserializer.deserialize_seq(BoundedEvents)
}

fn deserialize_event_detail<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let detail = String::deserialize(deserializer)?;
    validate_event_detail(&detail).map_err(D::Error::custom)?;
    Ok(detail)
}

fn validate_event_detail(detail: &str) -> Result<(), RunError> {
    let actual = detail.chars().count();
    if actual > MAX_JOURNAL_EVENT_DETAIL_CHARS {
        return Err(RunError::EventDetailTooLong {
            actual,
            max: MAX_JOURNAL_EVENT_DETAIL_CHARS,
        });
    }
    if contains_private_path(detail) {
        return Err(RunError::EventDetailPrivatePath);
    }
    if crate::brightdata::secret_prefix_outside_url(detail).is_some() {
        return Err(RunError::EventDetailSecret);
    }
    Ok(())
}

impl RunJournal {
    /// Check that independently persisted fields still describe one timeline.
    fn validate_integrity(&self) -> Result<(), RunError> {
        if self.schema_version != JOURNAL_SCHEMA_VERSION {
            return Err(Self::invalid_journal("schema version is not supported"));
        }
        if self.heal_rounds > self.max_heal_rounds {
            return Err(Self::invalid_journal(
                "repair rounds exceed their recorded budget",
            ));
        }

        let (replayed_state, replayed_at, requested_rounds) = self.replay_history()?;
        if replayed_state != self.state {
            return Err(Self::invalid_journal(
                "current state does not match the final event",
            ));
        }
        if replayed_at != self.updated_at {
            return Err(Self::invalid_journal(
                "updated_at does not match the final event",
            ));
        }
        if requested_rounds != self.heal_rounds {
            return Err(Self::invalid_journal(
                "repair-round count does not match the event history",
            ));
        }
        if self.heal_rounds > 0 && self.collector_id.is_none() {
            return Err(Self::invalid_journal(
                "repair history has no collector identity",
            ));
        }
        self.validate_pending_approval()
    }

    /// Replay the append-only portion through the lifecycle graph.
    fn replay_history(&self) -> Result<(RunState, UtcTimestamp, u32), RunError> {
        let mut previous_state = RunState::Prepared;
        let mut previous_at = self.created_at;
        let mut requested_rounds = 0_u32;
        for (index, event) in self.events.iter().enumerate() {
            if usize::try_from(event.sequence).ok() != Some(index) {
                return Err(Self::invalid_journal(
                    "event sequence numbers are not contiguous",
                ));
            }
            if !previous_state.allows(event.state) {
                return Err(Self::invalid_journal(
                    "event history contains an illegal state transition",
                ));
            }
            if event.at < previous_at {
                return Err(Self::invalid_journal("event timestamps move backward"));
            }
            if matches!(
                event.state,
                RunState::HealRequested
                    | RunState::HealProposed
                    | RunState::AwaitingApproval
                    | RunState::HealApproved
                    | RunState::HealRejected
            ) && event.fingerprint.is_none()
            {
                return Err(Self::invalid_journal(
                    "a repair event is missing its content identity",
                ));
            }
            if event.state == RunState::HealRequested {
                requested_rounds = requested_rounds
                    .checked_add(1)
                    .ok_or_else(|| Self::invalid_journal("repair-round count overflowed"))?;
            }
            previous_state = event.state;
            previous_at = event.at;
        }
        Ok((previous_state, previous_at, requested_rounds))
    }

    /// Check the content-bound state that exists only at the approval pause.
    fn validate_pending_approval(&self) -> Result<(), RunError> {
        match self.state {
            RunState::AwaitingApproval => {
                let Some(pending) = &self.pending_approval else {
                    return Err(Self::invalid_journal(
                        "awaiting approval has no pending proposal",
                    ));
                };
                if self.collector_id.as_ref() != Some(&pending.collector_id) {
                    return Err(Self::invalid_journal(
                        "pending approval names a different collector",
                    ));
                }
                if pending.proposed_at < self.created_at || pending.proposed_at > self.updated_at {
                    return Err(Self::invalid_journal(
                        "pending proposal time falls outside the journal",
                    ));
                }
                let proposal_matches = self.events.last().and_then(|event| event.fingerprint)
                    == Some(pending.proposal_fingerprint);
                if !proposal_matches {
                    return Err(Self::invalid_journal(
                        "pending proposal does not match the final event",
                    ));
                }
                let request_matches = self
                    .events
                    .iter()
                    .rev()
                    .find(|event| event.state == RunState::HealRequested)
                    .and_then(|event| event.fingerprint)
                    == Some(pending.request_fingerprint);
                if !request_matches {
                    return Err(Self::invalid_journal(
                        "pending proposal does not match its repair request",
                    ));
                }
            }
            _ if self.pending_approval.is_some() => {
                return Err(Self::invalid_journal(
                    "a proposal is pending outside the approval state",
                ));
            }
            _ => {}
        }
        Ok(())
    }

    const fn invalid_journal(detail: &'static str) -> RunError {
        RunError::InvalidJournal { detail }
    }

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
        self.ensure_transition(next)?;
        self.ensure_event_capacity(1)?;
        if at < self.updated_at {
            return Err(RunError::NonMonotonicTime {
                previous: self.updated_at,
                next: at,
            });
        }
        let detail = detail.as_ref();
        validate_event_detail(detail)?;
        let sequence = u32::try_from(self.events.len()).map_err(|_| RunError::JournalFull)?;
        self.events.push(RunEvent {
            sequence,
            state: next,
            at,
            detail: detail.to_owned(),
            fingerprint,
        });
        self.state = next;
        self.updated_at = at;
        Ok(())
    }

    /// Record a bounded repair request, consuming one round of the budget.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::HealRoundsExhausted`] when no repair remains, or a
    /// transition error if the journal cannot enter the requested state.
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
    ///
    /// # Errors
    ///
    /// Returns [`RunError::ProposalRequestMismatch`] or
    /// [`RunError::ProposalCollectorMismatch`] when the proposal does not answer
    /// the repair this journal requested. Returns a transition error if the
    /// journal cannot enter both [`RunState::HealProposed`] and
    /// [`RunState::AwaitingApproval`].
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
        self.check_proposal_lineage(proposal)?;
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

    /// Refuse a remote proposal that is not bound to this run's pending repair.
    fn check_proposal_lineage(&self, proposal: &HealProposal) -> Result<(), RunError> {
        let expected_request = self
            .events
            .last()
            .filter(|event| event.state == RunState::HealRequested)
            .and_then(|event| event.fingerprint)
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
    fn a_proposal_must_answer_the_recorded_request_and_collector() {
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
    fn resume_rejects_independently_edited_journal_fields() {
        let (journal, _) = awaiting_approval();
        let baseline = serde_json::to_value(journal).unwrap();
        let mut cases = Vec::new();

        let mut sequence = baseline.clone();
        sequence["events"][0]["sequence"] = serde_json::json!(7);
        cases.push((sequence, "sequence numbers"));

        let mut state = baseline.clone();
        state["state"] = serde_json::json!("produced");
        cases.push((state, "final event"));

        let mut timestamp = baseline.clone();
        timestamp["events"][1]["at"] = serde_json::json!("2026-08-17T11:59:00Z");
        cases.push((timestamp, "timestamps move backward"));

        let mut rounds = baseline.clone();
        rounds["heal_rounds"] = serde_json::json!(0);
        cases.push((rounds, "round count"));

        let mut pending = baseline.clone();
        pending["pending_approval"] = serde_json::Value::Null;
        cases.push((pending, "no pending proposal"));

        let mut private_detail = baseline.clone();
        private_detail["events"][0]["detail"] =
            serde_json::json!("read /home/operator/private/collector.json");
        cases.push((private_detail, "private absolute path"));

        let mut unknown = baseline;
        unknown["operator_note"] = serde_json::json!("not part of v1");
        cases.push((unknown, "unknown field"));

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
        assert!(RunId::parse("run-20260817-0001").is_ok());
        assert!(RunId::parse("../escape").is_err());
        assert!(RunId::parse("run/nested").is_err());
        assert!(RunId::parse("short").is_err());
        assert!(RunId::parse("-leading-dash-is-flag-shaped").is_err());
    }

    #[test]
    fn run_ids_offer_standard_text_interfaces() {
        let run_id: RunId = "run-20260817-0001".parse().unwrap();

        assert_eq!(run_id.to_string(), run_id.as_ref());
    }
}
