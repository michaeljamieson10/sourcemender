
use super::*;

#[test]
fn persisted_reports_cannot_exceed_the_runtime_issue_budget() {
    let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "not JSON");
    let report = ValidationReport {
        schema_version: REPORT_SCHEMA_VERSION.to_owned(),
        contract_id: "opportunity-baseline".to_owned(),
        status: ValidationStatus::Failed,
        record_count: 0,
        payload_bytes: 8,
        payload_fingerprint: Fingerprint::sha256(b"not JSON"),
        issues: vec![issue; MAX_VALIDATION_ISSUES + 1],
        validated_at: UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
    };

    let encoded = serde_json::to_vec(&report).unwrap();
    assert!(serde_json::from_slice::<ValidationReport>(&encoded).is_err());

    let baseline: Value = serde_json::from_slice(&encoded).unwrap();
    let mut unsafe_contract = baseline.clone();
    unsafe_contract["contract_id"] = serde_json::json!("x".repeat(129));
    assert!(serde_json::from_value::<ValidationReport>(unsafe_contract).is_err());

    let mut passed_with_issues = baseline.clone();
    passed_with_issues["issues"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    passed_with_issues["status"] = serde_json::json!("passed");
    assert!(serde_json::from_value::<ValidationReport>(passed_with_issues).is_err());

    let mut failed_without_issues = baseline;
    failed_without_issues["issues"] = serde_json::json!([]);
    assert!(serde_json::from_value::<ValidationReport>(failed_without_issues).is_err());
}
