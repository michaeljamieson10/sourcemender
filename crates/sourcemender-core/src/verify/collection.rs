//! Fingerprint and deterministic-validation replay for collector payloads.

use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use super::{missing_bytes, CheckId, VerificationCheck};
use crate::contract::ExtractionContract;
use crate::receipt::ValidationSummary;
use crate::validate::{validate_payload, ValidationReport};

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
    now: UtcTimestamp,
) -> [VerificationCheck; 2] {
    verify_collection(
        CollectionCheckSpec::INITIAL,
        payload,
        stored_validation,
        summary,
        contract,
        now,
    )
}

/// Verify the repaired collector payload and replay its recorded verdict.
pub(super) fn verify_repaired(
    payload: Option<&[u8]>,
    stored_validation: Option<&[u8]>,
    summary: Option<&ValidationSummary>,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> [VerificationCheck; 2] {
    verify_collection(
        CollectionCheckSpec::REPAIRED,
        payload,
        stored_validation,
        summary,
        contract,
        now,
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
    now: UtcTimestamp,
) -> [VerificationCheck; 2] {
    let claimed = summary.is_some();
    let fingerprint = match (payload, summary) {
        (Some(bytes), Some(summary)) => {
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
        _ => missing_bytes(
            spec.fingerprint_id,
            payload.is_some(),
            claimed,
            spec.missing_detail,
        ),
    };
    let determinism = determinism_check(
        spec.determinism_id,
        payload.unwrap_or_default(),
        stored_validation,
        claimed,
        contract,
        now,
    );

    [fingerprint, determinism]
}

/// Re-run the deterministic validator and compare against what was recorded.
///
/// This is the check that proves determinism: same bytes, same contract, same
/// verdict — including the exact set of issue codes.
fn determinism_check(
    id: CheckId,
    payload: &[u8],
    stored: Option<&[u8]>,
    claimed: bool,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> VerificationCheck {
    let Some(stored) = stored else {
        return if claimed {
            VerificationCheck::failed(
                id,
                "the receipt records a verdict but the stored one is missing",
                "a validation report",
                "missing",
            )
        } else {
            VerificationCheck::skipped(id, "no stored verdict to compare against")
        };
    };
    let Ok(recorded) = serde_json::from_slice::<ValidationReport>(stored) else {
        return VerificationCheck::failed(
            id,
            "the stored verdict could not be parsed",
            "a validation report",
            "unreadable",
        );
    };
    let replayed = validate_payload(payload, contract, now).report;
    if replayed.status != recorded.status {
        return VerificationCheck::failed(
            id,
            "re-validating the same bytes produced a different verdict",
            format!("{:?}", recorded.status),
            format!("{:?}", replayed.status),
        );
    }
    let recorded_codes = recorded.codes();
    let replayed_codes = replayed.codes();
    if recorded_codes != replayed_codes {
        return VerificationCheck::failed(
            id,
            "re-validating the same bytes produced different issue codes",
            format!("{recorded_codes:?}"),
            format!("{replayed_codes:?}"),
        );
    }
    if replayed.record_count != recorded.record_count {
        return VerificationCheck::failed(
            id,
            "re-validating the same bytes produced a different record count",
            recorded.record_count.to_string(),
            replayed.record_count.to_string(),
        );
    }
    VerificationCheck::passed(
        id,
        if recorded_codes.is_empty() {
            format!("{:?}, {} record(s)", replayed.status, replayed.record_count)
        } else {
            format!(
                "{:?}, identical codes: {}",
                replayed.status,
                recorded_codes
                    .iter()
                    .map(|code| code.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
    )
}
