//! The extraction contract: what SourceMender requires a collector to deliver.
//!
//! The contract is deliberately separate from the collector. Bright Data's
//! collector knows how to *get* fields; the contract declares which fields the
//! product cannot ship without. Tightening the contract is therefore a real,
//! ordinary product event — and it is exactly the event that makes a previously
//! healthy collector start failing, which is what `scraper heal` exists to fix.

use serde::{Deserialize, Serialize};

/// Every field the `sourcemender.research-opportunity.v1` schema can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldName {
    Title,
    Organizer,
    EventUrl,
    SourceUrl,
    AnnouncementDate,
    SubmissionDeadline,
    LocationType,
    LocationName,
    SoloAllowed,
    TeamMinimum,
    TeamMaximum,
    PrizeType,
    HardwarePrize,
    EstimatedPrizeValueUsd,
    RequirementsSummary,
    EligibilitySummary,
    SourceEvidence,
    ExtractedAt,
}

impl FieldName {
    /// The JSON key a collector is expected to emit.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Organizer => "organizer",
            Self::EventUrl => "event_url",
            Self::SourceUrl => "source_url",
            Self::AnnouncementDate => "announcement_date",
            Self::SubmissionDeadline => "submission_deadline",
            Self::LocationType => "location_type",
            Self::LocationName => "location_name",
            Self::SoloAllowed => "solo_allowed",
            Self::TeamMinimum => "team_minimum",
            Self::TeamMaximum => "team_maximum",
            Self::PrizeType => "prize_type",
            Self::HardwarePrize => "hardware_prize",
            Self::EstimatedPrizeValueUsd => "estimated_prize_value_usd",
            Self::RequirementsSummary => "requirements_summary",
            Self::EligibilitySummary => "eligibility_summary",
            Self::SourceEvidence => "source_evidence",
            Self::ExtractedAt => "extracted_at",
        }
    }

    /// Plain language for the heal prompt and the demo view.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Title => "the name of the event or announcement",
            Self::Organizer => "the organization running it",
            Self::EventUrl => "the canonical event page URL",
            Self::SourceUrl => "the URL the data was read from",
            Self::AnnouncementDate => "the announcement date as YYYY-MM-DD",
            Self::SubmissionDeadline => "the submission deadline as an RFC 3339 UTC timestamp",
            Self::LocationType => "remote, in_person, or hybrid",
            Self::LocationName => "the venue or city when not remote",
            Self::SoloAllowed => "whether a single participant may enter",
            Self::TeamMinimum => "the minimum team size as a number",
            Self::TeamMaximum => "the maximum team size as a number",
            Self::PrizeType => "hardware, cash, credits, or mixed",
            Self::HardwarePrize => "the exact physical hardware awarded, by name and model",
            Self::EstimatedPrizeValueUsd => "the prize value in whole US dollars as a number",
            Self::RequirementsSummary => {
                "a one or two sentence summary of what entrants must build"
            }
            Self::EligibilitySummary => "a one or two sentence summary of who may enter",
            Self::SourceEvidence => {
                // The shape is stated, not just the meaning. A collector asked
                // only for "the source URL and the exact text" answers with a
                // map keyed by field name — which is a reasonable reading and
                // still fails the validator, for a reason the request never
                // mentioned. Observed live on 2026-08-13.
                "a list of objects, one per extracted field, \
                 each with field, source_url, and source_excerpt"
            }
            Self::ExtractedAt => "the extraction time as an RFC 3339 UTC timestamp",
        }
    }

    /// A terse hint for the collector brief, where 500 characters is a hard
    /// external limit.
    ///
    /// `None` means the field name already says everything a collector needs;
    /// a hint exists only where the *shape* or *format* cannot be guessed.
    #[must_use]
    pub const fn brief_hint(self) -> Option<&'static str> {
        match self {
            Self::AnnouncementDate => Some("YYYY-MM-DD"),
            Self::SubmissionDeadline | Self::ExtractedAt => Some("RFC 3339 UTC"),
            Self::LocationType => Some("remote, in_person, or hybrid"),
            Self::SoloAllowed => Some("true or false"),
            Self::TeamMinimum | Self::TeamMaximum | Self::EstimatedPrizeValueUsd => {
                Some("a number")
            }
            Self::PrizeType => Some("hardware, cash, credits, or mixed"),
            Self::HardwarePrize => Some("exact name and model"),
            Self::RequirementsSummary | Self::EligibilitySummary => Some("one or two sentences"),
            Self::SourceEvidence => Some("list of {field, source_url, source_excerpt}"),
            Self::Title
            | Self::Organizer
            | Self::EventUrl
            | Self::SourceUrl
            | Self::LocationName => None,
        }
    }

    #[must_use]
    pub fn all() -> &'static [Self] {
        &[
            Self::Title,
            Self::Organizer,
            Self::EventUrl,
            Self::SourceUrl,
            Self::AnnouncementDate,
            Self::SubmissionDeadline,
            Self::LocationType,
            Self::LocationName,
            Self::SoloAllowed,
            Self::TeamMinimum,
            Self::TeamMaximum,
            Self::PrizeType,
            Self::HardwarePrize,
            Self::EstimatedPrizeValueUsd,
            Self::RequirementsSummary,
            Self::EligibilitySummary,
            Self::SourceEvidence,
            Self::ExtractedAt,
        ]
    }

    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        Self::all()
            .iter()
            .copied()
            .find(|field| field.as_str() == value)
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

    #[must_use]
    pub fn catalog() -> Vec<Self> {
        vec![Self::baseline(), Self::hardware_grade()]
    }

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
        for field in FieldName::all() {
            assert_eq!(FieldName::from_wire(field.as_str()), Some(*field));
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
