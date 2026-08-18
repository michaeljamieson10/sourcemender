//! Cross-field admission for the claims inside a run receipt.
//!
//! Serde owns individual field shape in `persistence`; this module owns the
//! relationships between already typed fields. Keeping those concerns apart
//! makes the receipt's fail-closed rules readable in the same order as the
//! request → proposal → decision → result story they protect.

use crate::brightdata::ApprovalDecision;
use crate::run::RunState;

use super::{RunMode, RunReceipt, ValidationSummary, RECEIPT_SCHEMA_VERSION};

/// Explain the first contradiction in one receipt.
pub(super) fn problem(receipt: &RunReceipt) -> Option<&'static str> {
    if receipt.schema_version != RECEIPT_SCHEMA_VERSION {
        return Some("schema version is not the one this build reads");
    }
    if matches!(receipt.mode, RunMode::Unknown) {
        return Some("persisted receipts must name live or fixture execution");
    }
    if receipt.started_at > receipt.completed_at {
        return Some("receipt completion time predates the start of the run");
    }
    if !crate::opportunity::source_origin_is_canonical(&receipt.source_origin) {
        return Some("receipt source origin is not the canonical public projection");
    }
    if let Some(problem) = receipt
        .initial_validation
        .as_ref()
        .and_then(validation_problem)
        .or_else(|| {
            receipt
                .final_validation
                .as_ref()
                .and_then(validation_problem)
        })
    {
        return Some(problem);
    }
    if let Some(problem) = repair_problem(receipt) {
        return Some(problem);
    }
    product_problem(receipt)
}

/// Check that a compact verdict agrees with its diagnosis and record count.
fn validation_problem(summary: &ValidationSummary) -> Option<&'static str> {
    if summary.status.passed() {
        if summary.record_count == 0 {
            return Some("passing validation summary records no admitted data");
        }
        if !summary.issue_codes.is_empty() || !summary.failing_fields.is_empty() {
            return Some("passing validation summary retains failure residue");
        }
    } else if summary.issue_codes.is_empty() {
        return Some("failed validation summary carries no named diagnosis");
    }
    None
}

/// Check the staged request → proposal → decision → result claim.
fn repair_problem(receipt: &RunReceipt) -> Option<&'static str> {
    let has_request = receipt.heal_request_fingerprint.is_some();
    let has_proposal = receipt.heal_proposal_fingerprint.is_some();
    let has_approval = receipt.approval.is_some();
    let has_result = receipt.final_validation.is_some();
    let claims_repair = has_request || has_proposal || has_approval || has_result;

    if receipt.heal_rounds > receipt.max_heal_rounds {
        return Some("receipt repair count exceeds its recorded budget");
    }
    if receipt.heal_rounds == 0 && claims_repair {
        return Some("receipt claims repair evidence but records zero repair rounds");
    }
    if receipt.heal_rounds > 0 && !has_request {
        return Some("receipt records a repair round without its request identity");
    }
    if has_proposal && !has_request {
        return Some("receipt records a proposal without its repair request");
    }
    if has_approval && !has_proposal {
        return Some("receipt records a decision without its proposal identity");
    }
    if has_request
        && receipt
            .initial_validation
            .as_ref()
            .is_none_or(|summary| summary.status.passed())
    {
        return Some("receipt records a repair request without a failed initial verdict");
    }

    if let Some(approval) = receipt.approval.as_ref() {
        if receipt.heal_proposal_fingerprint != Some(approval.proposal_fingerprint) {
            return Some("receipt decision names a different repair proposal");
        }
        if !(receipt.started_at..=receipt.completed_at).contains(&approval.decided_at) {
            return Some("receipt decision time falls outside the run");
        }
        if has_result && !matches!(approval.decision, ApprovalDecision::Approve) {
            return Some("receipt records a repaired result after rejecting the proposal");
        }
    }
    if has_result && !has_approval {
        return Some("receipt records a repaired result without an approval");
    }
    None
}

/// Check that product identities appear only after their lifecycle stages.
fn product_problem(receipt: &RunReceipt) -> Option<&'static str> {
    let document_state = matches!(
        receipt.final_state,
        RunState::Accepted | RunState::Analyzed | RunState::Produced | RunState::Exhausted
    );
    if receipt.document_fingerprint.is_some() && !document_state {
        return Some("receipt records a document before the lifecycle could accept one");
    }
    if receipt.document_fingerprint.is_none()
        && matches!(
            receipt.final_state,
            RunState::Accepted | RunState::Analyzed | RunState::Produced
        )
    {
        return Some("accepted-or-later receipt is missing its document identity");
    }

    let analysis_state = matches!(
        receipt.final_state,
        RunState::Analyzed | RunState::Produced | RunState::Exhausted
    );
    if receipt.analysis.is_some() && !analysis_state {
        return Some("receipt records analysis before the lifecycle could produce it");
    }
    if receipt.analysis.is_none()
        && matches!(receipt.final_state, RunState::Analyzed | RunState::Produced)
    {
        return Some("analyzed-or-later receipt is missing its analysis identity");
    }
    None
}
