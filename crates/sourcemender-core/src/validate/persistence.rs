//! Bounded deserialization for persisted validation reports.

use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use super::{ValidationReport, ValidationStatus, MAX_VALIDATION_ISSUES};
use crate::issue::ValidationIssue;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedValidationReport {
    #[serde(deserialize_with = "crate::text::deserialize_schema_version")]
    schema_version: String,
    #[serde(deserialize_with = "crate::contract::deserialize_contract_id")]
    contract_id: String,
    status: ValidationStatus,
    record_count: usize,
    payload_bytes: usize,
    payload_fingerprint: Fingerprint,
    #[serde(deserialize_with = "deserialize_issues")]
    issues: Vec<ValidationIssue>,
    validated_at: UtcTimestamp,
}

impl<'de> Deserialize<'de> for ValidationReport {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedValidationReport::deserialize(deserializer)?;
        if unchecked.status.passed() != unchecked.issues.is_empty() {
            return Err(D::Error::custom(
                "validation status contradicts the persisted diagnosis",
            ));
        }
        Ok(Self {
            schema_version: unchecked.schema_version,
            contract_id: unchecked.contract_id,
            status: unchecked.status,
            record_count: unchecked.record_count,
            payload_bytes: unchecked.payload_bytes,
            payload_fingerprint: unchecked.payload_fingerprint,
            issues: unchecked.issues,
            validated_at: unchecked.validated_at,
        })
    }
}

/// Read a diagnostic list without retaining more than the runtime budget.
pub(super) fn deserialize_issues<'de, D>(deserializer: D) -> Result<Vec<ValidationIssue>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedIssues;

    impl<'de> serde::de::Visitor<'de> for BoundedIssues {
        type Value = Vec<ValidationIssue>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {MAX_VALIDATION_ISSUES} validation issues"
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let capacity = sequence.size_hint().unwrap_or(0).min(MAX_VALIDATION_ISSUES);
            let mut issues = Vec::with_capacity(capacity);
            while let Some(issue) = sequence.next_element()? {
                if issues.len() == MAX_VALIDATION_ISSUES {
                    return Err(A::Error::custom(format_args!(
                        "validation report exceeds its {MAX_VALIDATION_ISSUES}-issue limit"
                    )));
                }
                issues.push(issue);
            }
            Ok(issues)
        }
    }

    deserializer.deserialize_seq(BoundedIssues)
}
