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

#![deny(missing_docs)]

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::contract::ExtractionContract;
use crate::receipt::{RunMode, RunReceipt, ValidationSummary};
use crate::validate::{validate_payload, ValidationReport};

mod repair;

use repair::verify_repair_chain;

/// Schema identifier written into each verification report.
pub const VERIFICATION_SCHEMA_VERSION: &str = "sourcemender.research-verification.v1";

/// Stable identity for each check, so results can be diffed across runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckId {
    /// Receipt declares the schema version this build understands.
    ReceiptSchema,
    /// Serialized receipt contains no credential or private path.
    ReceiptPrivacy,
    /// Initial collector bytes match the receipt's fingerprint.
    Collect1Fingerprint,
    /// Replaying initial validation reproduces the stored verdict.
    Validation1Determinism,
    /// Repair request re-derives its recorded identity.
    HealRequestFingerprint,
    /// Stored Bright Data response matches the proposal's recorded identity.
    HealResponseFingerprint,
    /// Repair proposal re-derives its recorded identity.
    HealProposalFingerprint,
    /// Proposal is bound to the request that was actually sent.
    HealProposalAnswersRequest,
    /// Decision is bound to the proposal that was reviewed.
    ApprovalBinding,
    /// Requested repair count remained within the recorded budget.
    HealRoundBudget,
    /// Repaired collector bytes match the receipt's fingerprint.
    Collect2Fingerprint,
    /// Replaying repaired validation reproduces the stored verdict.
    Validation2Determinism,
    /// Initial and repaired results used the same contract.
    SchemaStability,
    /// Accepted canonical document matches the receipt's fingerprint.
    DocumentFingerprint,
}

impl CheckId {
    /// Every verification check in the order it appears in a report.
    ///
    /// Keeping the order here makes the complete proof surface easy to audit
    /// and gives future checks one obvious place to register.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::ReceiptSchema,
            Self::ReceiptPrivacy,
            Self::Collect1Fingerprint,
            Self::Validation1Determinism,
            Self::HealRequestFingerprint,
            Self::HealResponseFingerprint,
            Self::HealProposalFingerprint,
            Self::HealProposalAnswersRequest,
            Self::ApprovalBinding,
            Self::HealRoundBudget,
            Self::Collect2Fingerprint,
            Self::Validation2Determinism,
            Self::SchemaStability,
            Self::DocumentFingerprint,
        ]
    }

    /// Stable machine-readable identifier used in persisted reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReceiptSchema => "receipt.schema",
            Self::ReceiptPrivacy => "receipt.privacy",
            Self::Collect1Fingerprint => "collect-1.fingerprint",
            Self::Validation1Determinism => "validation-1.determinism",
            Self::HealRequestFingerprint => "heal-request.fingerprint",
            Self::HealResponseFingerprint => "heal-response.fingerprint",
            Self::HealProposalFingerprint => "heal-proposal.fingerprint",
            Self::HealProposalAnswersRequest => "heal-proposal.answers-request",
            Self::ApprovalBinding => "approval.binding",
            Self::HealRoundBudget => "heal.round-budget",
            Self::Collect2Fingerprint => "collect-2.fingerprint",
            Self::Validation2Determinism => "validation-2.determinism",
            Self::SchemaStability => "schema.stability",
            Self::DocumentFingerprint => "document.fingerprint",
        }
    }

    /// What a reader should understand this check to mean.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::ReceiptSchema => "The receipt declares a schema this build can read",
            Self::ReceiptPrivacy => "The receipt carries no secret or private path",
            Self::Collect1Fingerprint => "The first collector payload matches its recorded hash",
            Self::Validation1Determinism => {
                "Re-validating the first payload reproduces the recorded rejection exactly"
            }
            Self::HealRequestFingerprint => "The heal request re-derives its recorded fingerprint",
            Self::HealResponseFingerprint => {
                "The proposal is anchored to the bytes Bright Data actually returned"
            }
            Self::HealProposalFingerprint => {
                "The heal proposal re-derives its recorded fingerprint"
            }
            Self::HealProposalAnswersRequest => {
                "The proposal answers the request that was actually sent"
            }
            Self::ApprovalBinding => "The approval names the exact proposal that was reviewed",
            Self::HealRoundBudget => "The run stayed inside its repair budget",
            Self::Collect2Fingerprint => "The repaired payload matches its recorded hash",
            Self::Validation2Determinism => {
                // Deliberately not "the recorded pass": this check replays the
                // recorded verdict, whatever it was, and a repaired run is not
                // guaranteed to have passed.
                "Re-validating the repaired payload reproduces the recorded verdict exactly"
            }
            Self::SchemaStability => {
                "The repaired result was judged against the same contract as the failure"
            }
            Self::DocumentFingerprint => "The accepted document matches its recorded hash",
        }
    }
}

impl std::fmt::Display for CheckId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Outcome of one independent evidence check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// Evidence was present and satisfied the check.
    Passed,
    /// Evidence was missing, unreadable, or contradicted the claim.
    Failed,
    /// The evidence this check needs was not part of the run.
    ///
    /// A run that never healed has no proposal to verify; that is not a
    /// failure, and it is never counted as a pass either.
    Skipped,
}

/// One named verification result with operator-facing context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationCheck {
    /// Stable identity of the proof obligation.
    pub id: CheckId,
    /// Plain-language description of what the check establishes.
    pub title: String,
    /// Pass, failure, or not-applicable result.
    pub status: CheckStatus,
    /// Bounded explanation of this result.
    pub detail: String,
    /// Recorded value when a mismatch needs comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// Re-derived value when a mismatch needs comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
}

impl VerificationCheck {
    fn passed(id: CheckId, detail: impl Into<String>) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Passed,
            detail: detail.into(),
            expected: None,
            actual: None,
        }
    }

    fn failed(
        id: CheckId,
        detail: impl Into<String>,
        expected: impl Into<String>,
        actual: impl Into<String>,
    ) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Failed,
            detail: detail.into(),
            expected: Some(expected.into()),
            actual: Some(actual.into()),
        }
    }

    fn skipped(id: CheckId, detail: impl Into<String>) -> Self {
        Self {
            id,
            title: id.title().to_owned(),
            status: CheckStatus::Skipped,
            detail: detail.into(),
            expected: None,
            actual: None,
        }
    }
}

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

/// Complete independent replay result for one persisted run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
    /// Version of the persisted verification-report shape.
    pub schema_version: String,
    /// Run identity read from the receipt, empty only when unreadable.
    pub run_id: String,
    /// Whether the receipt claims live or fixture execution.
    pub mode: RunMode,
    /// Ordered proof results emitted from the stable check registry.
    pub checks: Vec<VerificationCheck>,
    /// Injected UTC instant at which verification ran.
    pub verified_at: UtcTimestamp,
}

impl VerificationReport {
    /// True when nothing failed. Skipped checks never mask a failure.
    #[must_use]
    pub fn passed(&self) -> bool {
        !self
            .checks
            .iter()
            .any(|check| matches!(check.status, CheckStatus::Failed))
    }

    /// `(passed, failed, skipped)`
    #[must_use]
    pub fn counts(&self) -> (usize, usize, usize) {
        self.checks
            .iter()
            .fold((0, 0, 0), |(p, f, s), check| match check.status {
                CheckStatus::Passed => (p + 1, f, s),
                CheckStatus::Failed => (p, f + 1, s),
                CheckStatus::Skipped => (p, f, s + 1),
            })
    }

    /// Concise operator-facing summary of pass and failure counts.
    #[must_use]
    pub fn headline(&self) -> String {
        let (passed, failed, skipped) = self.counts();
        if failed == 0 {
            format!("{passed} check(s) verified, {skipped} not applicable")
        } else {
            format!("{failed} check(s) FAILED, {passed} verified")
        }
    }
}

/// Re-derive every identity in a run from the bytes it left behind.
///
/// `contract` must be the contract the run declared; the caller resolves it
/// from the receipt so a mismatched contract cannot silently "verify".
#[must_use]
pub fn verify_run(
    evidence: &RunEvidence<'_>,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> VerificationReport {
    let Some(receipt) = serde_json::from_slice::<RunReceipt>(evidence.receipt_bytes).ok() else {
        return unreadable_receipt_report(now);
    };

    let mut checks = Vec::with_capacity(CheckId::all().len());
    checks.extend(verify_receipt(&receipt, evidence.receipt_bytes));
    checks.extend(verify_collection(
        CollectionCheckSpec::INITIAL,
        evidence.collect_1,
        evidence.validation_1,
        receipt.initial_validation.as_ref(),
        contract,
        now,
    ));
    checks.extend(verify_repair_chain(evidence, &receipt));
    checks.push(verify_heal_round_budget(&receipt));
    checks.extend(verify_collection(
        CollectionCheckSpec::REPAIRED,
        evidence.collect_2,
        evidence.validation_2,
        receipt.final_validation.as_ref(),
        contract,
        now,
    ));
    checks.push(verify_schema_stability(&receipt));
    checks.push(verify_document(evidence.document, &receipt));

    VerificationReport {
        schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
        run_id: receipt.run_id.as_str().to_owned(),
        mode: receipt.mode,
        checks,
        verified_at: now,
    }
}

fn unreadable_receipt_report(now: UtcTimestamp) -> VerificationReport {
    VerificationReport {
        schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
        run_id: String::new(),
        mode: RunMode::Unknown,
        checks: vec![VerificationCheck::failed(
            CheckId::ReceiptSchema,
            "the receipt could not be parsed",
            crate::receipt::RECEIPT_SCHEMA_VERSION,
            "unreadable",
        )],
        verified_at: now,
    }
}

fn verify_receipt(receipt: &RunReceipt, receipt_bytes: &[u8]) -> [VerificationCheck; 2] {
    let schema = if receipt.schema_version == crate::receipt::RECEIPT_SCHEMA_VERSION {
        VerificationCheck::passed(CheckId::ReceiptSchema, receipt.schema_version.clone())
    } else {
        VerificationCheck::failed(
            CheckId::ReceiptSchema,
            "schema version is not the one this build reads",
            crate::receipt::RECEIPT_SCHEMA_VERSION,
            receipt.schema_version.clone(),
        )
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

fn verify_heal_round_budget(receipt: &RunReceipt) -> VerificationCheck {
    if receipt.heal_rounds <= receipt.max_heal_rounds {
        VerificationCheck::passed(
            CheckId::HealRoundBudget,
            format!(
                "{} of {} round(s)",
                receipt.heal_rounds, receipt.max_heal_rounds
            ),
        )
    } else {
        VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "more repair rounds than the budget allows",
            receipt.max_heal_rounds.to_string(),
            receipt.heal_rounds.to_string(),
        )
    }
}

fn verify_schema_stability(receipt: &RunReceipt) -> VerificationCheck {
    match (
        receipt.initial_validation.as_ref(),
        receipt.final_validation.as_ref(),
    ) {
        (Some(initial), Some(final_validation)) => {
            if initial.contract_id == final_validation.contract_id {
                VerificationCheck::passed(CheckId::SchemaStability, initial.contract_id.clone())
            } else {
                VerificationCheck::failed(
                    CheckId::SchemaStability,
                    "the repaired result was judged against a different contract",
                    initial.contract_id.clone(),
                    final_validation.contract_id.clone(),
                )
            }
        }
        _ => VerificationCheck::skipped(
            CheckId::SchemaStability,
            "this run has no before/after pair",
        ),
    }
}

fn verify_document(document: Option<&[u8]>, receipt: &RunReceipt) -> VerificationCheck {
    match (document, receipt.document_fingerprint) {
        (Some(bytes), Some(recorded)) => {
            let actual = Fingerprint::sha256(bytes);
            if actual == recorded {
                VerificationCheck::passed(CheckId::DocumentFingerprint, actual.short(16))
            } else {
                VerificationCheck::failed(
                    CheckId::DocumentFingerprint,
                    "the accepted document does not hash to the recorded value",
                    recorded.short(16),
                    actual.short(16),
                )
            }
        }
        (bytes, recorded) => missing_bytes(
            CheckId::DocumentFingerprint,
            bytes.is_some(),
            recorded.is_some(),
            "no document fingerprint was recorded",
        ),
    }
}

/// The same decision for evidence that is raw bytes rather than a parsed type.
fn missing_bytes(
    id: CheckId,
    present: bool,
    claimed: bool,
    nothing_to_check: &str,
) -> VerificationCheck {
    if claimed && !present {
        VerificationCheck::failed(
            id,
            "the receipt records this identity but the artifact is missing",
            "the artifact on disk",
            "missing",
        )
    } else {
        VerificationCheck::skipped(id, nothing_to_check)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heal::{HealProposal, HealRequest};
    use crate::receipt::{ApprovalRecord, RunMode, ValidationSummary};
    use crate::run::{RunId, RunJournal, RunState};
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

        let url = SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap();
        let collector = crate::CollectorId::parse("c_sourcemenderdemo01").unwrap();
        let request =
            HealRequest::from_report(&report_1, &contract, collector.clone(), url.clone(), now())
                .unwrap()
                .unwrap();
        let response = b"{\"status\":\"awaiting_approval\"}";
        let proposal = HealProposal {
            collector_id: collector,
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
        let mut receipt = RunReceipt::from_journal(&journal, RunMode::Fixture, BinarySource::Npx);
        receipt.initial_validation = Some(ValidationSummary::from_report(&report_1));
        receipt.final_validation = Some(ValidationSummary::from_report(&report_2));
        receipt.heal_request_fingerprint = Some(request.fingerprint());
        receipt.heal_proposal_fingerprint = Some(proposal.fingerprint());
        receipt.approval = Some(approval.clone());
        receipt.heal_rounds = 1;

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
            document: None,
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
        receipt.heal_rounds = 0;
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
            assert!(!check.title.is_empty());
            assert!(!check.detail.is_empty());
        }
        assert!(report.headline().contains("verified"));
    }
}
