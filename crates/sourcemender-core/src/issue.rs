//! `SourceMender`'s stable validation issue codes.
//!
//! Every code is a fixed string that appears in receipts, `--json` output, and
//! the demo progress view. They are part of the public contract: renaming one
//! invalidates existing receipts, so treat them as append-only.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::contains_private_path;

use crate::brightdata::{secret_prefix_outside_url, REDACTION_PLACEHOLDER};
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
    /// Bounded, single-line human detail.
    ///
    /// Recognized credential shapes and private filesystem paths are redacted
    /// before the text can enter a persisted report.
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

/// Make diagnostic text safe and bounded before it can enter a report.
///
/// Validation details are usually fixed vocabulary, but envelope identifiers
/// and unknown field names originate in hostile JSON. Keeping privacy handling
/// here makes every constructor share the same persistence boundary.
fn bounded_diagnostic(value: &str, max_chars: usize, fallback: &str) -> String {
    if diagnostic_is_private(value) {
        return REDACTION_PLACEHOLDER.to_owned();
    }
    bounded_single_line(value, max_chars, fallback)
}

fn diagnostic_is_private(value: &str) -> bool {
    contains_private_path(value) || secret_prefix_outside_url(value).is_some()
}

fn bounded_detail(detail: &str) -> String {
    bounded_diagnostic(detail, MAX_DETAIL_CHARS, "(no diagnostic detail)")
}

fn bounded_field(field: &str) -> String {
    bounded_diagnostic(field, MAX_FIELD_CHARS, "(unprintable field)")
}

fn deserialize_issue_field<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let field = Option::<String>::deserialize(deserializer)?;
    if field.as_deref().is_some_and(|value| {
        !is_canonical_single_line(value, MAX_FIELD_CHARS) || diagnostic_is_private(value)
    }) {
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
    if !is_canonical_single_line(&detail, MAX_DETAIL_CHARS) || diagnostic_is_private(&detail) {
        return Err(D::Error::custom("validation issue detail is not canonical"));
    }
    Ok(detail)
}

#[cfg(test)]
mod tests;
