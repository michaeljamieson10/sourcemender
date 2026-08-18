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
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::MAX_CAPTURED_OUTPUT_BYTES;
use crate::opportunity::SourceUrl;

mod error;
mod persistence;
mod response;

pub use error::DiscoveryError;
pub use response::parse_discovery;

/// Schema identifier written into every admitted discovery report.
pub const DISCOVERY_SCHEMA_VERSION: &str = "sourcemender.research-discovery.v1";

/// More candidates than this is noise for a human to choose from.
pub const MAX_DISCOVERED_SOURCES: usize = 25;
/// Largest raw discovery response admitted by either parser or worker.
pub const MAX_DISCOVERY_RESPONSE_BYTES: usize = MAX_CAPTURED_OUTPUT_BYTES;
const MAX_SNIPPET_CHARS: usize = 400;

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

/// Canonical report order: relevance descending, then title ascending.
fn compare_source_rank(left: &DiscoveredSource, right: &DiscoveredSource) -> std::cmp::Ordering {
    right
        .relevance
        .unwrap_or(0)
        .cmp(&left.relevance.unwrap_or(0))
        .then_with(|| left.title.cmp(&right.title))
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
