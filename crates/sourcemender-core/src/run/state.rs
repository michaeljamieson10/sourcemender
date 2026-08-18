//! The complete run lifecycle and its legal transition graph.

use serde::{Deserialize, Serialize};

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

    /// Whether a durable event in this state must carry the identity of the
    /// request or proposal it records.
    pub(crate) const fn requires_content_identity(self) -> bool {
        matches!(
            self,
            Self::HealRequested
                | Self::HealProposed
                | Self::AwaitingApproval
                | Self::HealApproved
                | Self::HealRejected
        )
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
