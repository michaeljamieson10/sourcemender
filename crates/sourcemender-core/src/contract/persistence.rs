//! Bounded admission for persisted extraction contracts.

use std::fmt;

use serde::Deserialize;

use crate::text::is_canonical_single_line;

use super::{ExtractionContract, FieldName, MAX_CONTRACT_RECORDS, MIN_CONTRACT_RECORDS};

/// Contract identities are human-readable protocol labels, not free-form prose.
const MAX_CONTRACT_ID_CHARS: usize = 128;
const MAX_CONTRACT_LABEL_CHARS: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedExtractionContract {
    #[serde(deserialize_with = "deserialize_contract_id")]
    contract_id: String,
    #[serde(deserialize_with = "deserialize_contract_label")]
    label: String,
    #[serde(deserialize_with = "deserialize_required_fields")]
    required_fields: Vec<FieldName>,
    min_records: usize,
    max_records: usize,
    max_extraction_age_seconds: Option<u64>,
    allow_unknown_fields: bool,
}

impl<'de> Deserialize<'de> for ExtractionContract {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedExtractionContract::deserialize(deserializer)?;
        if !(MIN_CONTRACT_RECORDS..=MAX_CONTRACT_RECORDS).contains(&unchecked.min_records) {
            return Err(D::Error::custom(format_args!(
                "contract minimum must be between {MIN_CONTRACT_RECORDS} and {MAX_CONTRACT_RECORDS}"
            )));
        }
        if unchecked.max_records < unchecked.min_records
            || unchecked.max_records > MAX_CONTRACT_RECORDS
        {
            return Err(D::Error::custom(format_args!(
                "contract maximum must be between its minimum and {MAX_CONTRACT_RECORDS}"
            )));
        }
        if matches!(unchecked.max_extraction_age_seconds, Some(0)) {
            return Err(D::Error::custom(
                "contract freshness window must be greater than zero seconds",
            ));
        }
        Ok(Self {
            contract_id: unchecked.contract_id,
            label: unchecked.label,
            required_fields: unchecked.required_fields,
            min_records: unchecked.min_records,
            max_records: unchecked.max_records,
            max_extraction_age_seconds: unchecked.max_extraction_age_seconds,
            allow_unknown_fields: unchecked.allow_unknown_fields,
        })
    }
}

pub(crate) fn deserialize_contract_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let contract_id = String::deserialize(deserializer)?;
    if !is_canonical_single_line(&contract_id, MAX_CONTRACT_ID_CHARS) {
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
    if !is_canonical_single_line(&label, MAX_CONTRACT_LABEL_CHARS) {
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
    deserialize_fields::<D, true>(deserializer)
}

pub(crate) fn deserialize_field_names<'de, D>(deserializer: D) -> Result<Vec<FieldName>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_fields::<D, false>(deserializer)
}

fn deserialize_fields<'de, D, const REQUIRE_NONEMPTY: bool>(
    deserializer: D,
) -> Result<Vec<FieldName>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedFields<const REQUIRE_NONEMPTY: bool>;

    impl<'de, const REQUIRE_NONEMPTY: bool> serde::de::Visitor<'de>
        for BoundedFields<REQUIRE_NONEMPTY>
    {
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
            while let Some(field) = sequence.next_element()? {
                if fields.len() == limit {
                    return Err(A::Error::custom("contract has too many required fields"));
                }
                if fields.contains(&field) {
                    return Err(A::Error::custom("contract repeats a required field"));
                }
                fields.push(field);
            }
            if REQUIRE_NONEMPTY && fields.is_empty() {
                return Err(A::Error::custom(
                    "contract must require at least one registered field",
                ));
            }
            Ok(fields)
        }
    }

    deserializer.deserialize_seq(BoundedFields::<REQUIRE_NONEMPTY>)
}
