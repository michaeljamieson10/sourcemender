//! Proof that a repair request came from this run's recorded rejection.

use super::evidence::{Evidence, ReceiptClaim};
use crate::heal::HealRequest;
use crate::receipt::RunReceipt;
use crate::text::comma_separated;
use crate::verify::{CheckId, VerificationCheck};

pub(super) fn verify_heal_request(
    request: &Evidence<HealRequest>,
    receipt: &RunReceipt,
) -> VerificationCheck {
    let recorded = receipt.heal_request_fingerprint;
    match (request, recorded) {
        (Evidence::Present(request), Some(recorded)) => {
            let actual = request.fingerprint();
            if actual != recorded {
                return VerificationCheck::failed(
                    CheckId::HealRequestFingerprint,
                    "the stored heal request does not re-derive its recorded fingerprint",
                    recorded.short(16),
                    actual.short(16),
                );
            }
            if let Err(mismatch) = verify_request_lineage(request, receipt) {
                return VerificationCheck::failed(
                    CheckId::HealRequestFingerprint,
                    mismatch.detail,
                    mismatch.expected,
                    mismatch.actual,
                );
            }
            if !request.prompt_is_derived_from_diagnosis() {
                return VerificationCheck::failed(
                    CheckId::HealRequestFingerprint,
                    "the heal prompt was not derived from its recorded diagnosis",
                    "the deterministic diagnosis-derived prompt",
                    "different bounded prompt",
                );
            }
            VerificationCheck::passed(
                CheckId::HealRequestFingerprint,
                format!("{}; bound to rejection and source", actual.short(16)),
            )
        }
        (parsed, recorded) => parsed.unusable(
            CheckId::HealRequestFingerprint,
            ReceiptClaim::from_recorded(recorded.is_some()),
            "this run requested no repair",
        ),
    }
}

/// Prove that fields outside the v1 request fingerprint still describe the
/// rejection and source this receipt records.
///
/// Widening the stable fingerprint would invalidate v1 evidence. This
/// explicit lineage check closes the same gap without changing that persisted
/// identity format.
fn verify_request_lineage(
    request: &HealRequest,
    receipt: &RunReceipt,
) -> Result<(), RequestMismatch> {
    let summary = receipt
        .initial_validation
        .as_ref()
        .filter(|summary| !summary.status.passed())
        .ok_or_else(|| RequestMismatch::missing("a failed initial validation"))?;
    if request.contract_id != receipt.contract_id {
        return Err(RequestMismatch::new(
            "the heal request names a different extraction contract",
            receipt.contract_id.as_str(),
            request.contract_id.as_str(),
        ));
    }
    let Some(collector) = receipt.collector_id.as_ref() else {
        return Err(RequestMismatch::missing("the receipt's collector identity"));
    };
    if request.collector_id != *collector {
        return Err(RequestMismatch::new(
            "the heal request names a different collector",
            collector.as_str(),
            request.collector_id.as_str(),
        ));
    }
    let request_source_fingerprint = request.verify_url.fingerprint();
    if request_source_fingerprint != receipt.source_url_fingerprint {
        return Err(RequestMismatch::new(
            "the heal request verifies against a different source URL",
            receipt.source_url_fingerprint.short(16),
            request_source_fingerprint.short(16),
        ));
    }
    if !request
        .verify_url
        .display_origin_matches(&receipt.source_origin)
    {
        return Err(RequestMismatch::new(
            "the heal request source does not match the receipt's displayed origin",
            receipt.source_origin.as_str(),
            request.verify_url.display_origin(),
        ));
    }
    if !request
        .failing_fields
        .iter()
        .map(|field| field.as_str())
        .eq(summary.failing_fields.iter().map(String::as_str))
    {
        return Err(RequestMismatch::new(
            "the heal request does not name the fields in the recorded rejection",
            summary.failing_fields.join(", "),
            comma_separated(request.failing_fields.iter().map(|field| field.as_str())),
        ));
    }
    if request.issue_codes != summary.issue_codes {
        return Err(RequestMismatch::new(
            "the heal request does not carry the recorded rejection codes",
            issue_codes(&summary.issue_codes),
            issue_codes(&request.issue_codes),
        ));
    }
    if !(receipt.started_at..=receipt.completed_at).contains(&request.requested_at) {
        return Err(RequestMismatch::new(
            "the heal request timestamp falls outside the recorded run",
            format!("{} through {}", receipt.started_at, receipt.completed_at),
            request.requested_at.to_string(),
        ));
    }

    Ok(())
}

struct RequestMismatch {
    detail: &'static str,
    expected: String,
    actual: String,
}

impl RequestMismatch {
    fn new(detail: &'static str, expected: impl Into<String>, actual: impl Into<String>) -> Self {
        Self {
            detail,
            expected: expected.into(),
            actual: actual.into(),
        }
    }

    fn missing(expected: &'static str) -> Self {
        Self::new(
            "the receipt cannot establish what triggered the heal request",
            expected,
            "missing",
        )
    }
}

fn issue_codes(codes: &[crate::issue::IssueCode]) -> String {
    comma_separated(codes.iter().map(|code| code.as_str()))
}
