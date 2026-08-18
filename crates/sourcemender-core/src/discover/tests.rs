use super::response::bounded_text;
use super::response::{
    RELEVANCE_ALIASES, RESULT_ARRAY_ALIASES, SNIPPET_ALIASES, TITLE_ALIASES, URL_ALIASES,
};
use super::*;
use crate::brightdata::AdapterError;
use crate::opportunity::MAX_TITLE_CHARS;
use serde_json::{json, Value};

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

// --- Ranking and persisted report admission ------------------------------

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
fn admitted_discovery_reports_round_trip_without_wire_changes() {
    let report = parse(&json!([
        {
            "url": "https://example.com/a",
            "title": "Alpha",
            "snippet": "Official rules",
            "relevance": 95
        },
        {"url": "https://example.org/b", "title": "Beta", "relevance": 40}
    ]))
    .unwrap();

    let encoded = serde_json::to_vec(&report).unwrap();
    let decoded: DiscoveryReport = serde_json::from_slice(&encoded).unwrap();

    assert_eq!(decoded, report);
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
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

    for unsafe_schema in [
        "x".repeat(crate::text::MAX_SCHEMA_VERSION_CHARS + 1),
        "discovery\u{1b}[2J.v1".to_owned(),
    ] {
        let mut unsafe_report = baseline.clone();
        unsafe_report["schema_version"] = json!(unsafe_schema);
        assert!(serde_json::from_value::<DiscoveryReport>(unsafe_report).is_err());
    }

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

    let mut noncanonical_intent = baseline.clone();
    noncanonical_intent["intent"] = json!("official\npages");
    assert!(serde_json::from_value::<DiscoveryReport>(noncanonical_intent).is_err());

    let mut noncanonical_title = baseline.clone();
    noncanonical_title["sources"][0]["title"] = json!("Alpha\nrenamed");
    assert!(serde_json::from_value::<DiscoveryReport>(noncanonical_title).is_err());

    let mut noncanonical_snippet = baseline.clone();
    noncanonical_snippet["sources"][0]["snippet"] = json!("Official\nrules");
    assert!(serde_json::from_value::<DiscoveryReport>(noncanonical_snippet).is_err());

    let mut duplicate_origin = baseline.clone();
    duplicate_origin["sources"][1]["url"] = json!("https://example.com/a/other");
    assert!(serde_json::from_value::<DiscoveryReport>(duplicate_origin).is_err());

    let mut unordered = baseline;
    unordered["sources"].as_array_mut().unwrap().swap(0, 1);
    assert!(serde_json::from_value::<DiscoveryReport>(unordered).is_err());
}

// --- Candidate admission, fallback, and deduplication --------------------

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

// --- Supported remote envelope and field aliases -------------------------

#[test]
fn envelope_spellings_are_unwrapped() {
    for key in RESULT_ARRAY_ALIASES {
        let report = parse(&json!({key: [{"url": "https://example.com/x", "title": "X"}]}));
        assert!(report.is_ok(), "{key} was not unwrapped");
    }

    let report = parse(&json!({
        "results": {"status": "pending"},
        "data": [{"url": "https://example.com/x", "title": "X"}]
    }));
    assert!(report.is_ok(), "a non-list alias hid the later result list");
}

#[test]
fn alias_field_names_are_accepted() {
    for key in URL_ALIASES {
        let report = parse(&json!([{key: "https://example.com/x", "title": "X"}])).unwrap();
        assert_eq!(report.sources[0].url.as_str(), "https://example.com/x");
    }
    for key in TITLE_ALIASES {
        let report = parse(&json!([{"url": "https://example.com/x", key: "Aliased"}])).unwrap();
        assert_eq!(report.sources[0].title, "Aliased");
    }
    for key in SNIPPET_ALIASES {
        let report = parse(&json!([{"url": "https://example.com/x", key: "text"}])).unwrap();
        assert_eq!(report.sources[0].snippet.as_deref(), Some("text"));
    }
    for key in RELEVANCE_ALIASES {
        let report = parse(&json!([{"url": "https://example.com/x", key: 70}])).unwrap();
        assert_eq!(report.sources[0].relevance, Some(70));
    }
}

// --- Remote text normalization and terminal safety -----------------------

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
fn bounded_text_keeps_control_only_tokens_out_of_canonical_spacing() {
    let input = "\u{1b}\t alpha\u{2003}be\u{7}ta gamma";

    assert_eq!(bounded_text(input, 12), "alpha beta g");
    assert_eq!(bounded_text(input, usize::MAX), "alpha beta gamma");
    assert_eq!(bounded_text(input, 0), "");
}

#[test]
fn control_only_tokens_cannot_make_a_live_report_fail_replay() {
    let report = parse(&json!([{
        "url": "https://example.com/x",
        "title": "\u{1b}\tClear \u{7} result",
        "snippet": "useful \u{1b} excerpt"
    }]))
    .unwrap();
    let encoded = serde_json::to_vec(&report).unwrap();
    let replayed: DiscoveryReport = serde_json::from_slice(&encoded).unwrap();

    assert_eq!(replayed, report);
    assert_eq!(report.sources[0].title, "Clear result");
    assert_eq!(report.sources[0].snippet.as_deref(), Some("useful excerpt"));
}

// --- Response failure and resource ceilings ------------------------------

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

    let at_limit = vec![b' '; MAX_DISCOVERY_RESPONSE_BYTES];
    assert!(matches!(
        parse_discovery(&at_limit, "q", "i", at()).unwrap_err(),
        DiscoveryError::NotJson(_)
    ));
}

// --- Request context and exact-response identity -------------------------

#[test]
fn the_report_revalidates_and_normalizes_its_request_context() {
    let raw = serde_json::to_vec(&json!([{"url": "https://example.com/x", "title": "X"}])).unwrap();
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
    let raw = serde_json::to_vec(&json!([{"url": "https://example.com/x", "title": "X"}])).unwrap();
    let report = parse_discovery(&raw, "q", "i", at()).unwrap();
    assert_eq!(report.response_fingerprint, Fingerprint::sha256(&raw));
}
