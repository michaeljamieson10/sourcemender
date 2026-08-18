//! Verification of the request → response → proposal → approval chain.
//!
//! Parsed evidence keeps absence distinct from unreadable or deleted data, so
//! a claimed artifact can never degrade into a harmless skipped check.

use sourcemender_foundation::Fingerprint;

use super::{CheckId, RunEvidence, VerificationCheck};
use crate::heal::{HealProposal, HealRequest};
use crate::receipt::{ApprovalRecord, RunReceipt};

pub(super) fn verify_repair_chain(
    evidence: &RunEvidence<'_>,
    receipt: &RunReceipt,
) -> [VerificationCheck; 5] {
    let request: Evidence<HealRequest> = Evidence::parse(evidence.heal_request);
    let proposal: Evidence<HealProposal> = Evidence::parse(evidence.heal_proposal);
    let approval: Evidence<ApprovalRecord> = Evidence::parse(evidence.approval);

    [
        verify_heal_request(&request, receipt.heal_request_fingerprint),
        verify_heal_response(
            &proposal,
            evidence.heal_response,
            receipt.heal_proposal_fingerprint.is_some(),
        ),
        verify_heal_proposal(&proposal, receipt.heal_proposal_fingerprint),
        verify_proposal_answers_request(&request, &proposal, receipt),
        verify_approval_binding(&approval, &proposal, receipt.approval.as_ref()),
    ]
}

fn verify_heal_request(
    request: &Evidence<HealRequest>,
    recorded: Option<Fingerprint>,
) -> VerificationCheck {
    match (request, recorded) {
        (Evidence::Present(request), Some(recorded)) => {
            let actual = request.fingerprint();
            if actual == recorded {
                VerificationCheck::passed(CheckId::HealRequestFingerprint, actual.short(16))
            } else {
                VerificationCheck::failed(
                    CheckId::HealRequestFingerprint,
                    "the stored heal request does not re-derive its recorded fingerprint",
                    recorded.short(16),
                    actual.short(16),
                )
            }
        }
        (parsed, recorded) => parsed.unusable(
            CheckId::HealRequestFingerprint,
            recorded.is_some(),
            "this run requested no repair",
        ),
    }
}

/// Anchor a parsed proposal to the exact envelope Bright Data returned.
///
/// Re-deriving only the proposal's own fingerprint would prove internal
/// consistency, not that it describes the third-party response on disk.
fn verify_heal_response(
    proposal: &Evidence<HealProposal>,
    response: Option<&[u8]>,
    claimed: bool,
) -> VerificationCheck {
    if !claimed {
        return VerificationCheck::skipped(
            CheckId::HealResponseFingerprint,
            "this run received no proposal",
        );
    }
    match (proposal, response) {
        (Evidence::Present(proposal), Some(bytes)) => {
            let actual = Fingerprint::sha256(bytes);
            if actual == proposal.response_fingerprint {
                VerificationCheck::passed(CheckId::HealResponseFingerprint, actual.short(16))
            } else {
                VerificationCheck::failed(
                    CheckId::HealResponseFingerprint,
                    "the stored Bright Data response is not the one the proposal summarises",
                    proposal.response_fingerprint.short(16),
                    actual.short(16),
                )
            }
        }
        (Evidence::Present(_), None) => VerificationCheck::failed(
            CheckId::HealResponseFingerprint,
            "a proposal was recorded but the response it summarises is missing",
            "heal-response.json",
            "missing",
        ),
        (parsed, _) => parsed.unusable(
            CheckId::HealResponseFingerprint,
            claimed,
            "this run received no proposal",
        ),
    }
}

fn verify_heal_proposal(
    proposal: &Evidence<HealProposal>,
    recorded: Option<Fingerprint>,
) -> VerificationCheck {
    match (proposal, recorded) {
        (Evidence::Present(proposal), Some(recorded)) => {
            let actual = proposal.fingerprint();
            if actual == recorded {
                VerificationCheck::passed(CheckId::HealProposalFingerprint, actual.short(16))
            } else {
                VerificationCheck::failed(
                    CheckId::HealProposalFingerprint,
                    "the stored proposal does not re-derive its recorded fingerprint",
                    recorded.short(16),
                    actual.short(16),
                )
            }
        }
        (parsed, recorded) => parsed.unusable(
            CheckId::HealProposalFingerprint,
            recorded.is_some(),
            "this run received no proposal",
        ),
    }
}

/// Prove that the proposed repair answers the request that was actually sent.
fn verify_proposal_answers_request(
    request: &Evidence<HealRequest>,
    proposal: &Evidence<HealProposal>,
    receipt: &RunReceipt,
) -> VerificationCheck {
    let claimed =
        receipt.heal_request_fingerprint.is_some() || receipt.heal_proposal_fingerprint.is_some();
    if !claimed {
        return VerificationCheck::skipped(
            CheckId::HealProposalAnswersRequest,
            "this run has no request/proposal pair",
        );
    }
    match (request, proposal) {
        (Evidence::Present(request), Evidence::Present(proposal)) => {
            let expected = request.fingerprint();
            if proposal.request_fingerprint == expected {
                VerificationCheck::passed(CheckId::HealProposalAnswersRequest, expected.short(16))
            } else {
                VerificationCheck::failed(
                    CheckId::HealProposalAnswersRequest,
                    "the proposal answers a different request",
                    expected.short(16),
                    proposal.request_fingerprint.short(16),
                )
            }
        }
        (request, proposal) => unusable_evidence(
            CheckId::HealProposalAnswersRequest,
            weaker(request.state(), proposal.state()),
            claimed,
            "this run has no request/proposal pair",
        ),
    }
}

/// Prove that approval names the exact proposal present in this evidence set.
fn verify_approval_binding(
    approval: &Evidence<ApprovalRecord>,
    proposal: &Evidence<HealProposal>,
    recorded: Option<&ApprovalRecord>,
) -> VerificationCheck {
    match (approval, proposal, recorded) {
        (Evidence::Present(record), Evidence::Present(proposal), Some(recorded)) => {
            if record != recorded {
                return VerificationCheck::failed(
                    CheckId::ApprovalBinding,
                    "the stored approval differs from the receipt's approval record",
                    approval_identity(recorded),
                    approval_identity(record),
                );
            }
            let expected = proposal.fingerprint();
            if record.proposal_fingerprint == expected {
                VerificationCheck::passed(
                    CheckId::ApprovalBinding,
                    format!(
                        "{} at {}{}",
                        expected.short(16),
                        record.decided_at,
                        if record.auto_approved {
                            " (auto-approved, unattended)"
                        } else {
                            ""
                        }
                    ),
                )
            } else {
                VerificationCheck::failed(
                    CheckId::ApprovalBinding,
                    "the approval names a proposal that is not the one on record",
                    expected.short(16),
                    record.proposal_fingerprint.short(16),
                )
            }
        }
        (approval, proposal, recorded) => unusable_evidence(
            CheckId::ApprovalBinding,
            weaker(approval.state(), proposal.state()),
            recorded.is_some(),
            "this run approved nothing",
        ),
    }
}

/// Compact, human-readable identity for the safe fields in one decision.
fn approval_identity(record: &ApprovalRecord) -> String {
    let decision = match record.decision {
        crate::brightdata::ApprovalDecision::Approve => "approve",
        crate::brightdata::ApprovalDecision::Reject => "reject",
    };
    format!(
        "{decision}, proposal {}, at {}, auto_approved={}",
        record.proposal_fingerprint.short(16),
        record.decided_at,
        record.auto_approved
    )
}

/// One evidence artifact, in one of the three states that matter.
///
/// The distinction is load-bearing. Collapsing "the run never produced this"
/// into "the bytes are gone" is what let a deleted file downgrade its check to
/// *not applicable* — and deletion is the easiest tamper there is.
enum Evidence<T> {
    /// The run legitimately never wrote it.
    Absent,
    /// It is on disk and does not parse.
    Unreadable,
    Present(T),
}

impl<T: serde::de::DeserializeOwned> Evidence<T> {
    fn parse(bytes: Option<&[u8]>) -> Self {
        match bytes {
            None => Self::Absent,
            Some(raw) => serde_json::from_slice(raw).map_or(Self::Unreadable, Self::Present),
        }
    }
}

/// [`Evidence`] without its payload, so two artifacts of different types can be
/// reasoned about together.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EvidenceState {
    Absent,
    Unreadable,
    Present,
}

impl<T> Evidence<T> {
    fn state(&self) -> EvidenceState {
        match self {
            Self::Absent => EvidenceState::Absent,
            Self::Unreadable => EvidenceState::Unreadable,
            Self::Present(_) => EvidenceState::Present,
        }
    }

    /// The check to emit when this artifact cannot be used.
    fn unusable(&self, id: CheckId, claimed: bool, nothing_to_check: &str) -> VerificationCheck {
        unusable_evidence(id, self.state(), claimed, nothing_to_check)
    }
}

/// `claimed` is whether the receipt records an identity for this artifact. A
/// receipt that names something it can no longer show is not "not applicable" —
/// it is a claim that failed to verify.
fn unusable_evidence(
    id: CheckId,
    state: EvidenceState,
    claimed: bool,
    nothing_to_check: &str,
) -> VerificationCheck {
    match state {
        EvidenceState::Unreadable => VerificationCheck::failed(
            id,
            "the stored evidence could not be parsed",
            "a readable artifact",
            "unreadable",
        ),
        EvidenceState::Absent if claimed => VerificationCheck::failed(
            id,
            "the receipt records this identity but the artifact is missing",
            "the artifact on disk",
            "missing",
        ),
        _ => VerificationCheck::skipped(id, nothing_to_check),
    }
}

/// Of a pair that must both be present, the state that explains the failure.
fn weaker(first: EvidenceState, second: EvidenceState) -> EvidenceState {
    if first == EvidenceState::Present {
        second
    } else {
        first
    }
}
