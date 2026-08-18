//! Cross-field admission for the claims inside a run receipt.
//!
//! Serde owns individual field shape in `persistence`; this module owns the
//! relationships between already typed fields. Keeping those concerns apart
//! makes the receipt's fail-closed rules readable in the same order as the
//! request → proposal → decision → result story they protect.

use crate::brightdata::ApprovalDecision;
use crate::run::RunState;
use crate::validate::ValidationStatus;

use super::{
    RunMode, RunReceipt, ValidationSummary, MAX_RECEIPT_HEAL_ROUNDS, RECEIPT_SCHEMA_VERSION,
};

/// Projection of the staged repair proof retained by a receipt.
///
/// Both repair-shape admission and final-state admission consume this same
/// projection, so one cannot silently reinterpret whether a request, proposal,
/// decision, or repaired result exists.
#[derive(Clone, Copy)]
pub(crate) struct RepairClaims {
    request: bool,
    proposal: bool,
    result: bool,
    decision: Option<ApprovalDecision>,
}

impl RepairClaims {
    pub(crate) const fn from_receipt(receipt: &RunReceipt) -> Self {
        let decision = match &receipt.approval {
            Some(approval) => Some(approval.decision),
            None => None,
        };
        Self {
            request: receipt.heal_request_fingerprint.is_some(),
            proposal: receipt.heal_proposal_fingerprint.is_some(),
            result: receipt.final_validation.is_some(),
            decision,
        }
    }

    pub(crate) const fn any(self) -> bool {
        self.request || self.proposal || self.decision.is_some() || self.result
    }

    const fn has_decision(self) -> bool {
        self.decision.is_some()
    }

    const fn approved(self) -> bool {
        matches!(self.decision, Some(ApprovalDecision::Approve))
    }

    const fn rejected(self) -> bool {
        matches!(self.decision, Some(ApprovalDecision::Reject))
    }
}

/// Projection of the initial and repaired validation frontier.
///
/// Receipt admission asks several lifecycle questions of the same two verdicts.
/// Keeping them together prevents those same-shaped statuses from being
/// independently reinterpreted by product and lifecycle checks.
#[derive(Clone, Copy)]
struct ValidationClaims {
    initial: Option<ValidationStatus>,
    repaired: Option<ValidationStatus>,
}

impl ValidationClaims {
    fn from_receipt(receipt: &RunReceipt) -> Self {
        Self {
            initial: receipt
                .initial_validation
                .as_ref()
                .map(|summary| summary.status),
            repaired: receipt
                .final_validation
                .as_ref()
                .map(|summary| summary.status),
        }
    }

    fn initial_failed(self) -> bool {
        self.initial.is_some_and(|status| !status.passed())
    }

    fn initial_passed(self) -> bool {
        self.initial.is_some_and(ValidationStatus::passed)
    }

    fn repaired_passed(self) -> bool {
        self.repaired.is_some_and(ValidationStatus::passed)
    }

    /// Whether the latest retained verdict is a pass.
    ///
    /// A repaired verdict supersedes the initial one even when a forged receipt
    /// makes them contradictory; preserving that precedence keeps the
    /// subsequent diagnostic stable.
    fn latest_passed(self) -> bool {
        self.repaired
            .or(self.initial)
            .is_some_and(ValidationStatus::passed)
    }
}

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
        if summary.contract_id != receipt.contract_id {
            return Some("receipt validation summary names a different contract");
        }
        if let Some(problem) = validation_problem(summary) {
            return Some(problem);
        }
    }
    if let Some(problem) = repair_problem(receipt) {
        return Some(problem);
    }
    product_problem(receipt).or_else(|| lifecycle_problem(receipt))
}

/// Check that a compact verdict agrees with its diagnosis and record count.
const fn validation_problem(summary: &ValidationSummary) -> Option<&'static str> {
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
    let claims = RepairClaims::from_receipt(receipt);

    if receipt.max_heal_rounds > MAX_RECEIPT_HEAL_ROUNDS {
        return Some("receipt v1 cannot represent more than one repair chain");
    }
    if receipt.heal_rounds > receipt.max_heal_rounds {
        return Some("receipt repair count exceeds its recorded budget");
    }
    if receipt.heal_rounds == 0 && claims.any() {
        return Some("receipt claims repair evidence but records zero repair rounds");
    }
    if receipt.heal_rounds > 0 && !claims.request {
        return Some("receipt records a repair round without its request identity");
    }
    if claims.has_decision() && !claims.proposal {
        return Some("receipt records a decision without its proposal identity");
    }
    if claims.request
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
        if claims.result && !matches!(approval.decision, ApprovalDecision::Approve) {
            return Some("receipt records a repaired result after rejecting the proposal");
        }
    }
    if claims.result && !claims.has_decision() {
        return Some("receipt records a repaired result without an approval");
    }
    None
}

/// Check that product identities appear only after their lifecycle stages.
fn product_problem(receipt: &RunReceipt) -> Option<&'static str> {
    let validations = ValidationClaims::from_receipt(receipt);

    if receipt.analysis.is_some() && receipt.document_fingerprint.is_none() {
        return Some("receipt records analysis without its accepted document identity");
    }
    if receipt.document_fingerprint.is_some() && !validations.latest_passed() {
        return Some("receipt records a document without a passing validation frontier");
    }
    if receipt.document_fingerprint.is_some() && !receipt.final_state.permits_document_identity() {
        return Some("receipt records a document before the lifecycle could accept one");
    }
    if receipt.document_fingerprint.is_none() && receipt.final_state.requires_document_identity() {
        return Some("accepted-or-later receipt is missing its document identity");
    }

    if receipt.analysis.is_some() && !receipt.final_state.permits_analysis_identity() {
        return Some("receipt records analysis before the lifecycle could produce it");
    }
    if receipt.analysis.is_none() && receipt.final_state.requires_analysis_identity() {
        return Some("analyzed-or-later receipt is missing its analysis identity");
    }
    None
}

/// Bind the claimed final lifecycle stage to the evidence reached by then.
///
/// `Exhausted` is deliberately permissive because any earlier stage may fail
/// into it. Every other state has one exact minimum evidence frontier; without
/// this check a forged late state could turn the missing earlier chain into
/// harmless skipped verification rows.
fn lifecycle_problem(receipt: &RunReceipt) -> Option<&'static str> {
    if receipt.collector_id.is_none() && receipt_retains_collector_activity(receipt) {
        return Some("collector activity is missing its custom collector identity");
    }

    let validations = ValidationClaims::from_receipt(receipt);
    let repair = RepairClaims::from_receipt(receipt);

    let problem = match receipt.final_state {
        RunState::Prepared | RunState::Collected => {
            receipt.initial_validation.is_some() || repair.any()
        }
        RunState::ValidationFailed => {
            let first_failure = validations.initial_failed() && !repair.any();
            let repaired_failure = validations.initial_failed()
                && repair.request
                && repair.proposal
                && repair.approved()
                && repair.result
                && !validations.repaired_passed();
            !first_failure && !repaired_failure
        }
        RunState::HealRequested => {
            !validations.initial_failed()
                || !repair.request
                || repair.proposal
                || repair.has_decision()
                || repair.result
        }
        RunState::HealProposed | RunState::AwaitingApproval => {
            !validations.initial_failed()
                || !repair.request
                || !repair.proposal
                || repair.has_decision()
                || repair.result
        }
        RunState::HealApproved | RunState::Recollected => {
            !validations.initial_failed()
                || !repair.request
                || !repair.proposal
                || !repair.approved()
                || repair.result
        }
        RunState::HealRejected => {
            !validations.initial_failed()
                || !repair.request
                || !repair.proposal
                || !repair.rejected()
                || repair.result
        }
        RunState::Validated | RunState::Accepted | RunState::Analyzed | RunState::Produced => {
            let direct_pass = validations.initial_passed() && !repair.any();
            let repaired_pass = validations.initial_failed()
                && repair.request
                && repair.proposal
                && repair.approved()
                && validations.repaired_passed();
            !direct_pass && !repaired_pass
        }
        RunState::Exhausted => false,
    };
    problem
        .then_some("final lifecycle state is ahead of its retained validation and repair evidence")
}

/// Whether the receipt's state or retained products prove a collector ran.
///
/// `Exhausted` alone is ambiguous because preparation can fail before the
/// first call. Once it retains any downstream identity, that ambiguity is
/// gone and the custom collector must remain traceable.
const fn receipt_retains_collector_activity(receipt: &RunReceipt) -> bool {
    if !matches!(
        receipt.final_state,
        RunState::Prepared | RunState::Exhausted
    ) {
        return true;
    }
    receipt.initial_validation.is_some()
        || RepairClaims::from_receipt(receipt).any()
        || receipt.document_fingerprint.is_some()
        || receipt.analysis.is_some()
}

#[cfg(test)]
mod tests {
    use crate::run::RunState;

    #[test]
    fn product_identity_rules_name_allowed_and_required_stages() {
        for state in RunState::all() {
            assert_eq!(
                state.permits_document_identity(),
                matches!(
                    state,
                    RunState::Accepted
                        | RunState::Analyzed
                        | RunState::Produced
                        | RunState::Exhausted
                )
            );
            assert_eq!(
                state.requires_document_identity(),
                matches!(
                    state,
                    RunState::Accepted | RunState::Analyzed | RunState::Produced
                )
            );
            assert_eq!(
                state.permits_analysis_identity(),
                matches!(
                    state,
                    RunState::Analyzed | RunState::Produced | RunState::Exhausted
                )
            );
            assert_eq!(
                state.requires_analysis_identity(),
                matches!(state, RunState::Analyzed | RunState::Produced)
            );
        }
    }
}
