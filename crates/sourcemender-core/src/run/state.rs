//! The complete run lifecycle and its legal transition graph.

use serde::{Deserialize, Serialize};

use crate::text::{is_lowercase_registry_key, strings_equal};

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

/// One authoritative row for a lifecycle state's persisted and human meaning.
///
/// Rows deliberately follow the enum declaration order. Keeping the wire
/// spelling, explanation, legal successors, and product obligations together
/// makes the complete control loop reviewable as one table and prevents those
/// views from drifting.
#[derive(Clone, Copy)]
struct RunStateSpec {
    state: RunState,
    wire_name: &'static str,
    summary: &'static str,
    allowed_next: &'static [RunState],
    identity: EventIdentityPolicy,
    decision: DecisionGate,
    permitted_products: ProductStage,
    required_products: ProductStage,
}

/// Identity proof one durable event must carry.
///
/// The variants encode the valid combinations directly: content-bound and
/// predecessor-continuing evidence always has an event identity. A state row
/// therefore cannot accidentally request one without the prerequisite proof.
#[derive(Clone, Copy)]
enum EventIdentityPolicy {
    None,
    Event,
    ContinuedEvent,
    Content,
    ContinuedContent,
}

impl EventIdentityPolicy {
    const fn requires_event(self) -> bool {
        !matches!(self, Self::None)
    }

    const fn continues_previous(self) -> bool {
        matches!(self, Self::ContinuedEvent | Self::ContinuedContent)
    }

    const fn requires_content(self) -> bool {
        matches!(self, Self::Content | Self::ContinuedContent)
    }
}

/// Whether progress stops at this state for an explicit operator decision.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DecisionGate {
    Continue,
    Paused,
}

/// Furthest product identity a lifecycle state may or must retain.
///
/// Analysis implies an accepted document because model input cannot precede
/// deterministic document admission.
#[derive(Clone, Copy)]
enum ProductStage {
    None,
    Document,
    Analysis,
}

impl ProductStage {
    /// Whether this frontier includes every identity required by `other`.
    // Rust 1.88 does not count anonymous const assertions as uses for
    // dead-code analysis, even though removing this method breaks the policy
    // proof below.
    #[allow(dead_code)]
    const fn contains(self, other: Self) -> bool {
        match other {
            Self::None => true,
            Self::Document => self.includes_document(),
            Self::Analysis => self.includes_analysis(),
        }
    }

    const fn includes_document(self) -> bool {
        matches!(self, Self::Document | Self::Analysis)
    }

    const fn includes_analysis(self) -> bool {
        matches!(self, Self::Analysis)
    }
}

macro_rules! state_spec {
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity None, decision Continue, products None / None)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; event_identity) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity Event, decision Continue, products None / None)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; event_identity, continues_identity) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity ContinuedEvent, decision Continue, products None / None)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; content_identity) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity Content, decision Continue, products None / None)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; content_identity, continues_identity) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity ContinuedContent, decision Continue, products None / None)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; content_identity, paused) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity Content, decision Paused, products None / None)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; content_identity, paused, continues_identity) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity ContinuedContent, decision Paused, products None / None)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; products $permitted:ident / $required:ident) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity None, decision Continue, products $permitted / $required)
    };
    ($state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?]; event_identity, products $permitted:ident / $required:ident) => {
        state_spec!(@full $state, $wire, $summary => [$($next),*];
            identity Event, decision Continue, products $permitted / $required)
    };
    (@full $state:ident, $wire:literal, $summary:literal => [$($next:ident),* $(,)?];
        identity $identity:ident, decision $decision:ident,
        products $permitted:ident / $required:ident) => {
        RunStateSpec {
            state: RunState::$state,
            wire_name: $wire,
            summary: $summary,
            allowed_next: &[$(RunState::$next),*],
            identity: EventIdentityPolicy::$identity,
            decision: DecisionGate::$decision,
            permitted_products: ProductStage::$permitted,
            required_products: ProductStage::$required,
        }
    };
}

// `Exhausted` intentionally remains the final declaration. Its discriminant
// makes an omitted registry row a compile-time array-length failure.
const RUN_STATE_COUNT: usize = RunState::Exhausted as usize + 1;

const RUN_STATE_SPECS: [RunStateSpec; RUN_STATE_COUNT] = [
    state_spec!(Prepared, "prepared", "ready to collect" => [Collected, Exhausted]),
    state_spec!(Collected, "collected", "the scraper returned data" => [
        Validated, ValidationFailed, Exhausted,
    ]; event_identity),
    state_spec!(ValidationFailed, "validation_failed", "the data was rejected" => [
        HealRequested, Exhausted,
    ]; event_identity, continues_identity),
    state_spec!(HealRequested, "heal_requested", "a repair was requested" => [
        HealProposed, Exhausted,
    ]; content_identity),
    state_spec!(HealProposed, "heal_proposed", "Bright Data proposed a repair" => [
        AwaitingApproval, Exhausted,
    ]; content_identity),
    state_spec!(AwaitingApproval, "awaiting_approval", "waiting for your approval" => [
        HealApproved, HealRejected,
    ]; content_identity, paused, continues_identity),
    state_spec!(HealApproved, "heal_approved", "the repair was approved" => [
        Recollected, Exhausted,
    ]; content_identity, continues_identity),
    state_spec!(HealRejected, "heal_rejected", "the repair was rejected" => [];
        content_identity, continues_identity),
    state_spec!(Recollected, "recollected", "the repaired scraper ran again" => [
        Validated, ValidationFailed, Exhausted,
    ]; event_identity),
    state_spec!(Validated, "validated", "the data satisfies the contract" => [
        Accepted, Exhausted,
    ]; event_identity, continues_identity),
    state_spec!(Accepted, "accepted", "the data was accepted as canonical" => [
        Analyzed, Exhausted,
    ]; event_identity, products Document / Document),
    state_spec!(Analyzed, "analyzed", "the DGX Spark analyzed the data" => [
        Produced, Exhausted,
    ]; event_identity, products Analysis / Analysis),
    state_spec!(Produced, "produced", "the briefing was rendered" => [];
        products Analysis / Analysis),
    // A later failure may retain products completed before exhaustion, but it
    // cannot require a product from the stage that failed.
    state_spec!(Exhausted, "exhausted", "the repair budget ran out" => [];
        products Analysis / None),
];

// Direct indexing is safe only while each row follows its enum declaration.
// Also prove that a state never requires a product identity it does not permit.
const _: () = {
    let mut index = 0;
    while index < RUN_STATE_SPECS.len() {
        assert!(RUN_STATE_SPECS[index].state as usize == index);
        assert!(is_lowercase_registry_key(RUN_STATE_SPECS[index].wire_name));
        assert!(!RUN_STATE_SPECS[index].summary.is_empty());
        assert!(
            !matches!(RUN_STATE_SPECS[index].decision, DecisionGate::Paused)
                || RUN_STATE_SPECS[index].identity.requires_content()
        );
        assert!(
            !matches!(RUN_STATE_SPECS[index].decision, DecisionGate::Paused)
                || !RUN_STATE_SPECS[index].allowed_next.is_empty()
        );
        assert!(RUN_STATE_SPECS[index]
            .permitted_products
            .contains(RUN_STATE_SPECS[index].required_products));

        let mut next_index = 0;
        while next_index < RUN_STATE_SPECS[index].allowed_next.len() {
            let next = RUN_STATE_SPECS[index].allowed_next[next_index];
            assert!(next as usize != index);
            let mut prior_next_index = 0;
            while prior_next_index < next_index {
                assert!(
                    RUN_STATE_SPECS[index].allowed_next[prior_next_index] as usize != next as usize
                );
                prior_next_index += 1;
            }
            next_index += 1;
        }

        let mut prior = 0;
        while prior < index {
            assert!(!strings_equal(
                RUN_STATE_SPECS[prior].wire_name,
                RUN_STATE_SPECS[index].wire_name
            ));
            assert!(!strings_equal(
                RUN_STATE_SPECS[prior].summary,
                RUN_STATE_SPECS[index].summary
            ));
            prior += 1;
        }
        index += 1;
    }

    // Every declared phase must participate in the workflow rooted at
    // `Prepared`; adding an orphan row is almost certainly an incomplete
    // extension. Repeated relaxation is a const-safe transitive-closure pass.
    let mut reachable = [false; RUN_STATE_COUNT];
    reachable[RunState::Prepared as usize] = true;
    let mut pass = 0;
    while pass < RUN_STATE_COUNT {
        let mut state_index = 0;
        while state_index < RUN_STATE_COUNT {
            if reachable[state_index] {
                let mut next_index = 0;
                while next_index < RUN_STATE_SPECS[state_index].allowed_next.len() {
                    reachable[RUN_STATE_SPECS[state_index].allowed_next[next_index] as usize] =
                        true;
                    next_index += 1;
                }
            }
            state_index += 1;
        }
        pass += 1;
    }

    // The reverse closure proves that no state can enter a closed cycle with
    // no successful or failed terminal outcome.
    let mut reaches_terminal = [false; RUN_STATE_COUNT];
    let mut state_index = 0;
    while state_index < RUN_STATE_COUNT {
        reaches_terminal[state_index] = RUN_STATE_SPECS[state_index].allowed_next.is_empty();
        state_index += 1;
    }
    pass = 0;
    while pass < RUN_STATE_COUNT {
        state_index = 0;
        while state_index < RUN_STATE_COUNT {
            let mut next_index = 0;
            while next_index < RUN_STATE_SPECS[state_index].allowed_next.len() {
                let next = RUN_STATE_SPECS[state_index].allowed_next[next_index] as usize;
                if reaches_terminal[next] {
                    reaches_terminal[state_index] = true;
                }
                next_index += 1;
            }
            state_index += 1;
        }
        pass += 1;
    }

    state_index = 0;
    while state_index < RUN_STATE_COUNT {
        assert!(reachable[state_index]);
        assert!(reaches_terminal[state_index]);
        state_index += 1;
    }
};

const ALL_RUN_STATES: [RunState; RUN_STATE_SPECS.len()] = run_states_from_specs();

/// Project the stable public order from the authoritative registry.
const fn run_states_from_specs() -> [RunState; RUN_STATE_SPECS.len()] {
    let mut states = [RunState::Prepared; RUN_STATE_SPECS.len()];
    let mut index = 0;
    while index < RUN_STATE_SPECS.len() {
        states[index] = RUN_STATE_SPECS[index].state;
        index += 1;
    }
    states
}

impl RunState {
    const fn spec(self) -> &'static RunStateSpec {
        &RUN_STATE_SPECS[self as usize]
    }

    /// Every state in narrative order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &ALL_RUN_STATES
    }

    /// Stable spelling persisted in journals and JSON output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.spec().wire_name
    }

    /// Plain language for the demo progress view.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        self.spec().summary
    }

    /// Whether the run has finished, successfully or not.
    ///
    /// Terminality is derived from the transition registry: a finished state
    /// is exactly one from which no further event is legal.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        self.allowed_next().is_empty()
    }

    /// Whether the run is paused for a human decision.
    #[must_use]
    pub const fn is_paused(self) -> bool {
        matches!(self.spec().decision, DecisionGate::Paused)
    }

    /// Whether a durable event in this state must carry the identity of the
    /// request or proposal it records.
    pub(crate) const fn requires_content_identity(self) -> bool {
        self.spec().identity.requires_content()
    }

    /// Whether a resumed journal event in this state must retain the identity
    /// of the payload, verdict, request, proposal, decision, or product it
    /// records.
    pub(crate) const fn requires_event_identity(self) -> bool {
        self.spec().identity.requires_event()
    }

    /// Whether this event must carry the same identity as its direct
    /// predecessor: a verdict continues its collection, and review/decision
    /// states continue one proposal.
    pub(crate) const fn continues_previous_identity(self) -> bool {
        self.spec().identity.continues_previous()
    }

    /// Whether a receipt in this state may retain an accepted document.
    pub(crate) const fn permits_document_identity(self) -> bool {
        self.spec().permitted_products.includes_document()
    }

    /// Whether a receipt in this state must retain an accepted document.
    pub(crate) const fn requires_document_identity(self) -> bool {
        self.spec().required_products.includes_document()
    }

    /// Whether a receipt in this state may retain a model-analysis identity.
    pub(crate) const fn permits_analysis_identity(self) -> bool {
        self.spec().permitted_products.includes_analysis()
    }

    /// Whether a receipt in this state must retain a model-analysis identity.
    pub(crate) const fn requires_analysis_identity(self) -> bool {
        self.spec().required_products.includes_analysis()
    }

    /// The legal successors of this state.
    ///
    /// Written as an explicit table rather than derived, because this table is
    /// the security property: there is no path from `ValidationFailed` to
    /// `Recollected` that does not pass through `AwaitingApproval`.
    #[must_use]
    pub const fn allowed_next(self) -> &'static [Self] {
        self.spec().allowed_next
    }

    /// Whether `next` is a legal direct successor in the lifecycle graph.
    #[must_use]
    pub fn allows(self, next: Self) -> bool {
        self.allowed_next().contains(&next)
    }
}
