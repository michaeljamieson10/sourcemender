//! The extraction contract: what SourceMender requires a collector to deliver.
//!
//! The contract is deliberately separate from the collector. Bright Data's
//! collector knows how to *get* fields; the contract declares which fields the
//! product cannot ship without. Tightening the contract is therefore a real,
//! ordinary product event — and it is exactly the event that makes a previously
//! healthy collector start failing, which is what `scraper heal` exists to fix.

#![deny(missing_docs)]

use serde::{Deserialize, Serialize};

/// Every field the `sourcemender.research-opportunity.v1` schema can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldName {
    /// Event or announcement name.
    Title,
    /// Organization running the event.
    Organizer,
    /// Canonical event page URL.
    EventUrl,
    /// Public URL from which the record was extracted.
    SourceUrl,
    /// Calendar date on which the event was announced.
    AnnouncementDate,
    /// UTC instant by which submissions are due.
    SubmissionDeadline,
    /// Whether participation is remote, in person, or hybrid.
    LocationType,
    /// Venue or city for a non-remote event.
    LocationName,
    /// Whether one person may enter without a team.
    SoloAllowed,
    /// Smallest permitted team size.
    TeamMinimum,
    /// Largest permitted team size.
    TeamMaximum,
    /// Whether the prize is hardware, cash, credits, or mixed.
    PrizeType,
    /// Exact physical hardware awarded, including model when available.
    HardwarePrize,
    /// Estimated whole-dollar value of the prize.
    EstimatedPrizeValueUsd,
    /// Short description of what entrants must build.
    RequirementsSummary,
    /// Short description of who may enter.
    EligibilitySummary,
    /// Field-level source citations supporting the record.
    SourceEvidence,
    /// UTC instant at which the extraction ran.
    ExtractedAt,
}

/// Everything downstream needs to know about one schema field.
///
/// The rows deliberately follow the enum declaration order. Keeping wire
/// names, human descriptions, and compact collector hints together prevents a
/// new field from being explained differently by validation, healing, and
/// collector creation.
#[derive(Clone, Copy)]
struct FieldSpec {
    field: FieldName,
    wire_name: &'static str,
    description: &'static str,
    brief_hint: Option<&'static str>,
}

const FIELD_SPECS: [FieldSpec; 18] = [
    FieldSpec {
        field: FieldName::Title,
        wire_name: "title",
        description: "the name of the event or announcement",
        brief_hint: None,
    },
    FieldSpec {
        field: FieldName::Organizer,
        wire_name: "organizer",
        description: "the organization running it",
        brief_hint: None,
    },
    FieldSpec {
        field: FieldName::EventUrl,
        wire_name: "event_url",
        description: "the canonical event page URL",
        brief_hint: None,
    },
    FieldSpec {
        field: FieldName::SourceUrl,
        wire_name: "source_url",
        description: "the URL the data was read from",
        brief_hint: None,
    },
    FieldSpec {
        field: FieldName::AnnouncementDate,
        wire_name: "announcement_date",
        description: "the announcement date as YYYY-MM-DD",
        brief_hint: Some("YYYY-MM-DD"),
    },
    FieldSpec {
        field: FieldName::SubmissionDeadline,
        wire_name: "submission_deadline",
        description: "the submission deadline as an RFC 3339 UTC timestamp",
        brief_hint: Some("RFC 3339 UTC"),
    },
    FieldSpec {
        field: FieldName::LocationType,
        wire_name: "location_type",
        description: "remote, in_person, or hybrid",
        brief_hint: Some("remote, in_person, or hybrid"),
    },
    FieldSpec {
        field: FieldName::LocationName,
        wire_name: "location_name",
        description: "the venue or city when not remote",
        brief_hint: None,
    },
    FieldSpec {
        field: FieldName::SoloAllowed,
        wire_name: "solo_allowed",
        description: "whether a single participant may enter",
        brief_hint: Some("true or false"),
    },
    FieldSpec {
        field: FieldName::TeamMinimum,
        wire_name: "team_minimum",
        description: "the minimum team size as a number",
        brief_hint: Some("a number"),
    },
    FieldSpec {
        field: FieldName::TeamMaximum,
        wire_name: "team_maximum",
        description: "the maximum team size as a number",
        brief_hint: Some("a number"),
    },
    FieldSpec {
        field: FieldName::PrizeType,
        wire_name: "prize_type",
        description: "hardware, cash, credits, or mixed",
        brief_hint: Some("hardware, cash, credits, or mixed"),
    },
    FieldSpec {
        field: FieldName::HardwarePrize,
        wire_name: "hardware_prize",
        description: "the exact physical hardware awarded, by name and model",
        brief_hint: Some("exact name and model"),
    },
    FieldSpec {
        field: FieldName::EstimatedPrizeValueUsd,
        wire_name: "estimated_prize_value_usd",
        description: "the prize value in whole US dollars as a number",
        brief_hint: Some("a number"),
    },
    FieldSpec {
        field: FieldName::RequirementsSummary,
        wire_name: "requirements_summary",
        description: "a one or two sentence summary of what entrants must build",
        brief_hint: Some("one or two sentences"),
    },
    FieldSpec {
        field: FieldName::EligibilitySummary,
        wire_name: "eligibility_summary",
        description: "a one or two sentence summary of who may enter",
        brief_hint: Some("one or two sentences"),
    },
    FieldSpec {
        field: FieldName::SourceEvidence,
        wire_name: "source_evidence",
        // The shape is stated, not just the meaning. Asking only for "the
        // source URL and exact text" can reasonably produce a map keyed by
        // field name, which still fails the validator.
        description: "a list of objects, one per extracted field, each with field, source_url, and source_excerpt",
        brief_hint: Some("list of {field, source_url, source_excerpt}"),
    },
    FieldSpec {
        field: FieldName::ExtractedAt,
        wire_name: "extracted_at",
        description: "the extraction time as an RFC 3339 UTC timestamp",
        brief_hint: Some("RFC 3339 UTC"),
    },
];

const ALL_FIELDS: [FieldName; 18] = [
    FieldName::Title,
    FieldName::Organizer,
    FieldName::EventUrl,
    FieldName::SourceUrl,
    FieldName::AnnouncementDate,
    FieldName::SubmissionDeadline,
    FieldName::LocationType,
    FieldName::LocationName,
    FieldName::SoloAllowed,
    FieldName::TeamMinimum,
    FieldName::TeamMaximum,
    FieldName::PrizeType,
    FieldName::HardwarePrize,
    FieldName::EstimatedPrizeValueUsd,
    FieldName::RequirementsSummary,
    FieldName::EligibilitySummary,
    FieldName::SourceEvidence,
    FieldName::ExtractedAt,
];

impl FieldName {
    const fn spec(self) -> &'static FieldSpec {
        &FIELD_SPECS[self as usize]
    }

    /// The JSON key a collector is expected to emit.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.spec().wire_name
    }

    /// Plain language for the heal prompt and the demo view.
    #[must_use]
    pub const fn description(self) -> &'static str {
        self.spec().description
    }

    /// A terse hint for the collector brief, where 500 characters is a hard
    /// external limit.
    ///
    /// `None` means the field name already says everything a collector needs;
    /// a hint exists only where the *shape* or *format* cannot be guessed.
    #[must_use]
    pub const fn brief_hint(self) -> Option<&'static str> {
        self.spec().brief_hint
    }

    /// Every schema field in stable declaration order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &ALL_FIELDS
    }

    /// Resolve an exact JSON field spelling to its typed identity.
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        FIELD_SPECS
            .iter()
            .find(|spec| spec.wire_name == value)
            .map(|spec| spec.field)
    }
}

impl std::fmt::Display for FieldName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// What a collector must deliver for a run to be accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractionContract {
    /// Stable id recorded in receipts, e.g. `opportunity-baseline`.
    pub contract_id: String,
    /// Human label for the demo view.
    pub label: String,
    /// Fields that must be present, non-null, and well formed.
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
            contract_id: "opportunity-baseline".to_owned(),
            label: "Baseline — identity and provenance".to_owned(),
            required_fields: vec![
                FieldName::Title,
                FieldName::Organizer,
                FieldName::EventUrl,
                FieldName::SourceUrl,
                FieldName::ExtractedAt,
            ],
            min_records: 1,
            max_records: 500,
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
            contract_id: "opportunity-hardware-grade".to_owned(),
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
            min_records: 1,
            max_records: 500,
            max_extraction_age_seconds: Some(30 * 24 * 60 * 60),
            allow_unknown_fields: true,
        }
    }

    /// Look up a contract by id. Unknown ids fail closed.
    #[must_use]
    pub fn by_id(contract_id: &str) -> Option<Self> {
        Self::catalog()
            .into_iter()
            .find(|contract| contract.contract_id == contract_id)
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
    /// fields SourceMender will later insist on. It lives here, next to the
    /// fields, because Bright Data caps a description at
    /// [`MAX_DESCRIPTION_CHARS`](crate::brightdata::MAX_DESCRIPTION_CHARS) —
    /// a limit the prose has to be written to fit, and a test can hold it to.
    #[must_use]
    pub fn collector_brief(&self) -> String {
        let fields = self
            .required_fields
            .iter()
            .map(|field| match field.brief_hint() {
                Some(hint) => format!("{} ({hint})", field.as_str()),
                None => field.as_str().to_owned(),
            })
            .collect::<Vec<_>>()
            .join("; ");
        format!(
            "For each hackathon or developer competition listed on the page, extract: {fields}. \
             Return one object per event."
        )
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
    fn field_names_round_trip_through_their_wire_spelling() {
        for (index, field) in FieldName::all().iter().enumerate() {
            assert_eq!(FIELD_SPECS[index].field, *field);
            assert_eq!(FieldName::from_wire(field.as_str()), Some(*field));
            assert_eq!(serde_json::to_value(field).unwrap(), field.as_str());
            assert!(!field.description().is_empty());
        }
        assert_eq!(FieldName::from_wire("not_a_field"), None);
    }

    #[test]
    fn unknown_contract_ids_fail_closed() {
        assert!(ExtractionContract::by_id("opportunity-baseline").is_some());
        assert!(ExtractionContract::by_id("opportunity-hardware-grade").is_some());
        assert!(ExtractionContract::by_id("whatever-i-typed").is_none());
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
