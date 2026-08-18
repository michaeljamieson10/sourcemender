//! `SourceMender`'s stable validation issue codes.
//!
//! Every code is a fixed string that appears in receipts, `--json` output, and
//! the demo progress view. They are part of the public contract: renaming one
//! invalidates existing receipts, so treat them as append-only.

use serde::{Deserialize, Serialize};

use crate::text::collapse_whitespace_bounded;

mod code;

pub use code::IssueCode;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Redacted, bounded human detail. Never contains payload secrets.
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
        field: impl Into<String>,
        detail: impl AsRef<str>,
    ) -> Self {
        Self {
            code,
            record_index: Some(record_index),
            field: Some(field.into()),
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

/// Bound the detail text so a hostile payload cannot inflate a receipt.
fn bounded_detail(detail: &str) -> String {
    let mut collapsed = collapse_whitespace_bounded(detail, MAX_DETAIL_CHARS);
    if !collapsed.was_truncated {
        return collapsed.value;
    }
    collapsed.value.pop();
    collapsed.value.push('…');
    collapsed.value
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "a\n\n  b\tc");
        assert_eq!(issue.detail, "a b c");
    }

    #[test]
    fn every_issue_describes_itself_in_plain_language() {
        // The demo must be understandable without reading logs, so no code may
        // ship with an empty summary.
        for (index, code) in IssueCode::all().enumerate() {
            assert_eq!(code as usize, index, "the issue registry is out of order");
            assert_eq!(serde_json::to_value(code).unwrap(), code.as_str());
            assert!(!code.summary().is_empty(), "{code} has no summary");
            assert!(
                code.as_str().starts_with("RESEARCH_"),
                "{code} is misprefixed"
            );
        }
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
