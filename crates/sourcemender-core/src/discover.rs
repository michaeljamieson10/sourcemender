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

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::{BoundedPrompt, MAX_CAPTURED_OUTPUT_BYTES, MAX_DESCRIPTION_CHARS};
use crate::opportunity::{SourceUrl, MAX_TITLE_CHARS};

mod error;
mod persistence;

pub use error::DiscoveryError;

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
    let rows = extract_rows(value).ok_or(DiscoveryError::UnexpectedShape)?;

    let mut sources = Vec::with_capacity(rows.len().min(MAX_DISCOVERED_SOURCES));
    let mut rejected = 0_usize;
    for row in rows {
        let Some(source) = admit_source(&row) else {
            rejected += 1;
            continue;
        };
        // One entry per origin: ten pages of the same site is one source.
        if sources
            .iter()
            .any(|admitted: &DiscoveredSource| admitted.url.shares_display_origin(&source.url))
        {
            rejected += 1;
            continue;
        }
        sources.push(source);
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
        query: query.into_string(),
        intent: intent.into_string(),
        sources,
        rejected,
        response_fingerprint: Fingerprint::sha256(raw),
        discovered_at,
    })
}

/// Admit one remote candidate independently of list-level rank and deduping.
fn admit_source(row: &Value) -> Option<DiscoveredSource> {
    let object = row.as_object()?;
    // The CLI has used more than one spelling across versions; accept the
    // documented aliases rather than guessing a single one.
    let raw_url = aliased_str(object, &URL_ALIASES).unwrap_or_default();
    let url = SourceUrl::parse(raw_url).ok()?;
    let title = bounded_text(
        aliased_str(object, &TITLE_ALIASES).unwrap_or_default(),
        MAX_TITLE_CHARS,
    );
    let snippet = aliased_str(object, &SNIPPET_ALIASES)
        .map(|text| bounded_text(text, MAX_SNIPPET_CHARS))
        .filter(|text| !text.is_empty());
    let relevance = aliased_u64(object, &RELEVANCE_ALIASES)
        .and_then(|value| u32::try_from(value.min(100)).ok());

    Some(DiscoveredSource {
        url,
        title: if title.is_empty() {
            "(untitled page)".to_owned()
        } else {
            title
        },
        snippet,
        relevance,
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

/// Move the first supported result array out of its remote envelope.
fn extract_rows(value: Value) -> Option<Vec<Value>> {
    match value {
        Value::Array(items) => Some(items),
        Value::Object(mut object) => {
            for key in ["results", "data", "items", "sources", "rows"] {
                if let Some(Value::Array(items)) = object.remove(key) {
                    return Some(items);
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
mod tests;
