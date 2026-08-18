//! Verification of the request → response → proposal → approval chain.
//!
//! Parsed evidence keeps absence distinct from unreadable or deleted data, so
//! a claimed artifact can never degrade into a harmless skipped check.

use serde_json::Value;
use sourcemender_foundation::Fingerprint;

use super::{CheckId, RunEvidence, VerificationCheck, MAX_VERIFICATION_METADATA_BYTES};
use crate::heal::{HealProposal, HealRequest};
use crate::receipt::{ApprovalRecord, RunReceipt};
use crate::text::comma_separated;

pub(super) fn verify_repair_chain(
    evidence: &RunEvidence<'_>,
    receipt: &RunReceipt,
) -> [VerificationCheck; 5] {
    let request: Evidence<HealRequest> = Evidence::parse(evidence.heal_request);
    let proposal: Evidence<HealProposal> = Evidence::parse(evidence.heal_proposal);
    let approval: Evidence<ApprovalRecord> = Evidence::parse(evidence.approval);

    [
        verify_heal_request(&request, receipt),
        verify_heal_response(
            &proposal,
            evidence.heal_response,
            receipt.heal_proposal_fingerprint.is_some(),
        ),
        verify_heal_proposal(&proposal, receipt.heal_proposal_fingerprint),
        verify_proposal_answers_request(&request, &proposal, receipt),
        verify_approval_binding(&approval, &proposal, receipt),
    ]
}

fn verify_heal_request(request: &Evidence<HealRequest>, receipt: &RunReceipt) -> VerificationCheck {
    let recorded = receipt.heal_request_fingerprint;
    match (request, recorded) {
        (Evidence::Present(request), Some(recorded)) => {
            let actual = request.fingerprint();
            if actual != recorded {
                return VerificationCheck::failed(
                    CheckId::HealRequestFingerprint,
                    "the stored heal request does not re-derive its recorded fingerprint",
                    recorded.short(16),
                    actual.short(16),
                );
            }
            if let Err(mismatch) = verify_request_lineage(request, receipt) {
                return VerificationCheck::failed(
                    CheckId::HealRequestFingerprint,
                    mismatch.detail,
                    mismatch.expected,
                    mismatch.actual,
                );
            }
            VerificationCheck::passed(
                CheckId::HealRequestFingerprint,
                format!("{}; bound to rejection and source", actual.short(16)),
            )
        }
        (parsed, recorded) => parsed.unusable(
            CheckId::HealRequestFingerprint,
            recorded.is_some(),
            "this run requested no repair",
        ),
    }
}

/// Prove that fields outside the legacy request fingerprint still describe the
/// rejection and source this receipt records.
///
/// Widening the stable fingerprint would invalidate historical evidence. This
/// explicit lineage check closes the same gap without changing that persisted
/// identity format.
fn verify_request_lineage(
    request: &HealRequest,
    receipt: &RunReceipt,
) -> Result<(), RequestMismatch> {
    let summary = receipt
        .initial_validation
        .as_ref()
        .filter(|summary| !summary.status.passed())
        .ok_or_else(|| RequestMismatch::missing("a failed initial validation"))?;
    if request.contract_id != receipt.contract_id {
        return Err(RequestMismatch::new(
            "the heal request names a different extraction contract",
            receipt.contract_id.as_str(),
            request.contract_id.as_str(),
        ));
    }
    let Some(collector) = receipt.collector_id.as_ref() else {
        return Err(RequestMismatch::missing("the receipt's collector identity"));
    };
    if request.collector_id != *collector {
        return Err(RequestMismatch::new(
            "the heal request names a different collector",
            collector.as_str(),
            request.collector_id.as_str(),
        ));
    }
    let request_source_fingerprint = request.verify_url.fingerprint();
    if request_source_fingerprint != receipt.source_url_fingerprint {
        return Err(RequestMismatch::new(
            "the heal request verifies against a different source URL",
            receipt.source_url_fingerprint.short(16),
            request_source_fingerprint.short(16),
        ));
    }
    if !request
        .verify_url
        .display_origin_matches(&receipt.source_origin)
    {
        return Err(RequestMismatch::new(
            "the heal request source does not match the receipt's displayed origin",
            receipt.source_origin.as_str(),
            request.verify_url.display_origin(),
        ));
    }
    if !request
        .failing_fields
        .iter()
        .map(|field| field.as_str())
        .eq(summary.failing_fields.iter().map(String::as_str))
    {
        return Err(RequestMismatch::new(
            "the heal request does not name the fields in the recorded rejection",
            summary.failing_fields.join(", "),
            comma_separated(request.failing_fields.iter().map(|field| field.as_str())),
        ));
    }
    if request.issue_codes != summary.issue_codes {
        return Err(RequestMismatch::new(
            "the heal request does not carry the recorded rejection codes",
            issue_codes(&summary.issue_codes),
            issue_codes(&request.issue_codes),
        ));
    }
    if !(receipt.started_at..=receipt.completed_at).contains(&request.requested_at) {
        return Err(RequestMismatch::new(
            "the heal request timestamp falls outside the recorded run",
            format!("{} through {}", receipt.started_at, receipt.completed_at),
            request.requested_at.to_string(),
        ));
    }

    Ok(())
}

struct RequestMismatch {
    detail: &'static str,
    expected: String,
    actual: String,
}

impl RequestMismatch {
    fn new(detail: &'static str, expected: impl Into<String>, actual: impl Into<String>) -> Self {
        Self {
            detail,
            expected: expected.into(),
            actual: actual.into(),
        }
    }

    fn missing(expected: &'static str) -> Self {
        Self::new(
            "the receipt cannot establish what triggered the heal request",
            expected,
            "missing",
        )
    }
}

fn issue_codes(codes: &[crate::issue::IssueCode]) -> String {
    comma_separated(codes.iter().map(|code| code.as_str()))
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
            if bytes.len() > MAX_VERIFICATION_METADATA_BYTES {
                return VerificationCheck::failed(
                    CheckId::HealResponseFingerprint,
                    "the stored Bright Data response exceeds the bounded verification metadata limit",
                    format!("at most {MAX_VERIFICATION_METADATA_BYTES} bytes"),
                    format!("{} bytes", bytes.len()),
                );
            }
            let actual = Fingerprint::sha256(bytes);
            if actual != proposal.response_fingerprint {
                return VerificationCheck::failed(
                    CheckId::HealResponseFingerprint,
                    "the stored Bright Data response is not the one the proposal summarises",
                    proposal.response_fingerprint.short(16),
                    actual.short(16),
                );
            }
            if let Err(check) = verify_response_metadata(bytes, proposal) {
                return check;
            }
            VerificationCheck::passed(
                CheckId::HealResponseFingerprint,
                format!("{}; status and next step match", actual.short(16)),
            )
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

/// Bind proposal text outside the legacy fingerprint to its hashed response.
///
/// Preserve the live adapter's historical projection exactly: any JSON root is
/// readable, a missing or non-string status becomes `"unknown"`, and a missing
/// or non-string next step becomes `None`. This leniency grants no authority—the
/// proposal must reproduce that projection and the response bytes must already
/// match its fingerprint—but keeping it stable lets old evidence replay.
fn verify_response_metadata(
    response: &[u8],
    proposal: &HealProposal,
) -> Result<(), VerificationCheck> {
    let value: Value = serde_json::from_slice(response).map_err(|_| {
        VerificationCheck::failed(
            CheckId::HealResponseFingerprint,
            "the hashed Bright Data response is not readable JSON",
            "the JSON envelope used to create the proposal",
            "unreadable",
        )
    })?;
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if proposal.status != status {
        return Err(VerificationCheck::failed(
            CheckId::HealResponseFingerprint,
            "the proposal status differs from the hashed Bright Data response",
            status,
            &proposal.status,
        ));
    }
    let next_step = value.get("next_step").and_then(Value::as_str);
    if proposal.next_step.as_deref() != next_step {
        return Err(VerificationCheck::failed(
            CheckId::HealResponseFingerprint,
            "the proposal next step differs from the hashed Bright Data response",
            option_text(next_step),
            option_text(proposal.next_step.as_deref()),
        ));
    }
    Ok(())
}

fn option_text(value: Option<&str>) -> &str {
    value.unwrap_or("(absent)")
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
            if proposal.request_fingerprint != expected {
                return VerificationCheck::failed(
                    CheckId::HealProposalAnswersRequest,
                    "the proposal answers a different request",
                    expected.short(16),
                    proposal.request_fingerprint.short(16),
                );
            }
            if proposal.collector_id != request.collector_id {
                return VerificationCheck::failed(
                    CheckId::HealProposalAnswersRequest,
                    "the proposal names a different collector than the request",
                    request.collector_id.as_str(),
                    proposal.collector_id.as_str(),
                );
            }
            if proposal.proposed_at < request.requested_at
                || proposal.proposed_at > receipt.completed_at
            {
                return VerificationCheck::failed(
                    CheckId::HealProposalAnswersRequest,
                    "the proposal timestamp does not follow its request inside the recorded run",
                    format!("{} through {}", request.requested_at, receipt.completed_at),
                    proposal.proposed_at.to_string(),
                );
            }
            VerificationCheck::passed(
                CheckId::HealProposalAnswersRequest,
                format!(
                    "{}; collector {}",
                    expected.short(16),
                    request.collector_id.as_str()
                ),
            )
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
    receipt: &RunReceipt,
) -> VerificationCheck {
    let recorded = receipt.approval.as_ref();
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
            if record.decided_at < proposal.proposed_at
                || !(receipt.started_at..=receipt.completed_at).contains(&record.decided_at)
            {
                return VerificationCheck::failed(
                    CheckId::ApprovalBinding,
                    "the approval timestamp does not follow its proposal inside the recorded run",
                    format!("{} through {}", proposal.proposed_at, receipt.completed_at),
                    record.decided_at.to_string(),
                );
            }
            if receipt.final_validation.is_some()
                && !matches!(
                    record.decision,
                    crate::brightdata::ApprovalDecision::Approve
                )
            {
                return VerificationCheck::failed(
                    CheckId::ApprovalBinding,
                    "the receipt records a repaired collection after rejecting the proposal",
                    "approve",
                    "reject",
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
            Some(raw) if raw.len() > MAX_VERIFICATION_METADATA_BYTES => Self::Unreadable,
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
