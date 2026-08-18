use super::*;

#[derive(Debug, serde::Deserialize)]
struct OptionalDiagnosis {
    #[serde(deserialize_with = "deserialize_issue_codes")]
    codes: Vec<IssueCode>,
}

#[derive(Debug, serde::Deserialize)]
struct RequiredDiagnosis {
    #[serde(deserialize_with = "deserialize_diagnosis_codes")]
    codes: Vec<IssueCode>,
}

#[test]
fn codes_round_trip_through_their_stable_wire_spelling() {
    let issue = ValidationIssue::field(
        IssueCode::ResearchFieldMissing,
        0,
        "hardware_prize",
        "required by contract",
    );
    let encoded = serde_json::to_value(&issue).unwrap();
    assert_eq!(encoded["code"], "RESEARCH_FIELD_MISSING");
    assert_eq!(encoded["field"], "hardware_prize");
    let decoded: ValidationIssue = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, issue);
}

#[test]
fn detail_text_is_bounded_against_hostile_payloads() {
    let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "x".repeat(10_000));
    assert!(issue.detail.chars().count() <= MAX_DETAIL_CHARS);
    assert!(issue.detail.ends_with('…'));
}

#[test]
fn detail_at_the_exact_limit_is_not_marked_as_truncated() {
    let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "x".repeat(MAX_DETAIL_CHARS));

    assert_eq!(issue.detail, "x".repeat(MAX_DETAIL_CHARS));
    assert!(!issue.detail.ends_with('…'));
}

#[test]
fn detail_text_collapses_whitespace_so_receipts_stay_single_line() {
    let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "a\n\n  b\tc\0");
    assert_eq!(issue.detail, "a b c");
}

#[test]
fn control_only_tokens_cannot_make_a_live_issue_fail_replay() {
    let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "\u{1b}\talpha \u{7} beta\u{0}");
    let encoded = serde_json::to_vec(&issue).unwrap();
    let replayed: ValidationIssue = serde_json::from_slice(&encoded).unwrap();

    assert_eq!(issue.detail, "alpha beta");
    assert_eq!(replayed, issue);
}

#[test]
fn issue_fields_are_bounded_and_terminal_safe() {
    let issue = ValidationIssue::field(
        IssueCode::ResearchSchemaDrift,
        0,
        format!("unknown\n{}\0tail", "x".repeat(MAX_FIELD_CHARS)),
        "not in schema",
    );
    let field = issue.field.as_deref().unwrap();
    assert!(field.chars().count() <= MAX_FIELD_CHARS);
    assert!(!field.chars().any(char::is_control));
    assert!(field.ends_with('…'));
}

#[test]
fn issue_text_redacts_recognized_secrets_and_private_paths() {
    let credential = format!("schema sk-live{} is unsupported", "X".repeat(20));
    let issue = ValidationIssue::new(IssueCode::ResearchSchemaVersionInvalid, &credential);
    assert!(!issue.detail.contains(&credential));
    assert!(issue.detail.contains(REDACTION_PLACEHOLDER));

    let issue = ValidationIssue::field(
        IssueCode::ResearchSchemaDrift,
        0,
        "/home/operator/private-token",
        "field is not part of the contract",
    );
    assert_eq!(issue.field.as_deref(), Some(REDACTION_PLACEHOLDER));
}

#[test]
fn persisted_issues_reject_noncanonical_operator_text() {
    let issue = ValidationIssue::field(
        IssueCode::ResearchFieldMissing,
        0,
        "hardware_prize",
        "required by contract",
    );

    let mut long_field = serde_json::to_value(&issue).unwrap();
    long_field["field"] = serde_json::json!("x".repeat(MAX_FIELD_CHARS + 1));
    assert!(serde_json::from_value::<ValidationIssue>(long_field).is_err());

    let mut multiline_detail = serde_json::to_value(issue).unwrap();
    multiline_detail["detail"] = serde_json::json!("forged\nsecond line");
    assert!(serde_json::from_value::<ValidationIssue>(multiline_detail).is_err());

    let private_detail = serde_json::json!({
        "code": "RESEARCH_NOT_JSON",
        "detail": "worker used /home/operator/private-input.json"
    });
    assert!(serde_json::from_value::<ValidationIssue>(private_detail).is_err());

    let secret_field = serde_json::json!({
        "code": "RESEARCH_SCHEMA_DRIFT",
        "record_index": 0,
        "field": format!("sk-live{}", "X".repeat(20)),
        "detail": "field is not part of the contract"
    });
    assert!(serde_json::from_value::<ValidationIssue>(secret_field).is_err());
}

#[test]
fn every_issue_describes_itself_in_plain_language() {
    // The demo must be understandable without reading logs, so no code may
    // ship with an empty summary.
    for (index, code) in IssueCode::all().enumerate() {
        assert_eq!(code as usize, index, "the issue registry is out of order");
        let encoded = serde_json::to_value(code).unwrap();
        assert_eq!(encoded, code.as_str());
        assert_eq!(serde_json::from_value::<IssueCode>(encoded).unwrap(), code);
        assert_eq!(code.to_string(), code.as_str());
        assert!(!code.summary().is_empty(), "{code} has no summary");
        assert!(
            code.as_str().starts_with("RESEARCH_"),
            "{code} is misprefixed"
        );
    }
}

#[test]
fn persisted_diagnosis_sets_enforce_the_complete_issue_registry() {
    let all_codes = IssueCode::all()
        .map(|code| serde_json::json!(code.as_str()))
        .collect::<Vec<_>>();

    let at_limit: OptionalDiagnosis =
        serde_json::from_value(serde_json::json!({ "codes": all_codes })).unwrap();
    assert_eq!(at_limit.codes.len(), IssueCode::all().len());

    let mut over_limit = all_codes.clone();
    over_limit.push(serde_json::json!(IssueCode::ResearchNotJson.as_str()));
    let error =
        serde_json::from_value::<OptionalDiagnosis>(serde_json::json!({ "codes": over_limit }))
            .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("issue-code list exceeds its registry"),
        "unexpected error: {error}"
    );

    let duplicate = serde_json::json!({
        "codes": ["RESEARCH_NOT_JSON", "RESEARCH_NOT_JSON"]
    });
    let error = serde_json::from_value::<OptionalDiagnosis>(duplicate).unwrap_err();
    assert!(error.to_string().contains("issue-code list repeats a code"));

    let optional: OptionalDiagnosis =
        serde_json::from_value(serde_json::json!({ "codes": [] })).unwrap();
    assert!(optional.codes.is_empty());
    let error = serde_json::from_value::<RequiredDiagnosis>(serde_json::json!({ "codes": [] }))
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("diagnosis must carry at least one issue code"));

    let required: RequiredDiagnosis = serde_json::from_value(serde_json::json!({
        "codes": ["RESEARCH_NOT_JSON"]
    }))
    .unwrap();
    assert_eq!(required.codes, vec![IssueCode::ResearchNotJson]);
}

#[test]
fn issue_descriptions_name_every_available_context_shape() {
    let code = IssueCode::ResearchFieldMissing;
    let payload = ValidationIssue::new(code, "detail is not shown here");
    let record = ValidationIssue::record(code, 7, "detail is not shown here");
    let field = ValidationIssue {
        code,
        record_index: None,
        field: Some("title".to_owned()),
        detail: "detail is not shown here".to_owned(),
    };
    let record_field = ValidationIssue::field(code, 7, "title", "detail is not shown here");

    assert_eq!(
        payload.describe(),
        "RESEARCH_FIELD_MISSING: a required field is missing"
    );
    assert_eq!(
        record.describe(),
        "RESEARCH_FIELD_MISSING: a required field is missing (record 7)"
    );
    assert_eq!(
        field.describe(),
        "RESEARCH_FIELD_MISSING: a required field is missing (field `title`)"
    );
    assert_eq!(
        record_field.describe(),
        "RESEARCH_FIELD_MISSING: a required field is missing (record 7, field `title`)"
    );
}
