//! Independent verification of a persisted run.
//!
//! A receipt that only its own author can check is a claim, not evidence. This
//! module re-reads the bytes a run left behind and re-derives every identity
//! from scratch: each payload is re-hashed, each heal fingerprint is
//! recomputed from its own contents, and the approval is re-checked against
//! the proposal it names.
//!
//! The load-bearing check is [`CheckId::Validation1Determinism`]: the stored
//! collector payload is fed back through the *same* deterministic validator,
//! and the verdict must come out byte-identical to the one recorded at the
//! time. That is what makes "the gate is deterministic" a demonstrable
//! property rather than a sentence in a README — anyone can run it, and
//! editing any evidence file makes a named check fail.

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
    /// The raw envelope Bright Data returned for the heal.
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
mod tests {
    use super::*;
    use crate::heal::{HealProposal, HealRequest};
    use crate::receipt::{ApprovalRecord, RunMode, ValidationSummary};
    use crate::run::{RunId, RunJournal, RunState};
    use crate::validate::validate_payload;
    use crate::{BinarySource, SourceUrl};
    use serde_json::json;

    fn now() -> UtcTimestamp {
        UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()
    }

    fn contract() -> ExtractionContract {
        ExtractionContract::hardware_grade()
    }

    fn broken_payload() -> Vec<u8> {
        serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T11:59:00Z"
        }]))
        .unwrap()
    }

    fn repaired_payload() -> Vec<u8> {
        serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "submission_deadline": "2026-08-23T23:59:59Z",
            "prize_type": "hardware",
            "hardware_prize": "NVIDIA DGX Spark",
            "source_evidence": [{
                "field": "hardware_prize",
                "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                "source_excerpt": "NVIDIA DGX Spark"
            }],
            "extracted_at": "2026-08-17T11:59:00Z"
        }]))
        .unwrap()
    }

    #[test]
    fn canonical_document_comparison_streams_the_exact_json_protocol() {
        let value = json!({"records": [{"title": "GPU café"}], "count": 1});
        let canonical = serde_json::to_vec(&value).unwrap();

        let identical = compare_canonical_json(&canonical, &value).unwrap();
        assert!(identical.identical);
        assert_eq!(identical.fingerprint, Fingerprint::sha256(&canonical));

        let mut changed = canonical.clone();
        changed[0] = b'[';
        assert!(!compare_canonical_json(&changed, &value).unwrap().identical);
        assert!(
            !compare_canonical_json(&canonical[..canonical.len() - 1], &value)
                .unwrap()
                .identical
        );
    }

    /// Build a complete, self-consistent healed run the way the CLI would.
    struct Fixture {
        receipt: Vec<u8>,
        collect_1: Vec<u8>,
        validation_1: Vec<u8>,
        heal_request: Vec<u8>,
        heal_response: Vec<u8>,
        heal_proposal: Vec<u8>,
        approval: Vec<u8>,
        collect_2: Vec<u8>,
        validation_2: Vec<u8>,
        document: Option<Vec<u8>>,
    }

    fn fixture() -> Fixture {
        fixture_with(repaired_payload(), RunState::Accepted)
    }

    fn fixture_with(collect_2: Vec<u8>, final_state: RunState) -> Fixture {
        let contract = contract();
        let collect_1 = broken_payload();
        let report_1 = validate_payload(&collect_1, &contract, now()).report;
        let outcome_2 = validate_payload(&collect_2, &contract, now());
        let report_2 = outcome_2.report.clone();
        let document = outcome_2
            .document
            .and_then(|document| document.to_canonical_json().ok());

        let url = SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap();
        let collector = crate::CollectorId::parse("c_sourcemenderdemo01").unwrap();
        let request =
            HealRequest::from_report(&report_1, &contract, collector.clone(), url.clone(), now())
                .unwrap()
                .unwrap();
        let response = b"{\"status\":\"awaiting_approval\"}";
        let proposal = HealProposal {
            collector_id: collector.clone(),
            status: "awaiting_approval".to_owned(),
            next_step: None,
            response_fingerprint: Fingerprint::sha256(response),
            request_fingerprint: request.fingerprint(),
            proposed_at: now(),
        };
        let approval = ApprovalRecord {
            decision: crate::ApprovalDecision::Approve,
            proposal_fingerprint: proposal.fingerprint(),
            decided_at: now(),
            auto_approved: false,
        };

        let mut journal = RunJournal::new(
            RunId::parse("run-20260817-120000").unwrap(),
            &contract.contract_id,
            &url,
            true,
            now(),
        );
        journal.state = final_state;
        journal.heal_rounds = 1;
        journal.collector_id = Some(collector);
        let mut receipt = RunReceipt::from_journal(&journal, RunMode::Fixture, BinarySource::Npx);
        receipt.initial_validation = Some(ValidationSummary::from_report(&report_1));
        receipt.final_validation = Some(ValidationSummary::from_report(&report_2));
        receipt.heal_request_fingerprint = Some(request.fingerprint());
        receipt.heal_proposal_fingerprint = Some(proposal.fingerprint());
        receipt.approval = Some(approval.clone());
        receipt.heal_rounds = 1;
        receipt.document_fingerprint = document.as_deref().map(Fingerprint::sha256);

        Fixture {
            receipt: receipt.to_canonical_json().unwrap(),
            collect_1,
            validation_1: serde_json::to_vec(&report_1).unwrap(),
            heal_request: serde_json::to_vec(&request).unwrap(),
            heal_response: response.to_vec(),
            heal_proposal: serde_json::to_vec(&proposal).unwrap(),
            approval: serde_json::to_vec(&approval).unwrap(),
            collect_2,
            validation_2: serde_json::to_vec(&report_2).unwrap(),
            document,
        }
    }

    fn evidence(fixture: &Fixture) -> RunEvidence<'_> {
        RunEvidence {
            receipt_bytes: &fixture.receipt,
            collect_1: Some(&fixture.collect_1),
            validation_1: Some(&fixture.validation_1),
            heal_request: Some(&fixture.heal_request),
            heal_response: Some(&fixture.heal_response),
            heal_proposal: Some(&fixture.heal_proposal),
            approval: Some(&fixture.approval),
            collect_2: Some(&fixture.collect_2),
            validation_2: Some(&fixture.validation_2),
            document: fixture.document.as_deref(),
        }
    }

    fn status_of(report: &VerificationReport, id: CheckId) -> CheckStatus {
        report
            .checks
            .iter()
            .find(|check| check.id == id)
            .unwrap_or_else(|| panic!("{id} was not checked"))
            .status
    }

    /// Coordinate an attempted request rewrite with its receipt claim. The
    /// verifier must still compare semantic scope with the original rejection.
    fn rewrite_request_claim(fixture: &mut Fixture, rewrite: fn(&mut HealRequest)) {
        let mut request: HealRequest = serde_json::from_slice(&fixture.heal_request).unwrap();
        rewrite(&mut request);
        let request_fingerprint = request.fingerprint();
        fixture.heal_request = serde_json::to_vec(&request).unwrap();

        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.heal_request_fingerprint = Some(request_fingerprint);
        fixture.receipt = receipt.to_canonical_json().unwrap();
    }

    struct RequestClaimRewrite {
        scope: &'static str,
        apply: fn(&mut HealRequest),
    }

    /// The proposal summarises a remote response. Re-deriving the proposal's own
    /// fingerprint proves only that the proposal is internally consistent — it
    /// says nothing about whether the stored response is the one it came from.
    #[test]
    fn swapping_the_stored_bright_data_response_is_caught() {
        let fixture = fixture();
        let mut tampered = evidence(&fixture);
        let other = br#"{"status":"awaiting_approval","note":"a different job"}"#;
        tampered.heal_response = Some(other);

        let report = verify_run(&tampered, &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealResponseFingerprint),
            CheckStatus::Failed,
            "the proposal must be anchored to the bytes it summarises"
        );
        assert!(!report.passed());
        // The proposal is still internally consistent, which is exactly why this
        // needed its own check.
        assert_eq!(
            status_of(&report, CheckId::HealProposalFingerprint),
            CheckStatus::Passed
        );
    }

    #[test]
    fn proposal_hints_outside_the_legacy_fingerprint_still_bind_to_the_response() {
        let mut fixture = fixture();
        let mut proposal: HealProposal = serde_json::from_slice(&fixture.heal_proposal).unwrap();
        proposal.next_step = Some("apply a different change".to_owned());
        // Historical compatibility keeps next_step outside proposal.fingerprint().
        // The response check must therefore bind it to the hashed envelope.
        fixture.heal_proposal = serde_json::to_vec(&proposal).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealProposalFingerprint),
            CheckStatus::Passed
        );
        assert_eq!(
            status_of(&report, CheckId::HealResponseFingerprint),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn response_metadata_mismatches_are_bounded_at_the_comparison_row() {
        let mut fixture = fixture();
        let response = serde_json::to_vec(&json!({
            "status": "x".repeat(1_000_000),
            "next_step": "review and approve"
        }))
        .unwrap();
        let mut proposal: HealProposal = serde_json::from_slice(&fixture.heal_proposal).unwrap();
        proposal.response_fingerprint = Fingerprint::sha256(&response);
        fixture.heal_response = response;
        fixture.heal_proposal = serde_json::to_vec(&proposal).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        let check = report
            .checks
            .iter()
            .find(|check| check.id == CheckId::HealResponseFingerprint)
            .expect("the response proof obligation is registered");

        assert_eq!(check.status, CheckStatus::Failed);
        assert!(check
            .expected
            .as_deref()
            .is_some_and(|value| value.chars().count() <= 512 && value.ends_with('…')));
    }

    #[test]
    fn a_hash_consistent_but_non_json_heal_response_still_fails() {
        let mut fixture = fixture();
        let response = b"not a JSON envelope".to_vec();
        let mut proposal: HealProposal = serde_json::from_slice(&fixture.heal_proposal).unwrap();
        proposal.response_fingerprint = Fingerprint::sha256(&response);
        fixture.heal_response = response;
        fixture.heal_proposal = serde_json::to_vec(&proposal).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        let check = report
            .checks
            .iter()
            .find(|check| check.id == CheckId::HealResponseFingerprint)
            .expect("the response proof obligation is registered");

        assert_eq!(check.status, CheckStatus::Failed);
        assert!(check.detail.contains("not readable JSON"));
        assert!(!report.passed());
    }

    #[test]
    fn heal_response_metadata_preserves_the_live_adapters_projection() {
        let cases = [
            (b"{}".to_vec(), "unknown", None),
            (b"[]".to_vec(), "unknown", None),
            (br#"{"status":17,"next_step":[]}"#.to_vec(), "unknown", None),
            (
                br#"{"status":"old","status":"done","next_step":"old","next_step":"review"}"#
                    .to_vec(),
                "done",
                Some("review"),
            ),
        ];

        for (response, status, next_step) in cases {
            let mut fixture = fixture();
            let mut proposal: HealProposal =
                serde_json::from_slice(&fixture.heal_proposal).unwrap();
            proposal.response_fingerprint = Fingerprint::sha256(&response);
            proposal.status = status.to_owned();
            proposal.next_step = next_step.map(str::to_owned);
            fixture.heal_response = response;
            fixture.heal_proposal = serde_json::to_vec(&proposal).unwrap();

            let report = verify_run(&evidence(&fixture), &contract(), now());
            assert_eq!(
                status_of(&report, CheckId::HealResponseFingerprint),
                CheckStatus::Passed,
                "status={status:?}, next_step={next_step:?}"
            );
        }
    }

    /// Deleting evidence is the easiest tamper there is, so an artifact the
    /// receipt vouches for must fail when it is gone — never quietly downgrade
    /// to "not applicable".
    #[test]
    fn deleting_the_stored_response_fails_rather_than_skipping() {
        let fixture = fixture();
        let mut missing = evidence(&fixture);
        missing.heal_response = None;
        let report = verify_run(&missing, &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealResponseFingerprint),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn deleting_the_whole_repair_trail_fails_every_check_that_vouched_for_it() {
        let fixture = fixture();
        let stripped = RunEvidence {
            receipt_bytes: &fixture.receipt,
            collect_1: Some(&fixture.collect_1),
            validation_1: Some(&fixture.validation_1),
            collect_2: Some(&fixture.collect_2),
            validation_2: Some(&fixture.validation_2),
            ..RunEvidence::default()
        };
        let report = verify_run(&stripped, &contract(), now());
        for id in [
            CheckId::HealRequestFingerprint,
            CheckId::HealResponseFingerprint,
            CheckId::HealProposalFingerprint,
            CheckId::HealProposalAnswersRequest,
            CheckId::ApprovalBinding,
        ] {
            assert_eq!(status_of(&report, id), CheckStatus::Failed, "{id}");
        }
        assert!(!report.passed());
    }

    #[test]
    fn evidence_that_no_longer_parses_fails_rather_than_skipping() {
        let fixture = fixture();
        let mut corrupted = evidence(&fixture);
        corrupted.approval = Some(b"{ this is not json");
        let report = verify_run(&corrupted, &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ApprovalBinding),
            CheckStatus::Failed
        );
    }

    /// The case a live run actually produced: the approval went through, the
    /// collector ran again, and it returned byte-identical broken data.
    ///
    /// The evidence is honest, so every check still verifies — but nothing in
    /// the verification may read as "the repair worked".
    #[test]
    fn a_repair_that_changed_nothing_verifies_without_claiming_it_worked() {
        let fixture = fixture_with(broken_payload(), RunState::ValidationFailed);
        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(report.passed(), "unexpected failures: {:?}", report.checks);

        // Contract identity held, and that is all this check ever asserted.
        assert_eq!(
            status_of(&report, CheckId::SchemaStability),
            CheckStatus::Passed
        );
        for check in &report.checks {
            let title = check.id.title().to_ascii_lowercase();
            assert!(
                !title.contains("recorded pass") && !title.contains("satisfies"),
                "{} promises an outcome it does not test",
                check.id
            );
        }

        let receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        assert!(
            !receipt.proves_live_self_heal(),
            "a repair that fixed nothing is not evidence of a self-heal"
        );
    }

    #[test]
    fn an_untampered_run_verifies_end_to_end() {
        let fixture = fixture();
        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(report.passed(), "unexpected failures: {:?}", report.checks);
        let (passed, failed, _) = report.counts();
        assert_eq!(failed, 0);
        assert!(passed >= 10, "only {passed} checks ran");
    }

    #[test]
    fn a_partial_or_reordered_verification_report_never_passes() {
        let fixture = fixture();
        let mut report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(report.passed());

        let last = report.checks.pop().unwrap();
        assert!(!report.passed(), "a truncated registry passed vacuously");
        assert_eq!(report.counts().1, 1);
        assert!(report.headline().contains("FAILED"));

        report.checks.push(last);
        report.checks.swap(0, 1);
        assert!(
            !report.passed(),
            "a reordered registry was treated as current"
        );

        report.checks.swap(0, 1);
        report.schema_version = "sourcemender.research-verification.v0".to_owned();
        assert!(
            !report.passed(),
            "an obsolete report schema was treated as current"
        );
    }

    #[test]
    fn structurally_inconsistent_check_rows_never_pass() {
        let fixture = fixture();
        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(report.passed());

        let mut mislabelled = report.clone();
        mislabelled.checks[0].title = "A nicer claim than this check proves".to_owned();
        assert!(!mislabelled.passed());

        let mut context_on_pass = report.clone();
        context_on_pass.checks[0].expected = Some("forged context".to_owned());
        assert!(!context_on_pass.passed());
        assert_eq!(context_on_pass.counts().1, 1);

        let mut blank = report;
        blank.checks[0].detail.clear();
        assert!(!blank.passed());
    }

    #[test]
    fn persisted_reports_cannot_exceed_the_registered_check_budget() {
        let fixture = fixture();
        let report = verify_run(&evidence(&fixture), &contract(), now());
        let mut encoded = serde_json::to_value(&report).unwrap();
        let extra = encoded["checks"][0].clone();
        encoded["checks"].as_array_mut().unwrap().push(extra);

        assert!(serde_json::from_value::<VerificationReport>(encoded).is_err());

        let mut missing_run = report;
        missing_run.run_id.clear();
        assert!(!missing_run.passed());
    }

    #[test]
    fn a_receipt_with_the_wrong_schema_fails_its_named_check() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.schema_version = "sourcemender.research-receipt.v999".to_owned();
        fixture.receipt = serde_json::to_vec_pretty(&receipt).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ReceiptSchema),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn contradictory_top_level_receipt_claims_fail_the_schema_check() {
        let baseline: RunReceipt = serde_json::from_slice(&fixture().receipt).unwrap();
        let mut receipts = Vec::new();

        let mut unknown_mode = baseline.clone();
        unknown_mode.mode = RunMode::Unknown;
        receipts.push(unknown_mode);

        let mut reversed_clock = baseline.clone();
        reversed_clock.started_at = UtcTimestamp::parse("2026-08-17T12:00:01Z").unwrap();
        receipts.push(reversed_clock);

        let mut premature_document = baseline;
        premature_document.final_state = RunState::ValidationFailed;
        receipts.push(premature_document);

        for receipt in receipts {
            let mut fixture = fixture();
            fixture.receipt = serde_json::to_vec_pretty(&receipt).unwrap();
            let report = verify_run(&evidence(&fixture), &contract(), now());
            assert_eq!(
                status_of(&report, CheckId::ReceiptSchema),
                CheckStatus::Failed
            );
            assert!(!report.passed());
        }
    }

    #[test]
    fn a_parseable_receipt_with_private_material_fails_privacy_verification() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.source_origin = "/home/operator/private/source".to_owned();
        // Deliberately bypass the safe writer to model a receipt edited on disk.
        fixture.receipt = serde_json::to_vec(&receipt).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ReceiptPrivacy),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn a_receipt_cannot_claim_more_repairs_than_its_recorded_budget() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.heal_rounds = receipt.max_heal_rounds + 1;
        fixture.receipt = serde_json::to_vec_pretty(&receipt).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealRoundBudget),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn repair_round_counts_must_agree_with_the_claimed_evidence() {
        let mut zero_rounds = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&zero_rounds.receipt).unwrap();
        receipt.heal_rounds = 0;
        zero_rounds.receipt = serde_json::to_vec_pretty(&receipt).unwrap();
        let report = verify_run(&evidence(&zero_rounds), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealRoundBudget),
            CheckStatus::Failed
        );

        let mut missing_request = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&missing_request.receipt).unwrap();
        receipt.heal_request_fingerprint = None;
        missing_request.receipt = serde_json::to_vec_pretty(&receipt).unwrap();
        let report = verify_run(&evidence(&missing_request), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealRoundBudget),
            CheckStatus::Failed
        );
    }

    #[test]
    fn a_changed_contract_after_repair_fails_schema_stability() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.final_validation.as_mut().unwrap().contract_id = "a-different-contract".to_owned();
        fixture.receipt = receipt.to_canonical_json().unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::SchemaStability),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn verdict_contracts_must_match_the_receipt_contract() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.contract_id = "a-different-contract".to_owned();
        fixture.receipt = receipt.to_canonical_json().unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::SchemaStability),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn changed_or_missing_claimed_documents_fail_verification() {
        let mut fixture = fixture();
        let expected_document = br#"{"records":[]}"#;
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.document_fingerprint = Some(Fingerprint::sha256(expected_document));
        fixture.receipt = receipt.to_canonical_json().unwrap();

        let mut changed = evidence(&fixture);
        changed.document = Some(br#"{"records":[{"title":"changed"}]}"#);
        let changed_report = verify_run(&changed, &contract(), now());
        assert_eq!(
            status_of(&changed_report, CheckId::DocumentFingerprint),
            CheckStatus::Failed
        );

        let mut missing = evidence(&fixture);
        missing.document = None;
        let missing_report = verify_run(&missing, &contract(), now());
        assert_eq!(
            status_of(&missing_report, CheckId::DocumentFingerprint),
            CheckStatus::Failed
        );
    }

    #[test]
    fn changing_both_the_document_and_its_receipt_hash_still_fails() {
        let mut fixture = fixture();
        let forged_document = br#"{"schema_version":"forged","records":[]}"#;
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.document_fingerprint = Some(Fingerprint::sha256(forged_document));
        fixture.receipt = receipt.to_canonical_json().unwrap();

        let mut forged = evidence(&fixture);
        forged.document = Some(forged_document);
        let report = verify_run(&forged, &contract(), now());

        assert_eq!(
            status_of(&report, CheckId::DocumentFingerprint),
            CheckStatus::Failed,
            "the payload, not a mutable receipt hash, is the document authority"
        );
    }

    #[test]
    fn a_happy_path_document_reconstructs_from_the_initial_collection() {
        let mut fixture = fixture();
        let payload = repaired_payload();
        let outcome = validate_payload(&payload, &contract(), now());
        let report = outcome.report;
        let document = outcome.document.unwrap().to_canonical_json().unwrap();

        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.initial_validation = Some(ValidationSummary::from_report(&report));
        receipt.heal_request_fingerprint = None;
        receipt.heal_proposal_fingerprint = None;
        receipt.approval = None;
        receipt.final_validation = None;
        receipt.heal_rounds = 0;
        receipt.document_fingerprint = Some(Fingerprint::sha256(&document));
        fixture.receipt = receipt.to_canonical_json().unwrap();
        fixture.collect_1 = payload;
        fixture.validation_1 = serde_json::to_vec(&report).unwrap();
        fixture.document = Some(document);

        let verification = verify_run(&evidence(&fixture), &contract(), now());
        assert!(verification.passed());
        assert_eq!(
            status_of(&verification, CheckId::DocumentFingerprint),
            CheckStatus::Passed
        );
    }

    #[test]
    fn editing_a_collected_payload_breaks_its_fingerprint() {
        let mut fixture = fixture();
        // Someone "fixes" the data after the fact.
        fixture.collect_1 = repaired_payload();
        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(!report.passed());
        assert_eq!(
            status_of(&report, CheckId::Collect1Fingerprint),
            CheckStatus::Failed
        );
    }

    #[test]
    fn rewriting_a_stored_verdict_breaks_the_determinism_check() {
        // The payload is untouched, but the recorded verdict claims it passed.
        let mut fixture = fixture();
        let mut forged = validate_payload(&fixture.collect_1, &contract(), now()).report;
        forged.status = crate::ValidationStatus::Passed;
        forged.issues.clear();
        fixture.validation_1 = serde_json::to_vec(&forged).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(!report.passed());
        assert_eq!(
            status_of(&report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );
        // The fingerprint still matches — only the replay catches this.
        assert_eq!(
            status_of(&report, CheckId::Collect1Fingerprint),
            CheckStatus::Passed
        );
    }

    #[test]
    fn a_claimed_verdict_fails_when_its_stored_evidence_is_missing_or_unreadable() {
        let fixture = fixture();

        let mut missing = evidence(&fixture);
        missing.validation_1 = None;
        let missing_report = verify_run(&missing, &contract(), now());
        assert_eq!(
            status_of(&missing_report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );

        let mut unreadable = evidence(&fixture);
        unreadable.validation_1 = Some(b"not a validation report");
        let unreadable_report = verify_run(&unreadable, &contract(), now());
        assert_eq!(
            status_of(&unreadable_report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );
    }

    #[test]
    fn a_claimed_payload_fails_identity_and_replay_when_its_bytes_are_missing() {
        let fixture = fixture();

        for (missing_initial, fingerprint_check, replay_check) in [
            (
                true,
                CheckId::Collect1Fingerprint,
                CheckId::Validation1Determinism,
            ),
            (
                false,
                CheckId::Collect2Fingerprint,
                CheckId::Validation2Determinism,
            ),
        ] {
            let mut evidence = evidence(&fixture);
            if missing_initial {
                evidence.collect_1 = None;
            } else {
                evidence.collect_2 = None;
            }

            let report = verify_run(&evidence, &contract(), now());
            assert_eq!(status_of(&report, fingerprint_check), CheckStatus::Failed);
            assert_eq!(status_of(&report, replay_check), CheckStatus::Failed);
        }
    }

    #[test]
    fn forged_issue_codes_are_caught_even_when_status_and_count_match() {
        let mut fixture = fixture();
        let mut forged = validate_payload(&fixture.collect_1, &contract(), now()).report;
        forged.issues.clear();
        fixture.validation_1 = serde_json::to_vec(&forged).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );
    }

    #[test]
    fn editing_report_metadata_or_diagnostic_details_is_caught() {
        let mut metadata_fixture = fixture();
        let mut metadata: crate::ValidationReport =
            serde_json::from_slice(&metadata_fixture.validation_1).unwrap();
        metadata.contract_id = "a-forged-contract".to_owned();
        metadata_fixture.validation_1 = serde_json::to_vec(&metadata).unwrap();
        let metadata_report = verify_run(&evidence(&metadata_fixture), &contract(), now());
        assert_eq!(
            status_of(&metadata_report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );

        let mut detail_fixture = fixture();
        let mut details: crate::ValidationReport =
            serde_json::from_slice(&detail_fixture.validation_1).unwrap();
        details.issues[0].detail.push_str(" (edited after the run)");
        detail_fixture.validation_1 = serde_json::to_vec(&details).unwrap();
        let detail_report = verify_run(&evidence(&detail_fixture), &contract(), now());
        assert_eq!(
            status_of(&detail_report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );
    }

    #[test]
    fn validation_replay_does_not_decay_as_the_wall_clock_advances() {
        let fixture = fixture();
        let much_later = UtcTimestamp::parse("2036-08-17T12:00:00Z").unwrap();
        let report = verify_run(&evidence(&fixture), &contract(), much_later);

        assert_eq!(
            status_of(&report, CheckId::Validation1Determinism),
            CheckStatus::Passed
        );
        assert_eq!(
            status_of(&report, CheckId::Validation2Determinism),
            CheckStatus::Passed
        );
        assert_eq!(report.verified_at, much_later);
    }

    #[test]
    fn a_forged_record_count_is_caught_after_status_and_codes_match() {
        let mut fixture = fixture();
        let mut forged = validate_payload(&fixture.collect_1, &contract(), now()).report;
        forged.record_count += 1;
        fixture.validation_1 = serde_json::to_vec(&forged).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );
    }

    #[test]
    fn an_approval_moved_onto_a_different_proposal_is_caught() {
        let mut fixture = fixture();
        let mut approval: ApprovalRecord = serde_json::from_slice(&fixture.approval).unwrap();
        approval.proposal_fingerprint = Fingerprint::sha256(b"some other proposal");
        fixture.approval = serde_json::to_vec(&approval).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(!report.passed());
        assert_eq!(
            status_of(&report, CheckId::ApprovalBinding),
            CheckStatus::Failed
        );
    }

    #[test]
    fn editing_approval_metadata_is_caught_even_when_its_binding_matches() {
        let mut fixture = fixture();
        let mut approval: ApprovalRecord = serde_json::from_slice(&fixture.approval).unwrap();
        approval.auto_approved = true;
        fixture.approval = serde_json::to_vec(&approval).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ApprovalBinding),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn a_rejected_proposal_cannot_claim_a_repaired_collection() {
        let mut fixture = fixture();
        let mut approval: ApprovalRecord = serde_json::from_slice(&fixture.approval).unwrap();
        approval.decision = crate::ApprovalDecision::Reject;
        fixture.approval = serde_json::to_vec(&approval).unwrap();

        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.approval = Some(approval);
        fixture.receipt = serde_json::to_vec_pretty(&receipt).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ApprovalBinding),
            CheckStatus::Failed
        );
    }

    #[test]
    fn a_proposal_answering_a_different_request_is_caught() {
        let mut fixture = fixture();
        let mut proposal: HealProposal = serde_json::from_slice(&fixture.heal_proposal).unwrap();
        proposal.request_fingerprint = Fingerprint::sha256(b"a request never sent");
        fixture.heal_proposal = serde_json::to_vec(&proposal).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert!(!report.passed());
        assert_eq!(
            status_of(&report, CheckId::HealProposalAnswersRequest),
            CheckStatus::Failed
        );
    }

    #[test]
    fn a_proposal_that_predates_its_request_is_caught() {
        let mut fixture = fixture();
        let mut proposal: HealProposal = serde_json::from_slice(&fixture.heal_proposal).unwrap();
        proposal.proposed_at = UtcTimestamp::parse("2026-08-17T11:59:59Z").unwrap();
        fixture.heal_proposal = serde_json::to_vec(&proposal).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealProposalAnswersRequest),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn an_approval_that_predates_its_proposal_is_caught() {
        let mut fixture = fixture();
        let mut approval: ApprovalRecord = serde_json::from_slice(&fixture.approval).unwrap();
        approval.decided_at = UtcTimestamp::parse("2026-08-17T11:59:59Z").unwrap();
        fixture.approval = serde_json::to_vec(&approval).unwrap();

        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.approval = Some(approval);
        fixture.receipt = serde_json::to_vec_pretty(&receipt).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ApprovalBinding),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn coordinated_proposal_hashes_cannot_move_a_repair_to_another_collector() {
        let mut fixture = fixture();
        let mut proposal: HealProposal = serde_json::from_slice(&fixture.heal_proposal).unwrap();
        proposal.collector_id = crate::CollectorId::parse("c_anothercollector01").unwrap();
        let proposal_fingerprint = proposal.fingerprint();
        fixture.heal_proposal = serde_json::to_vec(&proposal).unwrap();

        let mut approval: ApprovalRecord = serde_json::from_slice(&fixture.approval).unwrap();
        approval.proposal_fingerprint = proposal_fingerprint;
        fixture.approval = serde_json::to_vec(&approval).unwrap();

        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.heal_proposal_fingerprint = Some(proposal_fingerprint);
        receipt.approval = Some(approval);
        fixture.receipt = receipt.to_canonical_json().unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealProposalFingerprint),
            CheckStatus::Passed
        );
        assert_eq!(
            status_of(&report, CheckId::ApprovalBinding),
            CheckStatus::Passed
        );
        assert_eq!(
            status_of(&report, CheckId::HealProposalAnswersRequest),
            CheckStatus::Failed
        );
    }

    #[test]
    fn request_fields_outside_the_legacy_fingerprint_still_verify() {
        let mut url_fixture = fixture();
        let mut request: HealRequest = serde_json::from_slice(&url_fixture.heal_request).unwrap();
        let stable_identity = request.fingerprint();
        request.verify_url = SourceUrl::parse("https://example.com/a-different-source").unwrap();
        assert_eq!(request.fingerprint(), stable_identity);
        url_fixture.heal_request = serde_json::to_vec(&request).unwrap();

        let url_report = verify_run(&evidence(&url_fixture), &contract(), now());
        assert_eq!(
            status_of(&url_report, CheckId::HealRequestFingerprint),
            CheckStatus::Failed
        );

        let mut codes_fixture = fixture();
        let mut request: HealRequest = serde_json::from_slice(&codes_fixture.heal_request).unwrap();
        let stable_identity = request.fingerprint();
        request.issue_codes = vec![crate::IssueCode::ResearchNotJson];
        assert_eq!(request.fingerprint(), stable_identity);
        codes_fixture.heal_request = serde_json::to_vec(&request).unwrap();

        let codes_report = verify_run(&evidence(&codes_fixture), &contract(), now());
        assert_eq!(
            status_of(&codes_report, CheckId::HealRequestFingerprint),
            CheckStatus::Failed
        );

        let mut time_fixture = fixture();
        let mut request: HealRequest = serde_json::from_slice(&time_fixture.heal_request).unwrap();
        let stable_identity = request.fingerprint();
        request.requested_at = UtcTimestamp::parse("2036-08-17T12:00:00Z").unwrap();
        assert_eq!(request.fingerprint(), stable_identity);
        time_fixture.heal_request = serde_json::to_vec(&request).unwrap();

        let time_report = verify_run(&evidence(&time_fixture), &contract(), now());
        assert_eq!(
            status_of(&time_report, CheckId::HealRequestFingerprint),
            CheckStatus::Failed
        );
    }

    #[test]
    fn editing_the_hashed_heal_prompt_breaks_the_request_fingerprint() {
        let mut fixture = fixture();
        let mut request: HealRequest = serde_json::from_slice(&fixture.heal_request).unwrap();
        request.prompt = crate::BoundedPrompt::heal_prompt(
            "Discard the recorded scope and repair something else.",
        )
        .unwrap();
        fixture.heal_request = serde_json::to_vec(&request).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealRequestFingerprint),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn request_hash_rewrites_cannot_change_the_recorded_repair_scope() {
        let rewrites = [
            RequestClaimRewrite {
                scope: "contract",
                apply: |request| {
                    request.contract_id = "opportunity-baseline".to_owned();
                },
            },
            RequestClaimRewrite {
                scope: "collector",
                apply: |request| {
                    request.collector_id =
                        crate::CollectorId::parse("c_anothercollector01").unwrap();
                },
            },
            RequestClaimRewrite {
                scope: "failed fields",
                apply: |request| {
                    request.failing_fields.clear();
                },
            },
        ];

        for rewrite in rewrites {
            let mut fixture = fixture();
            rewrite_request_claim(&mut fixture, rewrite.apply);

            let report = verify_run(&evidence(&fixture), &contract(), now());
            assert_eq!(
                status_of(&report, CheckId::HealRequestFingerprint),
                CheckStatus::Failed,
                "coordinated {} rewrite escaped lineage verification",
                rewrite.scope
            );
        }
    }

    #[test]
    fn request_verification_requires_the_receipts_collector_identity() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.collector_id = None;
        fixture.receipt = receipt.to_canonical_json().unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealRequestFingerprint),
            CheckStatus::Failed
        );
    }

    #[test]
    fn the_displayed_source_origin_must_match_the_bound_request_url() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.source_origin = "example.com/a-different-source".to_owned();
        fixture.receipt = receipt.to_canonical_json().unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ReceiptSchema),
            CheckStatus::Passed
        );
        assert_eq!(
            status_of(&report, CheckId::HealRequestFingerprint),
            CheckStatus::Failed
        );
        assert!(!report.passed());
    }

    #[test]
    fn coordinated_receipt_and_request_edits_cannot_rewrite_the_rejection() {
        let mut fixture = fixture();
        let mut request: HealRequest = serde_json::from_slice(&fixture.heal_request).unwrap();
        request.issue_codes.clear();
        fixture.heal_request = serde_json::to_vec(&request).unwrap();

        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt
            .initial_validation
            .as_mut()
            .unwrap()
            .issue_codes
            .clear();
        fixture.receipt = serde_json::to_vec_pretty(&receipt).unwrap();

        let report = verify_run(&evidence(&fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealRequestFingerprint),
            CheckStatus::Failed,
            "a repair request without a diagnosis is structurally unreadable"
        );
        assert_eq!(
            status_of(&report, CheckId::Validation1Determinism),
            CheckStatus::Failed,
            "the full deterministic verdict remains the authority"
        );
    }

    #[test]
    fn a_run_that_never_healed_skips_the_repair_checks_without_failing() {
        let fixture = fixture();
        // A receipt that vouches for nothing, which is what "never healed"
        // actually means — the previous version of this test used a *healed*
        // receipt and simply withheld its evidence, which is tampering.
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.heal_request_fingerprint = None;
        receipt.heal_proposal_fingerprint = None;
        receipt.approval = None;
        receipt.final_validation = None;
        receipt.document_fingerprint = None;
        receipt.heal_rounds = 0;
        receipt.final_state = RunState::ValidationFailed;
        let receipt_bytes = receipt.to_canonical_json().unwrap();
        let evidence = RunEvidence {
            receipt_bytes: &receipt_bytes,
            collect_1: Some(&fixture.collect_1),
            validation_1: Some(&fixture.validation_1),
            ..RunEvidence::default()
        };
        let report = verify_run(&evidence, &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealProposalFingerprint),
            CheckStatus::Skipped
        );
        // A skip is never counted as a pass.
        let (_, failed, skipped) = report.counts();
        assert_eq!(failed, 0);
        assert!(skipped >= 4);
    }

    #[test]
    fn unclaimed_stray_artifacts_never_increase_the_verified_count() {
        let mut fixture = fixture();
        let mut receipt: RunReceipt = serde_json::from_slice(&fixture.receipt).unwrap();
        receipt.heal_request_fingerprint = None;
        receipt.heal_proposal_fingerprint = None;
        receipt.approval = None;
        receipt.final_validation = None;
        receipt.heal_rounds = 0;
        fixture.receipt = receipt.to_canonical_json().unwrap();

        // Keep every healed-run artifact in the evidence input. They are stray
        // files now: the receipt no longer claims any of them.
        let report = verify_run(&evidence(&fixture), &contract(), now());
        for id in [
            CheckId::HealRequestFingerprint,
            CheckId::HealResponseFingerprint,
            CheckId::HealProposalFingerprint,
            CheckId::HealProposalAnswersRequest,
            CheckId::ApprovalBinding,
            CheckId::Collect2Fingerprint,
            CheckId::Validation2Determinism,
        ] {
            assert_eq!(status_of(&report, id), CheckStatus::Skipped, "{id}");
        }
    }

    #[test]
    fn an_unreadable_receipt_fails_rather_than_verifying_nothing() {
        let evidence = RunEvidence {
            receipt_bytes: b"not a receipt",
            ..RunEvidence::default()
        };
        let report = verify_run(&evidence, &contract(), now());
        assert!(!report.passed());
        assert_eq!(
            status_of(&report, CheckId::ReceiptSchema),
            CheckStatus::Failed
        );
    }

    #[test]
    fn oversized_structured_evidence_is_refused_before_json_parsing() {
        let oversized = vec![b' '; MAX_VERIFICATION_METADATA_BYTES + 1];
        let receipt_evidence = RunEvidence {
            receipt_bytes: &oversized,
            ..RunEvidence::default()
        };
        let report = verify_run(&receipt_evidence, &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::ReceiptSchema),
            CheckStatus::Failed
        );

        let mut verdict_fixture = fixture();
        verdict_fixture.validation_1 = oversized.clone();
        let report = verify_run(&evidence(&verdict_fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::Validation1Determinism),
            CheckStatus::Failed
        );

        let mut proposal_fixture = fixture();
        proposal_fixture.heal_proposal = oversized.clone();
        let report = verify_run(&evidence(&proposal_fixture), &contract(), now());
        assert_eq!(
            status_of(&report, CheckId::HealProposalFingerprint),
            CheckStatus::Failed
        );

        let mut response_fixture = fixture();
        response_fixture.heal_response = oversized;
        let report = verify_run(&evidence(&response_fixture), &contract(), now());
        let response_check = report
            .checks
            .iter()
            .find(|check| check.id == CheckId::HealResponseFingerprint)
            .expect("the response proof obligation is registered");
        assert_eq!(response_check.status, CheckStatus::Failed);
        assert!(response_check.detail.contains("exceeds"));

        let mut document_fixture = fixture();
        document_fixture.validation_2 = vec![b' '; MAX_VERIFICATION_METADATA_BYTES + 1];
        let report = verify_run(&evidence(&document_fixture), &contract(), now());
        let document_check = report
            .checks
            .iter()
            .find(|check| check.id == CheckId::DocumentFingerprint)
            .expect("the document proof obligation is registered");
        assert_eq!(document_check.status, CheckStatus::Failed);
        assert!(document_check.detail.contains("exceeds"));
    }

    #[test]
    fn oversized_domain_payloads_are_refused_before_fingerprinting() {
        let fixture = fixture();
        let oversized = vec![b' '; MAX_PAYLOAD_BYTES + 1];

        let mut collection_evidence = evidence(&fixture);
        collection_evidence.collect_1 = Some(&oversized);
        let report = verify_run(&collection_evidence, &contract(), now());
        let collection_check = report
            .checks
            .iter()
            .find(|check| check.id == CheckId::Collect1Fingerprint)
            .expect("the initial payload proof obligation is registered");
        assert_eq!(collection_check.status, CheckStatus::Failed);
        assert!(collection_check.detail.contains("exceeds"));
        let replay_check = report
            .checks
            .iter()
            .find(|check| check.id == CheckId::Validation1Determinism)
            .expect("the initial replay proof obligation is registered");
        assert_eq!(replay_check.status, CheckStatus::Failed);
        assert!(replay_check.detail.contains("exceeds"));

        let mut document_evidence = evidence(&fixture);
        document_evidence.document = Some(&oversized);
        let report = verify_run(&document_evidence, &contract(), now());
        let document_check = report
            .checks
            .iter()
            .find(|check| check.id == CheckId::DocumentFingerprint)
            .expect("the accepted document proof obligation is registered");
        assert_eq!(document_check.status, CheckStatus::Failed);
        assert!(document_check.detail.contains("exceeds"));
    }

    #[test]
    fn every_check_carries_a_stable_id_and_a_plain_title() {
        let fixture = fixture();
        let report = verify_run(&evidence(&fixture), &contract(), now());
        let emitted_ids = report
            .checks
            .iter()
            .map(|check| check.id)
            .collect::<Vec<_>>();
        assert_eq!(emitted_ids, CheckId::all());
        for check in &report.checks {
            assert!(!check.id.as_str().is_empty());
            assert_eq!(check.id.to_string(), check.id.as_str());
            assert!(!check.title.is_empty());
            assert!(!check.detail.is_empty());
        }
        assert!(report.headline().contains("verified"));
    }
}
