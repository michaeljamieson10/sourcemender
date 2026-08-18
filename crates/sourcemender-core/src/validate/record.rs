//! Per-record normalization and semantic validation.
//!
//! Payload admission stays in the parent module. This module begins only after
//! JSON has been reduced to an object-shaped domain record.

use serde_json::{Map, Value};
use sourcemender_foundation::UtcTimestamp;

use super::{json_kind, CLOCK_SKEW_TOLERANCE_SECONDS};
use crate::contract::{ExtractionContract, FieldName};
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::{
    parse_timestamp, CalendarDate, LocationType, PrizeType, ResearchOpportunity, SourceEvidence,
    SourceUrl, UrlProblem, MAX_EVIDENCE_ENTRIES, MAX_EXCERPT_CHARS, MAX_HARDWARE_PRIZE_CHARS,
    MAX_LOCATION_CHARS, MAX_ORGANIZER_CHARS, MAX_PRIZE_VALUE_USD, MAX_SUMMARY_CHARS, MAX_TEAM_SIZE,
    MAX_TITLE_CHARS,
};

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
    check_unknown_fields(record, index, contract, issues);

    let title = text_field(
        record,
        FieldName::Title,
        MAX_TITLE_CHARS,
        index,
        contract,
        issues,
    );
    let organizer = text_field(
        record,
        FieldName::Organizer,
        MAX_ORGANIZER_CHARS,
        index,
        contract,
        issues,
    );
    let event_url = url_field(record, FieldName::EventUrl, index, contract, issues);
    let source_url = url_field(record, FieldName::SourceUrl, index, contract, issues);

    let announcement_date =
        date_field(record, FieldName::AnnouncementDate, index, contract, issues);
    let submission_deadline = timestamp_field(
        record,
        FieldName::SubmissionDeadline,
        index,
        contract,
        issues,
    );
    let extracted_at = timestamp_field(record, FieldName::ExtractedAt, index, contract, issues);

    check_timeline(
        Timeline {
            announcement_date,
            submission_deadline,
            extracted_at,
        },
        index,
        contract,
        now,
        issues,
    );

    let location_type = location_type_field(record, index, contract, issues);
    let location_name = optional_text(
        record,
        FieldName::LocationName,
        MAX_LOCATION_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();

    let prize_type = prize_type_field(record, index, contract, issues);

    let hardware_prize = text_field(
        record,
        FieldName::HardwarePrize,
        MAX_HARDWARE_PRIZE_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();
    // A hardware prize that names no hardware is the exact failure mode this
    // project exists to catch: structurally present, semantically empty.
    if prize_type.requires_hardware_description() && hardware_prize.trim().is_empty() {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchHardwarePrizeUndescribed,
            index,
            FieldName::HardwarePrize.as_str(),
            format!("prize_type is {prize_type:?} but no hardware is named"),
        ));
    }

    let estimated_prize_value_usd = prize_value_field(record, index, contract, issues);

    let team_minimum = number_field(record, FieldName::TeamMinimum, index, contract, issues)
        .map(|value| u32::try_from(value).unwrap_or(u32::MAX));
    let team_maximum = number_field(record, FieldName::TeamMaximum, index, contract, issues)
        .map(|value| u32::try_from(value).unwrap_or(u32::MAX));
    check_team_bounds(team_minimum, team_maximum, index, issues);

    let solo_allowed = solo_allowed_field(record, index, contract, issues);

    let requirements_summary = optional_text(
        record,
        FieldName::RequirementsSummary,
        MAX_SUMMARY_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();
    let eligibility_summary = optional_text(
        record,
        FieldName::EligibilitySummary,
        MAX_SUMMARY_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();

    let source_evidence = evidence_field(record, index, contract, issues);

    ensure_structural_fields(
        [
            (title.is_some(), FieldName::Title),
            (organizer.is_some(), FieldName::Organizer),
            (event_url.is_some(), FieldName::EventUrl),
            (source_url.is_some(), FieldName::SourceUrl),
            (extracted_at.is_some(), FieldName::ExtractedAt),
        ],
        index,
        contract,
        issues,
    );

    if issues.len() != before {
        return None;
    }
    Some(ResearchOpportunity {
        title: title?,
        organizer: organizer?,
        event_url: event_url?,
        source_url: source_url?,
        announcement_date,
        submission_deadline,
        location_type,
        location_name,
        solo_allowed,
        team_minimum,
        team_maximum,
        prize_type,
        hardware_prize,
        estimated_prize_value_usd,
        requirements_summary,
        eligibility_summary,
        source_evidence,
        extracted_at: extracted_at?,
    })
}

fn check_unknown_fields(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) {
    if contract.allow_unknown_fields {
        return;
    }
    for key in record.keys() {
        if FieldName::from_wire(key).is_none() {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchSchemaDrift,
                index,
                key.clone(),
                "field is not part of the contract",
            ));
        }
    }
}

/// Check relationships between individually valid dates and timestamps.
#[derive(Clone, Copy)]
struct Timeline {
    announcement_date: Option<CalendarDate>,
    submission_deadline: Option<UtcTimestamp>,
    extracted_at: Option<UtcTimestamp>,
}

fn check_timeline(
    timeline: Timeline,
    index: usize,
    contract: &ExtractionContract,
    now: UtcTimestamp,
    issues: &mut Vec<ValidationIssue>,
) {
    if let (Some(announced), Some(deadline)) =
        (timeline.announcement_date, timeline.submission_deadline)
    {
        if announced.at_utc_midnight() > deadline.as_datetime() {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchDateOrderImpossible,
                index,
                FieldName::AnnouncementDate.as_str(),
                format!(
                    "announced {} but the deadline is {}",
                    announced.to_iso(),
                    deadline.to_rfc3339()
                ),
            ));
        }
    }

    let Some(extracted) = timeline.extracted_at else {
        return;
    };
    let age = now.as_datetime() - extracted.as_datetime();
    if let Some(age_limit) = contract.max_extraction_age_seconds {
        if age.whole_seconds() > age_limit.min(i64::MAX as u64) as i64 {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchStaleExtraction,
                index,
                FieldName::ExtractedAt.as_str(),
                format!(
                    "extracted {} seconds ago; contract allows {age_limit}",
                    age.whole_seconds()
                ),
            ));
        }
    }
    // A timestamp in the future is as untrustworthy as a stale one, and it
    // would sail through any age limit. Checked for every contract, not just
    // those that set a maximum age, because no contract wants it.
    if age.whole_seconds() < -CLOCK_SKEW_TOLERANCE_SECONDS {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchStaleExtraction,
            index,
            FieldName::ExtractedAt.as_str(),
            format!("extracted {} seconds in the future", -age.whole_seconds()),
        ));
    }
}

fn location_type_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> LocationType {
    let field = FieldName::LocationType;
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!("contract `{}` requires this field", contract.contract_id),
                ));
            }
            LocationType::Unknown
        }
        Some(Value::String(value)) => LocationType::from_text(value),
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            LocationType::Unknown
        }
    }
}

fn prize_type_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> PrizeType {
    let field = FieldName::PrizeType;
    let prize_type = record
        .get(field.as_str())
        .and_then(Value::as_str)
        .map_or(PrizeType::Unknown, PrizeType::from_text);
    if contract.requires(field) {
        match prize_type {
            PrizeType::Unknown => issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldMissing,
                index,
                field.as_str(),
                "contract requires a recognised prize type",
            )),
            // `Other` means "a non-empty string we do not recognise". Letting it
            // through would satisfy the required-field check and quietly switch
            // off the hardware-description rule. The vocabulary is closed.
            PrizeType::Other => issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                "prize_type must be one of hardware, cash, credits, or mixed",
            )),
            _ => {}
        }
    }
    prize_type
}

fn prize_value_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<u64> {
    let field = FieldName::EstimatedPrizeValueUsd;
    let value = number_field(record, field, index, contract, issues)?;
    if value > MAX_PRIZE_VALUE_USD {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchPrizeValueInvalid,
            index,
            field.as_str(),
            format!("{value} exceeds the plausible maximum {MAX_PRIZE_VALUE_USD}"),
        ));
        None
    } else {
        Some(value)
    }
}

fn solo_allowed_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<bool> {
    let field = FieldName::SoloAllowed;
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!("contract `{}` requires this field", contract.contract_id),
                ));
            }
            None
        }
        Some(Value::Bool(value)) => Some(*value),
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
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
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) {
    for (present, field) in fields {
        if !present && !contract.requires(field) {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldMissing,
                index,
                field.as_str(),
                "a record cannot be recorded without this field",
            ));
        }
    }
}

fn check_team_bounds(
    minimum: Option<u32>,
    maximum: Option<u32>,
    index: usize,
    issues: &mut Vec<ValidationIssue>,
) {
    for (value, field) in [
        (minimum, FieldName::TeamMinimum),
        (maximum, FieldName::TeamMaximum),
    ] {
        if let Some(value) = value {
            if value == 0 || value > MAX_TEAM_SIZE {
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

/// A required, non-blank, bounded string.
fn text_field(
    record: &Map<String, Value>,
    field: FieldName,
    max_chars: usize,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<String> {
    let required = contract.requires(field);
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) => {
            let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
            if normalized.is_empty() {
                if required {
                    issues.push(ValidationIssue::field(
                        IssueCode::ResearchFieldEmpty,
                        index,
                        field.as_str(),
                        "field is present but blank",
                    ));
                }
                return None;
            }
            if normalized.chars().count() > max_chars {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldTooLong,
                    index,
                    field.as_str(),
                    format!(
                        "{} characters exceeds the {max_chars} limit",
                        normalized.chars().count()
                    ),
                ));
                return None;
            }
            Some(normalized)
        }
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

/// An optional bounded string. Absence is fine; a wrong type or overlong value is not.
/// Read a text field that most contracts do not demand.
///
/// It still has to honour `requires`: a contract that lists a field and then
/// sees it silently accepted as absent would make `ExtractionContract::requires`
/// a suggestion rather than a rule.
fn optional_text(
    record: &Map<String, Value>,
    field: FieldName,
    max_chars: usize,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<String> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!("contract `{}` requires this field", contract.contract_id),
                ));
            }
            None
        }
        Some(Value::String(value)) => {
            let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
            if normalized.chars().count() > max_chars {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldTooLong,
                    index,
                    field.as_str(),
                    format!(
                        "{} characters exceeds the {max_chars} limit",
                        normalized.chars().count()
                    ),
                ));
                return None;
            }
            Some(normalized)
        }
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn url_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<SourceUrl> {
    let required = contract.requires(field);
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) if value.trim().is_empty() => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldEmpty,
                    index,
                    field.as_str(),
                    "URL is present but blank",
                ));
            }
            None
        }
        Some(Value::String(value)) => match SourceUrl::parse(value) {
            Ok(url) => Some(url),
            Err(problem) => {
                let code = match problem {
                    UrlProblem::SchemeDisallowed => IssueCode::ResearchUrlSchemeDisallowed,
                    UrlProblem::Malformed | UrlProblem::TooLong => IssueCode::ResearchUrlMalformed,
                };
                issues.push(ValidationIssue::field(
                    code,
                    index,
                    field.as_str(),
                    match problem {
                        UrlProblem::SchemeDisallowed => "scheme is not https or http".to_owned(),
                        UrlProblem::TooLong => "URL exceeds the bounded length".to_owned(),
                        UrlProblem::Malformed => {
                            "not an absolute URL with a usable host".to_owned()
                        }
                    },
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a URL string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn date_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<CalendarDate> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) if value.trim().is_empty() => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldEmpty,
                    index,
                    field.as_str(),
                    "date is present but blank",
                ));
            }
            None
        }
        Some(Value::String(value)) => match CalendarDate::parse(value) {
            Ok(date) => Some(date),
            Err(_) => {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchDateMalformed,
                    index,
                    field.as_str(),
                    "expected YYYY-MM-DD",
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a date string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn timestamp_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<UtcTimestamp> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) if value.trim().is_empty() => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldEmpty,
                    index,
                    field.as_str(),
                    "timestamp is present but blank",
                ));
            }
            None
        }
        Some(Value::String(value)) => match parse_timestamp(value) {
            Some(timestamp) => Some(timestamp),
            None => {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchDateMalformed,
                    index,
                    field.as_str(),
                    "expected an RFC 3339 UTC timestamp",
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a timestamp string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn number_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<u64> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::Number(number)) => match number.as_u64() {
            Some(value) => Some(value),
            None => {
                issues.push(ValidationIssue::field(
                    if field == FieldName::EstimatedPrizeValueUsd {
                        IssueCode::ResearchPrizeValueInvalid
                    } else {
                        IssueCode::ResearchFieldType
                    },
                    index,
                    field.as_str(),
                    "expected a non-negative whole number",
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                if field == FieldName::EstimatedPrizeValueUsd {
                    IssueCode::ResearchPrizeValueInvalid
                } else {
                    IssueCode::ResearchFieldType
                },
                index,
                field.as_str(),
                format!("expected a number, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn evidence_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Vec<SourceEvidence> {
    let field = FieldName::SourceEvidence;
    let required = contract.requires(field);
    let raw = match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchSourceEvidenceMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            return Vec::new();
        }
        Some(Value::Array(items)) => items,
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a list, found {}", json_kind(other)),
            ));
            return Vec::new();
        }
    };
    if raw.is_empty() {
        if required {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchSourceEvidenceMissing,
                index,
                field.as_str(),
                "evidence list is empty",
            ));
        }
        return Vec::new();
    }
    if raw.len() > MAX_EVIDENCE_ENTRIES {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchFieldTooLong,
            index,
            field.as_str(),
            format!(
                "{} entries exceeds the {MAX_EVIDENCE_ENTRIES} limit",
                raw.len()
            ),
        ));
        return Vec::new();
    }
    let mut evidence = Vec::with_capacity(raw.len());
    for entry in raw {
        let Some(object) = entry.as_object() else {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                "each evidence entry must be an object",
            ));
            continue;
        };
        // Bounded by the schema rather than by a length: an entry citing a field
        // this build does not know is evidence for nothing.
        let cited_field = object
            .get("field")
            .and_then(Value::as_str)
            .and_then(FieldName::from_wire)
            .map(FieldName::as_str)
            .unwrap_or_default();
        let excerpt = object
            .get("source_excerpt")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = object
            .get("source_url")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if cited_field.trim().is_empty() || excerpt.trim().is_empty() {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchSourceEvidenceMissing,
                index,
                field.as_str(),
                "an evidence entry names no field or carries no excerpt",
            ));
            continue;
        }
        match SourceUrl::parse(url) {
            Ok(parsed) => evidence.push(SourceEvidence {
                field: cited_field.to_owned(),
                source_url: parsed,
                source_excerpt: excerpt.chars().take(MAX_EXCERPT_CHARS).collect(),
            }),
            // Tagged with the contract field, not the sub-path: `failing_fields`
            // matches issue fields against `FieldName`, and a sub-path it cannot
            // recognise is dropped — which turns a heal request for a broken
            // evidence URL into a false "the scraper returns no usable structured
            // data" complaint.
            Err(problem) => issues.push(ValidationIssue::field(
                match problem {
                    UrlProblem::SchemeDisallowed => IssueCode::ResearchUrlSchemeDisallowed,
                    UrlProblem::Malformed | UrlProblem::TooLong => IssueCode::ResearchUrlMalformed,
                },
                index,
                field.as_str(),
                "an evidence entry cites an unusable URL (source_url)",
            )),
        }
    }
    evidence
}
