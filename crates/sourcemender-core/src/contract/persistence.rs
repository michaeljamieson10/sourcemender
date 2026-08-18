//! Bounded admission for persisted extraction contracts.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;

use crate::text::bounded_single_line;

use super::FieldName;

/// Contract identities are human-readable protocol labels, not free-form prose.
const MAX_CONTRACT_ID_CHARS: usize = 128;
const MAX_CONTRACT_LABEL_CHARS: usize = 200;

pub(crate) fn deserialize_contract_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let contract_id = String::deserialize(deserializer)?;
    if contract_id.trim().is_empty()
        || bounded_single_line(&contract_id, MAX_CONTRACT_ID_CHARS, "") != contract_id
    {
        return Err(D::Error::custom(
            "contract id must be one bounded printable line",
        ));
    }
    Ok(contract_id)
}

pub(super) fn deserialize_contract_label<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let label = String::deserialize(deserializer)?;
    if label.trim().is_empty() || bounded_single_line(&label, MAX_CONTRACT_LABEL_CHARS, "") != label
    {
        return Err(D::Error::custom(
            "contract label must be one bounded printable line",
        ));
    }
    Ok(label)
}

pub(super) fn deserialize_required_fields<'de, D>(
    deserializer: D,
) -> Result<Vec<FieldName>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedFields;

    impl<'de> serde::de::Visitor<'de> for BoundedFields {
        type Value = Vec<FieldName>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {} unique registered fields",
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
                    return Err(A::Error::custom("contract has too many required fields"));
                }
                if !seen.insert(field) {
                    return Err(A::Error::custom("contract repeats a required field"));
                }
                fields.push(field);
            }
            Ok(fields)
        }
    }

    deserializer.deserialize_seq(BoundedFields)
}
