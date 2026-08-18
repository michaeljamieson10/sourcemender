//! Structural admission for repair requests read back from disk.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::UtcTimestamp;

use crate::brightdata::{BoundedPrompt, CollectorId};
use crate::contract::FieldName;
use crate::issue::IssueCode;
use crate::opportunity::SourceUrl;
use crate::text::bounded_single_line;

use super::HealRequest;

const MAX_CONTRACT_ID_CHARS: usize = 128;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedHealRequest {
    collector_id: CollectorId,
    #[serde(deserialize_with = "deserialize_contract_id")]
    contract_id: String,
    #[serde(deserialize_with = "deserialize_failing_fields")]
    failing_fields: Vec<FieldName>,
    #[serde(deserialize_with = "deserialize_issue_codes")]
    issue_codes: Vec<IssueCode>,
    prompt: BoundedPrompt,
    verify_url: SourceUrl,
    requested_at: UtcTimestamp,
}

impl<'de> Deserialize<'de> for HealRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let unchecked = UncheckedHealRequest::deserialize(deserializer)?;
        Ok(Self {
            collector_id: unchecked.collector_id,
            contract_id: unchecked.contract_id,
            failing_fields: unchecked.failing_fields,
            issue_codes: unchecked.issue_codes,
            prompt: unchecked.prompt,
            verify_url: unchecked.verify_url,
            requested_at: unchecked.requested_at,
        })
    }
}

fn deserialize_contract_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let contract_id = String::deserialize(deserializer)?;
    if contract_id.trim().is_empty()
        || bounded_single_line(&contract_id, MAX_CONTRACT_ID_CHARS, "") != contract_id
    {
        return Err(D::Error::custom(
            "heal request contract id must be one bounded printable line",
        ));
    }
    Ok(contract_id)
}

fn deserialize_failing_fields<'de, D>(deserializer: D) -> Result<Vec<FieldName>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedFields;

    impl<'de> serde::de::Visitor<'de> for BoundedFields {
        type Value = Vec<FieldName>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {} unique fields",
                FieldName::all().len()
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let limit = FieldName::all().len();
            let mut fields = Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(limit));
            let mut seen = BTreeSet::new();
            while let Some(field) = sequence.next_element()? {
                if fields.len() == limit {
                    return Err(A::Error::custom("heal request has too many failing fields"));
                }
                if !seen.insert(field) {
                    return Err(A::Error::custom("heal request repeats a failing field"));
                }
                fields.push(field);
            }
            Ok(fields)
        }
    }

    deserializer.deserialize_seq(BoundedFields)
}

fn deserialize_issue_codes<'de, D>(deserializer: D) -> Result<Vec<IssueCode>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedCodes;

    impl<'de> serde::de::Visitor<'de> for BoundedCodes {
        type Value = Vec<IssueCode>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "between 1 and {} unique issue codes",
                IssueCode::all().len()
            )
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
                    return Err(A::Error::custom("heal request has too many issue codes"));
                }
                if !seen.insert(code) {
                    return Err(A::Error::custom("heal request repeats an issue code"));
                }
                codes.push(code);
            }
            if codes.is_empty() {
                return Err(A::Error::custom(
                    "heal request must carry at least one issue code",
                ));
            }
            Ok(codes)
        }
    }

    deserializer.deserialize_seq(BoundedCodes)
}
