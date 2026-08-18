//! Append-only validation issue codes and their operator-facing summaries.

use serde::{Deserialize, Serialize};

use crate::text::{is_uppercase_registry_key, strings_equal};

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
/// exact Serde spelling persisted in v1 receipts.
// `ResearchPrivatePath` remains the final declaration so an omitted diagnosis
// row is a compile-time array-length failure rather than a wrong persisted code.
const ISSUE_CODE_COUNT: usize = IssueCode::ResearchPrivatePath as usize + 1;

const ISSUE_SPECS: [IssueSpec; ISSUE_CODE_COUNT] = [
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

// `IssueCode::spec` is a direct lookup used throughout validation and
// presentation. Keep its discriminants and registry rows identical by proof.
const _: () = {
    let mut index = 0;
    while index < ISSUE_SPECS.len() {
        assert!(ISSUE_SPECS[index].code as usize == index);
        assert!(is_uppercase_registry_key(ISSUE_SPECS[index].wire_name));
        assert!(!ISSUE_SPECS[index].summary.is_empty());
        let mut prior = 0;
        while prior < index {
            assert!(!strings_equal(
                ISSUE_SPECS[prior].wire_name,
                ISSUE_SPECS[index].wire_name
            ));
            prior += 1;
        }
        index += 1;
    }
};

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
