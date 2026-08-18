//! The DGX-local analysis step.
//!
//! Once a document has passed deterministic validation, a local model ranks the
//! opportunities and drafts a briefing. The model runs on the DGX Spark; no
//! cloud service is involved, and there is deliberately no fallback to one.
//!
//! The model's output is itself validated in Rust. Ranking is a judgment call
//! and a model is allowed to make it — but a model is not allowed to invent an
//! opportunity that was never collected, so every ranked title must match a
//! record that survived validation. That check is what keeps the "workers
//! produce candidates, Rust verifies" boundary intact all the way to the end of
//! the pipeline.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::opportunity::MAX_TITLE_CHARS;
use crate::text::{is_canonical_single_line, is_lowercase_registry_key, strings_are_unique};

mod error;
mod persistence;
mod request;
mod response;

pub use error::AnalysisError;
pub(crate) use persistence::{deserialize_model, deserialize_optional_model_revision};
pub use request::AnalysisRequest;
pub use response::parse_analysis;

/// Schema identifier written into every admitted analysis document.
pub const ANALYSIS_SCHEMA_VERSION: &str = "sourcemender.research-analysis.v1";

/// Ranked entries beyond this are noise for a briefing.
pub const MAX_RANKED_ENTRIES: usize = 25;
const MAX_RATIONALE_CHARS: usize = 400;
const MAX_BRIEFING_CHARS: usize = 2_000;
const MAX_NARRATION_CHARS: usize = 2_500;
const MAX_MODEL_ID_CHARS: usize = 256;
const MAX_MODEL_REVISION_CHARS: usize = 128;
/// Largest local-model response admitted before JSON parsing.
pub const MAX_ANALYSIS_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// A local model that has not answered in this long is not going to.
pub const DEFAULT_ANALYSIS_TIMEOUT_SECONDS: u64 = 600;

/// Model-response member containing the ranked opportunity array.
const RESPONSE_RANKED_KEY: &str = "ranked";
/// Model-response member containing the concise written briefing.
const RESPONSE_BRIEFING_KEY: &str = "briefing";
/// Model-response member containing narration-ready prose.
const RESPONSE_NARRATION_KEY: &str = "narration";
/// Complete model-authored response envelope understood by the parser.
const RESPONSE_KEYS: [&str; 3] = [
    RESPONSE_RANKED_KEY,
    RESPONSE_BRIEFING_KEY,
    RESPONSE_NARRATION_KEY,
];
/// Ranked-row member naming an admitted opportunity.
const RANKED_TITLE_KEY: &str = "title";
/// Ranked-row member carrying the model's bounded score.
const RANKED_SCORE_KEY: &str = "score";
/// Ranked-row member explaining the score.
const RANKED_WHY_KEY: &str = "why";
/// Complete model-authored member vocabulary for one ranked row.
const RANKED_ENTRY_KEYS: [&str; 3] = [RANKED_TITLE_KEY, RANKED_SCORE_KEY, RANKED_WHY_KEY];

const _: () = {
    assert!(strings_are_unique(&RESPONSE_KEYS));
    assert!(strings_are_unique(&RANKED_ENTRY_KEYS));
    let mut index = 0;
    while index < RESPONSE_KEYS.len() {
        assert!(is_lowercase_registry_key(RESPONSE_KEYS[index]));
        assert!(is_lowercase_registry_key(RANKED_ENTRY_KEYS[index]));
        index += 1;
    }
};

/// One ranked opportunity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankedOpportunity {
    /// Collected title, admitted against the request allowlist.
    #[serde(deserialize_with = "persistence::deserialize_ranked_title")]
    pub title: String,
    /// Model-authored priority from 0 through 100.
    #[serde(deserialize_with = "persistence::deserialize_score")]
    pub score: u32,
    /// Bounded rationale for the score.
    #[serde(deserialize_with = "persistence::deserialize_rationale")]
    pub why: String,
}

/// The validated analysis, safe to hand downstream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResearchAnalysis {
    /// Version of the persisted analysis shape.
    pub schema_version: String,
    /// Model identifier reported by the local service.
    pub model: String,
    /// Model revision reported by the local service, when supplied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_revision: Option<String>,
    /// Admitted entries ordered by descending score and then title.
    pub ranked: Vec<RankedOpportunity>,
    /// Bounded action-oriented prose for a reader.
    pub briefing: String,
    /// Narration-ready prose for the optional Fish S2 voiceover.
    pub narration: String,
    /// SHA-256 identity of the exact prompt pair.
    pub request_fingerprint: Fingerprint,
    /// SHA-256 identity of the exact model response bytes.
    pub response_fingerprint: Fingerprint,
    /// UTC time at which `SourceMender` admitted the response.
    pub analyzed_at: UtcTimestamp,
}

/// Canonical analysis order: descending score, then ascending title.
fn compare_ranked(left: &RankedOpportunity, right: &RankedOpportunity) -> std::cmp::Ordering {
    right
        .score
        .cmp(&left.score)
        .then_with(|| left.title.cmp(&right.title))
}

/// Admit the title shape shared by live model output and persisted replay.
fn validate_ranked_title(source: &str) -> Result<&str, AnalysisError> {
    let title = source.trim();
    if title.is_empty() {
        return Err(AnalysisError::Blank {
            field: RANKED_TITLE_KEY,
        });
    }
    let actual = title.chars().count();
    if actual > MAX_TITLE_CHARS {
        return Err(AnalysisError::TooLong {
            field: RANKED_TITLE_KEY,
            max: MAX_TITLE_CHARS,
            actual,
        });
    }
    if title
        .chars()
        .any(|character| character.is_control() && !character.is_whitespace())
    {
        return Err(AnalysisError::NonCanonical {
            field: RANKED_TITLE_KEY,
        });
    }
    Ok(title)
}

/// Validate service-authored identity text before it becomes provenance.
fn admit_metadata(value: &str, field: &'static str, max: usize) -> Result<(), AnalysisError> {
    if value.trim().is_empty() {
        return Err(AnalysisError::Blank { field });
    }
    let actual = value.chars().count();
    if actual > max {
        return Err(AnalysisError::TooLong { field, max, actual });
    }
    if !is_canonical_single_line(value, max) {
        return Err(AnalysisError::NonCanonical { field });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
