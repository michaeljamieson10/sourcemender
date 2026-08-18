//! Source discovery: deciding *what* to collect before deciding *how*.
//!
//! Bright Data's `discover` ranks public pages by AI-evaluated intent. That
//! makes it the layer above Scraper Studio — it finds the pages worth building
//! a collector against, which is the step most pipelines do by hand and then
//! never revisit when the web moves.
//!
//! The results are still remote data, so they go through the same treatment as
//! a collector payload: bounded, URL-validated against the scheme allowlist,
//! deduplicated by origin, and rejected outright when the response is not
//! structured. Discovery informs a human choice; it never silently
//! reconfigures a collector.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::{
    AdapterError, BoundedPrompt, MAX_CAPTURED_OUTPUT_BYTES, MAX_DESCRIPTION_CHARS,
};
use crate::opportunity::{SourceUrl, MAX_TITLE_CHARS};

mod persistence;

/// Schema identifier written into every admitted discovery report.
pub const DISCOVERY_SCHEMA_VERSION: &str = "sourcemender.research-discovery.v1";

/// More candidates than this is noise for a human to choose from.
pub const MAX_DISCOVERED_SOURCES: usize = 25;
/// Largest raw discovery response admitted by either parser or worker.
pub const MAX_DISCOVERY_RESPONSE_BYTES: usize = MAX_CAPTURED_OUTPUT_BYTES;
const MAX_SNIPPET_CHARS: usize = 400;

/// Bright Data CLI spellings observed across supported response envelopes.
const URL_ALIASES: [&str; 4] = ["url", "link", "page_url", "pageUrl"];
const TITLE_ALIASES: [&str; 3] = ["title", "name", "headline"];
const SNIPPET_ALIASES: [&str; 4] = ["snippet", "description", "summary", "content"];
const RELEVANCE_ALIASES: [&str; 3] = ["relevance", "score", "rank_score"];

/// One candidate page worth pointing a collector at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveredSource {
    /// Validated public page URL.
    pub url: SourceUrl,
    /// Bounded display title, with a deterministic fallback when absent.
    #[serde(deserialize_with = "persistence::deserialize_title")]
    pub title: String,
    /// Optional bounded excerpt supplied by Bright Data.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "persistence::deserialize_optional_snippet"
    )]
    pub snippet: Option<String>,
    /// Bright Data's relevance score when it supplied one, 0-100.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "persistence::deserialize_optional_relevance"
    )]
    pub relevance: Option<u32>,
}

impl DiscoveredSource {
    /// `host/first-path-segment`, used to dedupe near-identical results.
    #[must_use]
    pub fn origin(&self) -> String {
        self.url.display_origin()
    }
}

/// The validated result of one discovery request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiscoveryReport {
    /// Version of the persisted discovery report shape.
    pub schema_version: String,
    /// Normalized search query sent to Bright Data.
    pub query: String,
    /// Normalized ranking intent sent with the query.
    pub intent: String,
    /// Admitted, deduplicated candidates in deterministic rank order.
    pub sources: Vec<DiscoveredSource>,
    /// Candidates dropped as unusable or duplicate before the source ceiling.
    pub rejected: usize,
    /// SHA-256 identity of the exact remote response bytes.
    pub response_fingerprint: Fingerprint,
    /// UTC time at which `SourceMender` admitted the response.
    pub discovered_at: UtcTimestamp,
}

/// Why a remote discovery response could not become a report.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    /// The remote response exceeded the controller's bounded output envelope.
    #[error("discovery response is {actual} bytes; the bounded limit is {max}")]
    ResponseTooLarge {
        /// Raw response size observed before parsing.
        actual: usize,
        /// Maximum size this build admits.
        max: usize,
    },
    /// The query or ranking intent was not safe to send to Bright Data.
    #[error("discovery request is invalid: {0}")]
    InvalidRequest(#[from] AdapterError),
    /// The response was not valid JSON.
    #[error("discovery did not return JSON: {0}")]
    NotJson(String),
    /// Every returned candidate was absent, invalid, or a duplicate.
    #[error("discovery returned no usable public sources")]
    Empty,
    /// The JSON used no supported discovery envelope.
    #[error("discovery returned a shape this build does not recognise")]
    UnexpectedShape,
}

/// Parse and validate a Bright Data discovery response.
///
/// Tolerant about the envelope (the CLI may wrap rows), strict about every
/// individual candidate: an entry whose URL is not an allowlisted absolute
/// public URL is counted as rejected rather than passed through.
///
/// # Errors
///
/// Returns [`DiscoveryError::ResponseTooLarge`] before parsing an oversized
/// response, [`DiscoveryError::InvalidRequest`] when the request context would
/// not be safe to send to Bright Data, [`DiscoveryError::NotJson`] for
/// malformed JSON,
/// [`DiscoveryError::UnexpectedShape`] for an unsupported response envelope,
/// or [`DiscoveryError::Empty`] when no valid, unique public source survives.
pub fn parse_discovery(
    raw: &[u8],
    query: &str,
    intent: &str,
    discovered_at: UtcTimestamp,
) -> Result<DiscoveryReport, DiscoveryError> {
    if raw.len() > MAX_DISCOVERY_RESPONSE_BYTES {
        return Err(DiscoveryError::ResponseTooLarge {
            actual: raw.len(),
            max: MAX_DISCOVERY_RESPONSE_BYTES,
        });
    }
    // Re-admit the request at the evidence boundary instead of relying on the
    // CLI caller to have done so. The persisted report can then truthfully say
    // these are the same normalized, bounded values Bright Data accepts.
    let query = BoundedPrompt::new(query, "discovery query", MAX_DESCRIPTION_CHARS)?;
    let intent = BoundedPrompt::new(intent, "discovery intent", MAX_DESCRIPTION_CHARS)?;
    let value: Value =
        serde_json::from_slice(raw).map_err(|error| DiscoveryError::NotJson(error.to_string()))?;
    let rows = extract_rows(&value).ok_or(DiscoveryError::UnexpectedShape)?;

    let mut sources: Vec<DiscoveredSource> = Vec::new();
    let mut seen_origins = BTreeSet::new();
    let mut rejected = 0_usize;
    for row in rows {
        let Some(object) = row.as_object() else {
            rejected += 1;
            continue;
        };
        // The CLI has used more than one spelling across versions; accept the
        // documented aliases rather than guessing a single one.
        let raw_url = aliased_str(object, &URL_ALIASES).unwrap_or_default();
        let Ok(url) = SourceUrl::parse(raw_url) else {
            rejected += 1;
            continue;
        };
        // One entry per origin: ten pages of the same site is one source.
        if !seen_origins.insert(url.display_origin()) {
            rejected += 1;
            continue;
        }
        let title = bounded_text(
            aliased_str(object, &TITLE_ALIASES).unwrap_or_default(),
            MAX_TITLE_CHARS,
        );
        let snippet = aliased_str(object, &SNIPPET_ALIASES)
            .map(|text| bounded_text(text, MAX_SNIPPET_CHARS))
            .filter(|text| !text.is_empty());
        let relevance = aliased_u64(object, &RELEVANCE_ALIASES)
            .and_then(|value| u32::try_from(value.min(100)).ok());

        sources.push(DiscoveredSource {
            url,
            title: if title.is_empty() {
                "(untitled page)".to_owned()
            } else {
                title
            },
            snippet,
            relevance,
        });
        if sources.len() >= MAX_DISCOVERED_SOURCES {
            break;
        }
    }

    if sources.is_empty() {
        return Err(DiscoveryError::Empty);
    }
    // Highest relevance first; ties fall back to title so the order is stable.
    sources.sort_by(compare_sources);

    Ok(DiscoveryReport {
        schema_version: DISCOVERY_SCHEMA_VERSION.to_owned(),
        query: query.as_str().to_owned(),
        intent: intent.as_str().to_owned(),
        sources,
        rejected,
        response_fingerprint: Fingerprint::sha256(raw),
        discovered_at,
    })
}

fn aliased_str<'a>(
    object: &'a serde_json::Map<String, Value>,
    aliases: &[&str],
) -> Option<&'a str> {
    aliases
        .iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))
}

fn aliased_u64(object: &serde_json::Map<String, Value>, aliases: &[&str]) -> Option<u64> {
    aliases
        .iter()
        .find_map(|key| object.get(*key).and_then(Value::as_u64))
}

/// Normalize, strip, and bound one piece of text from a remote worker.
///
/// Whitespace is tokenized before control characters are removed, matching the
/// established display protocol. An escape sequence in a third party's page
/// title must not be able to move the cursor or repaint the reader's screen.
fn bounded_text(value: &str, max: usize) -> String {
    let mut output = String::with_capacity(value.len().min(max.saturating_mul(4)));
    let mut remaining = max;

    for (word_index, word) in value.split_whitespace().enumerate() {
        if word_index != 0 {
            if remaining == 0 {
                break;
            }
            output.push(' ');
            remaining -= 1;
        }

        for character in word.chars().filter(|character| !character.is_control()) {
            if remaining == 0 {
                return output;
            }
            output.push(character);
            remaining -= 1;
        }
    }

    output
}

fn compare_sources(left: &DiscoveredSource, right: &DiscoveredSource) -> std::cmp::Ordering {
    right
        .relevance
        .unwrap_or(0)
        .cmp(&left.relevance.unwrap_or(0))
        .then_with(|| left.title.cmp(&right.title))
}

fn extract_rows(value: &Value) -> Option<&[Value]> {
    match value {
        Value::Array(items) => Some(items.as_slice()),
        Value::Object(object) => {
            for key in ["results", "data", "items", "sources", "rows"] {
                if let Some(Value::Array(items)) = object.get(key) {
                    return Some(items.as_slice());
                }
            }
            None
        }
        _ => None,
    }
}

/// The default intent for the shipped vertical.
///
/// Kept here rather than in the CLI so the phrasing that drives Bright Data's
/// ranking is versioned alongside the contract it feeds.
#[must_use]
pub const fn default_intent() -> &'static str {
    "Find official announcement or rules pages for developer hackathons and \
     competitions whose prizes include physical AI or GPU hardware. Prefer the \
     organizer's own page over aggregators, news coverage, or listicles."
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at() -> UtcTimestamp {
        UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()
    }

    fn parse(value: &Value) -> Result<DiscoveryReport, DiscoveryError> {
        parse_discovery(
            &serde_json::to_vec(value).unwrap(),
            "ai hardware hackathons",
            default_intent(),
            at(),
        )
    }

    #[test]
    fn candidates_are_ranked_by_relevance() {
        let report = parse(&json!([
            {"url": "https://example.org/b", "title": "Beta", "relevance": 40},
            {"url": "https://example.com/a", "title": "Alpha", "relevance": 95},
        ]))
        .unwrap();
        assert_eq!(report.sources[0].title, "Alpha");
        assert_eq!(report.sources[0].relevance, Some(95));
        assert_eq!(report.rejected, 0);
    }

    #[test]
    fn persisted_reports_reapply_source_and_request_bounds() {
        let report = parse(&json!([
            {"url": "https://example.com/a", "title": "Alpha", "relevance": 95},
            {"url": "https://example.org/b", "title": "Beta", "relevance": 40}
        ]))
        .unwrap();
        let baseline = serde_json::to_value(&report).unwrap();

        let mut empty = baseline.clone();
        empty["sources"] = json!([]);
        assert!(serde_json::from_value::<DiscoveryReport>(empty).is_err());

        let mut future_schema = baseline.clone();
        future_schema["schema_version"] = json!("sourcemender.research-discovery.v2");
        assert!(serde_json::from_value::<DiscoveryReport>(future_schema).is_err());

        let mut oversized = baseline.clone();
        let source = baseline["sources"][0].clone();
        let mut sources = Vec::new();
        for index in 0..=MAX_DISCOVERED_SOURCES {
            let mut source = source.clone();
            source["url"] = json!(format!("https://site{index}.example/a"));
            sources.push(source);
        }
        oversized["sources"] = json!(sources);
        assert!(serde_json::from_value::<DiscoveryReport>(oversized).is_err());

        let mut invalid_relevance = baseline.clone();
        invalid_relevance["sources"][0]["relevance"] = json!(101);
        assert!(serde_json::from_value::<DiscoveryReport>(invalid_relevance).is_err());

        let mut noncanonical_query = baseline.clone();
        noncanonical_query["query"] = json!("ai\nhardware");
        assert!(serde_json::from_value::<DiscoveryReport>(noncanonical_query).is_err());

        let mut duplicate_origin = baseline.clone();
        duplicate_origin["sources"][1]["url"] = json!("https://example.com/a/other");
        assert!(serde_json::from_value::<DiscoveryReport>(duplicate_origin).is_err());

        let mut unordered = baseline;
        unordered["sources"].as_array_mut().unwrap().swap(0, 1);
        assert!(serde_json::from_value::<DiscoveryReport>(unordered).is_err());
    }

    #[test]
    fn an_unusable_url_is_rejected_rather_than_passed_through() {
        let report = parse(&json!([
            {"url": "https://good.example/x", "title": "Good"},
            {"url": "file:///etc/passwd", "title": "Local file"},
            {"url": "not a url", "title": "Junk"},
        ]))
        .unwrap();
        assert_eq!(report.sources.len(), 1);
        assert_eq!(report.rejected, 2);
    }

    #[test]
    fn scalar_rows_are_rejected_without_hiding_valid_candidates() {
        let report = parse(&json!([
            7,
            {"url": "https://example.com/x", "title": "Good"}
        ]))
        .unwrap();

        assert_eq!(report.sources.len(), 1);
        assert_eq!(report.rejected, 1);
    }

    #[test]
    fn blank_titles_receive_a_stable_origin_aware_fallback() {
        let report = parse(&json!([
            {"url": "https://example.com/events/one", "title": "  "}
        ]))
        .unwrap();

        assert_eq!(report.sources[0].title, "(untitled page)");
        assert_eq!(report.sources[0].origin(), "example.com/events");
    }

    #[test]
    fn admitted_sources_stop_at_the_human_review_ceiling() {
        let rows = (0..MAX_DISCOVERED_SOURCES + 5)
            .map(|index| {
                json!({
                    "url": format!("https://site{index}.example/events"),
                    "title": format!("Candidate {index}")
                })
            })
            .collect::<Vec<_>>();
        let report = parse(&Value::Array(rows)).unwrap();

        assert_eq!(report.sources.len(), MAX_DISCOVERED_SOURCES);
        assert_eq!(report.rejected, 0);
    }

    #[test]
    fn ten_pages_of_one_site_count_as_one_source() {
        let report = parse(&json!([
            {"url": "https://example.com/events/one", "title": "One"},
            {"url": "https://example.com/events/two", "title": "Two"},
            {"url": "https://other.example/events/three", "title": "Three"},
        ]))
        .unwrap();
        assert_eq!(report.sources.len(), 2);
        assert_eq!(report.rejected, 1);
    }

    #[test]
    fn envelope_spellings_are_unwrapped() {
        for key in ["results", "data", "items", "sources", "rows"] {
            let report = parse(&json!({key: [{"url": "https://example.com/x", "title": "X"}]}));
            assert!(report.is_ok(), "{key} was not unwrapped");
        }
    }

    #[test]
    fn alias_field_names_are_accepted() {
        let report = parse(&json!([
            {"link": "https://example.com/x", "headline": "Aliased", "description": "text", "score": 70}
        ]))
        .unwrap();
        assert_eq!(report.sources[0].title, "Aliased");
        assert_eq!(report.sources[0].snippet.as_deref(), Some("text"));
        assert_eq!(report.sources[0].relevance, Some(70));
    }

    #[test]
    fn terminal_escapes_in_third_party_text_are_stripped() {
        let report = parse(&json!([
            {"url": "https://example.com/x", "title": "Clear\u{1b}[2J screen", "snippet": "bell\u{7}"}
        ]))
        .unwrap();
        assert!(!report.sources[0].title.contains('\u{1b}'));
        assert!(!report.sources[0]
            .snippet
            .as_ref()
            .unwrap()
            .contains('\u{7}'));
    }

    #[test]
    fn text_from_a_remote_worker_is_bounded() {
        let report = parse(&json!([
            {"url": "https://example.com/x", "title": "t".repeat(5_000), "snippet": "s".repeat(5_000)}
        ]))
        .unwrap();
        assert!(report.sources[0].title.chars().count() <= MAX_TITLE_CHARS);
        assert!(report.sources[0].snippet.as_ref().unwrap().chars().count() <= MAX_SNIPPET_CHARS);
    }

    #[test]
    fn bounded_text_preserves_normalization_before_filtering_controls() {
        // Pin the established pipeline order: collapse whitespace, remove
        // controls, then truncate. A control-only first word therefore leaves
        // the separator that followed it.
        let input = "\u{1b}\t alpha\u{2003}be\u{7}ta gamma";

        assert_eq!(bounded_text(input, 12), " alpha beta ");
        assert_eq!(bounded_text(input, usize::MAX), " alpha beta gamma");
        assert_eq!(bounded_text(input, 0), "");
    }

    #[test]
    fn a_response_with_nothing_usable_fails_loudly() {
        assert_eq!(
            parse(&json!([{"url": "file:///etc/passwd"}])).unwrap_err(),
            DiscoveryError::Empty
        );
        assert_eq!(
            parse(&json!("a string")).unwrap_err(),
            DiscoveryError::UnexpectedShape
        );
        assert_eq!(
            parse(&json!({"unknown": []})).unwrap_err(),
            DiscoveryError::UnexpectedShape
        );
        assert!(matches!(
            parse_discovery(b"not json", "q", "i", at()).unwrap_err(),
            DiscoveryError::NotJson(_)
        ));
    }

    #[test]
    fn an_oversized_response_is_refused_before_json_parsing() {
        let oversized = vec![b' '; MAX_DISCOVERY_RESPONSE_BYTES + 1];

        assert_eq!(
            parse_discovery(&oversized, "q", "i", at()).unwrap_err(),
            DiscoveryError::ResponseTooLarge {
                actual: MAX_DISCOVERY_RESPONSE_BYTES + 1,
                max: MAX_DISCOVERY_RESPONSE_BYTES,
            }
        );
    }

    #[test]
    fn the_report_revalidates_and_normalizes_its_request_context() {
        let raw =
            serde_json::to_vec(&json!([{"url": "https://example.com/x", "title": "X"}])).unwrap();
        let report = parse_discovery(
            &raw,
            "  ai   hardware\n hackathons ",
            " rank\t official pages ",
            at(),
        )
        .unwrap();

        assert_eq!(report.query, "ai hardware hackathons");
        assert_eq!(report.intent, "rank official pages");

        let error = parse_discovery(
            &raw,
            &"q".repeat(crate::MAX_DESCRIPTION_CHARS + 1),
            "rank official pages",
            at(),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            DiscoveryError::InvalidRequest(AdapterError::TooLong {
                field: "discovery query",
                max: crate::MAX_DESCRIPTION_CHARS,
                actual
            }) if actual == crate::MAX_DESCRIPTION_CHARS + 1
        ));
    }

    #[test]
    fn parser_and_worker_share_one_discovery_response_ceiling() {
        assert_eq!(
            MAX_DISCOVERY_RESPONSE_BYTES,
            crate::MAX_CAPTURED_OUTPUT_BYTES
        );
    }

    #[test]
    fn the_report_fingerprints_the_exact_response() {
        let raw =
            serde_json::to_vec(&json!([{"url": "https://example.com/x", "title": "X"}])).unwrap();
        let report = parse_discovery(&raw, "q", "i", at()).unwrap();
        assert_eq!(report.response_fingerprint, Fingerprint::sha256(&raw));
    }
}
