
use serde_json::json;
use sourcemender_foundation::UtcTimestamp;

use super::*;
use crate::issue::{IssueCode, ValidationIssue};
use crate::validate::{validate_payload, ValidationStatus};

fn report() -> ValidationReport {
    validate_payload(
            br#"[{"title":"Demo","organizer":"Example","event_url":"https://example.com/event","source_url":"https://example.com/event","extracted_at":"2026-08-17T11:59:00Z"}]"#,
            &ExtractionContract::baseline(),
            UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
        )
        .report
}

fn assert_first_mismatch(
    mutate: impl FnOnce(&mut ValidationReport),
    expected_detail: &'static str,
) {
    let recorded = report();
    let mut replayed = recorded.clone();
    mutate(&mut replayed);

    assert_eq!(
        first_replay_mismatch(&recorded, &replayed)
            .expect("the changed report must be diagnosed")
            .detail,
        expected_detail
    );
}

#[test]
fn replay_diagnostics_follow_the_complete_report_protocol_order() {
    assert_first_mismatch(
        |report| report.schema_version.push_str(".future"),
        "re-validating the same bytes produced a different report schema",
    );
    assert_first_mismatch(
        |report| report.contract_id.push_str(".other"),
        "re-validating the same bytes produced a different contract identity",
    );
    assert_first_mismatch(
        |report| report.status = ValidationStatus::Failed,
        "re-validating the same bytes produced a different verdict",
    );
    assert_first_mismatch(
        |report| report.record_count += 1,
        "re-validating the same bytes produced a different record count",
    );
    assert_first_mismatch(
        |report| report.payload_bytes += 1,
        "re-validating the same bytes produced a different payload size",
    );
    assert_first_mismatch(
        |report| report.payload_fingerprint = Fingerprint::sha256(b"changed"),
        "re-validating the same bytes produced a different payload fingerprint",
    );
    assert_first_mismatch(
        |report| {
            report.issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                "changed diagnostics",
            ));
        },
        "re-validating the same bytes produced different ordered diagnostics",
    );
    assert_first_mismatch(
        |report| {
            report.validated_at = UtcTimestamp::parse("2026-08-17T12:00:01Z").unwrap();
        },
        "re-validating the same bytes produced a different complete report",
    );

    let unchanged = report();
    assert!(first_replay_mismatch(&unchanged, &unchanged).is_none());
}

#[test]
fn streamed_verification_identities_preserve_the_json_byte_protocol() {
    let value = json!({
        "status": "failed",
        "ordered_issues": ["missing_title", "stale_extraction"],
        "record_count": 3
    });
    let encoded = serde_json::to_vec(&value).unwrap();

    assert_eq!(
        json_fingerprint(&value).unwrap(),
        Fingerprint::sha256(encoded)
    );
}
