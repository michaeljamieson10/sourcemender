//! Structural admission for repair requests read back from disk.

use serde::Deserialize;
use sourcemender_foundation::UtcTimestamp;

use crate::brightdata::{BoundedPrompt, CollectorId};
use crate::contract::{deserialize_contract_id, deserialize_field_names, FieldName};
use crate::issue::{deserialize_diagnosis_codes, IssueCode};
use crate::opportunity::SourceUrl;

use super::HealRequest;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedHealRequest {
    collector_id: CollectorId,
    #[serde(deserialize_with = "deserialize_contract_id")]
    contract_id: String,
    #[serde(deserialize_with = "deserialize_field_names")]
    failing_fields: Vec<FieldName>,
    #[serde(deserialize_with = "deserialize_diagnosis_codes")]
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
