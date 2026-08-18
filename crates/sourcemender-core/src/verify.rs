//! Independent verification of a persisted run.
//!
//! A receipt that only its own author can check is a claim, not evidence. This
//! module re-reads the bytes a run left behind and re-derives every registered
//! identity in the collection, repair, and accepted-document chain: each
//! payload is re-hashed, each heal fingerprint is recomputed from its own
//! contents, and the approval is re-checked against the proposal it names.
//!
//! The load-bearing check is [`CheckId::Validation1Determinism`]: the stored
//! collector payload is fed back through the *same* deterministic validator,
//! and the verdict must come out byte-identical to the one recorded at the
//! time. That is what makes "the gate is deterministic" a demonstrable
//! property rather than a sentence in a README — anyone can run it, and
//! editing any artifact the receipt claims makes a named check fail.

use sourcemender_foundation::{Fingerprint, FingerprintWriter, UtcTimestamp};

use crate::contract::ExtractionContract;
use crate::receipt::{RunMode, RunReceipt, ValidationSummary};
use crate::validate::{validate_payload, ValidationReport, ValidationStatus, MAX_PAYLOAD_BYTES};

mod check;
mod collection;
mod repair;
mod report;

pub use check::{CheckId, CheckStatus, VerificationCheck};
use collection::{verify_initial, verify_repaired};
use repair::verify_repair_chain;
pub use report::{VerificationReport, VERIFICATION_SCHEMA_VERSION};

/// Largest structured proof artifact admitted to JSON parsing.
///
/// Raw collector payloads retain the validator's separate 16 MiB ceiling. The
/// Bright Data response is hashed exactly, then only its bounded envelope
/// metadata is parsed to bind it to the admitted proposal.
pub const MAX_VERIFICATION_METADATA_BYTES: usize = 4 * 1024 * 1024;

const _: () = assert!(
    crate::receipt::MAX_RECEIPT_BYTES <= MAX_VERIFICATION_METADATA_BYTES,
    "receipt encoding must never exceed the verifier's admission ceiling"
);

/// The bytes a run left on disk. The caller reads files; this module stays pure.
#[derive(Clone, Copy, Debug, Default)]
pub struct RunEvidence<'a> {
    /// Serialized receipt that states the run's claims.
    pub receipt_bytes: &'a [u8],
    /// Initial collector payload, when the run recorded one.
    pub collect_1: Option<&'a [u8]>,
    /// Stored deterministic verdict for the initial payload.
    pub validation_1: Option<&'a [u8]>,
    /// Repair request derived from the initial rejection.
    pub heal_request: Option<&'a [u8]>,
    /// Raw envelope stored as the Bright Data heal response.
    pub heal_response: Option<&'a [u8]>,
    /// Admitted proposal derived from the Bright Data response.
    pub heal_proposal: Option<&'a [u8]>,
    /// Operator decision bound to the proposal.
    pub approval: Option<&'a [u8]>,
    /// Collector payload returned after an approved repair.
    pub collect_2: Option<&'a [u8]>,
    /// Stored deterministic verdict for the repaired payload.
    pub validation_2: Option<&'a [u8]>,
    /// Accepted canonical document, when the run produced one.
    pub document: Option<&'a [u8]>,
}

/// Re-derive every identity in a run from the bytes it left behind.
///
/// `contract` must be the contract the run declared; the caller resolves it
/// from the receipt so a mismatched contract cannot silently "verify".
/// An unreadable or oversized receipt becomes a failed `receipt.schema` report
/// rather than an exception; the report pass predicate also requires the full
/// registered check sequence, so that diagnostic-only report cannot pass.
#[must_use]
pub fn verify_run(
    evidence: &RunEvidence<'_>,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> VerificationReport {
    if evidence.receipt_bytes.len() > MAX_VERIFICATION_METADATA_BYTES {
        return unreadable_receipt_report(
            now,
            "the receipt exceeds the bounded verification metadata limit",
            format!("{} bytes", evidence.receipt_bytes.len()),
        );
    }
    let Some(receipt) = serde_json::from_slice::<RunReceipt>(evidence.receipt_bytes).ok() else {
        return unreadable_receipt_report(now, "the receipt could not be parsed", "unreadable");
    };

    let mut checks = Vec::with_capacity(CheckId::all().len());
    checks.extend(verify_receipt(&receipt, evidence.receipt_bytes));
    checks.extend(verify_initial(
        evidence.collect_1,
        evidence.validation_1,
        receipt.initial_validation.as_ref(),
        contract,
    ));
    checks.extend(verify_repair_chain(evidence, &receipt));
    checks.push(verify_heal_round_budget(&receipt));
    checks.extend(verify_repaired(
        evidence.collect_2,
        evidence.validation_2,
        receipt.final_validation.as_ref(),
        contract,
    ));
    checks.push(verify_schema_stability(&receipt));
    checks.push(verify_document(evidence, &receipt, contract));

    VerificationReport {
        schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
        run_id: receipt.run_id.as_str().to_owned(),
        mode: receipt.mode,
        checks,
        verified_at: now,
    }
}

fn unreadable_receipt_report(
    now: UtcTimestamp,
    detail: impl AsRef<str>,
    actual: impl AsRef<str>,
) -> VerificationReport {
    VerificationReport {
        schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
        run_id: String::new(),
        mode: RunMode::Unknown,
        checks: vec![VerificationCheck::failed(
            CheckId::ReceiptSchema,
            detail.as_ref(),
            format!(
                "{} (at most {MAX_VERIFICATION_METADATA_BYTES} bytes)",
                crate::receipt::RECEIPT_SCHEMA_VERSION
            ),
            actual.as_ref(),
        )],
        verified_at: now,
    }
}

fn verify_receipt(receipt: &RunReceipt, receipt_bytes: &[u8]) -> [VerificationCheck; 2] {
    let schema = if let Some(problem) = receipt.shape_problem() {
        VerificationCheck::failed(
            CheckId::ReceiptSchema,
            problem,
            "a current, internally coherent receipt",
            &receipt.schema_version,
        )
    } else {
        VerificationCheck::passed(CheckId::ReceiptSchema, receipt.schema_version.as_str())
    };

    let privacy = match RunReceipt::verify_privacy(receipt_bytes) {
        Ok(()) => VerificationCheck::passed(
            CheckId::ReceiptPrivacy,
            "no credential-shaped text and no private absolute path",
        ),
        Err(error) => VerificationCheck::failed(
            CheckId::ReceiptPrivacy,
            error.to_string(),
            "clean",
            "leaked",
        ),
    };

    [schema, privacy]
}

fn verify_heal_round_budget(receipt: &RunReceipt) -> VerificationCheck {
    if receipt.heal_rounds > receipt.max_heal_rounds {
        return VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "more repair rounds than the budget allows",
            receipt.max_heal_rounds.to_string(),
            receipt.heal_rounds.to_string(),
        );
    }
    let claims_repair = receipt.heal_request_fingerprint.is_some()
        || receipt.heal_proposal_fingerprint.is_some()
        || receipt.approval.is_some()
        || receipt.final_validation.is_some();
    if receipt.heal_rounds == 0 && claims_repair {
        return VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "the receipt claims repair evidence but records zero repair rounds",
            "at least 1 round",
            "0 rounds",
        );
    }
    if receipt.heal_rounds > 0 && receipt.heal_request_fingerprint.is_none() {
        return VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "the receipt records a repair round without its request identity",
            "a heal request fingerprint",
            "missing",
        );
    }

    VerificationCheck::passed(
        CheckId::HealRoundBudget,
        format!(
            "{} of {} round(s)",
            receipt.heal_rounds, receipt.max_heal_rounds
        ),
    )
}

fn verify_schema_stability(receipt: &RunReceipt) -> VerificationCheck {
    match (
        receipt.initial_validation.as_ref(),
        receipt.final_validation.as_ref(),
    ) {
        (Some(initial), Some(final_validation)) => {
            if initial.contract_id == receipt.contract_id
                && final_validation.contract_id == receipt.contract_id
            {
                VerificationCheck::passed(CheckId::SchemaStability, receipt.contract_id.as_str())
            } else {
                VerificationCheck::failed(
                    CheckId::SchemaStability,
                    "the receipt and before/after verdicts do not name one contract",
                    &receipt.contract_id,
                    format!(
                        "initial={}, final={}",
                        initial.contract_id, final_validation.contract_id
                    ),
                )
            }
        }
        _ => VerificationCheck::skipped(
            CheckId::SchemaStability,
            "this run has no before/after pair",
        ),
    }
}

fn verify_document(
    evidence: &RunEvidence<'_>,
    receipt: &RunReceipt,
    contract: &ExtractionContract,
) -> VerificationCheck {
    let Some(recorded_fingerprint) = receipt.document_fingerprint else {
        return VerificationCheck::skipped(
            CheckId::DocumentFingerprint,
            "no document fingerprint was recorded",
        );
    };
    let Some(document) = evidence.document else {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the receipt records this identity but the artifact is missing",
            "the artifact on disk",
            "missing",
        );
    };
    if document.len() > MAX_PAYLOAD_BYTES {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the accepted document exceeds the validation byte limit",
            format!("at most {MAX_PAYLOAD_BYTES} bytes"),
            format!("{} bytes", document.len()),
        );
    }

    let actual_fingerprint = Fingerprint::sha256(document);
    if actual_fingerprint != recorded_fingerprint {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the accepted document does not hash to the recorded value",
            recorded_fingerprint.short(16),
            actual_fingerprint.short(16),
        );
    }

    let Some(source) = document_source(evidence, receipt) else {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the receipt records a document without the passing collection that produced it",
            "a passing validation and its payload",
            "missing",
        );
    };
    if source.summary.status != ValidationStatus::Passed {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the receipt records a document for a rejected collection",
            "a passing validation",
            "failed",
        );
    }
    if source.stored_validation.len() > MAX_VERIFICATION_METADATA_BYTES {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the document's stored validation report exceeds the bounded metadata limit",
            format!("at most {MAX_VERIFICATION_METADATA_BYTES} bytes"),
            format!("{} bytes", source.stored_validation.len()),
        );
    }
    let Ok(recorded_validation) =
        serde_json::from_slice::<ValidationReport>(source.stored_validation)
    else {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the document's stored validation report could not be parsed",
            "a validation report",
            "unreadable",
        );
    };
    let Some(reconstructed) =
        validate_payload(source.payload, contract, recorded_validation.validated_at).document
    else {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "re-validating the document's source payload did not admit a document",
            "an admitted document",
            "none",
        );
    };
    let Ok(comparison) = compare_canonical_json(document, &reconstructed) else {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the reconstructed document could not be encoded",
            "canonical JSON",
            "encoding failed",
        );
    };
    if !comparison.identical {
        return VerificationCheck::failed(
            CheckId::DocumentFingerprint,
            "the accepted document was not derived from the admitted collector payload",
            comparison.fingerprint.short(16),
            actual_fingerprint.short(16),
        );
    }

    VerificationCheck::passed(
        CheckId::DocumentFingerprint,
        format!("{}; reconstructed exactly", actual_fingerprint.short(16)),
    )
}

/// Stream canonical JSON into both a digest and an exact comparison against
/// stored bytes, avoiding a second payload-sized allocation during replay.
fn compare_canonical_json(
    stored: &[u8],
    value: &impl serde::Serialize,
) -> Result<CanonicalJsonComparison, serde_json::Error> {
    let mut writer = CanonicalJsonComparator::new(stored);
    serde_json::to_writer(&mut writer, value)?;
    Ok(writer.finish())
}

struct CanonicalJsonComparison {
    fingerprint: Fingerprint,
    identical: bool,
}

struct CanonicalJsonComparator<'a> {
    stored: &'a [u8],
    identical: bool,
    fingerprint: FingerprintWriter,
}

impl<'a> CanonicalJsonComparator<'a> {
    fn new(stored: &'a [u8]) -> Self {
        Self {
            stored,
            identical: true,
            fingerprint: FingerprintWriter::new(),
        }
    }

    fn finish(self) -> CanonicalJsonComparison {
        let identical = self.identical && self.fingerprint.bytes_written() == self.stored.len();
        CanonicalJsonComparison {
            fingerprint: self.fingerprint.finish(),
            identical,
        }
    }
}

impl std::io::Write for CanonicalJsonComparator<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let start = self.fingerprint.bytes_written();
        self.fingerprint.update(bytes);
        if self.identical {
            let end = self.fingerprint.bytes_written();
            self.identical = self.stored.get(start..end) == Some(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The three same-round inputs needed to reconstruct an accepted document.
struct DocumentSource<'a> {
    payload: &'a [u8],
    stored_validation: &'a [u8],
    summary: &'a ValidationSummary,
}

/// Choose the collection that can legitimately produce the accepted document.
///
/// A repaired run uses its final collection. A happy-path run has no final
/// collection and uses the initial one. Keeping that choice here prevents the
/// hash check from accidentally proving a document against the wrong round.
fn document_source<'a>(
    evidence: &'a RunEvidence<'a>,
    receipt: &'a RunReceipt,
) -> Option<DocumentSource<'a>> {
    if let Some(summary) = receipt.final_validation.as_ref() {
        return Some(DocumentSource {
            payload: evidence.collect_2?,
            stored_validation: evidence.validation_2?,
            summary,
        });
    }
    Some(DocumentSource {
        payload: evidence.collect_1?,
        stored_validation: evidence.validation_1?,
        summary: receipt.initial_validation.as_ref()?,
    })
}

#[cfg(test)]
mod tests;
