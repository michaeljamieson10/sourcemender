//! Stable verification vocabulary and individual check results.

use std::{borrow::Cow, fmt};

use serde::{Deserialize, Serialize};

use crate::text::{bounded_single_line, is_canonical_single_line};

/// Maximum operator-facing explanation retained in one verification row.
const MAX_CHECK_DETAIL_CHARS: usize = 512;
/// Maximum historical or current title retained in one verification row.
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedVerificationCheck {
    id: CheckId,
    #[serde(deserialize_with = "deserialize_title")]
    title: String,
    status: CheckStatus,
    #[serde(deserialize_with = "deserialize_detail")]
    detail: String,
    #[serde(default, deserialize_with = "deserialize_optional_value")]
    expected: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_value")]
    actual: Option<String>,
}

impl<'de> Deserialize<'de> for VerificationCheck {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedVerificationCheck::deserialize(deserializer)?;
        let check = Self {
            id: unchecked.id,
            title: unchecked.title,
            status: unchecked.status,
            detail: unchecked.detail,
            expected: unchecked.expected,
            actual: unchecked.actual,
        };
        if !check.has_valid_wire_shape() {
            return Err(D::Error::custom("verification row contradicts its status"));
        }
        Ok(check)
    }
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
        text_is_canonical(&self.title, MAX_CHECK_TITLE_CHARS)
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
fn bounded_check_text(value: Cow<'_, str>, max: usize) -> String {
    if is_canonical_single_line(&value, max) {
        value.into_owned()
    } else {
        bounded_single_line(&value, max, "(empty)")
    }
}

fn text_is_canonical(value: &str, max: usize) -> bool {
    is_canonical_single_line(value, max)
}

fn deserialize_detail<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let detail = String::deserialize(deserializer)?;
    if !text_is_canonical(&detail, MAX_CHECK_DETAIL_CHARS) {
        return Err(D::Error::custom(
            "verification detail is not one bounded printable line",
        ));
    }
    Ok(detail)
}

fn deserialize_title<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let title = String::deserialize(deserializer)?;
    if !text_is_canonical(&title, MAX_CHECK_TITLE_CHARS) {
        return Err(D::Error::custom(
            "verification title is not one bounded printable line",
        ));
    }
    Ok(title)
}

fn deserialize_optional_value<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let value = Option::<String>::deserialize(deserializer)?;
    if value
        .as_deref()
        .is_some_and(|text| !text_is_canonical(text, MAX_CHECK_VALUE_CHARS))
    {
        return Err(D::Error::custom(
            "verification comparison is not one bounded printable line",
        ));
    }
    Ok(value)
}

pub(super) fn deserialize_checks<'de, D>(
    deserializer: D,
) -> Result<Vec<VerificationCheck>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedChecks;

    impl<'de> serde::de::Visitor<'de> for BoundedChecks {
        type Value = Vec<VerificationCheck>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {} verification checks",
                CheckId::all().len()
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let limit = CheckId::all().len();
            let mut checks = Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(limit));
            while let Some(check) = sequence.next_element()? {
                if checks.len() == limit {
                    return Err(A::Error::custom(format_args!(
                        "verification report exceeds its {limit}-check registry"
                    )));
                }
                checks.push(check);
            }
            Ok(checks)
        }
    }

    deserializer.deserialize_seq(BoundedChecks)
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

    #[test]
    fn canonical_owned_check_text_keeps_its_buffer() {
        let detail = "sha256 abcdef0123456789".to_owned();
        let original_buffer = detail.as_ptr();

        let check = VerificationCheck::passed(CheckId::Collect1Fingerprint, detail);

        assert_eq!(check.detail.as_ptr(), original_buffer);
    }

    #[test]
    fn persisted_rows_reject_status_shape_and_text_contradictions() {
        let check = VerificationCheck::passed(CheckId::ReceiptSchema, "current schema");

        let mut comparison_on_pass = serde_json::to_value(&check).unwrap();
        comparison_on_pass["expected"] = serde_json::json!("something else");
        assert!(serde_json::from_value::<VerificationCheck>(comparison_on_pass).is_err());

        let mut wrong_title = serde_json::to_value(&check).unwrap();
        wrong_title["title"] = serde_json::json!("A broader claim");
        let wrong_title: VerificationCheck = serde_json::from_value(wrong_title).unwrap();
        assert!(!wrong_title.is_well_formed());

        let mut long_detail = serde_json::to_value(check).unwrap();
        long_detail["detail"] = serde_json::json!("x".repeat(MAX_CHECK_DETAIL_CHARS + 1));
        assert!(serde_json::from_value::<VerificationCheck>(long_detail).is_err());
    }
}
