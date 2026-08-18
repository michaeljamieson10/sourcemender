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
    // Preserve evidence order: diagnose the initial verdict before the repaired
    // one, because it is the first claim a reviewer encounters in the receipt.
    for summary in [
        receipt.initial_validation.as_ref(),
        receipt.final_validation.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(problem) = validation_problem(summary) {
            return Some(problem);
        }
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
    if receipt.document_fingerprint.is_some() && !state_allows_document(receipt.final_state) {
        return Some("receipt records a document before the lifecycle could accept one");
    }
    if receipt.document_fingerprint.is_none() && state_requires_document(receipt.final_state) {
        return Some("accepted-or-later receipt is missing its document identity");
    }

    if receipt.analysis.is_some() && !state_allows_analysis(receipt.final_state) {
        return Some("receipt records analysis before the lifecycle could produce it");
    }
    if receipt.analysis.is_none() && state_requires_analysis(receipt.final_state) {
        return Some("analyzed-or-later receipt is missing its analysis identity");
    }
    None
}

/// States that may legitimately retain a document, including later failure.
const fn state_allows_document(state: RunState) -> bool {
    state_requires_document(state) || matches!(state, RunState::Exhausted)
}

/// Successful lifecycle stages whose claim requires a document identity.
const fn state_requires_document(state: RunState) -> bool {
    matches!(
        state,
        RunState::Accepted | RunState::Analyzed | RunState::Produced
    )
}

/// States that may legitimately retain analysis, including later failure.
const fn state_allows_analysis(state: RunState) -> bool {
    state_requires_analysis(state) || matches!(state, RunState::Exhausted)
}

/// Successful lifecycle stages whose claim requires an analysis identity.
const fn state_requires_analysis(state: RunState) -> bool {
    matches!(state, RunState::Analyzed | RunState::Produced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_identity_rules_name_allowed_and_required_stages() {
        for state in RunState::all() {
            assert_eq!(
                state_allows_document(*state),
                matches!(
                    state,
                    RunState::Accepted
                        | RunState::Analyzed
                        | RunState::Produced
                        | RunState::Exhausted
                )
            );
            assert_eq!(
                state_requires_document(*state),
                matches!(
                    state,
                    RunState::Accepted | RunState::Analyzed | RunState::Produced
                )
            );
            assert_eq!(
                state_allows_analysis(*state),
                matches!(
                    state,
                    RunState::Analyzed | RunState::Produced | RunState::Exhausted
                )
            );
            assert_eq!(
                state_requires_analysis(*state),
                matches!(state, RunState::Analyzed | RunState::Produced)
            );
        }
    }
}
