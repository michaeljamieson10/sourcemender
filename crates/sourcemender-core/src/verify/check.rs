//! Stable verification vocabulary and individual check results.

use serde::{Deserialize, Serialize};

use crate::text::collapse_whitespace_bounded;

/// Maximum operator-facing explanation retained in one verification row.
const MAX_CHECK_DETAIL_CHARS: usize = 512;
/// Maximum recorded or re-derived comparison value retained in one row.
const MAX_CHECK_VALUE_CHARS: usize = 512;

/// Stable identity for each check, so results can be diffed across runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckId {
    /// Receipt declares the schema version this build understands.
    ReceiptSchema,
    /// Serialized receipt contains no credential or private path.
    ReceiptPrivacy,
    /// Initial collector bytes match the receipt's fingerprint.
    Collect1Fingerprint,
    /// Replaying initial validation reproduces the stored verdict.
    Validation1Determinism,
    /// Repair request re-derives its identity and matches the rejection.
    HealRequestFingerprint,
    /// Stored Bright Data response matches the proposal's recorded identity.
    HealResponseFingerprint,
    /// Repair proposal re-derives its recorded identity.
    HealProposalFingerprint,
    /// Proposal is bound to the request and collector actually sent.
    HealProposalAnswersRequest,
    /// Decision is bound to the proposal and authorizes any repaired output.
    ApprovalBinding,
    /// Repair count matches its evidence and remains within budget.
    HealRoundBudget,
    /// Repaired collector bytes match the receipt's fingerprint.
    Collect2Fingerprint,
    /// Replaying repaired validation reproduces the stored verdict.
    Validation2Determinism,
    /// Initial and repaired results used the same contract.
    SchemaStability,
    /// Accepted document matches both the receipt and its admitted payload.
    DocumentFingerprint,
}

impl CheckId {
    /// Every verification check in the order it appears in a report.
    ///
    /// Keeping the order here makes the complete proof surface easy to audit
    /// and gives future checks one obvious place to register.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::ReceiptSchema,
            Self::ReceiptPrivacy,
            Self::Collect1Fingerprint,
            Self::Validation1Determinism,
            Self::HealRequestFingerprint,
            Self::HealResponseFingerprint,
            Self::HealProposalFingerprint,
            Self::HealProposalAnswersRequest,
            Self::ApprovalBinding,
            Self::HealRoundBudget,
            Self::Collect2Fingerprint,
            Self::Validation2Determinism,
            Self::SchemaStability,
            Self::DocumentFingerprint,
        ]
    }

    /// Stable machine-readable identifier used in persisted reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReceiptSchema => "receipt.schema",
            Self::ReceiptPrivacy => "receipt.privacy",
            Self::Collect1Fingerprint => "collect-1.fingerprint",
            Self::Validation1Determinism => "validation-1.determinism",
            Self::HealRequestFingerprint => "heal-request.fingerprint",
            Self::HealResponseFingerprint => "heal-response.fingerprint",
            Self::HealProposalFingerprint => "heal-proposal.fingerprint",
            Self::HealProposalAnswersRequest => "heal-proposal.answers-request",
            Self::ApprovalBinding => "approval.binding",
            Self::HealRoundBudget => "heal.round-budget",
            Self::Collect2Fingerprint => "collect-2.fingerprint",
            Self::Validation2Determinism => "validation-2.determinism",
            Self::SchemaStability => "schema.stability",
            Self::DocumentFingerprint => "document.fingerprint",
        }
    }

    /// What a reader should understand this check to mean.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::ReceiptSchema => "The receipt declares a schema this build can read",
            Self::ReceiptPrivacy => "The receipt carries no secret or private path",
            Self::Collect1Fingerprint => "The first collector payload matches its recorded hash",
            Self::Validation1Determinism => {
                "Re-validating the first payload reproduces the recorded rejection exactly"
            }
            Self::HealRequestFingerprint => {
                "The heal request matches the recorded rejection, collector, and source"
            }
            Self::HealResponseFingerprint => {
                "The proposal is anchored to the bytes Bright Data actually returned"
            }
            Self::HealProposalFingerprint => {
                "The heal proposal re-derives its recorded fingerprint"
            }
            Self::HealProposalAnswersRequest => {
                "The proposal answers the request for the collector that was actually sent"
            }
            Self::ApprovalBinding => {
                "The decision names the proposal and authorizes any repaired collection"
            }
            Self::HealRoundBudget => {
                "The repair count matches its evidence and stays inside its budget"
            }
            Self::Collect2Fingerprint => "The repaired payload matches its recorded hash",
            Self::Validation2Determinism => {
                // Deliberately not "the recorded pass": this check replays the
                // recorded verdict, whatever it was, and a repaired run is not
                // guaranteed to have passed.
                "Re-validating the repaired payload reproduces the recorded verdict exactly"
            }
            Self::SchemaStability => "Both verdicts match the contract declared by the receipt",
            Self::DocumentFingerprint => {
                "The accepted document reconstructs from its admitted collector payload"
            }
        }
    }
}

impl std::fmt::Display for CheckId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Outcome of one independent evidence check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// Evidence was present and satisfied the check.
    Passed,
    /// Evidence was missing, unreadable, or contradicted the claim.
    Failed,
    /// The evidence this check needs was not part of the run.
    ///
    /// A run that never healed has no proposal to verify; that is not a
    /// failure, and it is never counted as a pass either.
    Skipped,
}

/// One named verification result with operator-facing context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationCheck {
    /// Stable identity of the proof obligation.
    pub id: CheckId,
    /// Plain-language description of what the check establishes.
    pub title: String,
    /// Pass, failure, or not-applicable result.
    pub status: CheckStatus,
    /// Bounded explanation of this result.
    pub detail: String,
    /// Recorded value when a mismatch needs comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// Re-derived value when a mismatch needs comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
}

impl VerificationCheck {
    pub(super) fn passed(id: CheckId, detail: impl Into<String>) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Passed,
            detail: bounded_check_text(detail, MAX_CHECK_DETAIL_CHARS),
            expected: None,
            actual: None,
        }
    }

    pub(super) fn failed(
        id: CheckId,
        detail: impl Into<String>,
        expected: impl Into<String>,
        actual: impl Into<String>,
    ) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Failed,
            detail: bounded_check_text(detail, MAX_CHECK_DETAIL_CHARS),
            expected: Some(bounded_check_text(expected, MAX_CHECK_VALUE_CHARS)),
            actual: Some(bounded_check_text(actual, MAX_CHECK_VALUE_CHARS)),
        }
    }

    pub(super) fn skipped(id: CheckId, detail: impl Into<String>) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Skipped,
            detail: bounded_check_text(detail, MAX_CHECK_DETAIL_CHARS),
            expected: None,
            actual: None,
        }
    }

    /// Whether a persisted row still matches the shape implied by its status.
    pub(super) fn is_well_formed(&self) -> bool {
        self.title == self.id.title()
            && text_is_canonical(&self.detail, MAX_CHECK_DETAIL_CHARS)
            && match self.status {
                CheckStatus::Passed | CheckStatus::Skipped => {
                    self.expected.is_none() && self.actual.is_none()
                }
                CheckStatus::Failed => {
                    self.expected
                        .as_deref()
                        .is_some_and(|value| text_is_canonical(value, MAX_CHECK_VALUE_CHARS))
                        && self
                            .actual
                            .as_deref()
                            .is_some_and(|value| text_is_canonical(value, MAX_CHECK_VALUE_CHARS))
                }
            }
    }
}

/// Normalize remote or persisted text into one bounded terminal-safe line.
fn bounded_check_text(value: impl Into<String>, max: usize) -> String {
    let value = value.into();
    let mut collapsed = collapse_whitespace_bounded(&value, max);
    collapsed.value.retain(|character| !character.is_control());

    if collapsed.value.is_empty() {
        return "(empty)".to_owned();
    }
    if collapsed.was_truncated {
        collapsed.value.pop();
        collapsed.value.push('…');
    }
    collapsed.value
}

fn text_is_canonical(value: &str, max: usize) -> bool {
    value == bounded_check_text(value, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_text_is_single_line_printable_and_bounded() {
        let passed = VerificationCheck::passed(
            CheckId::ReceiptPrivacy,
            format!("  clear\n{}\0tail  ", "x".repeat(MAX_CHECK_DETAIL_CHARS)),
        );
        assert!(passed.detail.chars().count() <= MAX_CHECK_DETAIL_CHARS);
        assert!(!passed.detail.chars().any(char::is_control));
        assert!(passed.detail.ends_with('…'));
        assert!(passed.is_well_formed());

        let failed = VerificationCheck::failed(
            CheckId::ReceiptSchema,
            "mismatch",
            "e".repeat(MAX_CHECK_VALUE_CHARS + 1),
            "\u{1b}",
        );
        assert!(failed
            .expected
            .as_deref()
            .is_some_and(|value| value.chars().count() <= MAX_CHECK_VALUE_CHARS));
        assert_eq!(failed.actual.as_deref(), Some("(empty)"));
        assert!(failed.is_well_formed());
    }
}
