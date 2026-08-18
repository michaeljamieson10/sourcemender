use super::*;
use crate::contract::ExtractionContract;
use crate::opportunity::{ResearchDocument, MAX_TITLE_CHARS};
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

// Request construction from already admitted records.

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
fn model_prompt_and_persisted_rows_share_one_response_vocabulary() {
    let request = request();
    for key in RESPONSE_KEYS.into_iter().chain(RANKED_ENTRY_KEYS) {
        assert!(
            request.user_prompt.contains(&format!("\"{key}\"")),
            "model instructions omitted `{key}`"
        );
    }

    let raw = serde_json::to_vec(&json!({
        "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "real"}],
        "briefing": "b",
        "narration": "n"
    }))
    .unwrap();
    let analysis = parse_analysis(&raw, &request, "m", None, at()).unwrap();
    let row = serde_json::to_value(&analysis.ranked[0]).unwrap();
    let object = row.as_object().unwrap();

    assert_eq!(object.len(), RANKED_ENTRY_KEYS.len());
    for key in RANKED_ENTRY_KEYS {
        assert!(
            object.contains_key(key),
            "persisted ranking omitted `{key}`"
        );
    }
}

// Live response admission and model provenance.

#[test]
fn a_well_formed_response_is_accepted() {
    let raw = serde_json::to_vec(&json!({
            "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "Solo eligible, high value hardware prize, closes soon."}],
            "briefing": "One opportunity stands out this week.",
            "narration": "One opportunity stands out this week, and the deadline is close.",
            // A live service may add envelope metadata. It is ignored before
            // persistence; the admitted ResearchAnalysis shape stays closed.
            "provider_latency_ms": 42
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
    assert_eq!(
        parse_analysis(&raw, &request(), "model\nforged", None, at()).unwrap_err(),
        AnalysisError::NonCanonical { field: "model" }
    );
    assert_eq!(
        parse_analysis(
            &raw,
            &request(),
            "model",
            Some("revision\u{1b}[31m".to_owned()),
            at()
        )
        .unwrap_err(),
        AnalysisError::NonCanonical {
            field: "model_revision"
        }
    );
}

// Persisted analysis replay.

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

    for unsafe_schema in [
        "x".repeat(crate::text::MAX_SCHEMA_VERSION_CHARS + 1),
        "analysis\u{1b}[2J.v1".to_owned(),
    ] {
        let mut unsafe_analysis = serde_json::to_value(&analysis).unwrap();
        unsafe_analysis["schema_version"] = json!(unsafe_schema);
        assert!(serde_json::from_value::<ResearchAnalysis>(unsafe_analysis).is_err());
    }

    let mut nested = serde_json::to_value(&analysis).unwrap();
    nested["ranked"][0]["unverified_extra"] = json!(true);
    assert!(serde_json::from_value::<ResearchAnalysis>(nested).is_err());
}

#[test]
fn admitted_analysis_round_trips_through_its_persisted_shape() {
    let raw = serde_json::to_vec(&json!({
        "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "real"}],
        "briefing": "Use the validated evidence.",
        "narration": "One admitted opportunity remains."
    }))
    .unwrap();
    let analysis = parse_analysis(
        &raw,
        &request(),
        "open-model/briefing",
        Some("sha-abcdef".to_owned()),
        at(),
    )
    .unwrap();

    let encoded = serde_json::to_vec(&analysis).unwrap();
    let decoded: ResearchAnalysis = serde_json::from_slice(&encoded).unwrap();

    assert_eq!(decoded, analysis);
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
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
fn persisted_analysis_rejects_noncanonical_authored_text() {
    let raw = serde_json::to_vec(&json!({
        "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "real"}],
        "briefing": "b",
        "narration": "n"
    }))
    .unwrap();
    let analysis = parse_analysis(&raw, &request(), "m", None, at()).unwrap();
    let baseline = serde_json::to_value(&analysis).unwrap();
    let assert_rejected = |candidate, expected: &str| {
        let error = serde_json::from_value::<ResearchAnalysis>(candidate).unwrap_err();
        assert!(
            error.to_string().contains(expected),
            "expected {expected:?}, got {error}"
        );
    };

    let mut padded_title = baseline.clone();
    padded_title["ranked"][0]["title"] = json!(" Into the Scrape-Verse");
    assert_rejected(padded_title, "ranked title is not canonical");

    let mut spaced_title = baseline.clone();
    spaced_title["ranked"][0]["title"] = json!("Into  the Scrape-Verse");
    assert_rejected(spaced_title, "ranked title is not canonical");

    let mut multiline_title = baseline.clone();
    multiline_title["ranked"][0]["title"] = json!("Into the\nScrape-Verse");
    assert_rejected(multiline_title, "ranked title is not canonical");

    let mut blank_rationale = baseline.clone();
    blank_rationale["ranked"][0]["why"] = json!("  ");
    assert_rejected(blank_rationale, "why must not be blank");

    let mut multiline_rationale = baseline.clone();
    multiline_rationale["ranked"][0]["why"] = json!("first\nsecond");
    assert_rejected(multiline_rationale, "persisted why is not canonical");

    let mut controlled_briefing = baseline.clone();
    controlled_briefing["briefing"] = json!("clear\u{1b}[2J");
    assert_rejected(controlled_briefing, "persisted briefing is not canonical");

    let mut blank_briefing = baseline.clone();
    blank_briefing["briefing"] = json!("");
    assert_rejected(blank_briefing, "briefing must not be blank");

    let mut oversized_narration = baseline.clone();
    oversized_narration["narration"] = json!("n".repeat(MAX_NARRATION_CHARS + 1));
    assert_rejected(oversized_narration, "narration is 2501 characters");

    let mut multiline_revision = baseline;
    multiline_revision["model_revision"] = json!("revision\nforged");
    assert_rejected(
        multiline_revision,
        "model_revision must be one canonical printable line",
    );
}

#[test]
fn persisted_analysis_rejects_empty_and_misordered_rankings() {
    let raw = serde_json::to_vec(&json!({
        "ranked": [{"title": "Into the Scrape-Verse", "score": 95, "why": "real"}],
        "briefing": "b",
        "narration": "n"
    }))
    .unwrap();
    let analysis = parse_analysis(&raw, &request(), "m", None, at()).unwrap();
    let baseline = serde_json::to_value(&analysis).unwrap();

    let mut empty = baseline.clone();
    empty["ranked"] = json!([]);
    assert!(serde_json::from_value::<ResearchAnalysis>(empty).is_err());

    let mut wrong_title_order = baseline;
    wrong_title_order["ranked"] = json!([
        {"title": "Zulu", "score": 50, "why": "later"},
        {"title": "Alpha", "score": 50, "why": "earlier"}
    ]);
    let error = serde_json::from_value::<ResearchAnalysis>(wrong_title_order).unwrap_err();
    assert!(error
        .to_string()
        .contains("analysis ranking is not in canonical score/title order"));
}

// Title allowlisting and per-record cardinality.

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
    let analysis = parse_analysis(&raw, &request(), "m", None, at()).unwrap();
    assert_eq!(analysis.ranked[0].title, "into the SCRAPE-VERSE");

    let encoded = serde_json::to_vec(&analysis).unwrap();
    let replayed: ResearchAnalysis = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(replayed, analysis);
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

// Outer response shape and typed members.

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
fn wrong_model_json_types_name_their_actual_boundary() {
    let cases = [
        (
            json!([]),
            AnalysisError::WrongType {
                field: "root",
                expected: "an object",
            },
        ),
        (
            json!({"ranked": {}, "briefing": "b", "narration": "n"}),
            AnalysisError::WrongType {
                field: "ranked",
                expected: "an array",
            },
        ),
        (
            json!({"ranked": ["not an entry"], "briefing": "b", "narration": "n"}),
            AnalysisError::WrongType {
                field: "each ranked entry",
                expected: "an object",
            },
        ),
        (
            json!({
                "ranked": [{"title": 7, "score": 50, "why": "x"}],
                "briefing": "b",
                "narration": "n"
            }),
            AnalysisError::WrongType {
                field: "title",
                expected: "a string",
            },
        ),
        (
            json!({
                "ranked": [{"title": "Into the Scrape-Verse", "score": -1, "why": "x"}],
                "briefing": "b",
                "narration": "n"
            }),
            AnalysisError::WrongType {
                field: "score",
                expected: "a non-negative integer",
            },
        ),
        (
            json!({
                "ranked": [{"title": "Into the Scrape-Verse", "score": 50, "why": "x"}],
                "briefing": ["not prose"],
                "narration": "n"
            }),
            AnalysisError::WrongType {
                field: "briefing",
                expected: "a string",
            },
        ),
    ];

    for (response, expected) in cases {
        let raw = serde_json::to_vec(&response).unwrap();
        assert_eq!(
            parse_analysis(&raw, &request(), "m", None, at()).unwrap_err(),
            expected
        );
    }
}

// Ranking, authored-text, and score bounds.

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
fn model_authored_prose_normalizes_layout_but_refuses_terminal_controls() {
    let formatted = serde_json::to_vec(&json!({
        "ranked": [{
            "title": "Into the Scrape-Verse",
            "score": 50,
            "why": "clear\nreason"
        }],
        "briefing": "short\tbriefing",
        "narration": "spoken words"
    }))
    .unwrap();
    let analysis = parse_analysis(&formatted, &request(), "m", None, at()).unwrap();
    assert_eq!(analysis.ranked[0].why, "clear reason");
    assert_eq!(analysis.briefing, "short briefing");

    let unsafe_response = serde_json::to_vec(&json!({
        "ranked": [{
            "title": "Into the Scrape-Verse",
            "score": 50,
            "why": "clear\u{1b}[2J"
        }],
        "briefing": "short briefing",
        "narration": "spoken words"
    }))
    .unwrap();
    assert_eq!(
        parse_analysis(&unsafe_response, &request(), "m", None, at()).unwrap_err(),
        AnalysisError::NonCanonical { field: "why" }
    );
}

#[test]
fn model_authored_titles_normalize_layout_but_refuse_terminal_controls() {
    let formatted = serde_json::to_vec(&json!({
        "ranked": [{
            "title": "Into\tthe\nScrape-Verse",
            "score": 50,
            "why": "clear reason"
        }],
        "briefing": "short briefing",
        "narration": "spoken words"
    }))
    .unwrap();
    let analysis = parse_analysis(&formatted, &request(), "m", None, at()).unwrap();
    assert_eq!(analysis.ranked[0].title, "Into the Scrape-Verse");

    let unsafe_response = serde_json::to_vec(&json!({
        "ranked": [{
            "title": "Into the\u{1b}[2J Scrape-Verse",
            "score": 50,
            "why": "clear reason"
        }],
        "briefing": "short briefing",
        "narration": "spoken words"
    }))
    .unwrap();
    assert_eq!(
        parse_analysis(&unsafe_response, &request(), "m", None, at()).unwrap_err(),
        AnalysisError::NonCanonical { field: "title" }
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

// Canonical ordering and stable request identity.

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
    let reference_payload = format!("{}\n{}", request.system_prompt, request.user_prompt);

    assert_eq!(
        request.fingerprint().to_string(),
        "7f1bd0c80d305b9ceddd19bcaaed1302f8f9b97811b366eea254e511a71aff8c",
        "the checked-in prompt protocol changed"
    );
    assert_eq!(
        request.fingerprint(),
        Fingerprint::sha256_namespaced("research-analysis-request", reference_payload)
    );
}
