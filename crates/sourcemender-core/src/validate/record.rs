//! Per-record normalization and semantic validation.
//!
//! Payload admission stays in the parent module. This module begins only after
//! JSON has been reduced to an object-shaped domain record.

use serde_json::{Map, Value};
use sourcemender_foundation::UtcTimestamp;

use super::{has_issue_capacity, json_kind, CLOCK_SKEW_TOLERANCE_SECONDS};
use crate::contract::{ExtractionContract, FieldName};
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::{
    CalendarDate, LocationType, PrizeType, ResearchOpportunity, SourceEvidence, SourceUrl,
    MAX_HARDWARE_PRIZE_CHARS, MAX_LOCATION_CHARS, MAX_ORGANIZER_CHARS, MAX_PRIZE_VALUE_USD,
    MAX_SUMMARY_CHARS, MAX_TEAM_SIZE, MAX_TITLE_CHARS,
};

mod field;

use field::{
    date_field, evidence_field, number_field, optional_text, text_field, timestamp_field, url_field,
};

/// Enough examples to explain schema drift without hiding known-field errors.
const MAX_UNKNOWN_FIELD_ISSUES_PER_RECORD: usize = 32;

/// Immutable identity shared by every rule that validates one record.
///
/// Diagnostics remain a separate mutable argument so every rule makes its
/// observable effect explicit, while these three same-record values cannot be
/// accidentally mixed across helper calls.
#[derive(Clone, Copy)]
struct RecordView<'a> {
    record: &'a Map<String, Value>,
    index: usize,
    contract: &'a ExtractionContract,
}

/// Validate one record and normalize it. Returns `None` when the record is too
/// broken to normalize; every reason is recorded in `issues` either way.
pub(super) fn validate_record(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    now: UtcTimestamp,
    issues: &mut Vec<ValidationIssue>,
) -> Option<ResearchOpportunity> {
    let before = issues.len();
    let view = RecordView {
        record,
        index,
        contract,
    };
    check_unknown_fields(view, issues);

    let identity = read_identity(view, issues);
    let timeline = read_timeline(view, issues);
    check_timeline(timeline, view, now, issues);
    let location = read_location(view, issues);
    let prize = read_prize(view, issues);
    let team = read_team(view, issues);
    let solo_allowed = solo_allowed_field(view, issues);
    let narrative = read_narrative(view, issues);

    ensure_structural_fields(
        [
            (identity.title.is_some(), FieldName::Title),
            (identity.organizer.is_some(), FieldName::Organizer),
            (identity.event_url.is_some(), FieldName::EventUrl),
            (identity.source_url.is_some(), FieldName::SourceUrl),
            (timeline.extracted_at.is_some(), FieldName::ExtractedAt),
        ],
        view,
        issues,
    );

    if issues.len() != before {
        return None;
    }
    Some(ResearchOpportunity {
        title: identity.title?,
        organizer: identity.organizer?,
        event_url: identity.event_url?,
        source_url: identity.source_url?,
        announcement_date: timeline.announcement_date,
        submission_deadline: timeline.submission_deadline,
        location_type: location.location_type,
        location_name: location.location_name,
        solo_allowed,
        team_minimum: team.minimum,
        team_maximum: team.maximum,
        prize_type: prize.prize_type,
        hardware_prize: prize.hardware_prize,
        estimated_prize_value_usd: prize.estimated_value_usd,
        requirements_summary: narrative.requirements,
        eligibility_summary: narrative.eligibility,
        source_evidence: narrative.evidence,
        extracted_at: timeline.extracted_at?,
    })
}

/// Fields that establish a record's human and public identity.
struct IdentityFields {
    title: Option<String>,
    organizer: Option<String>,
    event_url: Option<SourceUrl>,
    source_url: Option<SourceUrl>,
}

fn read_identity(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> IdentityFields {
    let title = text_field(view, FieldName::Title, MAX_TITLE_CHARS, issues);
    let organizer = text_field(view, FieldName::Organizer, MAX_ORGANIZER_CHARS, issues);
    let event_url = url_field(view, FieldName::EventUrl, issues);
    let source_url = url_field(view, FieldName::SourceUrl, issues);
    IdentityFields {
        title,
        organizer,
        event_url,
        source_url,
    }
}

/// Check relationships between individually valid dates and timestamps.
#[derive(Clone, Copy)]
struct Timeline {
    announcement_date: Option<CalendarDate>,
    submission_deadline: Option<UtcTimestamp>,
    extracted_at: Option<UtcTimestamp>,
}

fn read_timeline(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> Timeline {
    let announcement_date = date_field(view, FieldName::AnnouncementDate, issues);
    let submission_deadline = timestamp_field(view, FieldName::SubmissionDeadline, issues);
    let extracted_at = timestamp_field(view, FieldName::ExtractedAt, issues);
    Timeline {
        announcement_date,
        submission_deadline,
        extracted_at,
    }
}

struct LocationFields {
    location_type: LocationType,
    location_name: String,
}

fn read_location(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> LocationFields {
    let location_type = location_type_field(view, issues);
    let location_name = optional_text(view, FieldName::LocationName, MAX_LOCATION_CHARS, issues)
        .unwrap_or_default();
    LocationFields {
        location_type,
        location_name,
    }
}

struct PrizeFields {
    prize_type: PrizeType,
    hardware_prize: String,
    estimated_value_usd: Option<u64>,
}

fn read_prize(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> PrizeFields {
    let prize_type = prize_type_field(view, issues);
    let hardware_prize = text_field(
        view,
        FieldName::HardwarePrize,
        MAX_HARDWARE_PRIZE_CHARS,
        issues,
    )
    .unwrap_or_default();

    // A hardware prize that names no hardware is the exact failure mode this
    // project exists to catch: structurally present, semantically empty.
    // `text_field` already collapsed whitespace, so emptiness is the complete
    // semantic test here rather than another normalization pass.
    if prize_type.requires_hardware_description() && hardware_prize.is_empty() {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchHardwarePrizeUndescribed,
            view.index,
            FieldName::HardwarePrize.as_str(),
            format!("prize_type is {prize_type:?} but no hardware is named"),
        ));
    }

    PrizeFields {
        prize_type,
        hardware_prize,
        estimated_value_usd: prize_value_field(view, issues),
    }
}

struct TeamFields {
    minimum: Option<u32>,
    maximum: Option<u32>,
}

fn read_team(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> TeamFields {
    let raw_minimum = number_field(view, FieldName::TeamMinimum, issues);
    let raw_maximum = number_field(view, FieldName::TeamMaximum, issues);
    check_team_bounds(raw_minimum, raw_maximum, view.index, issues);
    let minimum = raw_minimum.and_then(|value| u32::try_from(value).ok());
    let maximum = raw_maximum.and_then(|value| u32::try_from(value).ok());
    TeamFields { minimum, maximum }
}

struct NarrativeFields {
    requirements: String,
    eligibility: String,
    evidence: Vec<SourceEvidence>,
}

fn read_narrative(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> NarrativeFields {
    let requirements = optional_text(
        view,
        FieldName::RequirementsSummary,
        MAX_SUMMARY_CHARS,
        issues,
    )
    .unwrap_or_default();
    let eligibility = optional_text(
        view,
        FieldName::EligibilitySummary,
        MAX_SUMMARY_CHARS,
        issues,
    )
    .unwrap_or_default();
    let evidence = evidence_field(view, issues);
    NarrativeFields {
        requirements,
        eligibility,
        evidence,
    }
}

fn check_unknown_fields(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) {
    if view.contract.allow_unknown_fields {
        return;
    }
    let mut reported = 0;
    for key in view.record.keys() {
        if FieldName::from_wire(key).is_none() {
            if reported >= MAX_UNKNOWN_FIELD_ISSUES_PER_RECORD {
                break;
            }
            if has_issue_capacity(issues) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchSchemaDrift,
                    view.index,
                    key,
                    "field is not part of the contract",
                ));
            }
            reported += 1;
        }
    }
}

fn check_timeline(
    timeline: Timeline,
    view: RecordView<'_>,
    now: UtcTimestamp,
    issues: &mut Vec<ValidationIssue>,
) {
    if let (Some(announced), Some(deadline)) =
        (timeline.announcement_date, timeline.submission_deadline)
    {
        if announced.at_utc_midnight() > deadline.as_datetime() {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchDateOrderImpossible,
                view.index,
                FieldName::AnnouncementDate.as_str(),
                format!("announced {announced} but the deadline is {deadline}"),
            ));
        }
    }

    let Some(extracted) = timeline.extracted_at else {
        return;
    };
    let age_seconds = (now.as_datetime() - extracted.as_datetime()).whole_seconds();
    if let Some(age_limit) = view.contract.max_extraction_age_seconds {
        let age_limit = i64::try_from(age_limit).unwrap_or(i64::MAX);
        if age_seconds > age_limit {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchStaleExtraction,
                view.index,
                FieldName::ExtractedAt.as_str(),
                format!("extracted {age_seconds} seconds ago; contract allows {age_limit}"),
            ));
        }
    }
    // A timestamp in the future is as untrustworthy as a stale one, and it
    // would sail through any age limit. Checked for every contract, not just
    // those that set a maximum age, because no contract wants it.
    if age_seconds < -CLOCK_SKEW_TOLERANCE_SECONDS {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchStaleExtraction,
            view.index,
            FieldName::ExtractedAt.as_str(),
            format!("extracted {} seconds in the future", -age_seconds),
        ));
    }
}

fn location_type_field(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> LocationType {
    let field = FieldName::LocationType;
    let required = view.contract.requires(field);
    match view.record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    view.index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires this field",
                        view.contract.contract_id
                    ),
                ));
            }
            LocationType::Unknown
        }
        Some(Value::String(value)) => {
            let location_type = LocationType::from_text(value);
            if required && matches!(location_type, LocationType::Unknown) {
                let (code, detail) = if value.trim().is_empty() {
                    (IssueCode::ResearchFieldEmpty, "field is present but blank")
                } else {
                    (
                        IssueCode::ResearchFieldType,
                        "location_type must be one of remote, in_person, or hybrid",
                    )
                };
                issues.push(ValidationIssue::field(
                    code,
                    view.index,
                    field.as_str(),
                    detail,
                ));
            }
            location_type
        }
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                view.index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            LocationType::Unknown
        }
    }
}

fn prize_type_field(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> PrizeType {
    let field = FieldName::PrizeType;
    let required = view.contract.requires(field);
    match view.record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    view.index,
                    field.as_str(),
                    "contract requires a recognised prize type",
                ));
            }
            PrizeType::Unknown
        }
        Some(Value::String(value)) => {
            let prize_type = PrizeType::from_text(value);
            if required {
                match prize_type {
                    PrizeType::Unknown if value.trim().is_empty() => {
                        issues.push(ValidationIssue::field(
                            IssueCode::ResearchFieldEmpty,
                            view.index,
                            field.as_str(),
                            "field is present but blank",
                        ));
                    }
                    PrizeType::Unknown => issues.push(ValidationIssue::field(
                        IssueCode::ResearchFieldMissing,
                        view.index,
                        field.as_str(),
                        "contract requires a recognised prize type",
                    )),
                    // `Other` means "a non-empty string we do not recognise".
                    // Letting it through would satisfy the required-field check
                    // and quietly switch off the hardware-description rule.
                    PrizeType::Other => issues.push(ValidationIssue::field(
                        IssueCode::ResearchFieldType,
                        view.index,
                        field.as_str(),
                        "prize_type must be one of hardware, cash, credits, or mixed",
                    )),
                    _ => {}
                }
            }
            prize_type
        }
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                view.index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            PrizeType::Unknown
        }
    }
}

fn prize_value_field(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> Option<u64> {
    let field = FieldName::EstimatedPrizeValueUsd;
    let value = number_field(view, field, issues)?;
    if value > MAX_PRIZE_VALUE_USD {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchPrizeValueInvalid,
            view.index,
            field.as_str(),
            format!("{value} exceeds the plausible maximum {MAX_PRIZE_VALUE_USD}"),
        ));
        None
    } else {
        Some(value)
    }
}

fn solo_allowed_field(view: RecordView<'_>, issues: &mut Vec<ValidationIssue>) -> Option<bool> {
    let field = FieldName::SoloAllowed;
    match view.record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if view.contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    view.index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires this field",
                        view.contract.contract_id
                    ),
                ));
            }
            None
        }
        Some(Value::Bool(value)) => Some(*value),
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                view.index,
                field.as_str(),
                format!("expected a boolean, found {}", json_kind(other)),
            ));
            None
        }
    }
}

/// Report missing identity fields even when a custom contract forgot them.
fn ensure_structural_fields(
    fields: [(bool, FieldName); 5],
    view: RecordView<'_>,
    issues: &mut Vec<ValidationIssue>,
) {
    for (present, field) in fields {
        if !present && !view.contract.requires(field) {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldMissing,
                view.index,
                field.as_str(),
                "a record cannot be recorded without this field",
            ));
        }
    }
}

fn check_team_bounds(
    minimum: Option<u64>,
    maximum: Option<u64>,
    index: usize,
    issues: &mut Vec<ValidationIssue>,
) {
    for (value, field) in [
        (minimum, FieldName::TeamMinimum),
        (maximum, FieldName::TeamMaximum),
    ] {
        if let Some(value) = value {
            if value == 0 || value > u64::from(MAX_TEAM_SIZE) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchTeamSizeInvalid,
                    index,
                    field.as_str(),
                    format!("{value} is outside 1..={MAX_TEAM_SIZE}"),
                ));
            }
        }
    }
    if let (Some(minimum), Some(maximum)) = (minimum, maximum) {
        if minimum > maximum {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchTeamSizeInvalid,
                index,
                FieldName::TeamMinimum.as_str(),
                format!("minimum {minimum} exceeds maximum {maximum}"),
            ));
        }
    }
}
