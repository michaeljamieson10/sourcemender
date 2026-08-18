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
use crate::opportunity::SourceUrl;

mod error;
mod id;
mod persistence;
mod repair;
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

    /// Move to an ordinary lifecycle state, recording why.
    ///
    /// Content-bound repair states are deliberately excluded. Enter them only
    /// through [`Self::request_heal`], [`Self::propose_heal`],
    /// [`Self::approve`], or [`Self::reject`] so the request, proposal, and
    /// decision lineage is checked before the journal changes.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::InvalidTransition`] when the lifecycle graph has no
    /// edge to `next`, [`RunError::ContentBoundTransition`] when `next` belongs
    /// to the typed repair path, [`RunError::EventIdentityMissing`] or
    /// [`RunError::ContinuedIdentityMismatch`] when its evidence identity is
    /// incomplete, [`RunError::CollectorIdentityMissing`] when collector-backed
    /// work has no custom Collector ID, [`RunError::JournalFull`] at the event ceiling,
    /// [`RunError::NonMonotonicTime`] when `at` moves the timeline backward, or
    /// a detail error when the explanation is unbounded or unsafe to persist.
    pub fn transition(
        &mut self,
        next: RunState,
        at: UtcTimestamp,
        detail: impl AsRef<str>,
        fingerprint: Option<Fingerprint>,
    ) -> Result<(), RunError> {
        if next.requires_content_identity() {
            return Err(RunError::ContentBoundTransition {
                state: next.as_str(),
            });
        }
        self.transition_detail(next, at, Cow::Borrowed(detail.as_ref()), fingerprint)
    }

    /// Enter a repair state with its already checked content identity.
    fn transition_content(
        &mut self,
        next: RunState,
        at: UtcTimestamp,
        detail: &'static str,
        fingerprint: Fingerprint,
    ) -> Result<(), RunError> {
        self.transition_detail(next, at, Cow::Borrowed(detail), Some(fingerprint))
    }

    /// Enter a repair state while moving its assembled explanation.
    fn transition_content_owned(
        &mut self,
        next: RunState,
        at: UtcTimestamp,
        detail: String,
        fingerprint: Fingerprint,
    ) -> Result<(), RunError> {
        self.transition_detail(next, at, Cow::Owned(detail), Some(fingerprint))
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
        if next.requires_event_identity() && fingerprint.is_none() {
            return Err(RunError::EventIdentityMissing {
                state: next.as_str(),
            });
        }
        if next.continues_previous_identity()
            && fingerprint != self.events.last().and_then(|event| event.fingerprint)
        {
            return Err(RunError::ContinuedIdentityMismatch {
                state: next.as_str(),
            });
        }
        if self.collector_id.is_none() && self.collector_identity_required_for(next) {
            return Err(RunError::CollectorIdentityMissing {
                state: next.as_str(),
            });
        }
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

    /// Whether the transition can only happen after a collector is assigned.
    ///
    /// `Prepared -> Exhausted` is the one legal terminal path that may fail
    /// before any collector call. Entering `Collected` crosses that boundary;
    /// every later source state proves it was crossed already.
    const fn collector_identity_required_for(&self, next: RunState) -> bool {
        !matches!(self.state, RunState::Prepared) || matches!(next, RunState::Collected)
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

    const fn ensure_event_capacity(&self, additional: usize) -> Result<(), RunError> {
        if self.events.len().saturating_add(additional) <= MAX_JOURNAL_EVENTS {
            Ok(())
        } else {
            Err(RunError::JournalFull)
        }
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
