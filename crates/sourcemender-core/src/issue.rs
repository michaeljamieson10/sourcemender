//! `SourceMender`'s stable validation issue codes.
//!
//! Every code is a fixed string that appears in receipts, `--json` output, and
//! the demo progress view. They are part of the public contract: renaming one
//! invalidates existing receipts, so treat them as append-only.

use serde::{Deserialize, Serialize};

use crate::text::{bounded_single_line, is_canonical_single_line};

mod code;
mod persistence;

pub use code::IssueCode;
pub(crate) use persistence::{deserialize_diagnosis_codes, deserialize_issue_codes};

/// One deterministic reason a payload failed, with enough context to act on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationIssue {
    /// Stable machine-readable reason for the rejection.
    pub code: IssueCode,
    /// Index of the offending record, when the issue is record-scoped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_index: Option<usize>,
    /// The offending field name, when the issue is field-scoped.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_issue_field"
    )]
    pub field: Option<String>,
    /// Redacted, bounded human detail. Never contains payload secrets.
    #[serde(deserialize_with = "deserialize_issue_detail")]
    pub detail: String,
}

impl ValidationIssue {
    /// Create a payload-level issue with bounded operator detail.
    #[must_use]
    pub fn new(code: IssueCode, detail: impl AsRef<str>) -> Self {
        Self {
            code,
            record_index: None,
            field: None,
            detail: bounded_detail(detail.as_ref()),
        }
    }

    /// Create an issue scoped to one field of one record.
    #[must_use]
    pub fn field(
        code: IssueCode,
        record_index: usize,
        field: impl AsRef<str>,
        detail: impl AsRef<str>,
    ) -> Self {
        Self {
            code,
            record_index: Some(record_index),
            field: Some(bounded_field(field.as_ref())),
            detail: bounded_detail(detail.as_ref()),
        }
    }

    /// Create an issue scoped to one record but no particular field.
    #[must_use]
    pub fn record(code: IssueCode, record_index: usize, detail: impl AsRef<str>) -> Self {
        Self {
            code,
            record_index: Some(record_index),
            field: None,
            detail: bounded_detail(detail.as_ref()),
        }
    }

    /// A one-line operator-facing rendering for the demo progress view.
    #[must_use]
    pub fn describe(&self) -> String {
        match (self.record_index, self.field.as_deref()) {
            (Some(index), Some(field)) => {
                format!(
                    "{}: {} (record {index}, field `{field}`)",
                    self.code,
                    self.code.summary()
                )
            }
            (Some(index), None) => {
                format!("{}: {} (record {index})", self.code, self.code.summary())
            }
            (None, Some(field)) => {
                format!("{}: {} (field `{field}`)", self.code, self.code.summary())
            }
            (None, None) => format!("{}: {}", self.code, self.code.summary()),
        }
    }
}

const MAX_DETAIL_CHARS: usize = 240;
const MAX_FIELD_CHARS: usize = 128;

/// Bound the detail text so a hostile payload cannot inflate a report.
fn bounded_detail(detail: &str) -> String {
    bounded_single_line(detail, MAX_DETAIL_CHARS, "(no diagnostic detail)")
}

fn bounded_field(field: &str) -> String {
    bounded_single_line(field, MAX_FIELD_CHARS, "(unprintable field)")
}

fn deserialize_issue_field<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let field = Option::<String>::deserialize(deserializer)?;
    if field
        .as_deref()
        .is_some_and(|value| !is_canonical_single_line(value, MAX_FIELD_CHARS))
    {
        return Err(D::Error::custom("validation issue field is not canonical"));
    }
    Ok(field)
}

fn deserialize_issue_detail<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let detail = String::deserialize(deserializer)?;
    if !is_canonical_single_line(&detail, MAX_DETAIL_CHARS) {
        return Err(D::Error::custom("validation issue detail is not canonical"));
    }
    Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, serde::Deserialize)]
    struct OptionalDiagnosis {
        #[serde(deserialize_with = "deserialize_issue_codes")]
        codes: Vec<IssueCode>,
    }

    #[derive(Debug, serde::Deserialize)]
    struct RequiredDiagnosis {
        #[serde(deserialize_with = "deserialize_diagnosis_codes")]
        codes: Vec<IssueCode>,
    }

    #[test]
    fn codes_round_trip_through_their_stable_wire_spelling() {
        let issue = ValidationIssue::field(
            IssueCode::ResearchFieldMissing,
            0,
            "hardware_prize",
            "required by contract",
        );
        let encoded = serde_json::to_value(&issue).unwrap();
        assert_eq!(encoded["code"], "RESEARCH_FIELD_MISSING");
        assert_eq!(encoded["field"], "hardware_prize");
        let decoded: ValidationIssue = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, issue);
    }

    #[test]
    fn detail_text_is_bounded_against_hostile_payloads() {
        let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "x".repeat(10_000));
        assert!(issue.detail.chars().count() <= MAX_DETAIL_CHARS);
        assert!(issue.detail.ends_with('…'));
    }

    #[test]
    fn detail_at_the_exact_limit_is_not_marked_as_truncated() {
        let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "x".repeat(MAX_DETAIL_CHARS));

        assert_eq!(issue.detail, "x".repeat(MAX_DETAIL_CHARS));
        assert!(!issue.detail.ends_with('…'));
    }

    #[test]
    fn detail_text_collapses_whitespace_so_receipts_stay_single_line() {
        let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "a\n\n  b\tc\0");
        assert_eq!(issue.detail, "a b c");
    }

    #[test]
    fn issue_fields_are_bounded_and_terminal_safe() {
        let issue = ValidationIssue::field(
            IssueCode::ResearchSchemaDrift,
            0,
            format!("unknown\n{}\0tail", "x".repeat(MAX_FIELD_CHARS)),
            "not in schema",
        );
        let field = issue.field.as_deref().unwrap();
        assert!(field.chars().count() <= MAX_FIELD_CHARS);
        assert!(!field.chars().any(char::is_control));
        assert!(field.ends_with('…'));
    }

    #[test]
    fn persisted_issues_reject_noncanonical_operator_text() {
        let issue = ValidationIssue::field(
            IssueCode::ResearchFieldMissing,
            0,
            "hardware_prize",
            "required by contract",
        );

        let mut long_field = serde_json::to_value(&issue).unwrap();
        long_field["field"] = serde_json::json!("x".repeat(MAX_FIELD_CHARS + 1));
        assert!(serde_json::from_value::<ValidationIssue>(long_field).is_err());

        let mut multiline_detail = serde_json::to_value(issue).unwrap();
        multiline_detail["detail"] = serde_json::json!("forged\nsecond line");
        assert!(serde_json::from_value::<ValidationIssue>(multiline_detail).is_err());
    }

    #[test]
    fn every_issue_describes_itself_in_plain_language() {
        // The demo must be understandable without reading logs, so no code may
        // ship with an empty summary.
        for (index, code) in IssueCode::all().enumerate() {
            assert_eq!(code as usize, index, "the issue registry is out of order");
            let encoded = serde_json::to_value(code).unwrap();
            assert_eq!(encoded, code.as_str());
            assert_eq!(serde_json::from_value::<IssueCode>(encoded).unwrap(), code);
            assert_eq!(code.to_string(), code.as_str());
            assert!(!code.summary().is_empty(), "{code} has no summary");
            assert!(
                code.as_str().starts_with("RESEARCH_"),
                "{code} is misprefixed"
            );
        }
    }

    #[test]
    fn persisted_diagnosis_sets_enforce_the_complete_issue_registry() {
        let all_codes = IssueCode::all()
            .map(|code| serde_json::json!(code.as_str()))
            .collect::<Vec<_>>();

        let at_limit: OptionalDiagnosis =
            serde_json::from_value(serde_json::json!({ "codes": all_codes })).unwrap();
        assert_eq!(at_limit.codes.len(), IssueCode::all().len());

        let mut over_limit = all_codes.clone();
        over_limit.push(serde_json::json!(IssueCode::ResearchNotJson.as_str()));
        let error =
            serde_json::from_value::<OptionalDiagnosis>(serde_json::json!({ "codes": over_limit }))
                .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("issue-code list exceeds its registry"),
            "unexpected error: {error}"
        );

        let duplicate = serde_json::json!({
            "codes": ["RESEARCH_NOT_JSON", "RESEARCH_NOT_JSON"]
        });
        let error = serde_json::from_value::<OptionalDiagnosis>(duplicate).unwrap_err();
        assert!(error.to_string().contains("issue-code list repeats a code"));

        let optional: OptionalDiagnosis =
            serde_json::from_value(serde_json::json!({ "codes": [] })).unwrap();
        assert!(optional.codes.is_empty());
        let error = serde_json::from_value::<RequiredDiagnosis>(serde_json::json!({ "codes": [] }))
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("diagnosis must carry at least one issue code"));

        let required: RequiredDiagnosis = serde_json::from_value(serde_json::json!({
            "codes": ["RESEARCH_NOT_JSON"]
        }))
        .unwrap();
        assert_eq!(required.codes, vec![IssueCode::ResearchNotJson]);
    }

    #[test]
    fn issue_descriptions_name_every_available_context_shape() {
        let code = IssueCode::ResearchFieldMissing;
        let payload = ValidationIssue::new(code, "detail is not shown here");
        let record = ValidationIssue::record(code, 7, "detail is not shown here");
        let field = ValidationIssue {
            code,
            record_index: None,
            field: Some("title".to_owned()),
            detail: "detail is not shown here".to_owned(),
        };
        let record_field = ValidationIssue::field(code, 7, "title", "detail is not shown here");

        assert_eq!(
            payload.describe(),
            "RESEARCH_FIELD_MISSING: a required field is missing"
        );
        assert_eq!(
            record.describe(),
            "RESEARCH_FIELD_MISSING: a required field is missing (record 7)"
        );
        assert_eq!(
            field.describe(),
            "RESEARCH_FIELD_MISSING: a required field is missing (field `title`)"
        );
        assert_eq!(
            record_field.describe(),
            "RESEARCH_FIELD_MISSING: a required field is missing (record 7, field `title`)"
        );
    }
}
