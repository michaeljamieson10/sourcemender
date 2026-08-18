//! Bounded, integrity-checked admission of durable run journals.
//!
//! Serialization preserves the public [`RunJournal`] field order. Reading is
//! deliberately stricter: a private wire shape bounds the event list, then
//! replays it through the lifecycle before mutable state can resume.

use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::{contains_private_path, Fingerprint, UtcTimestamp};

use crate::brightdata::CollectorId;
use crate::text::is_canonical_single_line;

use super::{
    PendingApproval, RunError, RunEvent, RunId, RunJournal, RunState, JOURNAL_SCHEMA_VERSION,
    MAX_JOURNAL_EVENTS, MAX_JOURNAL_EVENT_DETAIL_CHARS,
};

/// Raw serde shape kept private so resuming always crosses integrity checks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedRunJournal {
    #[serde(deserialize_with = "crate::text::deserialize_schema_version")]
    schema_version: String,
    run_id: RunId,
    #[serde(deserialize_with = "crate::contract::deserialize_contract_id")]
    contract_id: String,
    collector_id: Option<CollectorId>,
    source_url_fingerprint: Fingerprint,
    #[serde(deserialize_with = "crate::opportunity::deserialize_source_origin")]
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

pub(super) fn deserialize_event_detail<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let detail = String::deserialize(deserializer)?;
    validate_event_detail(&detail).map_err(D::Error::custom)?;
    Ok(detail)
}

pub(super) fn validate_event_detail(detail: &str) -> Result<(), RunError> {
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
    if !is_canonical_single_line(detail, MAX_JOURNAL_EVENT_DETAIL_CHARS) {
        return Err(RunError::EventDetailNonCanonical);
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

        let history = self.replay_history()?;
        if history.final_state != self.state {
            return Err(Self::invalid_journal(
                "current state does not match the final event",
            ));
        }
        if history.updated_at != self.updated_at {
            return Err(Self::invalid_journal(
                "updated_at does not match the final event",
            ));
        }
        if history.heal_rounds != self.heal_rounds {
            return Err(Self::invalid_journal(
                "repair-round count does not match the event history",
            ));
        }
        if history.collector_ran && self.collector_id.is_none() {
            return Err(Self::invalid_journal(
                "collector activity has no collector identity",
            ));
        }
        self.validate_pending_approval()
    }

    /// Replay the append-only portion through the lifecycle graph.
    fn replay_history(&self) -> Result<ReplayedHistory, RunError> {
        let mut replay = ReplayCursor::prepared(self.created_at);
        for (index, event) in self.events.iter().enumerate() {
            replay.admit(index, event)?;
        }
        Ok(replay.finish())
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
                let request_event = self
                    .events
                    .iter()
                    .rev()
                    .find(|event| event.state == RunState::HealRequested);
                if request_event.and_then(|event| event.fingerprint)
                    != Some(pending.request_fingerprint)
                {
                    return Err(Self::invalid_journal(
                        "pending proposal does not match its repair request",
                    ));
                }
                if request_event.is_some_and(|event| pending.proposed_at < event.at) {
                    return Err(Self::invalid_journal(
                        "pending proposal predates its repair request",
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
}

/// Mutable frontier reconstructed while admitting one journal event at a time.
///
/// Keeping the predecessor state, time, and identity together makes adjacency
/// checks hard to separate when replay evolves with new lifecycle states.
struct ReplayCursor {
    state: RunState,
    updated_at: UtcTimestamp,
    fingerprint: Option<Fingerprint>,
    heal_rounds: u32,
    collector_ran: bool,
}

impl ReplayCursor {
    const fn prepared(created_at: UtcTimestamp) -> Self {
        Self {
            state: RunState::Prepared,
            updated_at: created_at,
            fingerprint: None,
            heal_rounds: 0,
            collector_ran: false,
        }
    }

    fn admit(&mut self, index: usize, event: &RunEvent) -> Result<(), RunError> {
        if usize::try_from(event.sequence).ok() != Some(index) {
            return Err(RunJournal::invalid_journal(
                "event sequence numbers are not contiguous",
            ));
        }
        if !self.state.allows(event.state) {
            return Err(RunJournal::invalid_journal(
                "event history contains an illegal state transition",
            ));
        }
        if event.at < self.updated_at {
            return Err(RunJournal::invalid_journal(
                "event timestamps move backward",
            ));
        }
        if event.state.requires_event_identity() && event.fingerprint.is_none() {
            return Err(RunJournal::invalid_journal(
                "a content-bearing event is missing its content identity",
            ));
        }
        if event.state.continues_previous_identity() && event.fingerprint != self.fingerprint {
            return Err(RunJournal::invalid_journal(
                "an event changes the content identity it is meant to continue",
            ));
        }
        if event.state == RunState::HealRequested {
            self.heal_rounds = self
                .heal_rounds
                .checked_add(1)
                .ok_or_else(|| RunJournal::invalid_journal("repair-round count overflowed"))?;
        }
        self.collector_ran |= matches!(event.state, RunState::Collected | RunState::Recollected);
        self.state = event.state;
        self.updated_at = event.at;
        self.fingerprint = event.fingerprint;
        Ok(())
    }

    const fn finish(self) -> ReplayedHistory {
        ReplayedHistory {
            final_state: self.state,
            updated_at: self.updated_at,
            heal_rounds: self.heal_rounds,
            collector_ran: self.collector_ran,
        }
    }
}

/// Claims reconstructed solely from the append-only event sequence.
struct ReplayedHistory {
    final_state: RunState,
    updated_at: UtcTimestamp,
    heal_rounds: u32,
    collector_ran: bool,
}
