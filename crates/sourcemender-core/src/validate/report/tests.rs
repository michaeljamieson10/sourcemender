
use super::*;

#[test]
fn rejection_headlines_retain_sorted_counts_without_intermediate_rows() {
    let report = ValidationReport {
        schema_version: "validation.v1".to_owned(),
        contract_id: "opportunity.v1".to_owned(),
        status: ValidationStatus::Failed,
        record_count: 2,
        payload_bytes: 10,
        payload_fingerprint: Fingerprint::sha256(b"rejected"),
        issues: vec![
            ValidationIssue::new(IssueCode::ResearchUnexpectedShape, "wrong envelope"),
            ValidationIssue::new(IssueCode::ResearchNotJson, "not JSON"),
            ValidationIssue::new(IssueCode::ResearchNotJson, "still not JSON"),
        ],
        validated_at: UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
    };

    assert_eq!(
        report.headline(),
        "rejected against contract `opportunity.v1`: RESEARCH_NOT_JSON x2, \
             RESEARCH_UNEXPECTED_SHAPE x1"
    );
}

#[test]
fn combined_diagnosis_matches_the_public_ordered_projections() {
    let report = ValidationReport {
        schema_version: "validation.v1".to_owned(),
        contract_id: "opportunity.v1".to_owned(),
        status: ValidationStatus::Failed,
        record_count: 1,
        payload_bytes: 10,
        payload_fingerprint: Fingerprint::sha256(b"rejected"),
        issues: vec![
            ValidationIssue::field(
                IssueCode::ResearchFieldMissing,
                0,
                "hardware_prize",
                "missing",
            ),
            ValidationIssue::field(
                IssueCode::ResearchFieldType,
                0,
                "hardware_prize",
                "wrong type",
            ),
            ValidationIssue::field(
                IssueCode::ResearchFieldMissing,
                0,
                "submission_deadline",
                "missing",
            ),
        ],
        validated_at: UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
    };

    let diagnosis = report.diagnosis();

    assert_eq!(diagnosis.issue_codes, report.codes());
    assert_eq!(diagnosis.failing_fields, report.failing_fields());
}
