//! The extraction contract: what `SourceMender` requires a collector to deliver.
//!
//! The contract is deliberately separate from the collector. Bright Data's
//! collector knows how to *get* fields; the contract declares which fields the
//! product cannot ship without. Tightening the contract is therefore a real,
//! ordinary product event — and it is exactly the event that makes a previously
//! healthy collector start failing, which is what `scraper heal` exists to fix.

use serde::Serialize;

mod field;
mod persistence;

pub use field::FieldName;
pub(crate) use persistence::{deserialize_contract_id, deserialize_field_names};

const MIN_CONTRACT_RECORDS: usize = 1;
pub(crate) const MAX_CONTRACT_RECORDS: usize = 500;
const BASELINE_CONTRACT_ID: &str = "opportunity-baseline";
const HARDWARE_GRADE_CONTRACT_ID: &str = "opportunity-hardware-grade";

/// What a collector must deliver for a run to be accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExtractionContract {
    /// Stable id recorded in receipts, e.g. `opportunity-baseline`.
    #[serde(deserialize_with = "persistence::deserialize_contract_id")]
    pub contract_id: String,
    /// Human label for the demo view.
    #[serde(deserialize_with = "persistence::deserialize_contract_label")]
    pub label: String,
    /// Fields that must be present, non-null, and well formed.
    #[serde(deserialize_with = "persistence::deserialize_required_fields")]
    pub required_fields: Vec<FieldName>,
    /// Reject a run that returns fewer records than this.
    pub min_records: usize,
    /// Reject a run that returns more records than this.
    pub max_records: usize,
    /// Reject records whose `extracted_at` is older than this, when set.
    pub max_extraction_age_seconds: Option<u64>,
    /// When false, a record carrying unknown keys is flagged as schema drift.
    pub allow_unknown_fields: bool,
}

impl ExtractionContract {
    /// The contract a freshly built collector is expected to satisfy.
    ///
    /// Identity and provenance only — enough to know *what* was found and
    /// *where* it came from.
    #[must_use]
    pub fn baseline() -> Self {
        Self {
            contract_id: BASELINE_CONTRACT_ID.to_owned(),
            label: "Baseline — identity and provenance".to_owned(),
            required_fields: vec![
                FieldName::Title,
                FieldName::Organizer,
                FieldName::EventUrl,
                FieldName::SourceUrl,
                FieldName::ExtractedAt,
            ],
            min_records: MIN_CONTRACT_RECORDS,
            max_records: MAX_CONTRACT_RECORDS,
            max_extraction_age_seconds: None,
            allow_unknown_fields: true,
        }
    }

    /// The contract the product actually needs to publish a briefing.
    ///
    /// This is the tightened contract used in the demo. The baseline brief does
    /// not request its added fields, so baseline-shaped output produces a real,
    /// named, deterministic failure and a real reason to ask Scraper Studio to
    /// heal.
    #[must_use]
    pub fn hardware_grade() -> Self {
        Self {
            contract_id: HARDWARE_GRADE_CONTRACT_ID.to_owned(),
            label: "Hardware grade — prize, deadline, and source evidence required".to_owned(),
            required_fields: vec![
                FieldName::Title,
                FieldName::Organizer,
                FieldName::EventUrl,
                FieldName::SourceUrl,
                FieldName::ExtractedAt,
                FieldName::PrizeType,
                FieldName::HardwarePrize,
                FieldName::SubmissionDeadline,
                FieldName::SourceEvidence,
            ],
            min_records: MIN_CONTRACT_RECORDS,
            max_records: MAX_CONTRACT_RECORDS,
            max_extraction_age_seconds: Some(30 * 24 * 60 * 60),
            allow_unknown_fields: true,
        }
    }

    /// Look up a contract by id. Unknown ids fail closed.
    #[must_use]
    pub fn by_id(contract_id: &str) -> Option<Self> {
        match contract_id {
            BASELINE_CONTRACT_ID => Some(Self::baseline()),
            HARDWARE_GRADE_CONTRACT_ID => Some(Self::hardware_grade()),
            _ => None,
        }
    }

    /// Every contract profile shipped by this build.
    #[must_use]
    pub fn catalog() -> Vec<Self> {
        vec![Self::baseline(), Self::hardware_grade()]
    }

    /// Whether this contract requires the named field.
    #[must_use]
    pub fn requires(&self, field: FieldName) -> bool {
        self.required_fields.contains(&field)
    }

    /// The plain-English brief Scraper Studio builds a collector from.
    ///
    /// Derived from the contract so the collector is asked for exactly the
    /// fields `SourceMender` will later insist on. It lives here, next to the
    /// fields, because Bright Data caps a description at
    /// [`MAX_DESCRIPTION_CHARS`](crate::brightdata::MAX_DESCRIPTION_CHARS) —
    /// a limit the prose has to be written to fit, and a test can hold it to.
    #[must_use]
    pub fn collector_brief(&self) -> String {
        let mut brief = String::with_capacity(crate::brightdata::MAX_DESCRIPTION_CHARS);
        brief.push_str("For each hackathon or developer competition listed on the page, extract: ");
        for (index, field) in self.required_fields.iter().enumerate() {
            if index > 0 {
                brief.push_str("; ");
            }
            brief.push_str(field.as_str());
            if let Some(hint) = field.brief_hint() {
                brief.push_str(" (");
                brief.push_str(hint);
                brief.push(')');
            }
        }
        brief.push_str(". Return one object per event.");
        brief
    }

    /// Fields this contract requires that another one does not.
    ///
    /// Drives the heal prompt: the collector is told precisely what it is
    /// missing, in the contract's own words.
    #[must_use]
    pub fn newly_required_since(&self, previous: &Self) -> Vec<FieldName> {
        self.required_fields
            .iter()
            .copied()
            .filter(|field| !previous.requires(*field))
            .collect()
    }
}

#[cfg(test)]
mod tests;
