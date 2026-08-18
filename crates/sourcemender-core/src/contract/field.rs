//! Stable extraction-field vocabulary and its shared metadata registry.

use serde::{Deserialize, Serialize};

use crate::text::{is_lowercase_registry_key, strings_equal};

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

// `ExtractedAt` remains the final declaration so an omitted metadata row is a
// compile-time array-length failure rather than a mislabelled field at runtime.
const FIELD_COUNT: usize = FieldName::ExtractedAt as usize + 1;

const FIELD_SPECS: [FieldSpec; FIELD_COUNT] = [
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

// `FieldName::spec` uses direct indexing on the validation hot path. Prove the
// enum/registry relationship while compiling the crate.
const _: () = {
    let mut index = 0;
    while index < FIELD_SPECS.len() {
        assert!(FIELD_SPECS[index].field as usize == index);
        assert!(is_lowercase_registry_key(FIELD_SPECS[index].wire_name));
        assert!(!FIELD_SPECS[index].description.is_empty());
        if let Some(hint) = FIELD_SPECS[index].brief_hint {
            assert!(!hint.is_empty());
        }
        let mut prior = 0;
        while prior < index {
            assert!(!strings_equal(
                FIELD_SPECS[prior].wire_name,
                FIELD_SPECS[index].wire_name
            ));
            assert!(!strings_equal(
                FIELD_SPECS[prior].description,
                FIELD_SPECS[index].description
            ));
            prior += 1;
        }
        index += 1;
    }
};

const ALL_FIELDS: [FieldName; FIELD_SPECS.len()] = fields_from_specs();

/// Project the ordered public vocabulary from its authoritative registry.
const fn fields_from_specs() -> [FieldName; FIELD_SPECS.len()] {
    let mut fields = [FieldName::Title; FIELD_SPECS.len()];
    let mut index = 0;
    while index < FIELD_SPECS.len() {
        fields[index] = FIELD_SPECS[index].field;
        index += 1;
    }
    fields
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_names_round_trip_through_their_wire_spelling() {
        assert_eq!(FieldName::all().len(), FIELD_SPECS.len());
        for (index, field) in FieldName::all().iter().enumerate() {
            assert_eq!(FIELD_SPECS[index].field, *field);
            assert_eq!(FieldName::from_wire(field.as_str()), Some(*field));
            let encoded = serde_json::to_value(field).unwrap();
            assert_eq!(encoded, field.as_str());
            assert_eq!(
                serde_json::from_value::<FieldName>(encoded).unwrap(),
                *field
            );
            assert_eq!(field.to_string(), field.as_str());
            assert!(!field.description().is_empty());
            assert!(field.brief_hint().is_none_or(|hint| !hint.is_empty()));
        }
        assert_eq!(FieldName::from_wire("not_a_field"), None);
    }
}
