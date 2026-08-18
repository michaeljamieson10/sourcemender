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

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::opportunity::MAX_TITLE_CHARS;
use crate::text::{
    collapse_whitespace_ascii_lowercase, collapse_whitespace_bounded, collapsed_char_count,
};

#[cfg(test)]
use crate::opportunity::ResearchDocument;

mod persistence;
mod request;

pub(crate) use persistence::{deserialize_model, deserialize_optional_model_revision};
pub use request::AnalysisRequest;

/// Schema identifier written into every admitted analysis document.
pub const ANALYSIS_SCHEMA_VERSION: &str = "sourcemender.research-analysis.v1";

/// Ranked entries beyond this are noise for a briefing.
const MAX_RANKED_ENTRIES: usize = 25;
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
    /// Narration-ready prose for the existing Fish S2 path.
    pub narration: String,
    /// SHA-256 identity of the exact prompt pair.
    pub request_fingerprint: Fingerprint,
    /// SHA-256 identity of the exact model response bytes.
    pub response_fingerprint: Fingerprint,
    /// UTC time at which `SourceMender` admitted the response.
    pub analyzed_at: UtcTimestamp,
}

/// Why a model response was rejected.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AnalysisError {
    /// The model response exceeded the parser's outer byte boundary.
    #[error("the model response is {actual} bytes; the bounded limit is {max}")]
    ResponseTooLarge {
        /// Raw response size observed before parsing.
        actual: usize,
        /// Maximum size this build admits.
        max: usize,
    },
    /// The response was not valid JSON.
    #[error("the model did not return JSON: {0}")]
    NotJson(String),
    /// A required response member was absent or had the wrong shape.
    #[error("the model response is missing {field}")]
    MissingField {
        /// Required member name.
        field: &'static str,
    },
    /// The model returned an empty ranking.
    #[error("the model returned no ranked opportunities")]
    EmptyRanking,
    /// The ranking exceeded the bounded entry count.
    #[error("the model returned {actual} ranked entries; the limit is {MAX_RANKED_ENTRIES}")]
    TooManyRanked {
        /// Number of entries returned.
        actual: usize,
    },
    /// A ranked title did not match any validated record.
    #[error(
        "the model ranked {title:?}, which was never collected -- refusing a hallucinated opportunity"
    )]
    HallucinatedTitle {
        /// Unrecognized model-authored title.
        title: String,
    },
    /// The model repeated one admitted title in the same ranking.
    #[error("the model ranked {title:?} more than once")]
    DuplicateTitle {
        /// Repeated model-authored title.
        title: String,
    },
    /// A text field exceeded its character ceiling.
    #[error("{field} is {actual} characters; the limit is {max}")]
    TooLong {
        /// Text field that exceeded its ceiling.
        field: &'static str,
        /// Maximum admitted character count.
        max: usize,
        /// Character count that was returned.
        actual: usize,
    },
    /// A ranking score fell outside the admitted 0–100 range.
    #[error("score {actual} for {title:?} is outside 0..=100")]
    ScoreOutOfRange {
        /// Title whose ranking carried the invalid score.
        title: String,
        /// Score returned by the model.
        actual: u64,
    },
    /// A required text field contained only whitespace.
    #[error("{field} must not be blank")]
    Blank {
        /// Blank response or provenance member name.
        field: &'static str,
    },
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
/// is not JSON, omits a required member, exceeds a field bound, carries an
/// invalid score, ranks a title outside the request's validated allowlist, or
/// supplies blank or oversized model provenance.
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
    let object = value
        .as_object()
        .ok_or(AnalysisError::MissingField { field: "ranked" })?;

    let ranked = parse_ranking(object.get("ranked"), &request.permitted_titles)?;

    let briefing = bounded_prose(object.get("briefing"), "briefing", MAX_BRIEFING_CHARS)?;
    let narration = bounded_prose(object.get("narration"), "narration", MAX_NARRATION_CHARS)?;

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
    value: Option<&serde_json::Value>,
    permitted_titles: &[String],
) -> Result<Vec<RankedOpportunity>, AnalysisError> {
    let ranked_value = value
        .and_then(serde_json::Value::as_array)
        .ok_or(AnalysisError::MissingField { field: "ranked" })?;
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
    let mut remaining_titles = BTreeMap::new();
    for title in permitted_titles {
        *remaining_titles.entry(normalize_title(title)).or_insert(0) += 1;
    }
    let mut ranked = Vec::with_capacity(ranked_value.len());
    for entry in ranked_value {
        ranked.push(parse_ranked_entry(entry, &mut remaining_titles)?);
    }
    ranked.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    Ok(ranked)
}

/// Validate one model-authored ranking against the collected title allowlist.
fn parse_ranked_entry(
    entry: &serde_json::Value,
    remaining_titles: &mut BTreeMap<String, usize>,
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
    Ok(title.to_owned())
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::ExtractionContract;
    use crate::validate::validate_payload;
    use serde_json::json;

    fn at() -> UtcTimestamp {
        UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()
    }

    fn document() -> ResearchDocument {
        let payload = serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "submission_deadline": "2026-08-23T23:59:59Z",
            "prize_type": "hardware",
            "hardware_prize": "NVIDIA DGX Spark",
            "estimated_prize_value_usd": 5000,
            "solo_allowed": true,
            "requirements_summary": "Build a self-healing web-data application.",
            "source_evidence": [{
                "field": "hardware_prize",
                "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                "source_excerpt": "NVIDIA DGX Spark"
            }],
            "extracted_at": "2026-08-17T11:59:00Z"
        }]))
        .unwrap();
        validate_payload(&payload, &ExtractionContract::hardware_grade(), at())
            .document
            .expect("the fixture satisfies the contract")
    }

    fn request() -> AnalysisRequest {
        AnalysisRequest::from_document(&document()).unwrap()
    }

    #[test]
    fn the_request_describes_only_validated_records() {
        let request = request();
        assert!(request.user_prompt.contains("Into the Scrape-Verse"));
        assert!(request.user_prompt.contains("NVIDIA DGX Spark"));
        // Never a filesystem path, and never the full URL with its query string.
        assert!(!request.user_prompt.contains("/home/"));
        assert!(request.user_prompt.contains("wemakedevs.org/hackathons"));
        assert_eq!(request.permitted_titles, vec!["Into the Scrape-Verse"]);
    }

    #[test]
    fn the_request_renders_missing_and_negative_facts_conservatively() {
        let mut document = document();
        let record = &mut document.records[0];
        record.hardware_prize.clear();
        record.estimated_prize_value_usd = None;
        record.submission_deadline = None;
        record.solo_allowed = Some(false);
        record.requirements_summary = format!("{} tail that must be truncated", "x".repeat(240));

        let request = AnalysisRequest::from_document(&document).unwrap();

        assert!(request.user_prompt.contains("prize: not specified"));
        assert!(request.user_prompt.contains("deadline: unknown"));
        assert!(request.user_prompt.contains("solo allowed: no"));
        assert!(!request.user_prompt.contains("tail that must be truncated"));
    }

    #[test]
    fn prompt_truncation_counts_unicode_characters_after_normalizing_space() {
        let mut document = document();
        document.records[0].requirements_summary = format!("  {}\nignored  ", "é".repeat(240));

        let request = AnalysisRequest::from_document(&document).unwrap();
        let requirements = request
            .user_prompt
            .lines()
            .find_map(|line| line.trim().strip_prefix("requirements: "))
            .expect("request includes the bounded requirements summary");

        assert_eq!(requirements.chars().count(), 240);
        assert!(!requirements.contains("ignored"));
    }

    #[test]
    fn a_well_formed_response_is_accepted() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "Solo eligible, high value hardware prize, closes soon."}],
            "briefing": "One opportunity stands out this week.",
            "narration": "One opportunity stands out this week, and the deadline is close."
        }))
        .unwrap();
        let analysis = parse_analysis(&raw, &request(), "llama3.3:latest", None, at()).unwrap();
        assert_eq!(analysis.ranked.len(), 1);
        assert_eq!(analysis.ranked[0].score, 95);
        assert_eq!(analysis.schema_version, ANALYSIS_SCHEMA_VERSION);
        assert_eq!(analysis.model, "llama3.3:latest");
    }

    #[test]
    fn model_provenance_is_bounded_before_persistence() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "real"}],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();

        assert_eq!(
            parse_analysis(&raw, &request(), "  ", None, at()).unwrap_err(),
            AnalysisError::Blank { field: "model" }
        );
        assert_eq!(
            parse_analysis(&raw, &request(), "m", Some("\t".to_owned()), at()).unwrap_err(),
            AnalysisError::Blank {
                field: "model_revision"
            }
        );
        assert_eq!(
            parse_analysis(
                &raw,
                &request(),
                &"m".repeat(MAX_MODEL_ID_CHARS + 1),
                None,
                at()
            )
            .unwrap_err(),
            AnalysisError::TooLong {
                field: "model",
                max: MAX_MODEL_ID_CHARS,
                actual: MAX_MODEL_ID_CHARS + 1,
            }
        );
        assert_eq!(
            parse_analysis(
                &raw,
                &request(),
                "m",
                Some("r".repeat(MAX_MODEL_REVISION_CHARS + 1)),
                at()
            )
            .unwrap_err(),
            AnalysisError::TooLong {
                field: "model_revision",
                max: MAX_MODEL_REVISION_CHARS,
                actual: MAX_MODEL_REVISION_CHARS + 1,
            }
        );
    }

    #[test]
    fn persisted_analysis_has_closed_outer_and_ranked_shapes() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "real"}],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();
        let analysis = parse_analysis(&raw, &request(), "m", None, at()).unwrap();

        let mut outer = serde_json::to_value(&analysis).unwrap();
        outer["unverified_extra"] = json!(true);
        assert!(serde_json::from_value::<ResearchAnalysis>(outer).is_err());

        let mut future_schema = serde_json::to_value(&analysis).unwrap();
        future_schema["schema_version"] = json!("sourcemender.research-analysis.v2");
        assert!(serde_json::from_value::<ResearchAnalysis>(future_schema).is_err());

        let mut nested = serde_json::to_value(&analysis).unwrap();
        nested["ranked"][0]["unverified_extra"] = json!(true);
        assert!(serde_json::from_value::<ResearchAnalysis>(nested).is_err());
    }

    #[test]
    fn persisted_analysis_reapplies_runtime_bounds_and_order() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "real"}],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();
        let analysis = parse_analysis(&raw, &request(), "m", None, at()).unwrap();
        let baseline = serde_json::to_value(&analysis).unwrap();

        let mut oversized = baseline.clone();
        oversized["ranked"] = json!(vec![baseline["ranked"][0].clone(); MAX_RANKED_ENTRIES + 1]);
        assert!(serde_json::from_value::<ResearchAnalysis>(oversized).is_err());

        let mut invalid_score = baseline.clone();
        invalid_score["ranked"][0]["score"] = json!(101);
        assert!(serde_json::from_value::<ResearchAnalysis>(invalid_score).is_err());

        let mut noncanonical_prose = baseline.clone();
        noncanonical_prose["briefing"] = json!("first\nsecond");
        assert!(serde_json::from_value::<ResearchAnalysis>(noncanonical_prose).is_err());

        let mut oversized_model = baseline.clone();
        oversized_model["model"] = json!("m".repeat(MAX_MODEL_ID_CHARS + 1));
        assert!(serde_json::from_value::<ResearchAnalysis>(oversized_model).is_err());

        let mut unordered = baseline;
        let mut higher = unordered["ranked"][0].clone();
        higher["score"] = json!(100);
        unordered["ranked"].as_array_mut().unwrap().push(higher);
        assert!(serde_json::from_value::<ResearchAnalysis>(unordered).is_err());
    }

    #[test]
    fn a_hallucinated_opportunity_is_refused() {
        // The whole point of the last gate: a model may rank, it may not invent.
        let raw = serde_json::to_vec(&json!({
            "ranked": [
                {"title": "Into the Scrape-Verse", "score": 95, "why": "real"},
                {"title": "Totally Real GPU Giveaway", "score": 99, "why": "invented"}
            ],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();
        let error = parse_analysis(&raw, &request(), "llama3.3:latest", None, at()).unwrap_err();
        assert_eq!(
            error,
            AnalysisError::HallucinatedTitle {
                title: "Totally Real GPU Giveaway".to_owned()
            }
        );
    }

    #[test]
    fn cosmetic_title_differences_are_tolerated() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "  into the   SCRAPE-VERSE ", "score": 90, "why": "same event"}],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();
        assert!(parse_analysis(&raw, &request(), "m", None, at()).is_ok());
    }

    #[test]
    fn cosmetic_title_variants_cannot_duplicate_one_opportunity() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [
                {"title": "Into the Scrape-Verse", "score": 90, "why": "first"},
                {"title": "  into the   SCRAPE-VERSE ", "score": 80, "why": "same event"}
            ],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();

        assert_eq!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::DuplicateTitle {
                title: "into the   SCRAPE-VERSE".to_owned()
            }
        );
    }

    #[test]
    fn a_shared_title_can_appear_once_per_validated_record() {
        let mut request = request();
        request
            .permitted_titles
            .push("  into the SCRAPE-VERSE ".to_owned());
        let raw = serde_json::to_vec(&json!({
            "ranked": [
                {"title": "Into the Scrape-Verse", "score": 90, "why": "first source"},
                {"title": "into the scrape-verse", "score": 80, "why": "second source"}
            ],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();

        assert!(parse_analysis(&raw, &request, "m", None, at()).is_ok());
    }

    #[test]
    fn a_non_json_response_is_refused() {
        let error =
            parse_analysis(b"Sure! Here is my analysis:", &request(), "m", None, at()).unwrap_err();
        assert!(matches!(error, AnalysisError::NotJson(_)));
    }

    #[test]
    fn an_oversized_response_is_refused_before_json_parsing() {
        let oversized = vec![b' '; MAX_ANALYSIS_RESPONSE_BYTES + 1];

        assert_eq!(
            parse_analysis(&oversized, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::ResponseTooLarge {
                actual: MAX_ANALYSIS_RESPONSE_BYTES + 1,
                max: MAX_ANALYSIS_RESPONSE_BYTES,
            }
        );

        let at_limit = vec![b' '; MAX_ANALYSIS_RESPONSE_BYTES];
        assert!(matches!(
            parse_analysis(&at_limit, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::NotJson(_)
        ));
    }

    #[test]
    fn missing_prose_fields_are_refused() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 1, "why": "x"}]
        }))
        .unwrap();
        assert_eq!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::MissingField { field: "briefing" }
        );
    }

    #[test]
    fn an_empty_ranking_is_refused() {
        let raw =
            serde_json::to_vec(&json!({"ranked": [], "briefing": "b", "narration": "n"})).unwrap();
        assert_eq!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::EmptyRanking
        );
    }

    #[test]
    fn an_oversized_ranking_is_refused_before_entry_admission() {
        let entry = json!({
            "title": "Into the Scrape-Verse",
            "score": 50,
            "why": "x"
        });
        let raw = serde_json::to_vec(&json!({
            "ranked": vec![entry; MAX_RANKED_ENTRIES + 1],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();

        assert_eq!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::TooManyRanked {
                actual: MAX_RANKED_ENTRIES + 1
            }
        );
    }

    #[test]
    fn blank_model_authored_text_is_refused_at_its_field_boundary() {
        let blank_title = serde_json::to_vec(&json!({
            "ranked": [{"title": "  ", "score": 50, "why": "x"}],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();
        assert_eq!(
            parse_analysis(&blank_title, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::Blank { field: "title" }
        );

        let blank_why = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 50, "why": "\n\t"}],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();
        assert_eq!(
            parse_analysis(&blank_why, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::Blank { field: "why" }
        );
    }

    #[test]
    fn a_model_authored_title_cannot_exceed_the_record_schema_bound() {
        let overlong = "x".repeat(MAX_TITLE_CHARS + 1);
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": overlong, "score": 50, "why": "x"}],
            "briefing": "b",
            "narration": "n"
        }))
        .unwrap();

        assert_eq!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::TooLong {
                field: "title",
                max: MAX_TITLE_CHARS,
                actual: MAX_TITLE_CHARS + 1,
            }
        );
    }

    #[test]
    fn an_out_of_range_score_is_refused() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 900, "why": "x"}],
            "briefing": "b", "narration": "n"
        }))
        .unwrap();
        assert!(matches!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::ScoreOutOfRange { .. }
        ));
    }

    #[test]
    fn runaway_prose_is_bounded() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 50, "why": "x"}],
            "briefing": "b",
            "narration": "word ".repeat(2_000)
        }))
        .unwrap();
        assert_eq!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::TooLong {
                field: "narration",
                max: MAX_NARRATION_CHARS,
                actual: 9_999,
            }
        );
    }

    #[test]
    fn the_ranking_is_sorted_deterministically() {
        let mut request = request();
        request
            .permitted_titles
            .push("Another Verified Event".to_owned());
        let raw = serde_json::to_vec(&json!({
            "ranked": [
                {"title": "Into the Scrape-Verse", "score": 40, "why": "a"},
                {"title": "Another Verified Event", "score": 90, "why": "b"}
            ],
            "briefing": "b", "narration": "n"
        }))
        .unwrap();
        let analysis = parse_analysis(&raw, &request, "m", None, at()).unwrap();
        assert_eq!(analysis.ranked[0].score, 90);
        assert_eq!(analysis.ranked[0].title, "Another Verified Event");
        assert_eq!(analysis.ranked[1].score, 40);
    }

    #[test]
    fn the_request_fingerprint_is_stable_for_the_same_document() {
        assert_eq!(request().fingerprint(), request().fingerprint());
    }

    #[test]
    fn request_fingerprints_retain_the_established_prompt_protocol() {
        let request = request();
        let legacy_payload = format!("{}\n{}", request.system_prompt, request.user_prompt);

        assert_eq!(
            request.fingerprint(),
            Fingerprint::sha256_namespaced("research-analysis-request", legacy_payload)
        );
    }
}
