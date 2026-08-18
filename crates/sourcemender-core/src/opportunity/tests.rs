use super::*;

// --- Timestamp identity ---------------------------------------------------

#[test]
fn a_local_offset_names_the_same_instant_as_its_utc_spelling() {
    assert_eq!(
        parse_timestamp("2026-08-23T19:59:59-04:00").unwrap(),
        UtcTimestamp::parse("2026-08-23T23:59:59Z").unwrap()
    );
}

// --- Public URL admission and privacy projections ------------------------

#[test]
fn urls_require_an_allowlisted_scheme_and_a_real_host() {
    assert!(SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").is_ok());
    assert!(SourceUrl::parse("http://example.com/a").is_ok());
    assert_eq!(
        SourceUrl::parse("file:///etc/passwd").unwrap_err(),
        UrlProblem::SchemeDisallowed
    );
    assert_eq!(
        SourceUrl::parse("javascript:alert(1)").unwrap_err(),
        UrlProblem::Malformed
    );
    assert_eq!(
        SourceUrl::parse("data:text/html,<h1>hi").unwrap_err(),
        UrlProblem::Malformed
    );
    assert_eq!(
        SourceUrl::parse("https://localhost/x").unwrap_err(),
        UrlProblem::Malformed
    );
    assert_eq!(
        SourceUrl::parse("not a url").unwrap_err(),
        UrlProblem::Malformed
    );
    for value in ["ht*tp://example.com", "https:///event"] {
        assert_eq!(
            SourceUrl::parse(value).unwrap_err(),
            UrlProblem::Malformed,
            "admitted {value:?}"
        );
    }
}

#[test]
fn urls_carrying_credentials_are_rejected_outright() {
    assert_eq!(
        SourceUrl::parse("https://user:sk-secret@example.com/data").unwrap_err(),
        UrlProblem::Malformed
    );
}

#[test]
fn url_ports_are_numeric_and_within_the_protocol_range() {
    for value in [
        "https://example.com:443/events",
        "http://example.com:65535/events",
    ] {
        assert!(SourceUrl::parse(value).is_ok(), "refused {value}");
    }
    for value in [
        "https://example.com:/events",
        "https://example.com:https/events",
        "https://example.com:65536/events",
        "https://example.com:443:80/events",
    ] {
        assert_eq!(
            SourceUrl::parse(value).unwrap_err(),
            UrlProblem::Malformed,
            "admitted {value}"
        );
    }
}

#[test]
fn control_whitespace_and_markup_cannot_hide_inside_a_url() {
    for value in [
        "https://example.com/a path",
        "https://example.com/a\npath",
        "https://example.com/a\\path",
        "https://example.com/<script>",
        "https://example.com/?q=\"quoted\"",
    ] {
        assert_eq!(
            SourceUrl::parse(value).unwrap_err(),
            UrlProblem::Malformed,
            "admitted {value:?}"
        );
    }
}

#[test]
fn urls_round_trip_through_json_admission() {
    let url: SourceUrl = "https://example.com:443/events?id=7".parse().unwrap();
    let encoded = serde_json::to_string(&url).unwrap();
    let decoded: SourceUrl = serde_json::from_str(&encoded).unwrap();

    assert_eq!(decoded, url);
    assert_eq!(url.to_string(), "https://example.com:443/events?id=7");
    assert!(serde_json::from_str::<SourceUrl>(r#""file:///etc/passwd""#).is_err());
}

#[test]
fn url_rejections_have_operator_facing_explanations() {
    assert_eq!(
        SourceUrl::parse("not a url").unwrap_err().to_string(),
        "expected an absolute public URL"
    );
    assert_eq!(
        SourceUrl::parse("file:///tmp/data")
            .unwrap_err()
            .to_string(),
        "URL scheme is not allowlisted"
    );
}

#[test]
fn url_scheme_admission_is_ascii_case_insensitive() {
    let url = SourceUrl::parse("HTTPS://example.com/event").unwrap();

    assert_eq!(url.as_str(), "HTTPS://example.com/event");
    assert_eq!(url.display_origin(), "example.com/event");
}

#[test]
fn overlong_urls_are_bounded() {
    let long = format!("https://example.com/{}", "a".repeat(MAX_URL_CHARS));
    assert_eq!(SourceUrl::parse(&long).unwrap_err(), UrlProblem::TooLong);

    let long_and_malformed = format!("https://example.com/a path/{}", "a".repeat(MAX_URL_CHARS));
    assert_eq!(
        SourceUrl::parse(&long_and_malformed).unwrap_err(),
        UrlProblem::TooLong
    );
}

#[test]
fn display_origin_hides_query_strings() {
    let url = SourceUrl::parse("https://example.com/hackathons/x?token=abc123").unwrap();
    assert_eq!(url.display_origin(), "example.com/hackathons");
    assert!(!url.display_origin().contains("abc123"));

    let origin_only = SourceUrl::parse("https://example.com?token=abc123").unwrap();
    assert_eq!(origin_only.display_origin(), "example.com");
}

#[test]
fn display_origin_appends_the_same_privacy_safe_projection() {
    let url = SourceUrl::parse("https://example.com/hackathons/final?id=secret#private").unwrap();
    let mut output = "source: ".to_owned();

    url.write_display_origin(&mut output).unwrap();

    assert_eq!(output, "source: example.com/hackathons");
    assert!(url.display_origin_matches("example.com/hackathons"));
    assert!(!url.display_origin_matches("example.com/final"));
    assert!(url.shares_display_origin(
        &SourceUrl::parse("https://example.com/hackathons/another").unwrap()
    ));
    assert!(!url
        .shares_display_origin(&SourceUrl::parse("https://example.com/events/another").unwrap()));
    assert_eq!(
        output.strip_prefix("source: ").unwrap(),
        url.display_origin()
    );
}

#[test]
fn persisted_origins_are_exact_privacy_safe_url_projections() {
    #[derive(Deserialize)]
    struct StoredOrigin {
        #[serde(deserialize_with = "deserialize_source_origin")]
        value: String,
    }

    let admitted: StoredOrigin =
        serde_json::from_value(serde_json::json!({"value": "example.com/events"})).unwrap();
    assert_eq!(admitted.value, "example.com/events");
    assert!(source_origin_is_canonical("example.com"));
    assert!(source_origin_is_canonical("example.com:443/events"));
    assert!(source_origin_is_canonical("sub.example.com/event%2Ffinal"));

    for value in [
        "https://example.com/events",
        "example.com/events/too-specific",
        "example.com/events?token=secret",
        "example.com/events#private",
        "example.com/",
        "example.com//events",
        "user@example.com/events",
        "example.com:not-a-port/events",
        "localhost/events",
    ] {
        assert!(
            serde_json::from_value::<StoredOrigin>(serde_json::json!({"value": value})).is_err(),
            "admitted {value:?}"
        );
    }
    assert!(!source_origin_is_canonical(&"x".repeat(MAX_URL_CHARS)));
}

// --- Calendar values and normalized vocabularies -------------------------

#[test]
fn calendar_dates_round_trip() {
    let date: CalendarDate = "2026-08-17".parse().unwrap();
    assert_eq!(date.to_iso(), "2026-08-17");
    assert_eq!(date.to_string(), "2026-08-17");
    assert_eq!(date.as_date(), date.at_utc_midnight().date());
    assert!(CalendarDate::parse("17/08/2026").is_err());
    assert!(CalendarDate::parse("2026-13-01").is_err());
    for value in ["202a-08-17", "2026-0x-17", "2026-08-xy"] {
        assert!(CalendarDate::parse(value).is_err(), "admitted {value:?}");
    }
}

#[test]
fn calendar_dates_round_trip_through_json_with_useful_errors() {
    let date = CalendarDate::parse("2026-08-17").unwrap();
    let encoded = serde_json::to_string(&date).unwrap();

    assert_eq!(encoded, r#""2026-08-17""#);
    assert_eq!(
        serde_json::from_str::<CalendarDate>(&encoded).unwrap(),
        date
    );
    assert_eq!(
        serde_json::from_str::<CalendarDate>(r#""\u0032026-08-17""#).unwrap(),
        date
    );
    assert_eq!(
        CalendarDate::parse("2026-02-30").unwrap_err().to_string(),
        "expected a valid YYYY-MM-DD calendar date"
    );
}

#[test]
fn prize_type_knows_when_hardware_must_be_named() {
    assert!(PrizeType::from_text("hardware").requires_hardware_description());
    assert!(PrizeType::from_text("Mixed").requires_hardware_description());
    assert!(!PrizeType::from_text("cash").requires_hardware_description());
    assert_eq!(PrizeType::from_text("bragging rights"), PrizeType::Other);
}

#[test]
fn prize_type_normalizes_every_supported_source_spelling() {
    let vocabularies: [(&[&str], PrizeType); 5] = [
        (&HARDWARE_PRIZE_ALIASES, PrizeType::Hardware),
        (&CASH_PRIZE_ALIASES, PrizeType::Cash),
        (&CREDIT_PRIZE_ALIASES, PrizeType::Credits),
        (&MIXED_PRIZE_ALIASES, PrizeType::Mixed),
        (&UNKNOWN_PRIZE_ALIASES, PrizeType::Unknown),
    ];
    for (aliases, expected) in vocabularies {
        for alias in aliases {
            assert_eq!(PrizeType::from_text(alias), expected, "source: {alias:?}");
        }
    }

    for (source, expected) in [
        (" DEVICE ", PrizeType::Hardware),
        ("Gpu", PrizeType::Hardware),
        ("Money", PrizeType::Cash),
        ("PRIZE_MONEY", PrizeType::Cash),
        ("Credit", PrizeType::Credits),
        ("CLOUD_CREDITS", PrizeType::Credits),
        ("Combination", PrizeType::Mixed),
        ("None", PrizeType::Unknown),
        ("bragging rights", PrizeType::Other),
    ] {
        assert_eq!(PrizeType::from_text(source), expected, "source: {source:?}");
    }
}

#[test]
fn location_type_normalizes_every_supported_source_spelling() {
    let vocabularies: [(&[&str], LocationType); 3] = [
        (&REMOTE_LOCATION_ALIASES, LocationType::Remote),
        (&IN_PERSON_LOCATION_ALIASES, LocationType::InPerson),
        (&HYBRID_LOCATION_ALIASES, LocationType::Hybrid),
    ];
    for (aliases, expected) in vocabularies {
        for alias in aliases {
            assert_eq!(
                LocationType::from_text(alias),
                expected,
                "source: {alias:?}"
            );
        }
    }

    for (source, expected) in [
        (" ONLINE ", LocationType::Remote),
        ("Virtual", LocationType::Remote),
        ("in person", LocationType::InPerson),
        ("IN-PERSON", LocationType::InPerson),
        ("on site", LocationType::InPerson),
        ("on-site", LocationType::InPerson),
        ("somewhere", LocationType::Unknown),
        ("on  site", LocationType::Unknown),
    ] {
        assert_eq!(
            LocationType::from_text(source),
            expected,
            "source: {source:?}"
        );
    }
}

// --- Opportunity and document identity -----------------------------------

#[test]
fn identity_ignores_cosmetic_drift_but_not_a_different_event() {
    let base = sample();
    let mut restyled = base.clone();
    restyled.title = "  into   the SCRAPE-VERSE ".to_owned();
    restyled.organizer = "We Make Devs".to_owned();
    restyled.hardware_prize = "DGX Spark".to_owned();
    assert_eq!(base.identity(), restyled.identity());

    let mut other = base.clone();
    other.event_url = SourceUrl::parse("https://example.com/other").unwrap();
    assert_ne!(base.identity(), other.identity());
}

#[test]
fn identity_retains_the_established_fingerprint_protocol() {
    let mut opportunity = sample();
    opportunity.title = "  ÉCLAIR\u{2003}GPU Challenge  ".to_owned();
    opportunity.event_url = SourceUrl::parse("https://example.com/Event/Final/").unwrap();
    let normalized_title = crate::text::collapse_whitespace_ascii_lowercase(&opportunity.title);
    let url = opportunity
        .event_url
        .as_str()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let reference_payload = format!("{normalized_title}\n{url}");

    assert_eq!(
        opportunity.identity(),
        Fingerprint::sha256_namespaced("research-opportunity", reference_payload)
    );
}

#[test]
fn streamed_ascii_case_folding_preserves_utf8_at_batch_boundaries() {
    let value = format!("{}🛠B", "A".repeat(255));
    let mut streamed = FingerprintWriter::new();

    update_ascii_lowercase(&mut streamed, &value);

    assert_eq!(
        streamed.finish(),
        Fingerprint::sha256(value.to_ascii_lowercase())
    );
}

#[test]
fn documents_fingerprint_deterministically() {
    let document = ResearchDocument::new(
        "opportunity.v1",
        vec![sample()],
        UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
    );
    let first = document.fingerprint().unwrap();
    assert_eq!(
        first,
        Fingerprint::sha256(document.to_canonical_json().unwrap()),
        "streaming must preserve the established canonical-byte identity"
    );
    let round_tripped: ResearchDocument =
        serde_json::from_slice(&document.to_canonical_json().unwrap()).unwrap();
    assert_eq!(round_tripped.fingerprint().unwrap(), first);
}

// --- Persisted document admission ----------------------------------------

#[test]
fn persisted_documents_bound_their_versioned_record_envelope() {
    let document = ResearchDocument::new(
        "opportunity-hardware-grade",
        vec![sample()],
        UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
    );
    let baseline = serde_json::to_value(document).unwrap();

    let mut empty = baseline.clone();
    empty["records"] = serde_json::json!([]);
    assert!(serde_json::from_value::<ResearchDocument>(empty).is_err());

    let mut future_schema = baseline.clone();
    future_schema["schema_version"] = serde_json::json!("sourcemender.research-opportunity.v2");
    assert!(serde_json::from_value::<ResearchDocument>(future_schema).is_err());

    for unsafe_schema in [
        "x".repeat(crate::text::MAX_SCHEMA_VERSION_CHARS + 1),
        "document\u{1b}[2J.v1".to_owned(),
    ] {
        let mut unsafe_document = baseline.clone();
        unsafe_document["schema_version"] = serde_json::json!(unsafe_schema);
        assert!(serde_json::from_value::<ResearchDocument>(unsafe_document).is_err());
    }

    let mut long_title = baseline.clone();
    long_title["records"][0]["title"] = serde_json::json!("x".repeat(MAX_TITLE_CHARS + 1));
    assert!(serde_json::from_value::<ResearchDocument>(long_title).is_err());

    let mut noncanonical_organizer = baseline.clone();
    noncanonical_organizer["records"][0]["organizer"] = serde_json::json!("We\nMake Devs");
    assert!(serde_json::from_value::<ResearchDocument>(noncanonical_organizer).is_err());

    let mut terminal_control_title = baseline.clone();
    terminal_control_title["records"][0]["title"] =
        serde_json::json!("Into the \u{1b}[2JScrape-Verse");
    assert!(serde_json::from_value::<ResearchDocument>(terminal_control_title).is_err());

    let mut blank_title = baseline.clone();
    blank_title["records"][0]["title"] = serde_json::json!("");
    assert!(serde_json::from_value::<ResearchDocument>(blank_title).is_err());

    let mut invalid_team = baseline.clone();
    invalid_team["records"][0]["team_maximum"] = serde_json::json!(MAX_TEAM_SIZE + 1);
    assert!(serde_json::from_value::<ResearchDocument>(invalid_team).is_err());

    let mut inverted_team = baseline.clone();
    inverted_team["records"][0]["team_minimum"] = serde_json::json!(5);
    inverted_team["records"][0]["team_maximum"] = serde_json::json!(4);
    assert!(serde_json::from_value::<ResearchDocument>(inverted_team).is_err());

    let mut invalid_prize = baseline.clone();
    invalid_prize["records"][0]["estimated_prize_value_usd"] =
        serde_json::json!(MAX_PRIZE_VALUE_USD + 1);
    assert!(serde_json::from_value::<ResearchDocument>(invalid_prize).is_err());

    let mut unnamed_hardware = baseline.clone();
    unnamed_hardware["records"][0]["hardware_prize"] = serde_json::json!("");
    assert!(serde_json::from_value::<ResearchDocument>(unnamed_hardware).is_err());

    let mut impossible_dates = baseline.clone();
    impossible_dates["records"][0]["announcement_date"] = serde_json::json!("2026-08-24");
    assert!(serde_json::from_value::<ResearchDocument>(impossible_dates).is_err());

    let mut unknown_evidence_field = baseline.clone();
    unknown_evidence_field["records"][0]["source_evidence"][0]["field"] =
        serde_json::json!("future_field");
    assert!(serde_json::from_value::<ResearchDocument>(unknown_evidence_field).is_err());

    let mut long_excerpt = baseline.clone();
    long_excerpt["records"][0]["source_evidence"][0]["source_excerpt"] =
        serde_json::json!("x".repeat(MAX_EXCERPT_CHARS + 1));
    assert!(serde_json::from_value::<ResearchDocument>(long_excerpt).is_err());

    let mut terminal_control_excerpt = baseline.clone();
    terminal_control_excerpt["records"][0]["source_evidence"][0]["source_excerpt"] =
        serde_json::json!("hardware\u{1b}[2Jproof");
    assert!(serde_json::from_value::<ResearchDocument>(terminal_control_excerpt).is_err());

    let mut excess_evidence = baseline.clone();
    let evidence = excess_evidence["records"][0]["source_evidence"][0].clone();
    excess_evidence["records"][0]["source_evidence"] = serde_json::Value::Array(
        (0..=MAX_EVIDENCE_ENTRIES)
            .map(|_| evidence.clone())
            .collect(),
    );
    assert!(serde_json::from_value::<ResearchDocument>(excess_evidence).is_err());

    let record = baseline["records"][0].clone();
    let mut duplicate = baseline.clone();
    duplicate["records"] = serde_json::json!([record, record]);
    assert!(serde_json::from_value::<ResearchDocument>(duplicate).is_err());

    let unique_record = |index: usize| {
        let mut unique = record.clone();
        unique["title"] = serde_json::json!(format!("Opportunity {index}"));
        unique["event_url"] = serde_json::json!(format!("https://example.com/events/{index}"));
        unique
    };
    let mut at_limit = baseline.clone();
    at_limit["records"] = serde_json::Value::Array(
        (0..crate::contract::MAX_CONTRACT_RECORDS)
            .map(&unique_record)
            .collect(),
    );
    assert!(serde_json::from_value::<ResearchDocument>(at_limit).is_ok());

    let mut excess = baseline;
    excess["records"] = serde_json::Value::Array(
        (0..=crate::contract::MAX_CONTRACT_RECORDS)
            .map(unique_record)
            .collect(),
    );
    assert!(serde_json::from_value::<ResearchDocument>(excess).is_err());
}

// --- Nested evidence wire vocabulary -------------------------------------

#[test]
fn source_evidence_serialization_matches_its_closed_member_vocabulary() {
    let evidence = serde_json::to_value(&sample().source_evidence[0]).unwrap();
    let object = evidence.as_object().unwrap();

    assert_eq!(object.len(), SOURCE_EVIDENCE_KEYS.len());
    for key in SOURCE_EVIDENCE_KEYS {
        assert!(
            object.contains_key(key),
            "serialized citation omitted `{key}`"
        );
    }
}

// --- Timestamp wire compatibility ----------------------------------------

#[test]
fn timestamps_accept_both_utc_spellings() {
    assert!(parse_timestamp("2026-08-23T23:59:59Z").is_some());
    assert!(parse_timestamp("2026-08-23T23:59:59+00:00").is_some());
    assert!(parse_timestamp("not-a-time").is_none());
}

pub(super) fn sample() -> ResearchOpportunity {
    ResearchOpportunity {
        title: "Into the Scrape-Verse".to_owned(),
        organizer: "WeMakeDevs".to_owned(),
        event_url: SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap(),
        source_url: SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap(),
        announcement_date: CalendarDate::parse("2026-08-01").ok(),
        submission_deadline: parse_timestamp("2026-08-23T23:59:59Z"),
        location_type: LocationType::Remote,
        location_name: String::new(),
        solo_allowed: Some(true),
        team_minimum: Some(1),
        team_maximum: Some(4),
        prize_type: PrizeType::Hardware,
        hardware_prize: "NVIDIA DGX Spark".to_owned(),
        estimated_prize_value_usd: Some(5_000),
        requirements_summary: "Build a self-healing web-data application.".to_owned(),
        eligibility_summary: "Open to developers worldwide.".to_owned(),
        source_evidence: vec![SourceEvidence {
            field: "hardware_prize".to_owned(),
            source_url: SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse")
                .unwrap(),
            source_excerpt: "NVIDIA DGX Spark".to_owned(),
        }],
        extracted_at: UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
    }
}
