//! Bounded admission for canonical research documents read from disk.

use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::UtcTimestamp;

use crate::contract::{FieldName, MAX_CONTRACT_RECORDS};
use crate::text::collapse_whitespace;

use super::{
    ResearchDocument, ResearchOpportunity, SourceEvidence, MAX_EVIDENCE_ENTRIES, MAX_EXCERPT_CHARS,
    MAX_HARDWARE_PRIZE_CHARS, MAX_LOCATION_CHARS, MAX_ORGANIZER_CHARS, MAX_SUMMARY_CHARS,
    MAX_TITLE_CHARS, SCHEMA_VERSION,
};

pub(super) fn deserialize_title<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_canonical_text(deserializer, "title", MAX_TITLE_CHARS)
}

pub(super) fn deserialize_organizer<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_canonical_text(deserializer, "organizer", MAX_ORGANIZER_CHARS)
}

pub(super) fn deserialize_location<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_canonical_text(deserializer, "location_name", MAX_LOCATION_CHARS)
}

pub(super) fn deserialize_hardware_prize<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_canonical_text(deserializer, "hardware_prize", MAX_HARDWARE_PRIZE_CHARS)
}

pub(super) fn deserialize_summary<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_canonical_text(deserializer, "summary", MAX_SUMMARY_CHARS)
}

fn deserialize_canonical_text<'de, D>(
    deserializer: D,
    field: &'static str,
    max: usize,
) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let text = String::deserialize(deserializer)?;
    if text.chars().count() > max || collapse_whitespace(&text) != text {
        return Err(D::Error::custom(format_args!(
            "persisted {field} is not bounded canonical text"
        )));
    }
    Ok(text)
}

pub(super) fn deserialize_evidence_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let field = String::deserialize(deserializer)?;
    if FieldName::from_wire(&field).is_none() {
        return Err(D::Error::custom(
            "source evidence names an unregistered field",
        ));
    }
    Ok(field)
}

pub(super) fn deserialize_evidence_excerpt<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let excerpt = String::deserialize(deserializer)?;
    if excerpt.trim().is_empty() || excerpt.chars().count() > MAX_EXCERPT_CHARS {
        return Err(D::Error::custom(format_args!(
            "source excerpt must contain at most {MAX_EXCERPT_CHARS} characters"
        )));
    }
    Ok(excerpt)
}

pub(super) fn deserialize_evidence<'de, D>(deserializer: D) -> Result<Vec<SourceEvidence>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedEvidence;

    impl<'de> serde::de::Visitor<'de> for BoundedEvidence {
        type Value = Vec<SourceEvidence>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(formatter, "at most {MAX_EVIDENCE_ENTRIES} source citations")
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let mut evidence =
                Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(MAX_EVIDENCE_ENTRIES));
            while let Some(entry) = sequence.next_element()? {
                if evidence.len() == MAX_EVIDENCE_ENTRIES {
                    return Err(A::Error::custom(format_args!(
                        "record exceeds its {MAX_EVIDENCE_ENTRIES}-citation limit"
                    )));
                }
                evidence.push(entry);
            }
            Ok(evidence)
        }
    }

    deserializer.deserialize_seq(BoundedEvidence)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedResearchDocument {
    schema_version: String,
    #[serde(deserialize_with = "crate::contract::deserialize_contract_id")]
    contract_id: String,
    collected_at: UtcTimestamp,
    #[serde(deserialize_with = "deserialize_records")]
    records: Vec<ResearchOpportunity>,
}

impl<'de> Deserialize<'de> for ResearchDocument {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let unchecked = UncheckedResearchDocument::deserialize(deserializer)?;
        if unchecked.schema_version != SCHEMA_VERSION {
            return Err(D::Error::custom(format_args!(
                "unsupported research document schema {:?}",
                unchecked.schema_version
            )));
        }
        Ok(Self {
            schema_version: unchecked.schema_version,
            contract_id: unchecked.contract_id,
            collected_at: unchecked.collected_at,
            records: unchecked.records,
        })
    }
}

fn deserialize_records<'de, D>(deserializer: D) -> Result<Vec<ResearchOpportunity>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoundedRecords;

    impl<'de> serde::de::Visitor<'de> for BoundedRecords {
        type Value = Vec<ResearchOpportunity>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "between 1 and {MAX_CONTRACT_RECORDS} research records"
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            use serde::de::Error as _;

            let mut records =
                Vec::with_capacity(sequence.size_hint().unwrap_or(0).min(MAX_CONTRACT_RECORDS));
            while let Some(record) = sequence.next_element()? {
                if records.len() == MAX_CONTRACT_RECORDS {
                    return Err(A::Error::custom(format_args!(
                        "research document exceeds its {MAX_CONTRACT_RECORDS}-record limit"
                    )));
                }
                records.push(record);
            }
            if records.is_empty() {
                return Err(A::Error::custom(
                    "accepted research document contains no records",
                ));
            }
            Ok(records)
        }
    }

    deserializer.deserialize_seq(BoundedRecords)
}
