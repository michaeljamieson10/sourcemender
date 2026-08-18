//! Bounded admission for canonical research documents read from disk.

use std::fmt;

use serde::Deserialize;
use sourcemender_foundation::UtcTimestamp;

use crate::contract::MAX_CONTRACT_RECORDS;

use super::{ResearchDocument, ResearchOpportunity, SCHEMA_VERSION};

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
