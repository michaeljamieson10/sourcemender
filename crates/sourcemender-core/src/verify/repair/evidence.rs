//! Evidence presence and readability states shared across repair artifacts.

use crate::verify::{CheckId, VerificationCheck, MAX_VERIFICATION_METADATA_BYTES};

/// One evidence artifact, in one of the three states that matter.
///
/// The distinction is load-bearing. Collapsing "the run never produced this"
/// into "the bytes are gone" is what lets a deleted file downgrade its check to
/// *not applicable* — and deletion is the easiest tamper there is.
pub(super) enum Evidence<T> {
    /// The run legitimately never wrote it.
    Absent,
    /// It is on disk and does not parse.
    Unreadable,
    Present(T),
}

impl<T: serde::de::DeserializeOwned> Evidence<T> {
    pub(super) fn parse(bytes: Option<&[u8]>) -> Self {
        match bytes {
            None => Self::Absent,
            Some(raw) if raw.len() > MAX_VERIFICATION_METADATA_BYTES => Self::Unreadable,
            Some(raw) => serde_json::from_slice(raw).map_or(Self::Unreadable, Self::Present),
        }
    }
}

/// [`Evidence`] without its payload, so two artifacts of different types can be
/// reasoned about together.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EvidenceState {
    Absent,
    Unreadable,
    Present,
}

/// Whether the receipt says this evidence artifact must exist.
///
/// Keeping the claim as a named state prevents a positional `bool` from
/// obscuring the fail-closed branch at verification call sites.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiptClaim {
    /// The receipt carries no identity for this artifact.
    Unclaimed,
    /// The receipt records an identity that the artifact must prove.
    Recorded,
}

impl ReceiptClaim {
    pub(super) const fn from_recorded(recorded: bool) -> Self {
        if recorded {
            Self::Recorded
        } else {
            Self::Unclaimed
        }
    }
}

impl<T> Evidence<T> {
    pub(super) const fn state(&self) -> EvidenceState {
        match self {
            Self::Absent => EvidenceState::Absent,
            Self::Unreadable => EvidenceState::Unreadable,
            Self::Present(_) => EvidenceState::Present,
        }
    }

    /// The check to emit when this artifact cannot be used.
    pub(super) fn unusable(
        &self,
        id: CheckId,
        claim: ReceiptClaim,
        nothing_to_check: &str,
    ) -> VerificationCheck {
        unusable_evidence(id, self.state(), claim, nothing_to_check)
    }
}

/// `claim` records whether the receipt names an identity for this artifact. A
/// receipt that names something it can no longer show is not "not applicable" —
/// it is a claim that failed to verify.
pub(super) fn unusable_evidence(
    id: CheckId,
    state: EvidenceState,
    claim: ReceiptClaim,
    nothing_to_check: &str,
) -> VerificationCheck {
    match (state, claim) {
        (EvidenceState::Unreadable, _) => VerificationCheck::failed(
            id,
            "the stored evidence could not be parsed",
            "a readable artifact",
            "unreadable",
        ),
        (EvidenceState::Absent, ReceiptClaim::Recorded) => VerificationCheck::failed(
            id,
            "the receipt records this identity but the artifact is missing",
            "the artifact on disk",
            "missing",
        ),
        _ => VerificationCheck::skipped(id, nothing_to_check),
    }
}

/// Return the first non-present state from a pair that must both be present.
pub(super) fn first_unusable(first: EvidenceState, second: EvidenceState) -> EvidenceState {
    if first == EvidenceState::Present {
        second
    } else {
        first
    }
}
