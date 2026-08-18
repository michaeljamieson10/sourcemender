//! The extraction contract: what `SourceMender` requires a collector to deliver.
//!
//! The contract is deliberately separate from the collector. Bright Data's
//! collector knows how to *get* fields; the contract declares which fields the
//! product cannot ship without. Tightening the contract is therefore a real,
//! ordinary product event — and it is exactly the event that makes a previously
//! healthy collector start failing, which is what `scraper heal` exists to fix.

use serde::Serialize;

use crate::text::{is_lowercase_registry_key, strings_equal};

mod field;
mod persistence;

pub use field::FieldName;
pub(crate) use persistence::{deserialize_contract_id, deserialize_field_names};

const MIN_CONTRACT_RECORDS: usize = 1;
pub(crate) const MAX_CONTRACT_RECORDS: usize = 500;

/// One authoritative row for each extraction profile shipped by this build.
struct ContractSpec {
    contract_id: &'static str,
    label: &'static str,
    required_fields: &'static [FieldName],
    min_records: usize,
    max_records: usize,
    max_extraction_age_seconds: Option<u64>,
    allow_unknown_fields: bool,
}

const BASELINE_SPEC: ContractSpec = ContractSpec {
    contract_id: "opportunity-baseline",
    label: "Baseline — identity and provenance",
    required_fields: &[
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
};

const HARDWARE_GRADE_SPEC: ContractSpec = ContractSpec {
    contract_id: "opportunity-hardware-grade",
    label: "Hardware grade — prize, deadline, and source evidence required",
    required_fields: &[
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
};

const CONTRACT_SPECS: [&ContractSpec; 2] = [&BASELINE_SPEC, &HARDWARE_GRADE_SPEC];

const COLLECTOR_BRIEF_PREFIX: &str =
    "For each hackathon or developer competition listed on the page, extract: ";
const COLLECTOR_BRIEF_SUFFIX: &str = ". Return one object per event.";
const COMPACT_COLLECTOR_BRIEF_PREFIX: &str = "One JSON object per hackathon: ";

/// Keep shape hints whose meaning cannot reliably be inferred from a key when
/// the widest admitted custom contract needs the compact brief form.
const fn compact_brief_hint(field: FieldName) -> Option<&'static str> {
    match field {
        FieldName::AnnouncementDate
        | FieldName::SubmissionDeadline
        | FieldName::LocationType
        | FieldName::PrizeType
        | FieldName::SourceEvidence
        | FieldName::ExtractedAt => field.brief_hint(),
        _ => None,
    }
}

// A shipped profile must be meaningful before it can become selectable. Keep
// these structural guarantees at compile time; tests separately protect the
// public ids, ordering, persistence boundary, and relationships between rows.
const _: () = {
    let mut spec_index = 0;
    while spec_index < CONTRACT_SPECS.len() {
        let spec = CONTRACT_SPECS[spec_index];
        assert!(is_lowercase_registry_key(spec.contract_id));
        assert!(!spec.label.is_empty());
        assert!(spec.min_records >= MIN_CONTRACT_RECORDS);
        assert!(spec.min_records <= spec.max_records);
        assert!(spec.max_records <= MAX_CONTRACT_RECORDS);
        assert!(!spec.required_fields.is_empty());
        assert!(spec.required_fields.len() <= FieldName::all().len());
        if let Some(max_age) = spec.max_extraction_age_seconds {
            assert!(max_age > 0);
        }

        let mut prior_spec_index = 0;
        while prior_spec_index < spec_index {
            assert!(!strings_equal(
                CONTRACT_SPECS[prior_spec_index].contract_id,
                spec.contract_id
            ));
            assert!(!strings_equal(
                CONTRACT_SPECS[prior_spec_index].label,
                spec.label
            ));
            prior_spec_index += 1;
        }

        let mut field_index = 0;
        while field_index < spec.required_fields.len() {
            let mut prior_index = 0;
            while prior_index < field_index {
                assert!(
                    spec.required_fields[prior_index] as usize
                        != spec.required_fields[field_index] as usize
                );
                prior_index += 1;
            }
            field_index += 1;
        }
        spec_index += 1;
    }
};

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
        Self::from_spec(&BASELINE_SPEC)
    }

    /// The contract the product actually needs to publish a briefing.
    ///
    /// This is the tightened contract used in the demo. The baseline brief does
    /// not request its added fields, so baseline-shaped output produces a real,
    /// named, deterministic failure and a real reason to ask Scraper Studio to
    /// heal.
    #[must_use]
    pub fn hardware_grade() -> Self {
        Self::from_spec(&HARDWARE_GRADE_SPEC)
    }

    /// Look up a contract by id. Unknown ids fail closed.
    #[must_use]
    pub fn by_id(contract_id: &str) -> Option<Self> {
        CONTRACT_SPECS
            .iter()
            .copied()
            .find(|spec| spec.contract_id == contract_id)
            .map(Self::from_spec)
    }

    /// Every contract profile shipped by this build.
    #[must_use]
    pub fn catalog() -> Vec<Self> {
        CONTRACT_SPECS
            .iter()
            .copied()
            .map(Self::from_spec)
            .collect()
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
        let verbose = self.render_collector_brief(
            COLLECTOR_BRIEF_PREFIX,
            COLLECTOR_BRIEF_SUFFIX,
            FieldName::brief_hint,
        );
        if verbose.chars().count() <= crate::brightdata::MAX_DESCRIPTION_CHARS {
            return verbose;
        }

        // An admitted custom profile may require all 18 registered fields.
        // Retain every key while shortening only explanatory prose and hints
        // that the key already makes clear.
        self.render_collector_brief(COMPACT_COLLECTOR_BRIEF_PREFIX, ".", compact_brief_hint)
    }

    /// Render one deterministic prompt form without filtering required keys.
    fn render_collector_brief(
        &self,
        prefix: &str,
        suffix: &str,
        hint_for: fn(FieldName) -> Option<&'static str>,
    ) -> String {
        let mut brief = String::with_capacity(crate::brightdata::MAX_DESCRIPTION_CHARS);
        brief.push_str(prefix);
        for (index, field) in self.required_fields.iter().enumerate() {
            if index > 0 {
                brief.push_str("; ");
            }
            brief.push_str(field.as_str());
            if let Some(hint) = hint_for(*field) {
                brief.push_str(" (");
                brief.push_str(hint);
                brief.push(')');
            }
        }
        brief.push_str(suffix);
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

    /// Materialize the owned wire shape from one static profile row.
    fn from_spec(spec: &ContractSpec) -> Self {
        Self {
            contract_id: spec.contract_id.to_owned(),
            label: spec.label.to_owned(),
            required_fields: spec.required_fields.to_vec(),
            min_records: spec.min_records,
            max_records: spec.max_records,
            max_extraction_age_seconds: spec.max_extraction_age_seconds,
            allow_unknown_fields: spec.allow_unknown_fields,
        }
    }
}

#[cfg(test)]
mod tests;
