//! Stable verification vocabulary and individual check results.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::text::{
    bounded_single_line, is_canonical_single_line, is_lowercase_registry_key, strings_equal,
};

mod persistence;

pub(super) use persistence::deserialize_checks;

/// Maximum operator-facing explanation retained in one verification row.
const MAX_CHECK_DETAIL_CHARS: usize = 512;
/// Maximum admitted title retained in one verification row.
const MAX_CHECK_TITLE_CHARS: usize = 160;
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

/// One authoritative row for a proof obligation's diagnostic and human meaning.
struct CheckSpec {
    id: CheckId,
    proof_label: &'static str,
    title: &'static str,
}

macro_rules! check_spec {
    ($id:ident, $label:literal => $title:literal) => {
        CheckSpec {
            id: CheckId::$id,
            proof_label: $label,
            title: $title,
        }
    };
}

// `DocumentFingerprint` intentionally remains the final proof obligation. Its
// discriminant makes an omitted registry row fail compilation.
pub(super) const CHECK_COUNT: usize = CheckId::DocumentFingerprint as usize + 1;
const CHECK_SPECS: [CheckSpec; CHECK_COUNT] = [
    check_spec!(
        ReceiptSchema,
        "receipt.schema" => "The receipt declares a schema this build can read"
    ),
    check_spec!(
        ReceiptPrivacy,
        "receipt.privacy" => "The receipt carries no secret or private path"
    ),
    check_spec!(
        Collect1Fingerprint,
        "collect-1.fingerprint" => "The first collector payload matches its recorded hash"
    ),
    check_spec!(
        Validation1Determinism,
        "validation-1.determinism" => "Re-validating the first payload reproduces the recorded rejection exactly"
    ),
    check_spec!(
        HealRequestFingerprint,
        "heal-request.fingerprint" => "The heal request matches the recorded rejection, collector, and source"
    ),
    check_spec!(
        HealResponseFingerprint,
        "heal-response.fingerprint" => "The proposal is anchored to the bytes Bright Data actually returned"
    ),
    check_spec!(
        HealProposalFingerprint,
        "heal-proposal.fingerprint" => "The heal proposal re-derives its recorded fingerprint"
    ),
    check_spec!(
        HealProposalAnswersRequest,
        "heal-proposal.answers-request" => "The proposal answers the request for the collector that was actually sent"
    ),
    check_spec!(
        ApprovalBinding,
        "approval.binding" => "The decision names the proposal and authorizes any repaired collection"
    ),
    check_spec!(
        HealRoundBudget,
        "heal.round-budget" => "The repair count matches its evidence and stays inside its budget"
    ),
    check_spec!(
        Collect2Fingerprint,
        "collect-2.fingerprint" => "The repaired payload matches its recorded hash"
    ),
    // Deliberately not "the recorded pass": this check replays the recorded
    // verdict, whatever it was, and a repaired run is not guaranteed to pass.
    check_spec!(
        Validation2Determinism,
        "validation-2.determinism" => "Re-validating the repaired payload reproduces the recorded verdict exactly"
    ),
    check_spec!(
        SchemaStability,
        "schema.stability" => "Both verdicts match the contract declared by the receipt"
    ),
    check_spec!(
        DocumentFingerprint,
        "document.fingerprint" => "The accepted document reconstructs from its admitted collector payload"
    ),
];

// Direct indexing is safe only while each row follows its enum declaration.
// Prove completeness and order before any verifier can produce evidence.
const _: () = {
    let mut index = 0;
    while index < CHECK_SPECS.len() {
        assert!(CHECK_SPECS[index].id as usize == index);
        assert!(is_lowercase_registry_key(CHECK_SPECS[index].proof_label));
        assert!(!CHECK_SPECS[index].title.is_empty());
        let mut prior = 0;
        while prior < index {
            assert!(!strings_equal(
                CHECK_SPECS[prior].proof_label,
                CHECK_SPECS[index].proof_label
            ));
            assert!(!strings_equal(
                CHECK_SPECS[prior].title,
                CHECK_SPECS[index].title
            ));
            prior += 1;
        }
        index += 1;
    }
};

const ALL_CHECKS: [CheckId; CHECK_SPECS.len()] = checks_from_specs();

/// Project the stable public order from the authoritative registry.
const fn checks_from_specs() -> [CheckId; CHECK_SPECS.len()] {
    let mut checks = [CheckId::ReceiptSchema; CHECK_SPECS.len()];
    let mut index = 0;
    while index < CHECK_SPECS.len() {
        checks[index] = CHECK_SPECS[index].id;
        index += 1;
    }
    checks
}

impl CheckId {
    const fn spec(self) -> &'static CheckSpec {
        &CHECK_SPECS[self as usize]
    }

    /// Every verification check in the order it appears in a report.
    ///
    /// Keeping the order here makes the complete proof surface easy to audit
    /// and gives future checks one obvious place to register.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &ALL_CHECKS
    }

    /// Stable dotted label used by `Display` and code-oriented diagnostics.
    ///
    /// Persisted JSON retains the verification-v1 `snake_case` Serde spelling;
    /// keeping that protocol distinct preserves already checked-in evidence.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.spec().proof_label
    }

    /// What a reader should understand this check to mean.
    #[must_use]
    pub const fn title(self) -> &'static str {
        self.spec().title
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
    pub(super) fn passed<'a>(id: CheckId, detail: impl Into<Cow<'a, str>>) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Passed,
            detail: bounded_check_text(detail.into(), MAX_CHECK_DETAIL_CHARS),
            expected: None,
            actual: None,
        }
    }

    pub(super) fn failed<'detail, 'expected, 'actual>(
        id: CheckId,
        detail: impl Into<Cow<'detail, str>>,
        expected: impl Into<Cow<'expected, str>>,
        actual: impl Into<Cow<'actual, str>>,
    ) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Failed,
            detail: bounded_check_text(detail.into(), MAX_CHECK_DETAIL_CHARS),
            expected: Some(bounded_check_text(expected.into(), MAX_CHECK_VALUE_CHARS)),
            actual: Some(bounded_check_text(actual.into(), MAX_CHECK_VALUE_CHARS)),
        }
    }

    pub(super) fn skipped<'a>(id: CheckId, detail: impl Into<Cow<'a, str>>) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Skipped,
            detail: bounded_check_text(detail.into(), MAX_CHECK_DETAIL_CHARS),
            expected: None,
            actual: None,
        }
    }

    /// Whether a persisted row still matches the shape implied by its status.
    pub(super) fn is_well_formed(&self) -> bool {
        self.title == self.id.title() && self.has_valid_wire_shape()
    }

    fn has_valid_wire_shape(&self) -> bool {
        is_canonical_single_line(&self.title, MAX_CHECK_TITLE_CHARS)
            && is_canonical_single_line(&self.detail, MAX_CHECK_DETAIL_CHARS)
            && match self.status {
                CheckStatus::Passed | CheckStatus::Skipped => {
                    self.expected.is_none() && self.actual.is_none()
                }
                CheckStatus::Failed => {
                    self.expected
                        .as_deref()
                        .is_some_and(|value| is_canonical_single_line(value, MAX_CHECK_VALUE_CHARS))
                        && self.actual.as_deref().is_some_and(|value| {
                            is_canonical_single_line(value, MAX_CHECK_VALUE_CHARS)
                        })
                }
            }
    }
}

/// Normalize remote or persisted text into one bounded terminal-safe line.
fn bounded_check_text(value: Cow<'_, str>, max: usize) -> String {
    if is_canonical_single_line(&value, max) {
        value.into_owned()
    } else {
        bounded_single_line(&value, max, "(empty)")
    }
}

#[cfg(test)]
mod tests;
