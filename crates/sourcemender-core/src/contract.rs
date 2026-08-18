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
    /// This is the tightened contract used in the demo. A collector built for
    /// [`Self::baseline`] cannot satisfy it, which produces a real, named,
    /// deterministic failure and a real reason to ask Scraper Studio to heal.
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
mod tests {
    use super::*;

    #[test]
    fn unknown_contract_ids_fail_closed() {
        for contract in ExtractionContract::catalog() {
            assert_eq!(
                ExtractionContract::by_id(&contract.contract_id),
                Some(contract)
            );
        }
        assert!(ExtractionContract::by_id("whatever-i-typed").is_none());
    }

    #[test]
    fn persisted_contracts_use_the_shared_bounded_identity_rule() {
        let baseline = serde_json::to_value(ExtractionContract::baseline()).unwrap();

        let mut blank = baseline.clone();
        blank["contract_id"] = serde_json::json!("   ");
        assert!(serde_json::from_value::<ExtractionContract>(blank).is_err());

        let mut oversized = baseline.clone();
        oversized["contract_id"] = serde_json::json!("x".repeat(129));
        assert!(serde_json::from_value::<ExtractionContract>(oversized).is_err());

        let mut oversized_label = baseline.clone();
        oversized_label["label"] = serde_json::json!("x".repeat(201));
        assert!(serde_json::from_value::<ExtractionContract>(oversized_label).is_err());

        let mut duplicate_field = baseline.clone();
        let field = duplicate_field["required_fields"][0].clone();
        duplicate_field["required_fields"]
            .as_array_mut()
            .unwrap()
            .push(field);
        assert!(serde_json::from_value::<ExtractionContract>(duplicate_field).is_err());

        let all_fields = FieldName::all()
            .iter()
            .map(|field| serde_json::json!(field.as_str()))
            .collect::<Vec<_>>();
        let mut at_field_limit = baseline.clone();
        at_field_limit["required_fields"] = serde_json::Value::Array(all_fields.clone());
        assert!(serde_json::from_value::<ExtractionContract>(at_field_limit).is_ok());

        let mut over_field_limit = baseline.clone();
        let mut repeated_registry = all_fields;
        repeated_registry.push(serde_json::json!(FieldName::Title.as_str()));
        over_field_limit["required_fields"] = serde_json::Value::Array(repeated_registry);
        let error = serde_json::from_value::<ExtractionContract>(over_field_limit).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("contract has too many required fields"),
            "unexpected error: {error}"
        );

        let mut no_fields = baseline.clone();
        no_fields["required_fields"] = serde_json::json!([]);
        assert!(serde_json::from_value::<ExtractionContract>(no_fields).is_err());

        let mut zero_minimum = baseline.clone();
        zero_minimum["min_records"] = serde_json::json!(0);
        assert!(serde_json::from_value::<ExtractionContract>(zero_minimum).is_err());

        let mut inverted_range = baseline.clone();
        inverted_range["min_records"] = serde_json::json!(2);
        inverted_range["max_records"] = serde_json::json!(1);
        assert!(serde_json::from_value::<ExtractionContract>(inverted_range).is_err());

        let mut excessive_maximum = baseline.clone();
        excessive_maximum["max_records"] = serde_json::json!(MAX_CONTRACT_RECORDS + 1);
        assert!(serde_json::from_value::<ExtractionContract>(excessive_maximum).is_err());

        let mut unknown_member = baseline;
        unknown_member["future_policy"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ExtractionContract>(unknown_member).is_err());
    }

    #[test]
    fn every_shipped_contract_produces_a_brief_bright_data_will_accept() {
        for contract in ExtractionContract::catalog() {
            let brief = contract.collector_brief();
            // The default contract used to build a 630-character brief, which
            // the adapter refused before any call could be made — `source
            // create` was unusable unless you configured a smaller contract
            // first.
            assert!(
                brief.chars().count() <= crate::brightdata::MAX_DESCRIPTION_CHARS,
                "{} builds a {}-character brief; the limit is {}",
                contract.contract_id,
                brief.chars().count(),
                crate::brightdata::MAX_DESCRIPTION_CHARS
            );
            // Fitting must never come from quietly dropping a field.
            for field in &contract.required_fields {
                assert!(
                    brief.contains(field.as_str()),
                    "{} was left out of the {} brief",
                    field,
                    contract.contract_id
                );
            }
            assert!(crate::brightdata::BoundedPrompt::description(&brief).is_ok());
        }
    }

    #[test]
    fn the_brief_states_the_shape_of_the_field_a_name_cannot_describe() {
        let brief = ExtractionContract::hardware_grade().collector_brief();
        assert!(brief.contains("list of {field, source_url, source_excerpt}"));
    }

    #[test]
    fn collector_brief_text_is_a_stable_external_protocol() {
        assert_eq!(
            ExtractionContract::baseline().collector_brief(),
            "For each hackathon or developer competition listed on the page, extract: \
             title; organizer; event_url; source_url; extracted_at (RFC 3339 UTC). \
             Return one object per event."
        );
    }

    #[test]
    fn the_tightened_contract_is_a_strict_superset_of_the_baseline() {
        let baseline = ExtractionContract::baseline();
        let tightened = ExtractionContract::hardware_grade();
        for field in &baseline.required_fields {
            assert!(
                tightened.requires(*field),
                "{field} was dropped by the tightened contract"
            );
        }
        let added = tightened.newly_required_since(&baseline);
        assert!(added.contains(&FieldName::HardwarePrize));
        assert!(added.contains(&FieldName::SourceEvidence));
        assert!(added.contains(&FieldName::SubmissionDeadline));
        assert!(!added.contains(&FieldName::Title));
    }
}
