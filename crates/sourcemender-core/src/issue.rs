//! SourceMender's stable validation issue codes.
//!
//! Every code is a fixed string that appears in receipts, `--json` output, and
//! the demo progress view. They are part of the public contract: renaming one
//! invalidates existing receipts, so treat them as append-only.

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

impl IssueCode {
    /// The stable wire spelling used in receipts and JSON output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ResearchEmptyResult => "RESEARCH_EMPTY_RESULT",
            Self::ResearchNotJson => "RESEARCH_NOT_JSON",
            Self::ResearchHtmlResponse => "RESEARCH_HTML_RESPONSE",
            Self::ResearchBlockedPage => "RESEARCH_BLOCKED_PAGE",
            Self::ResearchUnexpectedShape => "RESEARCH_UNEXPECTED_SHAPE",
            Self::ResearchSchemaVersionMissing => "RESEARCH_SCHEMA_VERSION_MISSING",
            Self::ResearchSchemaVersionInvalid => "RESEARCH_SCHEMA_VERSION_INVALID",
            Self::ResearchFieldMissing => "RESEARCH_FIELD_MISSING",
            Self::ResearchFieldEmpty => "RESEARCH_FIELD_EMPTY",
            Self::ResearchFieldType => "RESEARCH_FIELD_TYPE",
            Self::ResearchFieldTooLong => "RESEARCH_FIELD_TOO_LONG",
            Self::ResearchUrlMalformed => "RESEARCH_URL_MALFORMED",
            Self::ResearchUrlSchemeDisallowed => "RESEARCH_URL_SCHEME_DISALLOWED",
            Self::ResearchDateMalformed => "RESEARCH_DATE_MALFORMED",
            Self::ResearchDateOrderImpossible => "RESEARCH_DATE_ORDER_IMPOSSIBLE",
            Self::ResearchSourceEvidenceMissing => "RESEARCH_SOURCE_EVIDENCE_MISSING",
            Self::ResearchHardwarePrizeUndescribed => "RESEARCH_HARDWARE_PRIZE_UNDESCRIBED",
            Self::ResearchPrizeValueInvalid => "RESEARCH_PRIZE_VALUE_INVALID",
            Self::ResearchTeamSizeInvalid => "RESEARCH_TEAM_SIZE_INVALID",
            Self::ResearchDuplicateRecord => "RESEARCH_DUPLICATE_RECORD",
            Self::ResearchRecordCountCollapse => "RESEARCH_RECORD_COUNT_COLLAPSE",
            Self::ResearchRecordCountExcess => "RESEARCH_RECORD_COUNT_EXCESS",
            Self::ResearchStaleExtraction => "RESEARCH_STALE_EXTRACTION",
            Self::ResearchSchemaDrift => "RESEARCH_SCHEMA_DRIFT",
            Self::ResearchSecretLeak => "RESEARCH_SECRET_LEAK",
            Self::ResearchPrivatePath => "RESEARCH_PRIVATE_PATH",
        }
    }

    /// A short operator-facing sentence for the demo progress view.
    ///
    /// The demo has to be understandable without reading logs, so every code
    /// carries plain language alongside its stable identifier.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::ResearchEmptyResult => "the scraper returned no data",
            Self::ResearchNotJson => "the scraper returned something that is not JSON",
            Self::ResearchHtmlResponse => "the scraper returned a web page instead of data",
            Self::ResearchBlockedPage => "the scraper was served a block or login page",
            Self::ResearchUnexpectedShape => "the result is not a usable record or list of records",
            Self::ResearchSchemaVersionMissing => "the document has no schema version",
            Self::ResearchSchemaVersionInvalid => "the document uses an unreadable schema version",
            Self::ResearchFieldMissing => "a required field is missing",
            Self::ResearchFieldEmpty => "a required field is blank",
            Self::ResearchFieldType => "a field has the wrong type",
            Self::ResearchFieldTooLong => "a field is longer than the contract allows",
            Self::ResearchUrlMalformed => "a URL is malformed",
            Self::ResearchUrlSchemeDisallowed => "a URL uses a disallowed scheme",
            Self::ResearchDateMalformed => "a date could not be parsed",
            Self::ResearchDateOrderImpossible => "the dates are in an impossible order",
            Self::ResearchSourceEvidenceMissing => "the record cites no source",
            Self::ResearchHardwarePrizeUndescribed => {
                "the record claims a hardware prize but never names the hardware"
            }
            Self::ResearchPrizeValueInvalid => "the prize value is not a plausible amount",
            Self::ResearchTeamSizeInvalid => "the team size range is impossible",
            Self::ResearchDuplicateRecord => "two records describe the same opportunity",
            Self::ResearchRecordCountCollapse => {
                "the scraper returned far fewer records than expected"
            }
            Self::ResearchRecordCountExcess => {
                "the scraper returned more records than the contract allows"
            }
            Self::ResearchStaleExtraction => "the extraction timestamp is too old to trust",
            Self::ResearchSchemaDrift => "the record carries fields the contract does not know",
            Self::ResearchSecretLeak => "the payload contains something shaped like a credential",
            Self::ResearchPrivatePath => "the payload contains a private filesystem path",
        }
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
    #[must_use]
    pub fn new(code: IssueCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            record_index: None,
            field: None,
            detail: bounded_detail(detail.into()),
        }
    }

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
        for code in ALL_CODES {
            assert!(!code.summary().is_empty(), "{code} has no summary");
            assert!(
                code.as_str().starts_with("RESEARCH_"),
                "{code} is misprefixed"
            );
        }
    }

    const ALL_CODES: [IssueCode; 26] = [
        IssueCode::ResearchEmptyResult,
        IssueCode::ResearchNotJson,
        IssueCode::ResearchHtmlResponse,
        IssueCode::ResearchBlockedPage,
        IssueCode::ResearchUnexpectedShape,
        IssueCode::ResearchSchemaVersionMissing,
        IssueCode::ResearchSchemaVersionInvalid,
        IssueCode::ResearchFieldMissing,
        IssueCode::ResearchFieldEmpty,
        IssueCode::ResearchFieldType,
        IssueCode::ResearchFieldTooLong,
        IssueCode::ResearchUrlMalformed,
        IssueCode::ResearchUrlSchemeDisallowed,
        IssueCode::ResearchDateMalformed,
        IssueCode::ResearchDateOrderImpossible,
        IssueCode::ResearchSourceEvidenceMissing,
        IssueCode::ResearchHardwarePrizeUndescribed,
        IssueCode::ResearchPrizeValueInvalid,
        IssueCode::ResearchTeamSizeInvalid,
        IssueCode::ResearchDuplicateRecord,
        IssueCode::ResearchRecordCountCollapse,
        IssueCode::ResearchRecordCountExcess,
        IssueCode::ResearchStaleExtraction,
        IssueCode::ResearchSchemaDrift,
        IssueCode::ResearchSecretLeak,
        IssueCode::ResearchPrivatePath,
    ];
}
