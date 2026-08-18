//! Operator-facing failures from the durable run state machine.

use sourcemender_foundation::UtcTimestamp;

use super::MAX_JOURNAL_EVENTS;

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
    /// A repair state was offered to the generic transition API instead of its
    /// content-binding operation.
    #[error("state {state} must be entered through its typed repair operation")]
    ContentBoundTransition {
        /// Repair state that requires request, proposal, or decision lineage.
        state: &'static str,
    },
    /// A payload, verdict, request, proposal, decision, or product transition
    /// omitted the identity its durable event must retain.
    #[error("state {state} requires a content fingerprint")]
    EventIdentityMissing {
        /// Content-bearing state whose event was refused.
        state: &'static str,
    },
    /// A verdict or decision transition did not continue the identity of the
    /// collection or proposal immediately before it.
    #[error("state {state} must continue the preceding event fingerprint")]
    ContinuedIdentityMismatch {
        /// State whose event switched away from its predecessor's identity.
        state: &'static str,
    },
    /// A collector-backed transition was attempted before assigning the
    /// custom Scraper Studio collector that produced it.
    #[error("state {state} requires a custom collector identity")]
    CollectorIdentityMissing {
        /// State whose producer identity was absent.
        state: &'static str,
    },
    /// The run has already consumed its configured repair budget.
    #[error("the repair budget of {max} round(s) is exhausted")]
    HealRoundsExhausted {
        /// Maximum repair rounds allowed for the run.
        max: u32,
    },
    /// A repair request names evidence or timing outside this run.
    #[error("repair request does not belong to this run: {reason}")]
    HealRequestMismatch {
        /// Stable explanation of the mismatched lineage member.
        reason: &'static str,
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
    /// A repair proposal was created before its request or after admission.
    #[error("repair proposal time does not belong to this run: {reason}")]
    ProposalTimeMismatch {
        /// Stable explanation of the causal-order violation.
        reason: &'static str,
    },
    /// Bright Data proposal text was blank, unsafe for a terminal, or oversized.
    #[error("repair proposal {field} must be one printable line of at most {max} characters")]
    InvalidProposalText {
        /// Proposal member that failed admission.
        field: &'static str,
        /// Character ceiling for that member.
        max: usize,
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
    /// A transition explanation was blank, ambiguously spaced, or unsafe to
    /// show as one terminal line.
    #[error("run event detail must be one nonempty printable line with canonical spacing")]
    EventDetailNonCanonical,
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
