//! Typed readers for fields inside one admitted JSON record.
//!
//! These helpers enforce presence, JSON type, normalization, and field-level
//! size or format bounds. Cross-field domain rules remain in the parent.

use serde_json::{Map, Value};
use sourcemender_foundation::UtcTimestamp;

use super::super::json_kind;
use crate::contract::{ExtractionContract, FieldName};
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::{
    parse_timestamp, CalendarDate, SourceEvidence, SourceUrl, UrlProblem, MAX_EVIDENCE_ENTRIES,
    MAX_EXCERPT_CHARS,
};
use crate::text::{char_prefix, collapse_whitespace_bounded, collapsed_char_count};

/// Collapse one untrusted field without first allocating its complete normalized form.
///
/// The validator still reports the exact normalized character count on failure,
/// but retains at most `max_chars` characters while deciding whether the field
/// can enter a canonical document.
fn normalize_bounded_text(value: &str, max_chars: usize) -> Result<String, usize> {
    let normalized = collapse_whitespace_bounded(value, max_chars);
    if normalized.was_truncated {
        Err(collapsed_char_count(value))
    } else {
        Ok(normalized.value)
    }
}

/// A required, non-blank, bounded string.
pub(super) fn text_field(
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
            let normalized = match normalize_bounded_text(value, max_chars) {
                Ok(normalized) => normalized,
                Err(actual) => {
                    issues.push(ValidationIssue::field(
                        IssueCode::ResearchFieldTooLong,
                        index,
                        field.as_str(),
                        format!("{actual} characters exceeds the {max_chars} limit"),
                    ));
                    return None;
                }
            };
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
pub(super) fn optional_text(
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
        Some(Value::String(value)) => match normalize_bounded_text(value, max_chars) {
            Ok(normalized) => Some(normalized),
            Err(actual) => {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldTooLong,
                    index,
                    field.as_str(),
                    format!("{actual} characters exceeds the {max_chars} limit"),
                ));
                None
            }
        },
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

pub(super) fn url_field(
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
                issues.push(ValidationIssue::field(
                    url_problem_code(problem),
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

pub(super) fn date_field(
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

pub(super) fn timestamp_field(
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

pub(super) fn number_field(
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

pub(super) fn evidence_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Vec<SourceEvidence> {
    let Some(entries) = evidence_entries(record, index, contract, issues) else {
        return Vec::new();
    };
    let mut evidence = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(parsed) = parse_evidence_entry(entry, index, issues) {
            evidence.push(parsed);
        }
    }
    evidence
}

/// Admit the bounded list before individual citations are interpreted.
fn evidence_entries<'a>(
    record: &'a Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<&'a [Value]> {
    let field = FieldName::SourceEvidence;
    let required = contract.requires(field);
    let entries = match record.get(field.as_str()) {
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
            return None;
        }
        Some(Value::Array(items)) => items.as_slice(),
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a list, found {}", json_kind(other)),
            ));
            return None;
        }
    };
    if entries.is_empty() {
        if required {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchSourceEvidenceMissing,
                index,
                field.as_str(),
                "evidence list is empty",
            ));
        }
        return None;
    }
    if entries.len() > MAX_EVIDENCE_ENTRIES {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchFieldTooLong,
            index,
            field.as_str(),
            format!(
                "{} entries exceeds the {MAX_EVIDENCE_ENTRIES} limit",
                entries.len()
            ),
        ));
        return None;
    }
    Some(entries)
}

/// Parse one field-level citation after its containing list was admitted.
fn parse_evidence_entry(
    entry: &Value,
    index: usize,
    issues: &mut Vec<ValidationIssue>,
) -> Option<SourceEvidence> {
    let field = FieldName::SourceEvidence;
    let Some(object) = entry.as_object() else {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchFieldType,
            index,
            field.as_str(),
            "each evidence entry must be an object",
        ));
        return None;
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
    if cited_field.is_empty() || excerpt.trim().is_empty() {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchSourceEvidenceMissing,
            index,
            field.as_str(),
            "an evidence entry names no field or carries no excerpt",
        ));
        return None;
    }
    match SourceUrl::parse(url) {
        Ok(source_url) => Some(SourceEvidence {
            field: cited_field.to_owned(),
            source_url,
            source_excerpt: char_prefix(excerpt, MAX_EXCERPT_CHARS).to_owned(),
        }),
        // Tagged with the contract field, not the sub-path: `failing_fields`
        // matches issue fields against `FieldName`, and a sub-path it cannot
        // recognise is dropped — which turns a heal request for a broken
        // evidence URL into a false "no usable structured data" complaint.
        Err(problem) => {
            issues.push(ValidationIssue::field(
                url_problem_code(problem),
                index,
                field.as_str(),
                "an evidence entry cites an unusable URL (source_url)",
            ));
            None
        }
    }
}

/// Stable validation code for each rejected public URL category.
const fn url_problem_code(problem: UrlProblem) -> IssueCode {
    match problem {
        UrlProblem::SchemeDisallowed => IssueCode::ResearchUrlSchemeDisallowed,
        UrlProblem::Malformed | UrlProblem::TooLong => IssueCode::ResearchUrlMalformed,
    }
}
