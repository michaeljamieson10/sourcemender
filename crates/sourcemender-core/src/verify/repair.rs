//! Verification of the request → response → proposal → approval chain.
//!
//! Parsed evidence keeps absence distinct from unreadable or deleted data, so
//! a claimed artifact can never degrade into a harmless skipped check.

use serde_json::Value;
use sourcemender_foundation::Fingerprint;

use super::{CheckId, RunEvidence, VerificationCheck, MAX_VERIFICATION_METADATA_BYTES};
use crate::heal::{HealProposal, HealRequest, PROPOSAL_NEXT_STEP_FIELD, PROPOSAL_STATUS_FIELD};
use crate::receipt::{ApprovalRecord, RunReceipt};

mod evidence;
mod request;

use evidence::{first_unusable, unusable_evidence, Evidence, ReceiptClaim};
use request::verify_heal_request;

/// Named proof rows produced by the repair evidence boundary.
///
/// Every member has the same Rust type, so a struct keeps response, proposal,
/// lineage, and approval checks from being swapped by positional assembly.
pub(super) struct RepairChecks {
    pub(super) request_fingerprint: VerificationCheck,
    pub(super) response_fingerprint: VerificationCheck,
    pub(super) proposal_fingerprint: VerificationCheck,
    pub(super) proposal_answers_request: VerificationCheck,
    pub(super) approval_binding: VerificationCheck,
}

pub(super) fn verify_repair_chain(
    evidence: &RunEvidence<'_>,
    receipt: &RunReceipt,
) -> RepairChecks {
    let request = Evidence::parse(evidence.heal_request);
    let proposal: Evidence<HealProposal> = Evidence::parse(evidence.heal_proposal);
    let approval: Evidence<ApprovalRecord> = Evidence::parse(evidence.approval);

    RepairChecks {
        request_fingerprint: verify_heal_request(&request, receipt),
        response_fingerprint: verify_heal_response(
            &proposal,
            evidence.heal_response,
            ReceiptClaim::from_recorded(receipt.heal_proposal_fingerprint.is_some()),
        ),
        proposal_fingerprint: verify_heal_proposal(&proposal, receipt.heal_proposal_fingerprint),
        proposal_answers_request: verify_proposal_answers_request(&request, &proposal, receipt),
        approval_binding: verify_approval_binding(&approval, &proposal, receipt),
    }
}

/// Anchor a parsed proposal to the exact response envelope stored beside it.
///
/// Re-deriving only the proposal's own fingerprint would prove internal
/// consistency, not that it describes the third-party response on disk.
fn verify_heal_response(
    proposal: &Evidence<HealProposal>,
    response: Option<&[u8]>,
    claim: ReceiptClaim,
) -> VerificationCheck {
    if claim == ReceiptClaim::Unclaimed {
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
            claim,
            "this run received no proposal",
        ),
    }
}

/// Bind proposal text outside the v1 fingerprint to its hashed response.
///
/// Preserve the live adapter's established projection exactly: any JSON root is
/// readable, a missing or non-string status becomes `"unknown"`, and a missing
/// or non-string next step becomes `None`. This leniency grants no authority—the
/// proposal must reproduce that projection and the response bytes must already
/// match its fingerprint—but keeping it stable lets v1 evidence replay.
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
        .get(PROPOSAL_STATUS_FIELD)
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
    let next_step = value.get(PROPOSAL_NEXT_STEP_FIELD).and_then(Value::as_str);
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
            ReceiptClaim::from_recorded(recorded.is_some()),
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
    let claim = ReceiptClaim::from_recorded(
        receipt.heal_request_fingerprint.is_some() || receipt.heal_proposal_fingerprint.is_some(),
    );
    if claim == ReceiptClaim::Unclaimed {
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
            first_unusable(request.state(), proposal.state()),
            claim,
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
                    crate::brightdata::ApprovalDecision::Approve.as_str(),
                    record.decision.as_str(),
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
            first_unusable(approval.state(), proposal.state()),
            ReceiptClaim::from_recorded(recorded.is_some()),
            "this run approved nothing",
        ),
    }
}

/// Compact, human-readable identity for the safe fields in one decision.
fn approval_identity(record: &ApprovalRecord) -> String {
    format!(
        "{}, proposal {}, at {}, auto_approved={}",
        record.decision.as_str(),
        record.proposal_fingerprint.short(16),
        record.decided_at,
        record.auto_approved
    )
}
