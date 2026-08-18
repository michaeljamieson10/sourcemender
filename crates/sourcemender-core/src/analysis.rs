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

use crate::opportunity::ResearchDocument;

/// Schema identifier written into every admitted analysis document.
pub const ANALYSIS_SCHEMA_VERSION: &str = "sourcemender.research-analysis.v1";

/// Ranked entries beyond this are noise for a briefing.
pub(crate) const MAX_RANKED_ENTRIES: usize = 25;
pub(crate) const MAX_RATIONALE_CHARS: usize = 400;
pub(crate) const MAX_BRIEFING_CHARS: usize = 2_000;
pub(crate) const MAX_NARRATION_CHARS: usize = 2_500;
/// A local model that has not answered in this long is not going to.
pub const DEFAULT_ANALYSIS_TIMEOUT_SECONDS: u64 = 600;

/// The instruction handed to the local model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AnalysisRequest {
    /// Fixed role and output constraints supplied to the model.
    pub system_prompt: String,
    /// Bounded description of the validated records to rank.
    pub user_prompt: String,
    /// Titles the model is allowed to rank. Anything else is a hallucination.
    pub permitted_titles: Vec<String>,
    /// SHA-256 identity of the validated document behind the prompt.
    pub document_fingerprint: Fingerprint,
}

impl AnalysisRequest {
    /// Build the request from a validated document.
    ///
    /// Only validated records are ever described to the model — the DGX never
    /// sees a rejected payload, a raw page, or a filesystem path.
    pub fn from_document(document: &ResearchDocument) -> Result<Self, serde_json::Error> {
        let permitted_titles = document
            .records
            .iter()
            .map(|record| record.title.clone())
            .collect::<Vec<_>>();

        let mut described = String::new();
        for (index, record) in document.records.iter().enumerate() {
            described.push_str(&format!(
                "\n{}. title: {}\n   organizer: {}\n   prize: {} ({:?}{})\n   deadline: {}\n   solo allowed: {}\n   requirements: {}\n   source: {}\n",
                index + 1,
                record.title,
                record.organizer,
                if record.hardware_prize.is_empty() {
                    "not specified"
                } else {
                    record.hardware_prize.as_str()
                },
                record.prize_type,
                record
                    .estimated_prize_value_usd
                    .map_or_else(String::new, |value| format!(", about ${value} USD")),
                record
                    .submission_deadline
                    .map_or_else(|| "unknown".to_owned(), |deadline| deadline.to_rfc3339()),
                record.solo_allowed.map_or("unknown", |allowed| if allowed {
                    "yes"
                } else {
                    "no"
                }),
                truncate(&record.requirements_summary, 240),
                record.source_url.display_origin(),
            ));
        }

        let system_prompt = "You are a research analyst for a solo developer who builds AI video \
             tooling on local hardware. Rank opportunities by how worth entering they are. \
             Weigh prize value, whether a solo entrant can win, how close the deadline is, and \
             how well the requirements match local-AI and web-data engineering. Answer with JSON \
             only. Never invent an opportunity that is not in the list."
            .to_owned();

        let user_prompt = format!(
            "Here are {count} verified opportunities:\n{described}\n\
             Return JSON with exactly this shape:\n\
             {{\"ranked\": [{{\"title\": \"<must match a title above exactly>\", \"score\": <0-100>, \
             \"why\": \"<one or two sentences>\"}}], \
             \"briefing\": \"<a short sourced paragraph a busy developer can act on>\", \
             \"narration\": \"<the same briefing written to be read aloud in about 45 seconds, \
             in complete spoken sentences, with no bullet points, no markdown, and no URLs>\"}}\n\
             Rank every opportunity. Use the titles exactly as written above.",
            count = document.records.len(),
        );

        Ok(Self {
            system_prompt,
            user_prompt,
            permitted_titles,
            document_fingerprint: document.fingerprint()?,
        })
    }

    /// Stable identity of the request, for the receipt.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::sha256_namespaced(
            "research-analysis-request",
            format!("{}\n{}", self.system_prompt, self.user_prompt),
        )
    }
}

/// One ranked opportunity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RankedOpportunity {
    /// Collected title, admitted against the request allowlist.
    pub title: String,
    /// Model-authored priority from 0 through 100.
    pub score: u32,
    /// Bounded rationale for the score.
    pub why: String,
}

/// The validated analysis, safe to hand downstream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// UTC time at which SourceMender admitted the response.
    pub analyzed_at: UtcTimestamp,
}

/// Why a model response was rejected.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AnalysisError {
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
    /// A prose field exceeded its character ceiling.
    #[error("{field} is {actual} characters; the limit is {max}")]
    TooLong {
        /// Response field that exceeded its ceiling.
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
        /// Blank response member name.
        field: &'static str,
    },
}

/// Validate a model response against the request that produced it.
///
/// This is the last Rust gate in the pipeline. It permits the model to rank and
/// to write prose, and refuses to let it introduce an opportunity that no
/// collector ever returned.
pub fn parse_analysis(
    raw: &[u8],
    request: &AnalysisRequest,
    model: &str,
    model_revision: Option<String>,
    analyzed_at: UtcTimestamp,
) -> Result<ResearchAnalysis, AnalysisError> {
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

    let mut ranked = Vec::with_capacity(ranked_value.len());
    for entry in ranked_value {
        ranked.push(parse_ranked_entry(entry, permitted_titles)?);
    }
    ranked.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    Ok(ranked)
}

/// Validate one model-authored ranking against the collected title allowlist.
fn parse_ranked_entry(
    entry: &serde_json::Value,
    permitted_titles: &[String],
) -> Result<RankedOpportunity, AnalysisError> {
    let title = entry
        .get("title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if title.is_empty() {
        return Err(AnalysisError::Blank { field: "title" });
    }
    // Cosmetic case/whitespace drift is tolerated; a title the collector never
    // returned is always a hallucination.
    if !permitted_titles
        .iter()
        .any(|permitted| normalize_title(permitted) == normalize_title(&title))
    {
        return Err(AnalysisError::HallucinatedTitle { title });
    }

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
    let why = bounded_prose(entry.get("why"), "why", MAX_RATIONALE_CHARS)?;

    Ok(RankedOpportunity {
        title,
        score: u32::try_from(score).unwrap_or(0),
        why,
    })
}

fn bounded_prose(
    value: Option<&serde_json::Value>,
    field: &'static str,
    max: usize,
) -> Result<String, AnalysisError> {
    let text = value
        .and_then(serde_json::Value::as_str)
        .ok_or(AnalysisError::MissingField { field })?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return Err(AnalysisError::Blank { field });
    }
    let actual = text.chars().count();
    if actual > max {
        return Err(AnalysisError::TooLong { field, max, actual });
    }
    Ok(text)
}

fn normalize_title(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn truncate(value: &str, max: usize) -> String {
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= max {
        return normalized;
    }
    normalized.chars().take(max).collect()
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
    fn a_non_json_response_is_refused() {
        let error =
            parse_analysis(b"Sure! Here is my analysis:", &request(), "m", None, at()).unwrap_err();
        assert!(matches!(error, AnalysisError::NotJson(_)));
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
        assert!(matches!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            AnalysisError::TooLong {
                field: "narration",
                ..
            }
        ));
    }

    #[test]
    fn the_ranking_is_sorted_deterministically() {
        let raw = serde_json::to_vec(&json!({
            "ranked": [
                {"title": "Into the Scrape-Verse", "score": 40, "why": "a"},
                {"title": "Into the Scrape-Verse", "score": 90, "why": "b"}
            ],
            "briefing": "b", "narration": "n"
        }))
        .unwrap();
        let analysis = parse_analysis(&raw, &request(), "m", None, at()).unwrap();
        assert_eq!(analysis.ranked[0].score, 90);
        assert_eq!(analysis.ranked[1].score, 40);
    }

    #[test]
    fn the_request_fingerprint_is_stable_for_the_same_document() {
        assert_eq!(request().fingerprint(), request().fingerprint());
    }
}
