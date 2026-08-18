//! Bounded deserialization for persisted validation reports.

use std::fmt;

use crate::issue::ValidationIssue;

use super::MAX_VALIDATION_ISSUES;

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
