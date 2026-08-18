//! Shared bounded admission for persisted issue-code sets.

use std::{collections::BTreeSet, fmt};

use super::IssueCode;

pub(crate) fn deserialize_issue_codes<'de, D>(deserializer: D) -> Result<Vec<IssueCode>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_codes::<D, false>(deserializer)
}

pub(crate) fn deserialize_diagnosis_codes<'de, D>(
    deserializer: D,
) -> Result<Vec<IssueCode>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_codes::<D, true>(deserializer)
}

fn deserialize_codes<'de, D, const REQUIRE_NONEMPTY: bool>(
    deserializer: D,
) -> Result<Vec<IssueCode>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct UniqueCodes<const REQUIRE_NONEMPTY: bool>;

    impl<'de, const REQUIRE_NONEMPTY: bool> serde::de::Visitor<'de> for UniqueCodes<REQUIRE_NONEMPTY> {
        type Value = Vec<IssueCode>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            if REQUIRE_NONEMPTY {
                write!(
                    formatter,
                    "between 1 and {} unique issue codes",
                    IssueCode::all().len()
                )
            } else {
                write!(
                    formatter,
                    "at most {} unique issue codes",
                    IssueCode::all().len()
                )
            }
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let limit = IssueCode::all().len();
            let mut codes = Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(limit));
            let mut seen = BTreeSet::new();
            while let Some(code) = sequence.next_element()? {
                if codes.len() == limit {
                    return Err(A::Error::custom("issue-code list exceeds its registry"));
                }
                if !seen.insert(code) {
                    return Err(A::Error::custom("issue-code list repeats a code"));
                }
                codes.push(code);
            }
            if REQUIRE_NONEMPTY && codes.is_empty() {
                return Err(A::Error::custom(
                    "diagnosis must carry at least one issue code",
                ));
            }
            Ok(codes)
        }
    }

    deserializer.deserialize_seq(UniqueCodes::<REQUIRE_NONEMPTY>)
}
