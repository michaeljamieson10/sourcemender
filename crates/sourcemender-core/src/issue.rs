//! SourceMender's stable validation issue codes.
//!
//! Every code is a fixed string that appears in receipts, `--json` output, and
//! the demo progress view. They are part of the public contract: renaming one
//! invalidates existing receipts, so treat them as append-only.

#![deny(missing_docs)]

use serde::{Deserialize, Serialize};

/// A deterministic reason an extraction result was rejected.
///
/// The variants are exhaustive on purpose. A validator that cannot name why it
/// rejected a payload is not a gate, it is an opinion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IssueCode {
    /// The worker returned nothing at all.
    ResearchEmptyResult,
    /// The payload is not valid JSON.
    ResearchNotJson,
    /// The payload is an HTML document rather than structured data.
    ResearchHtmlResponse,
    /// The payload looks like a CAPTCHA, login wall, or access-denied page.
    ResearchBlockedPage,
    /// The payload is not a usable collector result — a wrong shape, or
    /// one too large to parse at all.
    ResearchUnexpectedShape,
    /// A persisted document is missing its `schema_version`.
    ResearchSchemaVersionMissing,
    /// A persisted document declares a `schema_version` this build cannot read.
    ResearchSchemaVersionInvalid,
    /// A field required by the configured extraction contract is absent or null.
    ResearchFieldMissing,
    /// A required field is present but blank.
    ResearchFieldEmpty,
    /// A field is present but has the wrong JSON type.
    ResearchFieldType,
    /// A bounded field exceeds its maximum length.
    ResearchFieldTooLong,
    /// A URL field is not a well-formed absolute URL.
    ResearchUrlMalformed,
    /// A URL field uses a scheme outside the allowlist.
    ResearchUrlSchemeDisallowed,
    /// A date or timestamp field could not be parsed.
    ResearchDateMalformed,
    /// Dates are individually valid but their ordering is impossible.
    ResearchDateOrderImpossible,
    /// A record carries no source attribution.
    ResearchSourceEvidenceMissing,
    /// The record claims a hardware prize but never describes the hardware.
    ResearchHardwarePrizeUndescribed,
    /// A numeric prize value is negative, non-numeric, or implausibly large.
    ResearchPrizeValueInvalid,
    /// Team bounds are inverted, zero, or implausibly large.
    ResearchTeamSizeInvalid,
    /// Two records describe the same opportunity.
    ResearchDuplicateRecord,
    /// The result set is smaller than the contract's floor.
    ResearchRecordCountCollapse,
    /// The result set is larger than the contract's ceiling.
    ResearchRecordCountExcess,
    /// The extraction timestamp is older than the contract allows.
    ResearchStaleExtraction,
    /// A record carries fields the contract does not know about.
    ResearchSchemaDrift,
    /// The payload contains something shaped like a credential.
    ResearchSecretLeak,
    /// The payload contains a private absolute filesystem path.
    ResearchPrivatePath,
}

#[derive(Clone, Copy)]
struct IssueSpec {
    code: IssueCode,
    wire_name: &'static str,
    summary: &'static str,
}

/// Append-only registry for validation codes and their operator-facing meaning.
///
/// Rows follow the enum declaration order so the hot-path lookups stay a
/// direct array access. The registry test protects both that order and the
/// exact serde spelling persisted in historical receipts.
const ISSUE_SPECS: [IssueSpec; 26] = [
    IssueSpec {
        code: IssueCode::ResearchEmptyResult,
        wire_name: "RESEARCH_EMPTY_RESULT",
        summary: "the scraper returned no data",
    },
    IssueSpec {
        code: IssueCode::ResearchNotJson,
        wire_name: "RESEARCH_NOT_JSON",
        summary: "the scraper returned something that is not JSON",
    },
    IssueSpec {
        code: IssueCode::ResearchHtmlResponse,
        wire_name: "RESEARCH_HTML_RESPONSE",
        summary: "the scraper returned a web page instead of data",
    },
    IssueSpec {
        code: IssueCode::ResearchBlockedPage,
        wire_name: "RESEARCH_BLOCKED_PAGE",
        summary: "the scraper was served a block or login page",
    },
    IssueSpec {
        code: IssueCode::ResearchUnexpectedShape,
        wire_name: "RESEARCH_UNEXPECTED_SHAPE",
        summary: "the result is not a usable record or list of records",
    },
    IssueSpec {
        code: IssueCode::ResearchSchemaVersionMissing,
        wire_name: "RESEARCH_SCHEMA_VERSION_MISSING",
        summary: "the document has no schema version",
    },
    IssueSpec {
        code: IssueCode::ResearchSchemaVersionInvalid,
        wire_name: "RESEARCH_SCHEMA_VERSION_INVALID",
        summary: "the document uses an unreadable schema version",
    },
    IssueSpec {
        code: IssueCode::ResearchFieldMissing,
        wire_name: "RESEARCH_FIELD_MISSING",
        summary: "a required field is missing",
    },
    IssueSpec {
        code: IssueCode::ResearchFieldEmpty,
        wire_name: "RESEARCH_FIELD_EMPTY",
        summary: "a required field is blank",
    },
    IssueSpec {
        code: IssueCode::ResearchFieldType,
        wire_name: "RESEARCH_FIELD_TYPE",
        summary: "a field has the wrong type",
    },
    IssueSpec {
        code: IssueCode::ResearchFieldTooLong,
        wire_name: "RESEARCH_FIELD_TOO_LONG",
        summary: "a field is longer than the contract allows",
    },
    IssueSpec {
        code: IssueCode::ResearchUrlMalformed,
        wire_name: "RESEARCH_URL_MALFORMED",
        summary: "a URL is malformed",
    },
    IssueSpec {
        code: IssueCode::ResearchUrlSchemeDisallowed,
        wire_name: "RESEARCH_URL_SCHEME_DISALLOWED",
        summary: "a URL uses a disallowed scheme",
    },
    IssueSpec {
        code: IssueCode::ResearchDateMalformed,
        wire_name: "RESEARCH_DATE_MALFORMED",
        summary: "a date could not be parsed",
    },
    IssueSpec {
        code: IssueCode::ResearchDateOrderImpossible,
        wire_name: "RESEARCH_DATE_ORDER_IMPOSSIBLE",
        summary: "the dates are in an impossible order",
    },
    IssueSpec {
        code: IssueCode::ResearchSourceEvidenceMissing,
        wire_name: "RESEARCH_SOURCE_EVIDENCE_MISSING",
        summary: "the record cites no source",
    },
    IssueSpec {
        code: IssueCode::ResearchHardwarePrizeUndescribed,
        wire_name: "RESEARCH_HARDWARE_PRIZE_UNDESCRIBED",
        summary: "the record claims a hardware prize but never names the hardware",
    },
    IssueSpec {
        code: IssueCode::ResearchPrizeValueInvalid,
        wire_name: "RESEARCH_PRIZE_VALUE_INVALID",
        summary: "the prize value is not a plausible amount",
    },
    IssueSpec {
        code: IssueCode::ResearchTeamSizeInvalid,
        wire_name: "RESEARCH_TEAM_SIZE_INVALID",
        summary: "the team size range is impossible",
    },
    IssueSpec {
        code: IssueCode::ResearchDuplicateRecord,
        wire_name: "RESEARCH_DUPLICATE_RECORD",
        summary: "two records describe the same opportunity",
    },
    IssueSpec {
        code: IssueCode::ResearchRecordCountCollapse,
        wire_name: "RESEARCH_RECORD_COUNT_COLLAPSE",
        summary: "the scraper returned far fewer records than expected",
    },
    IssueSpec {
        code: IssueCode::ResearchRecordCountExcess,
        wire_name: "RESEARCH_RECORD_COUNT_EXCESS",
        summary: "the scraper returned more records than the contract allows",
    },
    IssueSpec {
        code: IssueCode::ResearchStaleExtraction,
        wire_name: "RESEARCH_STALE_EXTRACTION",
        summary: "the extraction timestamp is too old to trust",
    },
    IssueSpec {
        code: IssueCode::ResearchSchemaDrift,
        wire_name: "RESEARCH_SCHEMA_DRIFT",
        summary: "the record carries fields the contract does not know",
    },
    IssueSpec {
        code: IssueCode::ResearchSecretLeak,
        wire_name: "RESEARCH_SECRET_LEAK",
        summary: "the payload contains something shaped like a credential",
    },
    IssueSpec {
        code: IssueCode::ResearchPrivatePath,
        wire_name: "RESEARCH_PRIVATE_PATH",
        summary: "the payload contains a private filesystem path",
    },
];

impl IssueCode {
    const fn spec(self) -> &'static IssueSpec {
        &ISSUE_SPECS[self as usize]
    }

    /// All stable codes in receipt and presentation order.
    #[must_use]
    pub fn all() -> impl ExactSizeIterator<Item = Self> {
        ISSUE_SPECS.iter().map(|spec| spec.code)
    }

    /// The stable wire spelling used in receipts and JSON output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.spec().wire_name
    }

    /// A short operator-facing sentence for the demo progress view.
    ///
    /// The demo has to be understandable without reading logs, so every code
    /// carries plain language alongside its stable identifier.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        self.spec().summary
    }
}

impl std::fmt::Display for IssueCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One deterministic reason a payload failed, with enough context to act on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    pub fn new(code: IssueCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            record_index: None,
            field: None,
            detail: bounded_detail(detail.into()),
        }
    }

    /// Create an issue scoped to one field of one record.
    #[must_use]
    pub fn field(
        code: IssueCode,
        record_index: usize,
        field: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            code,
            record_index: Some(record_index),
            field: Some(field.into()),
            detail: bounded_detail(detail.into()),
        }
    }

    /// Create an issue scoped to one record but no particular field.
    #[must_use]
    pub fn record(code: IssueCode, record_index: usize, detail: impl Into<String>) -> Self {
        Self {
            code,
            record_index: Some(record_index),
            field: None,
            detail: bounded_detail(detail.into()),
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
fn bounded_detail(detail: String) -> String {
    let collapsed = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= MAX_DETAIL_CHARS {
        return collapsed;
    }
    collapsed
        .chars()
        .take(MAX_DETAIL_CHARS.saturating_sub(1))
        .chain(std::iter::once('…'))
        .collect()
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
}
