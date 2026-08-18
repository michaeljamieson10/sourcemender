//! Admission of one untrusted local-model response.

use std::collections::HashMap;

use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use super::{
    admit_metadata, compare_ranked, validate_ranked_title, AnalysisError, AnalysisRequest,
    RankedOpportunity, ResearchAnalysis, ANALYSIS_SCHEMA_VERSION, MAX_ANALYSIS_RESPONSE_BYTES,
    MAX_BRIEFING_CHARS, MAX_MODEL_ID_CHARS, MAX_MODEL_REVISION_CHARS, MAX_NARRATION_CHARS,
    MAX_RANKED_ENTRIES, MAX_RATIONALE_CHARS, RANKED_ENTRY_KEYS, RESPONSE_KEYS, RESPONSE_RANKED_KEY,
};
use crate::text::{
    collapse_whitespace_ascii_lowercase, collapse_whitespace_bounded, collapsed_char_count,
};

/// Validate a model response against the request that produced it.
///
/// This is the last Rust gate in the pipeline. It permits the model to rank and
/// to write prose, and refuses to let it introduce an opportunity that no
/// collector ever returned.
///
/// # Errors
///
/// Returns [`AnalysisError`] when the response exceeds the outer byte ceiling,
/// is not JSON, omits a required member, gives a member the wrong JSON type,
/// has an empty or over-limit ranking, exceeds a text bound, carries a score
/// outside 0–100, ranks an uncollected or duplicate title, or supplies blank,
/// oversized, or noncanonical model provenance.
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
        return Err(AnalysisError::WrongType {
            field: "root",
            expected: "an object",
        });
    };
    let [ranked_key, briefing_key, narration_key] = RESPONSE_KEYS;
    let ranked_value = object.remove(ranked_key);
    let briefing_value = object.remove(briefing_key);
    let narration_value = object.remove(narration_key);
    // Unknown model-authored members are intentionally ignored, but they need
    // not remain in memory while the admitted fields are normalized.
    drop(object);

    let ranked = parse_ranking(ranked_value, &request.permitted_titles)?;

    let briefing = bounded_prose(briefing_value.as_ref(), briefing_key, MAX_BRIEFING_CHARS)?;
    let narration = bounded_prose(narration_value.as_ref(), narration_key, MAX_NARRATION_CHARS)?;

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
    let Some(value) = value else {
        return Err(AnalysisError::MissingField {
            field: RESPONSE_RANKED_KEY,
        });
    };
    let serde_json::Value::Array(ranked_value) = value else {
        return Err(AnalysisError::WrongType {
            field: RESPONSE_RANKED_KEY,
            expected: "an array",
        });
    };
    if ranked_value.is_empty() {
        return Err(AnalysisError::EmptyRanking);
    }
    if ranked_value.len() > MAX_RANKED_ENTRIES {
        return Err(AnalysisError::TooManyRanked {
            actual: ranked_value.len(),
        });
    }

    // Normalize the validated title inventory once. Re-normalizing all collected
    // titles for every model-authored row makes admission O(rankings × records)
    // and repeats the same allocations on every comparison.
    let mut remaining_titles = PermittedTitles::from_collected(permitted_titles);
    let mut ranked = Vec::with_capacity(ranked_value.len());
    for entry in ranked_value {
        ranked.push(parse_ranked_entry(&entry, &mut remaining_titles)?);
    }
    ranked.sort_by(compare_ranked);
    Ok(ranked)
}

/// Validate one model-authored ranking against the collected title inventory.
fn parse_ranked_entry(
    entry: &serde_json::Value,
    remaining_titles: &mut PermittedTitles,
) -> Result<RankedOpportunity, AnalysisError> {
    let object = entry.as_object().ok_or(AnalysisError::WrongType {
        field: "each ranked entry",
        expected: "an object",
    })?;
    let [title_key, score_key, why_key] = RANKED_ENTRY_KEYS;
    let title = required_string(object.get(title_key), title_key)?;
    let title = validate_ranked_title(title)?;
    // Cosmetic case/whitespace drift is tolerated; a title the collector never
    // returned is always a hallucination.
    remaining_titles.admit(title)?;

    // A missing or non-numeric score must not silently become a ranking this
    // code invented.
    let score_value = object
        .get(score_key)
        .ok_or(AnalysisError::MissingField { field: score_key })?;
    let score = score_value.as_u64().ok_or(AnalysisError::WrongType {
        field: score_key,
        expected: "a non-negative integer",
    })?;
    if score > 100 {
        return Err(AnalysisError::ScoreOutOfRange {
            title: title.to_owned(),
            actual: score,
        });
    }
    let score = u32::try_from(score).map_err(|_| AnalysisError::ScoreOutOfRange {
        title: title.to_owned(),
        actual: score,
    })?;
    let why = bounded_prose(object.get(why_key), why_key, MAX_RATIONALE_CHARS)?;
    let title = canonicalize_ranked_title(title);

    Ok(RankedOpportunity { title, score, why })
}

/// Remaining occurrences of every title admitted from the collected document.
///
/// This is a multiset, not a boolean allowlist: repeated source titles may be
/// ranked only as many times as they appeared in the deterministic input.
struct PermittedTitles {
    remaining: HashMap<String, usize>,
}

impl PermittedTitles {
    fn from_collected(titles: &[String]) -> Self {
        let mut remaining = HashMap::with_capacity(titles.len());
        for title in titles {
            *remaining.entry(normalize_title(title)).or_insert(0) += 1;
        }
        Self { remaining }
    }

    fn admit(&mut self, title: &str) -> Result<(), AnalysisError> {
        let normalized = normalize_title(title);
        let Some(remaining) = self.remaining.get_mut(&normalized) else {
            return Err(AnalysisError::HallucinatedTitle {
                title: title.to_owned(),
            });
        };
        if *remaining == 0 {
            return Err(AnalysisError::DuplicateTitle {
                title: title.to_owned(),
            });
        }
        *remaining -= 1;
        Ok(())
    }
}

fn bounded_prose(
    value: Option<&serde_json::Value>,
    field: &'static str,
    max: usize,
) -> Result<String, AnalysisError> {
    let source = required_string(value, field)?;
    admit_prose_text(source, field, max)
}

fn required_string<'a>(
    value: Option<&'a serde_json::Value>,
    field: &'static str,
) -> Result<&'a str, AnalysisError> {
    let value = value.ok_or(AnalysisError::MissingField { field })?;
    value.as_str().ok_or(AnalysisError::WrongType {
        field,
        expected: "a string",
    })
}

fn admit_prose_text(
    source: &str,
    field: &'static str,
    max: usize,
) -> Result<String, AnalysisError> {
    // Line-breaking whitespace is normalized below. Other controls can move a
    // terminal cursor or alter a downstream narration file, so refuse them
    // rather than silently giving hostile text a different meaning.
    if source
        .chars()
        .any(|character| character.is_control() && !character.is_whitespace())
    {
        return Err(AnalysisError::NonCanonical { field });
    }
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

fn canonicalize_ranked_title(title: &str) -> String {
    // Cosmetic spacing remains acceptable for allowlist matching, but the
    // admitted artifact must be directly replayable through persisted shape.
    // The caller's raw title admission guarantees this cannot truncate.
    collapse_whitespace_bounded(title, super::MAX_TITLE_CHARS).value
}

fn normalize_title(value: &str) -> String {
    collapse_whitespace_ascii_lowercase(value)
}
