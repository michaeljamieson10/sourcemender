//! Admission of one untrusted Bright Data discovery response.

use serde_json::Value;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use super::{
    DiscoveredSource, DiscoveryError, DiscoveryReport, DISCOVERY_SCHEMA_VERSION,
    MAX_DISCOVERED_SOURCES, MAX_DISCOVERY_RESPONSE_BYTES, MAX_SNIPPET_CHARS,
};
use crate::brightdata::{BoundedPrompt, MAX_DESCRIPTION_CHARS};
use crate::opportunity::{SourceUrl, MAX_TITLE_CHARS};

/// Bright Data CLI spellings observed across supported response envelopes.
const URL_ALIASES: [&str; 4] = ["url", "link", "page_url", "pageUrl"];
const TITLE_ALIASES: [&str; 3] = ["title", "name", "headline"];
const SNIPPET_ALIASES: [&str; 4] = ["snippet", "description", "summary", "content"];
const RELEVANCE_ALIASES: [&str; 3] = ["relevance", "score", "rank_score"];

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
pub(super) fn bounded_text(value: &str, max: usize) -> String {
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

pub(super) fn compare_sources(
    left: &DiscoveredSource,
    right: &DiscoveredSource,
) -> std::cmp::Ordering {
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
