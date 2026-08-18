//! Proof that the accepted document came from the admitted collection.

use sourcemender_foundation::{Fingerprint, FingerprintWriter};

use super::{CheckId, RunEvidence, VerificationCheck, MAX_VERIFICATION_METADATA_BYTES};
use crate::contract::ExtractionContract;
use crate::receipt::{RunReceipt, ValidationSummary};
use crate::validate::{validate_payload, ValidationReport, ValidationStatus, MAX_PAYLOAD_BYTES};

pub(super) fn verify_document(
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
pub(super) fn compare_canonical_json(
    stored: &[u8],
    value: &impl serde::Serialize,
) -> Result<CanonicalJsonComparison, serde_json::Error> {
    let mut writer = CanonicalJsonComparator::new(stored);
    serde_json::to_writer(&mut writer, value)?;
    Ok(writer.finish())
}

pub(super) struct CanonicalJsonComparison {
    pub(super) fingerprint: Fingerprint,
    pub(super) identical: bool,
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
