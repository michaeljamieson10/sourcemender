//! Deterministic validation rules, exercised without a network or a process.
//!
//! Each test names the failure mode it protects. The point of the suite is that
//! "the extraction broke" is a reproducible verdict with a stable code, not an
//! opinion — that is what the self-healing story is built on.

use serde_json::{json, Value};
use sourcemender_core::{
    validate_document_bytes, validate_payload, ExtractionContract, FieldName, IssueCode,
    ValidationStatus,
};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

fn now() -> UtcTimestamp {
    UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()
}

/// A record that satisfies the strictest shipped contract.
fn complete_record() -> Value {
    json!({
        "title": "Into the Scrape-Verse",
        "organizer": "WeMakeDevs",
        "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
        "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
        "announcement_date": "2026-08-01",
        "submission_deadline": "2026-08-23T23:59:59Z",
        "location_type": "remote",
        "location_name": "",
        "solo_allowed": true,
        "team_minimum": 1,
        "team_maximum": 4,
        "prize_type": "hardware",
        "hardware_prize": "NVIDIA DGX Spark",
        "estimated_prize_value_usd": 5000,
        "requirements_summary": "Build a self-healing web-data application.",
        "eligibility_summary": "Open to developers worldwide.",
        "source_evidence": [{
            "field": "hardware_prize",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_excerpt": "NVIDIA DGX Spark personal AI supercomputer"
        }],
        "extracted_at": "2026-08-17T11:59:00Z"
    })
}

fn record_without(keys: &[&str]) -> Value {
    let mut record = complete_record();
    let object = record.as_object_mut().unwrap();
    for key in keys {
        object.remove(*key);
    }
    record
}

fn payload(records: &[Value]) -> Vec<u8> {
    serde_json::to_vec(&Value::Array(records.to_vec())).unwrap()
}

fn strict() -> ExtractionContract {
    ExtractionContract::hardware_grade()
}

fn requiring_only(field: FieldName) -> ExtractionContract {
    ExtractionContract {
        contract_id: format!("only-{}", field.as_str()),
        label: "single-field probe".to_owned(),
        required_fields: vec![field],
        min_records: 1,
        max_records: 500,
        max_extraction_age_seconds: None,
        allow_unknown_fields: true,
    }
}

fn codes(raw: &[u8], contract: &ExtractionContract) -> Vec<IssueCode> {
    validate_payload(raw, contract, now()).report.codes()
}

fn assert_rejected_with(raw: &[u8], contract: &ExtractionContract, expected: IssueCode) {
    let outcome = validate_payload(raw, contract, now());
    assert_eq!(
        outcome.report.status,
        ValidationStatus::Failed,
        "expected rejection, got {:?}",
        outcome.report.headline()
    );
    assert!(
        outcome.report.codes().contains(&expected),
        "expected {expected}, got {:?}",
        outcome.report.codes()
    );
    assert!(
        outcome.document.is_none(),
        "a failed validation must never yield a document"
    );
}

// --- the happy path -------------------------------------------------------

#[test]
fn a_complete_record_satisfies_the_strictest_contract() {
    let outcome = validate_payload(&payload(&[complete_record()]), &strict(), now());
    assert_eq!(outcome.report.status, ValidationStatus::Passed);
    assert!(outcome.report.issues.is_empty());
    let document = outcome
        .document
        .expect("passing validation yields a document");
    assert_eq!(document.schema_version, sourcemender_core::SCHEMA_VERSION);
    assert_eq!(document.records.len(), 1);
    assert_eq!(document.records[0].hardware_prize, "NVIDIA DGX Spark");
}

#[test]
fn a_single_record_object_is_accepted_without_an_array_wrapper() {
    let raw = serde_json::to_vec(&complete_record()).unwrap();
    assert_eq!(
        validate_payload(&raw, &strict(), now()).report.status,
        ValidationStatus::Passed
    );
}

#[test]
fn a_collector_envelope_is_unwrapped() {
    for key in [
        "data",
        "results",
        "records",
        "items",
        "rows",
        "events",
        "hackathons",
        "opportunities",
    ] {
        let raw = serde_json::to_vec(&json!({ key: [complete_record()] })).unwrap();
        assert_eq!(
            validate_payload(&raw, &strict(), now()).report.status,
            ValidationStatus::Passed,
            "envelope key {key} was not unwrapped"
        );
    }
}

#[test]
fn a_per_input_collector_envelope_is_unwrapped() {
    let payload = serde_json::to_vec(&json!([{
        "hackathons": [{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs with Bright Data",
            "event_url": "https://forms.gle/sDXYyuaDTPwhWtca7",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T12:00:00Z"
        }],
        "input": {
            "url": "https://www.wemakedevs.org/hackathons/scrape-verse"
        }
    }]))
    .unwrap();

    let outcome = validate_payload(
        &payload,
        &ExtractionContract::baseline(),
        UtcTimestamp::parse("2026-08-17T12:01:00Z").unwrap(),
    );

    assert_eq!(outcome.report.status, ValidationStatus::Passed);
    assert_eq!(outcome.report.record_count, 1);
    let document = outcome.document.expect("the nested record is accepted");
    assert_eq!(document.records[0].title.as_str(), "Into the Scrape-Verse");
}

// --- transport-level failures --------------------------------------------

#[test]
fn an_empty_payload_is_rejected() {
    assert_rejected_with(b"", &strict(), IssueCode::ResearchEmptyResult);
    assert_rejected_with(b"   \n  ", &strict(), IssueCode::ResearchEmptyResult);
    assert_rejected_with(b"[]", &strict(), IssueCode::ResearchEmptyResult);
    assert_rejected_with(b"{}", &strict(), IssueCode::ResearchEmptyResult);
}

#[test]
fn a_non_json_payload_is_rejected() {
    assert_rejected_with(b"{not json", &strict(), IssueCode::ResearchNotJson);
}

#[test]
fn invalid_utf8_is_rejected_rather_than_lossily_decoded() {
    assert_rejected_with(&[0xff, 0xfe, 0x00], &strict(), IssueCode::ResearchNotJson);
}

#[test]
fn an_html_page_is_recognised_as_not_being_data() {
    let html = b"<!DOCTYPE html><html><head><title>Hackathons</title></head><body><h1>Hi</h1></body></html>";
    assert_rejected_with(html, &strict(), IssueCode::ResearchHtmlResponse);
}

#[test]
fn a_bot_check_page_is_distinguished_from_ordinary_html() {
    let captcha = b"<!DOCTYPE html><html><body><h1>Verify you are human</h1><div class=\"captcha\"></div></body></html>";
    assert_rejected_with(captcha, &strict(), IssueCode::ResearchBlockedPage);

    let denied =
        b"<!DOCTYPE html><html><body><h1>403 Forbidden</h1><p>Access denied</p></body></html>";
    assert_rejected_with(denied, &strict(), IssueCode::ResearchBlockedPage);
}

#[test]
fn scalar_payload_kinds_have_stable_diagnostics() {
    for (raw, kind) in [
        (b"null".as_slice(), "null"),
        (b"true".as_slice(), "a boolean"),
        (b"42".as_slice(), "a number"),
        (b"\"a string\"".as_slice(), "a string"),
    ] {
        let outcome = validate_payload(raw, &strict(), now());
        assert_eq!(outcome.report.status, ValidationStatus::Failed);
        assert_eq!(outcome.report.issues.len(), 1);
        assert_eq!(
            outcome.report.issues[0].code,
            IssueCode::ResearchUnexpectedShape
        );
        assert_eq!(
            outcome.report.issues[0].detail,
            format!("expected records, found {kind}")
        );
    }

    assert_rejected_with(
        br#"{"unrelated":"object"}"#,
        &strict(),
        IssueCode::ResearchUnexpectedShape,
    );
}

#[test]
fn the_payload_byte_ceiling_is_inclusive() {
    let huge = vec![b' '; sourcemender_core::MAX_PAYLOAD_BYTES + 1];
    assert_rejected_with(&huge, &strict(), IssueCode::ResearchUnexpectedShape);

    let at_limit = vec![b' '; sourcemender_core::MAX_PAYLOAD_BYTES];
    assert_rejected_with(&at_limit, &strict(), IssueCode::ResearchEmptyResult);
}

// --- privacy ---------------------------------------------------------------

#[test]
fn a_credential_shaped_token_in_the_payload_is_refused() {
    let mut record = complete_record();
    let credential_shape = format!("{}{}", "sk-live", "X".repeat(20));
    record["requirements_summary"] = json!(format!("Use {credential_shape} to authenticate."));
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchSecretLeak,
    );
}

#[test]
fn a_bearer_token_in_the_payload_is_refused() {
    let mut record = complete_record();
    record["requirements_summary"] =
        json!("Call the endpoint with Bearer abcdef1234567890 to authenticate.");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchSecretLeak,
    );

    let mut ordinary_prose = complete_record();
    ordinary_prose["requirements_summary"] = json!("The bearer of good news may enter.");
    assert_eq!(
        validate_payload(&payload(&[ordinary_prose]), &strict(), now())
            .report
            .status,
        ValidationStatus::Passed
    );
}

#[test]
fn a_credential_shaped_slug_inside_a_url_is_not_a_credential() {
    // `sk-group-and-nvidia` is a news slug, not a key. The shared core exemption
    // must keep a legitimate source URL from failing an otherwise good record.
    let mut record = complete_record();
    let news_url = format!(
        "https://example.com/news/{}{}",
        "sk-", "group-and-nvidia-partnership"
    );
    record["source_url"] = json!(news_url);
    record["source_evidence"][0]["source_url"] = json!(news_url);
    let outcome = validate_payload(&payload(&[record]), &strict(), now());
    assert_eq!(
        outcome.report.status,
        ValidationStatus::Passed,
        "unexpected issues: {:?}",
        outcome.report.issues
    );
}

#[test]
fn a_credential_shaped_url_query_is_still_refused() {
    let mut record = complete_record();
    record["source_url"] = json!(format!(
        "https://example.com/news?token={}{}",
        "sk-live",
        "A".repeat(20)
    ));
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchSecretLeak,
    );
}

#[test]
fn a_private_absolute_path_in_the_payload_is_refused() {
    let mut record = complete_record();
    record["eligibility_summary"] = json!("See /home/operator/secrets/rules.txt");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchPrivatePath,
    );
}

#[test]
fn json_escapes_cannot_hide_credentials_or_private_paths() {
    let mut secret_record = complete_record();
    secret_record["requirements_summary"] =
        json!(format!("Use sk-live{} to authenticate.", "X".repeat(20)));
    let secret_raw = String::from_utf8(payload(&[secret_record]))
        .unwrap()
        .replace("sk-live", "\\u0073k-live");
    assert_rejected_with(
        secret_raw.as_bytes(),
        &strict(),
        IssueCode::ResearchSecretLeak,
    );

    let mut path_record = complete_record();
    path_record["eligibility_summary"] = json!("See /home/operator/private/rules.txt");
    let path_raw = String::from_utf8(payload(&[path_record]))
        .unwrap()
        .replace("/home", "\\u002fhome");
    assert_rejected_with(
        path_raw.as_bytes(),
        &strict(),
        IssueCode::ResearchPrivatePath,
    );
}

#[test]
fn malformed_json_is_still_scanned_before_its_parse_failure() {
    let raw = format!(r#"{{"title":"sk-live{}"#, "X".repeat(20));

    assert_eq!(
        codes(raw.as_bytes(), &strict()),
        [IssueCode::ResearchSecretLeak, IssueCode::ResearchNotJson]
    );
}

#[test]
fn decoded_secret_detection_keeps_precedence_over_an_escaped_private_path() {
    let mut record = complete_record();
    record["eligibility_summary"] = json!(format!(
        "Use sk-live{} from /home/operator/private/rules.txt",
        "X".repeat(20)
    ));
    let raw = String::from_utf8(payload(&[record]))
        .unwrap()
        .replace("sk-live", "\\u0073k-live")
        .replace("/home", "\\u002fhome");

    assert_eq!(
        codes(raw.as_bytes(), &strict()),
        [IssueCode::ResearchSecretLeak]
    );
}

#[test]
fn credential_detection_keeps_precedence_over_private_path_detection() {
    let mut record = complete_record();
    record["eligibility_summary"] = json!(format!(
        "Use {}{} from /home/operator/secrets/rules.txt",
        "sk-live",
        "X".repeat(20)
    ));

    assert_eq!(
        codes(&payload(&[record]), &strict()),
        [IssueCode::ResearchSecretLeak]
    );
}

#[test]
fn rejected_reports_do_not_echo_private_diagnostic_inputs() {
    let credential = format!("sk-live{}", "X".repeat(20));
    let mut record = complete_record();
    record
        .as_object_mut()
        .unwrap()
        .insert(credential.clone(), json!(true));
    let mut contract = strict();
    contract.allow_unknown_fields = false;

    let report = validate_payload(&payload(&[record]), &contract, now()).report;
    let encoded = serde_json::to_string(&report).unwrap();
    assert!(!encoded.contains(&credential));

    let mut document = serde_json::to_value(
        validate_payload(&payload(&[complete_record()]), &strict(), now())
            .document
            .unwrap(),
    )
    .unwrap();
    let private_path = "/home/operator/private/schema.json";
    document["schema_version"] = json!(private_path);

    let report =
        validate_document_bytes(&serde_json::to_vec(&document).unwrap(), &strict(), now()).report;
    let encoded = serde_json::to_string(&report).unwrap();
    assert!(!encoded.contains(private_path));
}

// --- required fields -------------------------------------------------------

#[test]
fn a_missing_required_field_names_itself() {
    let outcome = validate_payload(
        &payload(&[record_without(&["hardware_prize"])]),
        &strict(),
        now(),
    );
    assert_eq!(outcome.report.status, ValidationStatus::Failed);
    let issue = outcome
        .report
        .issues
        .iter()
        .find(|issue| issue.code == IssueCode::ResearchFieldMissing)
        .expect("a missing field must be reported");
    assert_eq!(issue.field.as_deref(), Some("hardware_prize"));
    assert_eq!(issue.record_index, Some(0));
    // The demo has to be readable without logs.
    assert!(issue.describe().contains("hardware_prize"));
}

#[test]
fn a_blank_required_field_is_distinguished_from_a_missing_one() {
    let mut record = complete_record();
    record["title"] = json!("   ");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchFieldEmpty,
    );
}

#[test]
fn required_optional_text_fields_reject_blank_values() {
    for field in [
        FieldName::LocationName,
        FieldName::RequirementsSummary,
        FieldName::EligibilitySummary,
    ] {
        let mut record = complete_record();
        record[field.as_str()] = json!("   ");

        let report = validate_payload(&payload(&[record]), &requiring_only(field), now()).report;
        assert!(
            report.issues.iter().any(|issue| {
                issue.code == IssueCode::ResearchFieldEmpty
                    && issue.field.as_deref() == Some(field.as_str())
            }),
            "a contract requiring `{field}` accepted a blank value"
        );
    }
}

#[test]
fn a_required_location_type_must_use_the_supported_vocabulary() {
    for (value, expected) in [
        ("   ", IssueCode::ResearchFieldEmpty),
        ("telepathic", IssueCode::ResearchFieldType),
    ] {
        let mut record = complete_record();
        record[FieldName::LocationType.as_str()] = json!(value);

        let report = validate_payload(
            &payload(&[record]),
            &requiring_only(FieldName::LocationType),
            now(),
        )
        .report;
        assert!(
            report.issues.iter().any(|issue| {
                issue.code == expected
                    && issue.field.as_deref() == Some(FieldName::LocationType.as_str())
            }),
            "a required location_type accepted `{value}`"
        );
    }
}

#[test]
fn record_issue_order_follows_the_documented_validation_stages() {
    let mut record = complete_record();
    record["title"] = json!(42);
    record["announcement_date"] = json!("not-a-date");
    record["location_name"] = json!(false);
    record["hardware_prize"] = json!("   ");
    record["team_minimum"] = json!(0);
    record["solo_allowed"] = json!("yes");
    record["requirements_summary"] = json!(true);

    let outcome = validate_payload(&payload(&[record]), &strict(), now());
    let codes: Vec<IssueCode> = outcome
        .report
        .issues
        .iter()
        .map(|issue| issue.code)
        .collect();

    assert_eq!(
        codes,
        [
            IssueCode::ResearchFieldType,
            IssueCode::ResearchDateMalformed,
            IssueCode::ResearchFieldType,
            IssueCode::ResearchFieldEmpty,
            IssueCode::ResearchHardwarePrizeUndescribed,
            IssueCode::ResearchTeamSizeInvalid,
            IssueCode::ResearchFieldType,
            IssueCode::ResearchFieldType,
        ]
    );
}

#[test]
fn a_required_field_of_the_wrong_type_is_rejected() {
    let mut record = complete_record();
    record["title"] = json!(12345);
    assert_rejected_with(&payload(&[record]), &strict(), IssueCode::ResearchFieldType);
}

#[test]
fn every_typed_reader_rejects_the_wrong_json_kind() {
    let mut record = complete_record();
    record["event_url"] = json!(false);
    record["announcement_date"] = json!([]);
    record["submission_deadline"] = json!(42);
    record["team_minimum"] = json!("one");
    record["prize_type"] = json!({"kind": "hardware"});
    record["estimated_prize_value_usd"] = json!("5000");
    record["requirements_summary"] = json!({"text": "not a string"});

    let report = validate_payload(&payload(&[record]), &strict(), now()).report;
    for (field, code) in [
        (FieldName::EventUrl, IssueCode::ResearchFieldType),
        (FieldName::AnnouncementDate, IssueCode::ResearchFieldType),
        (FieldName::SubmissionDeadline, IssueCode::ResearchFieldType),
        (FieldName::TeamMinimum, IssueCode::ResearchFieldType),
        (
            FieldName::EstimatedPrizeValueUsd,
            IssueCode::ResearchPrizeValueInvalid,
        ),
        (FieldName::PrizeType, IssueCode::ResearchFieldType),
        (FieldName::RequirementsSummary, IssueCode::ResearchFieldType),
    ] {
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == code && issue.field.as_deref() == Some(field.as_str())),
            "missing {code} for {field}"
        );
    }
}

#[test]
fn a_required_prize_type_names_why_its_value_is_unusable() {
    for (value, expected) in [
        (json!("   "), IssueCode::ResearchFieldEmpty),
        (json!("unknown"), IssueCode::ResearchFieldMissing),
        (json!("bragging rights"), IssueCode::ResearchFieldType),
        (json!(false), IssueCode::ResearchFieldType),
    ] {
        let mut record = complete_record();
        record[FieldName::PrizeType.as_str()] = value;

        let report = validate_payload(&payload(&[record]), &strict(), now()).report;
        assert!(
            report.issues.iter().any(|issue| {
                issue.code == expected
                    && issue.field.as_deref() == Some(FieldName::PrizeType.as_str())
            }),
            "unusable prize_type was not reported as {expected}"
        );
    }

    let mut optional_wrong_type = complete_record();
    optional_wrong_type[FieldName::PrizeType.as_str()] = json!(false);
    let baseline_report = validate_payload(
        &payload(&[optional_wrong_type]),
        &ExtractionContract::baseline(),
        now(),
    )
    .report;
    assert!(baseline_report.issues.iter().any(|issue| {
        issue.code == IssueCode::ResearchFieldType
            && issue.field.as_deref() == Some(FieldName::PrizeType.as_str())
    }));
}

#[test]
fn an_overlong_field_is_bounded() {
    let mut record = complete_record();
    record["title"] = json!(format!("  {}\n{}  ", "x".repeat(2_500), "y".repeat(2_500)));

    let report = validate_payload(&payload(&[record]), &strict(), now()).report;
    let issue = report
        .issues
        .iter()
        .find(|issue| issue.code == IssueCode::ResearchFieldTooLong)
        .expect("the oversized title must be rejected");

    assert_eq!(issue.field.as_deref(), Some(FieldName::Title.as_str()));
    assert_eq!(
        issue.detail, "5001 characters exceeds the 200 limit",
        "the bounded normalizer must retain the established exact diagnostic"
    );
}

#[test]
fn an_overlong_optional_field_is_still_rejected() {
    let mut record = complete_record();
    record["location_name"] = json!("x".repeat(5_000));

    let report = validate_payload(&payload(&[record]), &strict(), now()).report;
    assert!(report.issues.iter().any(|issue| {
        issue.code == IssueCode::ResearchFieldTooLong
            && issue.field.as_deref() == Some(FieldName::LocationName.as_str())
    }));
}

// --- URLs ------------------------------------------------------------------

#[test]
fn a_malformed_url_is_rejected() {
    let mut record = complete_record();
    record["event_url"] = json!("wemakedevs dot org");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchUrlMalformed,
    );
}

#[test]
fn a_disallowed_url_scheme_is_reported_separately_from_a_malformed_url() {
    let mut record = complete_record();
    record["event_url"] = json!("file:///etc/passwd");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchUrlSchemeDisallowed,
    );
}

#[test]
fn an_overlong_url_is_reported_without_retaining_it() {
    let mut record = complete_record();
    record["event_url"] = json!(format!("https://example.com/{}", "x".repeat(3_000)));

    let report = validate_payload(&payload(&[record]), &strict(), now()).report;
    let issue = report
        .issues
        .iter()
        .find(|issue| issue.field.as_deref() == Some(FieldName::EventUrl.as_str()))
        .expect("event URL failure is reported");
    assert_eq!(issue.code, IssueCode::ResearchUrlMalformed);
    assert!(issue.detail.contains("bounded length"));
    assert!(!issue.detail.contains("https://"));
}

// --- dates -----------------------------------------------------------------

#[test]
fn a_malformed_date_is_rejected() {
    let mut record = complete_record();
    record["announcement_date"] = json!("August 1st, 2026");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchDateMalformed,
    );
}

#[test]
fn a_malformed_deadline_timestamp_is_rejected() {
    let mut record = complete_record();
    record["submission_deadline"] = json!("next Friday");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchDateMalformed,
    );
}

#[test]
fn blank_required_urls_and_timestamps_are_named_as_empty() {
    let mut record = complete_record();
    for field in [
        FieldName::EventUrl,
        FieldName::SourceUrl,
        FieldName::SubmissionDeadline,
        FieldName::ExtractedAt,
    ] {
        record[field.as_str()] = json!("   ");
    }

    let report = validate_payload(&payload(&[record]), &strict(), now()).report;
    for field in [
        FieldName::EventUrl,
        FieldName::SourceUrl,
        FieldName::SubmissionDeadline,
        FieldName::ExtractedAt,
    ] {
        assert!(report.issues.iter().any(|issue| {
            issue.code == IssueCode::ResearchFieldEmpty
                && issue.field.as_deref() == Some(field.as_str())
        }));
    }
}

#[test]
fn an_event_cannot_be_announced_after_its_own_deadline() {
    let mut record = complete_record();
    record["announcement_date"] = json!("2026-09-01");
    record["submission_deadline"] = json!("2026-08-23T23:59:59Z");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchDateOrderImpossible,
    );
}

#[test]
fn a_stale_extraction_is_rejected_when_the_contract_sets_an_age_limit() {
    let mut record = complete_record();
    record["extracted_at"] = json!("2025-01-01T00:00:00Z");
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchStaleExtraction,
    );

    // The baseline contract sets no age limit, so the same record is fine there.
    let mut fresh_enough = complete_record();
    fresh_enough["extracted_at"] = json!("2025-01-01T00:00:00Z");
    assert_eq!(
        validate_payload(
            &payload(&[fresh_enough]),
            &ExtractionContract::baseline(),
            now()
        )
        .report
        .status,
        ValidationStatus::Passed
    );
}

#[test]
fn an_unbounded_age_limit_saturates_without_wrapping() {
    let mut contract = strict();
    contract.max_extraction_age_seconds = Some(u64::MAX);
    let mut old_record = complete_record();
    old_record["extracted_at"] = json!("2025-01-01T00:00:00Z");

    assert_eq!(
        validate_payload(&payload(&[old_record]), &contract, now())
            .report
            .status,
        ValidationStatus::Passed
    );
}

// --- semantic rules --------------------------------------------------------

#[test]
fn a_hardware_prize_that_names_no_hardware_is_rejected() {
    // This is the exact failure this project exists to catch: structurally
    // present, semantically empty.
    let mut record = complete_record();
    record["hardware_prize"] = json!("");
    assert_rejected_with(
        &payload(&[record]),
        &ExtractionContract::baseline(),
        IssueCode::ResearchHardwarePrizeUndescribed,
    );
}

#[test]
fn an_implausible_prize_value_is_rejected() {
    let mut record = complete_record();
    record["estimated_prize_value_usd"] = json!(999_999_999_999_u64);
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchPrizeValueInvalid,
    );
}

#[test]
fn a_negative_prize_value_is_rejected() {
    let mut record = complete_record();
    record["estimated_prize_value_usd"] = json!(-5);
    assert_rejected_with(
        &payload(&[record]),
        &strict(),
        IssueCode::ResearchPrizeValueInvalid,
    );
}

#[test]
fn impossible_team_bounds_are_rejected() {
    let mut inverted = complete_record();
    inverted["team_minimum"] = json!(5);
    inverted["team_maximum"] = json!(2);
    assert_rejected_with(
        &payload(&[inverted]),
        &strict(),
        IssueCode::ResearchTeamSizeInvalid,
    );

    let mut zero = complete_record();
    zero["team_minimum"] = json!(0);
    assert_rejected_with(
        &payload(&[zero]),
        &strict(),
        IssueCode::ResearchTeamSizeInvalid,
    );

    let actual = u64::from(u32::MAX) + 10;
    let mut oversized = complete_record();
    oversized["team_maximum"] = json!(actual);
    let report = validate_payload(&payload(&[oversized]), &strict(), now()).report;
    let issue = report
        .issues
        .iter()
        .find(|issue| issue.field.as_deref() == Some(FieldName::TeamMaximum.as_str()))
        .expect("oversized team maximum is reported");
    assert_eq!(issue.code, IssueCode::ResearchTeamSizeInvalid);
    assert!(issue.detail.starts_with(&actual.to_string()));
}

#[test]
fn a_record_without_source_attribution_is_rejected() {
    assert_rejected_with(
        &payload(&[record_without(&["source_evidence"])]),
        &strict(),
        IssueCode::ResearchSourceEvidenceMissing,
    );

    let mut empty = complete_record();
    empty["source_evidence"] = json!([]);
    assert_rejected_with(
        &payload(&[empty]),
        &strict(),
        IssueCode::ResearchSourceEvidenceMissing,
    );

    let mut excerptless = complete_record();
    excerptless["source_evidence"] = json!([{
        "field": "hardware_prize",
        "source_url": "https://example.com/x",
        "source_excerpt": ""
    }]);
    assert_rejected_with(
        &payload(&[excerptless]),
        &strict(),
        IssueCode::ResearchSourceEvidenceMissing,
    );
}

#[test]
fn malformed_source_attribution_stays_bound_to_the_evidence_field() {
    let mut wrong_list_type = complete_record();
    wrong_list_type["source_evidence"] = json!("citation");
    assert_rejected_with(
        &payload(&[wrong_list_type]),
        &strict(),
        IssueCode::ResearchFieldType,
    );

    let mut wrong_entry_type = complete_record();
    wrong_entry_type["source_evidence"] = json!([42]);
    assert_rejected_with(
        &payload(&[wrong_entry_type]),
        &strict(),
        IssueCode::ResearchFieldType,
    );

    let mut unsafe_url = complete_record();
    unsafe_url["source_evidence"][0]["source_url"] = json!("file:///tmp/private.txt");
    let outcome = validate_payload(&payload(&[unsafe_url]), &strict(), now());
    assert!(outcome
        .report
        .codes()
        .contains(&IssueCode::ResearchUrlSchemeDisallowed));
    assert_eq!(outcome.report.failing_fields(), [FieldName::SourceEvidence]);
}

#[test]
fn an_excessive_evidence_list_is_rejected_as_one_bounded_field() {
    let mut record = complete_record();
    let citation = record["source_evidence"][0].clone();
    record["source_evidence"] = json!(vec![citation; 33]);

    let report = validate_payload(&payload(&[record]), &strict(), now()).report;
    assert!(report.issues.iter().any(|issue| {
        issue.code == IssueCode::ResearchFieldTooLong
            && issue.field.as_deref() == Some(FieldName::SourceEvidence.as_str())
    }));
}

#[test]
fn source_excerpt_prefixes_are_unicode_safe() {
    let mut record = complete_record();
    record["source_evidence"][0]["source_excerpt"] = json!(format!("{}omitted", "é".repeat(500)));

    let document = validate_payload(&payload(&[record]), &strict(), now())
        .document
        .expect("the bounded citation remains admissible");
    let excerpt = &document.records[0].source_evidence[0].source_excerpt;

    assert_eq!(excerpt.chars().count(), 500);
    assert_eq!(excerpt, &"é".repeat(500));
}

#[test]
fn source_excerpts_preserve_layout_whitespace_but_refuse_terminal_controls() {
    let mut ordinary_layout = complete_record();
    ordinary_layout["source_evidence"][0]["source_excerpt"] =
        json!("NVIDIA DGX Spark\nphysical prize\tconfirmed");
    let document = validate_payload(&payload(&[ordinary_layout]), &strict(), now())
        .document
        .expect("ordinary excerpt layout remains verbatim");
    assert_eq!(
        document.records[0].source_evidence[0].source_excerpt,
        "NVIDIA DGX Spark\nphysical prize\tconfirmed"
    );

    for control in ['\u{0008}', '\u{001b}', '\u{007f}'] {
        let mut unsafe_excerpt = complete_record();
        unsafe_excerpt["source_evidence"][0]["source_excerpt"] =
            json!(format!("hardware{control}proof"));
        assert_rejected_with(
            &payload(&[unsafe_excerpt]),
            &strict(),
            IssueCode::ResearchSourceEvidenceMissing,
        );
    }
}

#[test]
fn normalized_record_text_strips_terminal_controls_before_admission() {
    let mut record = complete_record();
    for field in [
        "title",
        "organizer",
        "location_name",
        "hardware_prize",
        "requirements_summary",
        "eligibility_summary",
    ] {
        record[field] = json!(format!("safe \u{1b} {field}"));
    }

    let document = validate_payload(&payload(&[record]), &strict(), now())
        .document
        .expect("removing terminal controls leaves meaningful bounded text");
    for (text, field) in [
        (&document.records[0].title, "title"),
        (&document.records[0].organizer, "organizer"),
        (&document.records[0].location_name, "location_name"),
        (&document.records[0].hardware_prize, "hardware_prize"),
        (
            &document.records[0].requirements_summary,
            "requirements_summary",
        ),
        (
            &document.records[0].eligibility_summary,
            "eligibility_summary",
        ),
    ] {
        assert!(!text.chars().any(char::is_control));
        assert_eq!(text, &format!("safe {field}"));
    }
    assert!(
        serde_json::from_slice::<sourcemender_core::ResearchDocument>(
            &document.to_canonical_json().unwrap()
        )
        .is_ok()
    );
}

// --- result-set rules ------------------------------------------------------

#[test]
fn duplicate_records_are_detected() {
    assert_rejected_with(
        &payload(&[complete_record(), complete_record()]),
        &strict(),
        IssueCode::ResearchDuplicateRecord,
    );
}

#[test]
fn a_record_count_collapse_is_detected() {
    let mut contract = strict();
    contract.min_records = 5;
    assert_rejected_with(
        &payload(&[complete_record()]),
        &contract,
        IssueCode::ResearchRecordCountCollapse,
    );
}

#[test]
fn an_excessive_record_count_is_detected() {
    let mut contract = strict();
    contract.max_records = 1;
    let mut second = complete_record();
    second["title"] = json!("A Different Hackathon");
    second["event_url"] = json!("https://example.com/other");
    assert_rejected_with(
        &payload(&[complete_record(), second]),
        &contract,
        IssueCode::ResearchRecordCountExcess,
    );
}

#[test]
fn schema_drift_is_reported_when_the_contract_forbids_unknown_fields() {
    let mut contract = strict();
    contract.allow_unknown_fields = false;
    let mut record = complete_record();
    record["surprise_new_column"] = json!("appeared after a redesign");
    assert_rejected_with(
        &payload(&[record]),
        &contract,
        IssueCode::ResearchSchemaDrift,
    );
}

// --- persisted documents ---------------------------------------------------

#[test]
fn malformed_persisted_documents_fail_closed_with_stable_diagnostics() {
    let cases = [
        (
            vec![0xff],
            IssueCode::ResearchNotJson,
            "persisted document is not valid UTF-8",
        ),
        (
            b"not JSON".to_vec(),
            IssueCode::ResearchNotJson,
            "persisted document is not valid JSON",
        ),
        (
            serde_json::to_vec(&json!([complete_record()])).unwrap(),
            IssueCode::ResearchUnexpectedShape,
            "persisted document must be a JSON object",
        ),
    ];

    for (raw, code, detail) in cases {
        let outcome = validate_document_bytes(&raw, &strict(), now());

        assert_eq!(outcome.report.status, ValidationStatus::Failed);
        assert_eq!(outcome.report.payload_bytes, raw.len());
        assert_eq!(
            outcome.report.payload_fingerprint,
            Fingerprint::sha256(&raw)
        );
        assert_eq!(outcome.report.issues.len(), 1);
        assert_eq!(outcome.report.issues[0].code, code);
        assert_eq!(outcome.report.issues[0].detail, detail);
        assert!(outcome.document.is_none());
    }
}

#[test]
fn a_persisted_document_must_declare_a_schema_version() {
    let raw = serde_json::to_vec(&json!({ "records": [complete_record()] })).unwrap();
    let outcome = validate_document_bytes(&raw, &strict(), now());
    assert!(outcome
        .report
        .codes()
        .contains(&IssueCode::ResearchSchemaVersionMissing));
}

#[test]
fn a_persisted_document_from_a_future_schema_is_refused() {
    let raw = serde_json::to_vec(&json!({
        "schema_version": "sourcemender.research-opportunity.v99",
        "records": [complete_record()]
    }))
    .unwrap();
    let outcome = validate_document_bytes(&raw, &strict(), now());
    assert!(outcome
        .report
        .codes()
        .contains(&IssueCode::ResearchSchemaVersionInvalid));
}

#[test]
fn a_persisted_document_must_match_the_requested_contract() {
    for contract_id in [None, Some("opportunity-baseline")] {
        let mut document = json!({
            "schema_version": "sourcemender.research-opportunity.v1",
            "records": [complete_record()]
        });
        if let Some(contract_id) = contract_id {
            document["contract_id"] = json!(contract_id);
        }
        let raw = serde_json::to_vec(&document).unwrap();
        let outcome = validate_document_bytes(&raw, &strict(), now());

        assert_eq!(outcome.report.status, ValidationStatus::Failed);
        assert_eq!(
            outcome.report.issues[0].code,
            IssueCode::ResearchUnexpectedShape
        );
        assert!(outcome.report.issues[0].detail.contains("contract"));
    }
}

#[test]
fn a_persisted_document_must_carry_a_valid_collection_time() {
    for collected_at in [None, Some("not-a-timestamp")] {
        let mut document = json!({
            "schema_version": "sourcemender.research-opportunity.v1",
            "contract_id": strict().contract_id,
            "records": [complete_record()]
        });
        if let Some(collected_at) = collected_at {
            document["collected_at"] = json!(collected_at);
        }

        let outcome =
            validate_document_bytes(&serde_json::to_vec(&document).unwrap(), &strict(), now());
        assert_eq!(outcome.report.status, ValidationStatus::Failed);
        assert!(outcome.report.issues[0].detail.contains("collected_at"));
    }
}

#[test]
fn revalidation_preserves_the_document_collection_time() {
    let collected_at = UtcTimestamp::parse("2026-08-17T11:59:30Z").unwrap();
    let mut document = validate_payload(&payload(&[complete_record()]), &strict(), now())
        .document
        .unwrap();
    document.collected_at = collected_at;

    let outcome = validate_document_bytes(&document.to_canonical_json().unwrap(), &strict(), now());
    assert_eq!(outcome.report.validated_at, now());
    assert_eq!(outcome.document.unwrap().collected_at, collected_at);
}

#[test]
fn privacy_scanning_covers_the_complete_document_envelope() {
    for (field, leaked) in [
        ("debug_path", "/home/operator/private/source"),
        ("debug_token", "sk-liveABCDEFGHIJKLMNOP"),
    ] {
        let mut document = serde_json::to_value(
            validate_payload(&payload(&[complete_record()]), &strict(), now())
                .document
                .unwrap(),
        )
        .unwrap();
        document[field] = json!(leaked);

        let outcome =
            validate_document_bytes(&serde_json::to_vec(&document).unwrap(), &strict(), now());
        assert_eq!(outcome.report.status, ValidationStatus::Failed);
        assert!(outcome.report.codes().iter().any(|code| matches!(
            code,
            IssueCode::ResearchPrivatePath | IssueCode::ResearchSecretLeak
        )));
    }

    let mut document = serde_json::to_value(
        validate_payload(&payload(&[complete_record()]), &strict(), now())
            .document
            .unwrap(),
    )
    .unwrap();
    document["debug_token"] = json!(format!("sk-live{}", "X".repeat(20)));
    let escaped = String::from_utf8(serde_json::to_vec(&document).unwrap())
        .unwrap()
        .replace("sk-live", "\\u0073k-live");
    let outcome = validate_document_bytes(escaped.as_bytes(), &strict(), now());

    assert_eq!(outcome.report.status, ValidationStatus::Failed);
    assert!(outcome
        .report
        .codes()
        .contains(&IssueCode::ResearchSecretLeak));
}

#[test]
fn a_versioned_document_cannot_silently_drop_unknown_envelope_members() {
    let mut document = serde_json::to_value(
        validate_payload(&payload(&[complete_record()]), &strict(), now())
            .document
            .unwrap(),
    )
    .unwrap();
    document["operator_note"] = json!("this member is not part of v1");

    let outcome =
        validate_document_bytes(&serde_json::to_vec(&document).unwrap(), &strict(), now());
    assert_eq!(outcome.report.status, ValidationStatus::Failed);
    assert_eq!(
        outcome.report.issues[0].code,
        IssueCode::ResearchUnexpectedShape
    );
    assert!(outcome.report.issues[0].detail.contains("top-level"));
}

#[test]
fn an_oversized_persisted_document_is_refused_before_parsing() {
    let raw = vec![b' '; sourcemender_core::MAX_PAYLOAD_BYTES + 1];
    let outcome = validate_document_bytes(&raw, &strict(), now());

    assert_eq!(outcome.report.payload_bytes, raw.len());
    assert_eq!(outcome.report.record_count, 0);
    assert_eq!(outcome.report.issues.len(), 1);
    assert_eq!(
        outcome.report.issues[0].code,
        IssueCode::ResearchUnexpectedShape
    );
    assert!(outcome.report.issues[0].detail.contains("bounded limit"));
}

#[test]
fn a_well_formed_persisted_document_revalidates() {
    let document = validate_payload(&payload(&[complete_record()]), &strict(), now())
        .document
        .unwrap();
    let raw = document.to_canonical_json().unwrap();
    let outcome = validate_document_bytes(&raw, &strict(), now());
    assert_eq!(outcome.report.status, ValidationStatus::Passed);
}

#[test]
fn document_revalidation_preserves_the_direct_records_protocol() {
    let records = json!([complete_record()]);
    let records_bytes = serde_json::to_vec(&records).unwrap();
    let direct = validate_payload(&records_bytes, &strict(), now());
    let document_bytes = serde_json::to_vec(&json!({
        "schema_version": "sourcemender.research-opportunity.v1",
        "contract_id": strict().contract_id,
        "collected_at": "2026-08-17T12:00:00Z",
        "records": records,
    }))
    .unwrap();
    let persisted = validate_document_bytes(&document_bytes, &strict(), now());

    assert_eq!(persisted.report, direct.report);
    assert_eq!(persisted.document, direct.document);
}

// --- determinism -----------------------------------------------------------

#[test]
fn the_same_bytes_always_produce_the_same_verdict_and_fingerprint() {
    let raw = payload(&[complete_record()]);
    let first = validate_payload(&raw, &strict(), now()).report;
    let second = validate_payload(&raw, &strict(), now()).report;
    assert_eq!(first, second);
    assert_eq!(first.payload_fingerprint, second.payload_fingerprint);
}

#[test]
fn different_bytes_produce_different_fingerprints() {
    let a = validate_payload(&payload(&[complete_record()]), &strict(), now())
        .report
        .payload_fingerprint;
    let b = validate_payload(&payload(&[record_without(&["title"])]), &strict(), now())
        .report
        .payload_fingerprint;
    assert_ne!(a, b);
}

// --- the demo's controlled break ------------------------------------------

#[test]
fn tightening_the_contract_is_what_breaks_a_previously_healthy_collector() {
    // A collector built for the baseline contract returns identity and
    // provenance only. That is a complete, passing result under the contract it
    // was built for...
    let baseline_shaped = record_without(&[
        "hardware_prize",
        "prize_type",
        "submission_deadline",
        "source_evidence",
    ]);
    let raw = payload(&[baseline_shaped]);
    assert_eq!(
        validate_payload(&raw, &ExtractionContract::baseline(), now())
            .report
            .status,
        ValidationStatus::Passed,
        "the baseline contract must accept a baseline-shaped record"
    );

    // ...and the same bytes are deterministically rejected once the product
    // needs prize, deadline, and evidence. No model, no ambiguity.
    let outcome = validate_payload(&raw, &strict(), now());
    assert_eq!(outcome.report.status, ValidationStatus::Failed);

    // The report must name exactly what a heal request has to recover.
    let failing = outcome.report.failing_fields();
    assert!(failing.contains(&FieldName::HardwarePrize));
    assert!(failing.contains(&FieldName::SubmissionDeadline));
    assert!(failing.contains(&FieldName::SourceEvidence));
    assert!(!failing.contains(&FieldName::Title));
}

#[test]
fn the_repaired_result_returns_the_identical_schema_version() {
    let broken = payload(&[record_without(&["hardware_prize", "source_evidence"])]);
    assert_eq!(
        validate_payload(&broken, &strict(), now()).report.status,
        ValidationStatus::Failed
    );

    let repaired = validate_payload(&payload(&[complete_record()]), &strict(), now());
    assert_eq!(repaired.report.status, ValidationStatus::Passed);
    // Stability is the whole promise: downstream stages never learn that a
    // repair happened.
    assert_eq!(
        repaired.document.unwrap().schema_version,
        sourcemender_core::SCHEMA_VERSION
    );
}

#[test]
fn every_rejection_carries_a_stable_code_and_plain_language() {
    let raw = payload(&[record_without(&["hardware_prize"])]);
    let report = validate_payload(&raw, &strict(), now()).report;
    assert!(!report.headline().is_empty());
    for issue in &report.issues {
        assert!(issue.code.as_str().starts_with("RESEARCH_"));
        assert!(!issue.code.summary().is_empty());
        assert!(!issue.detail.is_empty());
    }
    assert!(!codes(&raw, &strict()).is_empty());
}

/// `ExtractionContract::requires` has to bind for every field the schema can
/// carry, not just the ones the two shipped contracts happen to list. Five
/// fields once ignored it entirely, so a contract could demand them and the
/// validator would accept a record that omitted them.
#[test]
fn requiring_any_single_field_actually_rejects_a_record_that_omits_it() {
    for field in FieldName::all() {
        let contract = requiring_only(*field);
        let raw = payload(&[record_without(&[field.as_str()])]);
        let report = validate_payload(&raw, &contract, now()).report;
        assert_eq!(
            report.status,
            ValidationStatus::Failed,
            "a contract requiring `{field}` accepted a record without it"
        );
        assert!(
            report.failing_fields().contains(field),
            "`{field}` was not named as the reason"
        );
    }
}

#[test]
fn an_extraction_timestamped_in_the_future_is_refused() {
    let mut record = complete_record();
    record["extracted_at"] = json!("2099-01-01T00:00:00Z");
    let raw = payload(&[record]);
    // Checked under the baseline contract too: no contract wants a timestamp
    // from the future, whether or not it sets a maximum age.
    for contract in [ExtractionContract::baseline(), strict()] {
        assert!(codes(&raw, &contract).contains(&IssueCode::ResearchStaleExtraction));
    }
}

#[test]
fn a_payload_far_over_the_record_ceiling_does_not_build_an_unbounded_issue_list() {
    let contract = strict();
    let records: Vec<Value> = (0..contract.max_records + 50).map(|_| json!({})).collect();
    let report = validate_payload(&payload(&records), &contract, now()).report;
    assert_eq!(report.status, ValidationStatus::Failed);
    assert!(
        codes(&payload(&records), &contract).contains(&IssueCode::ResearchRecordCountExcess),
        "the count itself must still be reported"
    );
    // Every record past the ceiling would otherwise contribute one issue per
    // required field, for a list far larger than the payload.
    assert!(
        report.issues.len() <= contract.max_records * FieldName::all().len(),
        "{} issues for {} records",
        report.issues.len(),
        records.len()
    );
}

#[test]
fn invalid_array_entries_cannot_build_an_unbounded_issue_list() {
    let entries = vec![json!(false); sourcemender_core::MAX_VALIDATION_ISSUES + 100];
    let report = validate_payload(&payload(&entries), &strict(), now()).report;

    assert_eq!(report.status, ValidationStatus::Failed);
    assert_eq!(
        report.issues.len(),
        sourcemender_core::MAX_VALIDATION_ISSUES
    );
    assert!(report
        .issues
        .iter()
        .all(|issue| issue.code == IssueCode::ResearchUnexpectedShape));
}

#[test]
fn unknown_schema_keys_are_bounded_without_hiding_known_field_failures() {
    let mut record = complete_record();
    let object = record.as_object_mut().expect("fixture is a JSON object");
    object.remove("title");
    object.insert(format!("a{}", "x".repeat(10_000)), json!(true));
    for index in 0..sourcemender_core::MAX_VALIDATION_ISSUES + 100 {
        object.insert(format!("unknown_{index:04}"), json!(index));
    }
    let mut contract = strict();
    contract.allow_unknown_fields = false;

    let report = validate_payload(&payload(&[record]), &contract, now()).report;

    assert_eq!(report.status, ValidationStatus::Failed);
    assert_eq!(report.issues.len(), 33);
    assert!(report.issues.len() < sourcemender_core::MAX_VALIDATION_ISSUES);
    assert_eq!(
        report
            .issues
            .iter()
            .filter(|issue| issue.code == IssueCode::ResearchSchemaDrift)
            .count(),
        32
    );
    assert!(report
        .issues
        .iter()
        .filter_map(|issue| issue.field.as_deref())
        .all(|field| field.chars().count() <= 128));
    assert!(report
        .issues
        .iter()
        .any(|issue| issue.code == IssueCode::ResearchFieldMissing
            && issue.field.as_deref() == Some("title")));
}

/// A passing verdict promises the document holds every record that was counted.
/// The five identity fields are structural, so a record missing one has to be
/// reported rather than quietly dropped on the way into the document.
#[test]
fn a_passing_payload_yields_a_document_holding_every_record_it_counted() {
    let contract = ExtractionContract {
        contract_id: "identity-only".to_owned(),
        label: "identity probe".to_owned(),
        required_fields: vec![FieldName::Title],
        min_records: 1,
        max_records: 500,
        max_extraction_age_seconds: None,
        allow_unknown_fields: true,
    };
    // The second record has a title but no organizer, so it cannot become a
    // ResearchOpportunity even though the contract does not ask for one.
    let raw = payload(&[complete_record(), json!({"title": "Half a record"})]);
    let outcome = validate_payload(&raw, &contract, now());
    match outcome.document {
        Some(document) => assert_eq!(document.records.len(), outcome.report.record_count),
        None => assert_eq!(outcome.report.status, ValidationStatus::Failed),
    }
}
