//! Fingerprint and deterministic-validation replay for collector payloads.

use serde::Serialize;
use sourcemender_foundation::{Fingerprint, FingerprintWriter};

use super::{CheckId, VerificationCheck, MAX_VERIFICATION_METADATA_BYTES};
use crate::contract::ExtractionContract;
use crate::receipt::ValidationSummary;
use crate::text::push_comma_separated;
use crate::validate::{validate_payload, ValidationReport, MAX_PAYLOAD_BYTES};

#[derive(Clone, Copy)]
struct CollectionCheckSpec {
    fingerprint_id: CheckId,
    determinism_id: CheckId,
    missing_detail: &'static str,
    mismatch_detail: &'static str,
}

impl CollectionCheckSpec {
    const INITIAL: Self = Self {
        fingerprint_id: CheckId::Collect1Fingerprint,
        determinism_id: CheckId::Validation1Determinism,
        missing_detail: "no first collection recorded",
        mismatch_detail: "the stored payload does not hash to the recorded value",
    };

    const REPAIRED: Self = Self {
        fingerprint_id: CheckId::Collect2Fingerprint,
        determinism_id: CheckId::Validation2Determinism,
        missing_detail: "this run never re-collected",
        mismatch_detail: "the stored repaired payload does not hash to the recorded value",
    };
}

/// Verify the initial collector payload and replay its recorded verdict.
pub(super) fn verify_initial(
    payload: Option<&[u8]>,
    stored_validation: Option<&[u8]>,
    summary: Option<&ValidationSummary>,
    contract: &ExtractionContract,
) -> [VerificationCheck; 2] {
    verify_collection(
        CollectionCheckSpec::INITIAL,
        payload,
        stored_validation,
        summary,
        contract,
    )
}

/// Verify the repaired collector payload and replay its recorded verdict.
pub(super) fn verify_repaired(
    payload: Option<&[u8]>,
    stored_validation: Option<&[u8]>,
    summary: Option<&ValidationSummary>,
    contract: &ExtractionContract,
) -> [VerificationCheck; 2] {
    verify_collection(
        CollectionCheckSpec::REPAIRED,
        payload,
        stored_validation,
        summary,
        contract,
    )
}

/// Verify one collector payload and replay the verdict recorded for it.
///
/// Both collection rounds follow the same proof protocol. Representing the
/// varying names as data prevents the initial and repaired paths from drifting
/// as the verifier grows.
fn verify_collection(
    spec: CollectionCheckSpec,
    payload: Option<&[u8]>,
    stored_validation: Option<&[u8]>,
    summary: Option<&ValidationSummary>,
    contract: &ExtractionContract,
) -> [VerificationCheck; 2] {
    let Some(summary) = summary else {
        return [
            VerificationCheck::skipped(spec.fingerprint_id, spec.missing_detail),
            VerificationCheck::skipped(spec.determinism_id, "no stored verdict was claimed"),
        ];
    };
    let fingerprint = match payload {
        Some(bytes) if bytes.len() > MAX_PAYLOAD_BYTES => {
            oversized_payload(spec.fingerprint_id, bytes.len())
        }
        Some(bytes) => {
            let actual = Fingerprint::sha256(bytes);
            if actual == summary.payload_fingerprint {
                VerificationCheck::passed(spec.fingerprint_id, actual.short(16))
            } else {
                VerificationCheck::failed(
                    spec.fingerprint_id,
                    spec.mismatch_detail,
                    summary.payload_fingerprint.short(16),
                    actual.short(16),
                )
            }
        }
        None => missing_claimed_payload(spec.fingerprint_id),
    };
    let payload = payload.unwrap_or_default();
    let determinism = if payload.len() > MAX_PAYLOAD_BYTES {
        oversized_payload(spec.determinism_id, payload.len())
    } else {
        determinism_check(
            spec.determinism_id,
            payload,
            stored_validation,
            summary,
            contract,
        )
    };

    [fingerprint, determinism]
}

/// A receipt summary always names a payload fingerprint, so absent bytes are a
/// failed proof rather than a collection round that never happened.
fn missing_claimed_payload(id: CheckId) -> VerificationCheck {
    VerificationCheck::failed(
        id,
        "the receipt records this identity but the artifact is missing",
        "the artifact on disk",
        "missing",
    )
}

/// Refuse an oversized payload consistently across both proof obligations.
fn oversized_payload(id: CheckId, actual_bytes: usize) -> VerificationCheck {
    VerificationCheck::failed(
        id,
        "the stored collector payload exceeds the validation byte limit",
        format!("at most {MAX_PAYLOAD_BYTES} bytes"),
        format!("{actual_bytes} bytes"),
    )
}

/// Re-run the deterministic validator and compare against what was recorded.
///
/// This is the check that proves determinism: same bytes, same contract, same
/// report — including schema, contract, counts, payload identity, and ordered
/// diagnostic details.
fn determinism_check(
    id: CheckId,
    payload: &[u8],
    stored: Option<&[u8]>,
    summary: &ValidationSummary,
    contract: &ExtractionContract,
) -> VerificationCheck {
    let Some(stored) = stored else {
        return VerificationCheck::failed(
            id,
            "the receipt records a verdict but the stored one is missing",
            "a validation report",
            "missing",
        );
    };
    if stored.len() > MAX_VERIFICATION_METADATA_BYTES {
        return VerificationCheck::failed(
            id,
            "the stored verdict exceeds the bounded verification metadata limit",
            format!("at most {MAX_VERIFICATION_METADATA_BYTES} bytes"),
            format!("{} bytes", stored.len()),
        );
    }
    let Ok(recorded) = serde_json::from_slice::<ValidationReport>(stored) else {
        return VerificationCheck::failed(
            id,
            "the stored verdict could not be parsed",
            "a validation report",
            "unreadable",
        );
    };
    let recorded_summary = ValidationSummary::from_report(&recorded);
    if recorded_summary != *summary {
        return VerificationCheck::failed(
            id,
            "the receipt's verdict summary differs from the stored validation report",
            summary_identity(summary),
            summary_identity(&recorded_summary),
        );
    }
    // Reproduce the original decision, not the wall clock at which somebody
    // happens to verify it. Freshness rules are time-sensitive, so using the
    // later verification instant would make honest evidence decay.
    let replayed = validate_payload(payload, contract, recorded.validated_at).report;
    if let Some(mismatch) = first_replay_mismatch(&recorded, &replayed) {
        return VerificationCheck::failed(id, mismatch.detail, mismatch.expected, mismatch.actual);
    }
    let recorded_codes = &recorded_summary.issue_codes;
    let detail = if recorded_codes.is_empty() {
        format!("{:?}, {} record(s)", replayed.status, replayed.record_count)
    } else {
        let mut detail = format!("{:?}, identical codes: ", replayed.status);
        push_comma_separated(&mut detail, recorded_codes.iter().map(|code| code.as_str()));
        detail
    };
    VerificationCheck::passed(id, detail)
}

/// Name the first observable difference in deterministic report order.
fn first_replay_mismatch(
    recorded: &ValidationReport,
    replayed: &ValidationReport,
) -> Option<ReplayMismatch> {
    if replayed.schema_version != recorded.schema_version {
        return Some(ReplayMismatch::new(
            "re-validating the same bytes produced a different report schema",
            &recorded.schema_version,
            &replayed.schema_version,
        ));
    }
    if replayed.contract_id != recorded.contract_id {
        return Some(ReplayMismatch::new(
            "re-validating the same bytes produced a different contract identity",
            &recorded.contract_id,
            &replayed.contract_id,
        ));
    }
    if replayed.status != recorded.status {
        return Some(ReplayMismatch::new(
            "re-validating the same bytes produced a different verdict",
            format!("{:?}", recorded.status),
            format!("{:?}", replayed.status),
        ));
    }
    if replayed.record_count != recorded.record_count {
        return Some(ReplayMismatch::new(
            "re-validating the same bytes produced a different record count",
            recorded.record_count.to_string(),
            replayed.record_count.to_string(),
        ));
    }
    if replayed.payload_bytes != recorded.payload_bytes {
        return Some(ReplayMismatch::new(
            "re-validating the same bytes produced a different payload size",
            recorded.payload_bytes.to_string(),
            replayed.payload_bytes.to_string(),
        ));
    }
    if replayed.payload_fingerprint != recorded.payload_fingerprint {
        return Some(ReplayMismatch::new(
            "re-validating the same bytes produced a different payload fingerprint",
            recorded.payload_fingerprint.short(16),
            replayed.payload_fingerprint.short(16),
        ));
    }
    if replayed.issues != recorded.issues {
        return Some(ReplayMismatch::new(
            "re-validating the same bytes produced different ordered diagnostics",
            issue_identity(recorded),
            issue_identity(replayed),
        ));
    }
    // The comparisons above make today's mismatches useful to an operator.
    // This whole-report guard makes a field added tomorrow fail closed until
    // its specific diagnostic is added here as well.
    (replayed != recorded).then(|| {
        ReplayMismatch::new(
            "re-validating the same bytes produced a different complete report",
            report_identity(recorded),
            report_identity(replayed),
        )
    })
}

struct ReplayMismatch {
    detail: &'static str,
    expected: String,
    actual: String,
}

impl ReplayMismatch {
    fn new(detail: &'static str, expected: impl Into<String>, actual: impl Into<String>) -> Self {
        Self {
            detail,
            expected: expected.into(),
            actual: actual.into(),
        }
    }
}

/// Compact identity for a bounded issue list; never copy its full remote text
/// into a verification mismatch.
fn issue_identity(report: &ValidationReport) -> String {
    let count = report.issues.len();
    json_fingerprint(&report.issues).map_or_else(
        |_| format!("{count} issue(s), not serializable"),
        |fingerprint| format!("{count} issue(s), sha256 {}", fingerprint.short(16)),
    )
}

/// Compact identity for the complete deterministic report.
fn report_identity(report: &ValidationReport) -> String {
    json_fingerprint(report).map_or_else(
        |_| "not serializable".to_owned(),
        |fingerprint| format!("sha256 {}", fingerprint.short(16)),
    )
}

/// Compact identity for the receipt-sized projection of a verdict.
fn summary_identity(summary: &ValidationSummary) -> String {
    json_fingerprint(summary).map_or_else(
        |_| "not serializable".to_owned(),
        |fingerprint| format!("sha256 {}", fingerprint.short(16)),
    )
}

/// Hash the exact compact JSON protocol without retaining its serialized form.
fn json_fingerprint<T: Serialize + ?Sized>(value: &T) -> Result<Fingerprint, serde_json::Error> {
    let mut writer = FingerprintWriter::new();
    serde_json::to_writer(&mut writer, value)?;
    Ok(writer.finish())
}

#[cfg(test)]
mod tests {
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
}
