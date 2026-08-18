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

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::opportunity::MAX_TITLE_CHARS;
use crate::text::{
    collapse_whitespace_ascii_lowercase, collapse_whitespace_bounded, collapsed_char_count,
    is_canonical_single_line,
};

mod error;
mod persistence;
mod request;

pub use error::AnalysisError;
pub(crate) use persistence::{deserialize_model, deserialize_optional_model_revision};
pub use request::AnalysisRequest;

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
    /// Immutable model revision when the service supplied one.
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

/// Validate a model response against the request that produced it.
///
/// This is the last Rust gate in the pipeline. It permits the model to rank and
/// to write prose, and refuses to let it introduce an opportunity that no
/// collector ever returned.
///
/// # Errors
///
/// Returns [`AnalysisError`] when the response exceeds the outer byte ceiling,
/// is not JSON, omits a required member, has an empty or over-limit ranking,
/// exceeds a text bound, carries a score outside 0–100, ranks an uncollected or
/// duplicate title, or supplies blank, oversized, or noncanonical model
/// provenance.
pub fn parse_analysis(
    raw: &[u8],
    request: &AnalysisRequest,
    model: &str,
    model_revision: Option<String>,
    analyzed_at: UtcTimestamp,
) -> Result<ResearchAnalysis, AnalysisError> {
    if raw.len() > MAX_ANALYSIS_RESPONSE_BYTES {
        return Err(AnalysisError::ResponseTooLarge {
            actual: raw.len(),
            max: MAX_ANALYSIS_RESPONSE_BYTES,
        });
    }
    admit_metadata(model, "model", MAX_MODEL_ID_CHARS)?;
    if let Some(revision) = model_revision.as_deref() {
        admit_metadata(revision, "model_revision", MAX_MODEL_REVISION_CHARS)?;
    }

    let value: serde_json::Value =
        serde_json::from_slice(raw).map_err(|error| AnalysisError::NotJson(error.to_string()))?;
    let serde_json::Value::Object(mut object) = value else {
        return Err(AnalysisError::MissingField { field: "ranked" });
    };
    let ranked_value = object.remove("ranked");
    let briefing_value = object.remove("briefing");
    let narration_value = object.remove("narration");
    // Unknown model-authored members are intentionally ignored, but they need
    // not remain in memory while the admitted fields are normalized.
    drop(object);

    let ranked = parse_ranking(ranked_value, &request.permitted_titles)?;

    let briefing = bounded_prose(briefing_value.as_ref(), "briefing", MAX_BRIEFING_CHARS)?;
    let narration = bounded_prose(narration_value.as_ref(), "narration", MAX_NARRATION_CHARS)?;

    Ok(ResearchAnalysis {
        schema_version: ANALYSIS_SCHEMA_VERSION.to_owned(),
        model: model.to_owned(),
        model_revision,
        ranked,
        briefing,
        narration,
        request_fingerprint: request.fingerprint(),
        response_fingerprint: Fingerprint::sha256(raw),
        analyzed_at,
    })
}

/// Parse and deterministically order the model's ranking.
fn parse_ranking(
    value: Option<serde_json::Value>,
    permitted_titles: &[String],
) -> Result<Vec<RankedOpportunity>, AnalysisError> {
    let Some(serde_json::Value::Array(ranked_value)) = value else {
        return Err(AnalysisError::MissingField { field: "ranked" });
    };
    if ranked_value.is_empty() {
        return Err(AnalysisError::EmptyRanking);
    }
    if ranked_value.len() > MAX_RANKED_ENTRIES {
        return Err(AnalysisError::TooManyRanked {
            actual: ranked_value.len(),
        });
    }

    // Normalize the validated allowlist once. Re-normalizing all collected
    // titles for every model-authored row makes admission O(rankings × records)
    // and repeats the same allocations on every comparison.
    let mut remaining_titles = HashMap::with_capacity(permitted_titles.len());
    for title in permitted_titles {
        *remaining_titles.entry(normalize_title(title)).or_insert(0) += 1;
    }
    let mut ranked = Vec::with_capacity(ranked_value.len());
    for entry in ranked_value {
        ranked.push(parse_ranked_entry(&entry, &mut remaining_titles)?);
    }
    ranked.sort_by(compare_ranked);
    Ok(ranked)
}

/// Canonical analysis order: descending score, then ascending title.
fn compare_ranked(left: &RankedOpportunity, right: &RankedOpportunity) -> std::cmp::Ordering {
    right
        .score
        .cmp(&left.score)
        .then_with(|| left.title.cmp(&right.title))
}

/// Validate one model-authored ranking against the collected title allowlist.
fn parse_ranked_entry(
    entry: &serde_json::Value,
    remaining_titles: &mut HashMap<String, usize>,
) -> Result<RankedOpportunity, AnalysisError> {
    let title = entry
        .get("title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let title = admit_ranked_title(title)?;
    // Cosmetic case/whitespace drift is tolerated; a title the collector never
    // returned is always a hallucination.
    let normalized_title = normalize_title(&title);
    let Some(remaining) = remaining_titles.get_mut(&normalized_title) else {
        return Err(AnalysisError::HallucinatedTitle { title });
    };
    if *remaining == 0 {
        return Err(AnalysisError::DuplicateTitle { title });
    }
    *remaining -= 1;

    // A missing or non-numeric score must not silently become a ranking this
    // code invented.
    let score = entry
        .get("score")
        .and_then(serde_json::Value::as_u64)
        .ok_or(AnalysisError::MissingField { field: "score" })?;
    if score > 100 {
        return Err(AnalysisError::ScoreOutOfRange {
            title,
            actual: score,
        });
    }
    let score = u32::try_from(score).map_err(|_| AnalysisError::ScoreOutOfRange {
        title: title.clone(),
        actual: score,
    })?;
    let why = bounded_prose(entry.get("why"), "why", MAX_RATIONALE_CHARS)?;

    Ok(RankedOpportunity { title, score, why })
}

fn bounded_prose(
    value: Option<&serde_json::Value>,
    field: &'static str,
    max: usize,
) -> Result<String, AnalysisError> {
    let source = value
        .and_then(serde_json::Value::as_str)
        .ok_or(AnalysisError::MissingField { field })?;
    admit_prose_text(source, field, max)
}

fn admit_prose_text(
    source: &str,
    field: &'static str,
    max: usize,
) -> Result<String, AnalysisError> {
    let collapsed = collapse_whitespace_bounded(source, max);
    if collapsed.value.is_empty() {
        return Err(AnalysisError::Blank { field });
    }
    if collapsed.was_truncated {
        let actual = collapsed_char_count(source);
        return Err(AnalysisError::TooLong { field, max, actual });
    }
    Ok(collapsed.value)
}

fn admit_ranked_title(source: &str) -> Result<String, AnalysisError> {
    validate_ranked_title(source).map(str::to_owned)
}

fn validate_ranked_title(source: &str) -> Result<&str, AnalysisError> {
    let title = source.trim();
    if title.is_empty() {
        return Err(AnalysisError::Blank { field: "title" });
    }
    let actual = title.chars().count();
    if actual > MAX_TITLE_CHARS {
        return Err(AnalysisError::TooLong {
            field: "title",
            max: MAX_TITLE_CHARS,
            actual,
        });
    }
    Ok(title)
}

fn normalize_title(value: &str) -> String {
    collapse_whitespace_ascii_lowercase(value)
}

/// Validate service-authored identity text before it becomes persisted provenance.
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
