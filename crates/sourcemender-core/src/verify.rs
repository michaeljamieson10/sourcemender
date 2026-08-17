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

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::contract::ExtractionContract;
use crate::heal::{HealProposal, HealRequest};
use crate::receipt::{ApprovalRecord, RunMode, RunReceipt};
use crate::validate::{validate_payload, ValidationReport};

pub const VERIFICATION_SCHEMA_VERSION: &str = "sourcemender.research-verification.v1";

/// Stable identity for each check, so results can be diffed across runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckId {
    ReceiptSchema,
    ReceiptPrivacy,
    Collect1Fingerprint,
    Validation1Determinism,
    HealRequestFingerprint,
    HealResponseFingerprint,
    HealProposalFingerprint,
    HealProposalAnswersRequest,
    ApprovalBinding,
    HealRoundBudget,
    Collect2Fingerprint,
    Validation2Determinism,
    SchemaStability,
    DocumentFingerprint,
}

impl CheckId {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    /// The evidence this check needs was not part of the run.
    ///
    /// A run that never healed has no proposal to verify; that is not a
    /// failure, and it is never counted as a pass either.
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationCheck {
    pub id: CheckId,
    pub title: String,
    pub status: CheckStatus,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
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
    pub receipt_bytes: &'a [u8],
    pub collect_1: Option<&'a [u8]>,
    pub validation_1: Option<&'a [u8]>,
    pub heal_request: Option<&'a [u8]>,
    /// The raw envelope Bright Data returned for the heal.
    pub heal_response: Option<&'a [u8]>,
    pub heal_proposal: Option<&'a [u8]>,
    pub approval: Option<&'a [u8]>,
    pub collect_2: Option<&'a [u8]>,
    pub validation_2: Option<&'a [u8]>,
    pub document: Option<&'a [u8]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub schema_version: String,
    pub run_id: String,
    pub mode: RunMode,
    pub checks: Vec<VerificationCheck>,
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
#[allow(clippy::too_many_lines)]
pub fn verify_run(
    evidence: &RunEvidence<'_>,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> VerificationReport {
    let mut checks = Vec::new();

    let receipt: Option<RunReceipt> = serde_json::from_slice(evidence.receipt_bytes).ok();
    let Some(receipt) = receipt else {
        checks.push(VerificationCheck::failed(
            CheckId::ReceiptSchema,
            "the receipt could not be parsed",
            crate::receipt::RECEIPT_SCHEMA_VERSION,
            "unreadable",
        ));
        return VerificationReport {
            schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
            run_id: String::new(),
            mode: RunMode::Unknown,
            checks,
            verified_at: now,
        };
    };

    // --- the receipt itself -------------------------------------------
    if receipt.schema_version == crate::receipt::RECEIPT_SCHEMA_VERSION {
        checks.push(VerificationCheck::passed(
            CheckId::ReceiptSchema,
            receipt.schema_version.clone(),
        ));
    } else {
        checks.push(VerificationCheck::failed(
            CheckId::ReceiptSchema,
            "schema version is not the one this build reads",
            crate::receipt::RECEIPT_SCHEMA_VERSION,
            receipt.schema_version.clone(),
        ));
    }
    match RunReceipt::verify_privacy(evidence.receipt_bytes) {
        Ok(()) => checks.push(VerificationCheck::passed(
            CheckId::ReceiptPrivacy,
            "no credential-shaped text and no private absolute path",
        )),
        Err(error) => checks.push(VerificationCheck::failed(
            CheckId::ReceiptPrivacy,
            error.to_string(),
            "clean",
            "leaked",
        )),
    }

    // --- the first collection -----------------------------------------
    match (evidence.collect_1, receipt.initial_validation.as_ref()) {
        (Some(bytes), Some(summary)) => {
            let actual = Fingerprint::sha256(bytes);
            if actual == summary.payload_fingerprint {
                checks.push(VerificationCheck::passed(
                    CheckId::Collect1Fingerprint,
                    actual.short(16),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::Collect1Fingerprint,
                    "the stored payload does not hash to the recorded value",
                    summary.payload_fingerprint.short(16),
                    actual.short(16),
                ));
            }
            checks.push(determinism_check(
                CheckId::Validation1Determinism,
                bytes,
                evidence.validation_1,
                true,
                contract,
                now,
            ));
        }
        (bytes, summary) => {
            // A recorded verdict is a claim that the payload existed.
            let claimed = summary.is_some();
            checks.push(missing_bytes(
                CheckId::Collect1Fingerprint,
                bytes.is_some(),
                claimed,
                "no first collection recorded",
            ));
            checks.push(determinism_check(
                CheckId::Validation1Determinism,
                bytes.unwrap_or_default(),
                evidence.validation_1,
                claimed,
                contract,
                now,
            ));
        }
    }

    // --- the repair chain ---------------------------------------------
    let heal_request: Evidence<HealRequest> = Evidence::parse(evidence.heal_request);
    let heal_proposal: Evidence<HealProposal> = Evidence::parse(evidence.heal_proposal);
    let approval: Evidence<ApprovalRecord> = Evidence::parse(evidence.approval);

    match (&heal_request, receipt.heal_request_fingerprint) {
        (Evidence::Present(request), Some(recorded)) => {
            let actual = request.fingerprint();
            if actual == recorded {
                checks.push(VerificationCheck::passed(
                    CheckId::HealRequestFingerprint,
                    actual.short(16),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::HealRequestFingerprint,
                    "the stored heal request does not re-derive its recorded fingerprint",
                    recorded.short(16),
                    actual.short(16),
                ));
            }
        }
        (parsed, recorded) => checks.push(parsed.unusable(
            CheckId::HealRequestFingerprint,
            recorded.is_some(),
            "this run requested no repair",
        )),
    }

    // The proposal's own fingerprint re-derives from fields the proposal itself
    // carries, so on its own it proves internal consistency and nothing more.
    // This is the link back to the third party: the stored response must be the
    // bytes the proposal says it summarised.
    match (&heal_proposal, evidence.heal_response) {
        (Evidence::Present(proposal), Some(bytes)) => {
            let actual = Fingerprint::sha256(bytes);
            if actual == proposal.response_fingerprint {
                checks.push(VerificationCheck::passed(
                    CheckId::HealResponseFingerprint,
                    actual.short(16),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::HealResponseFingerprint,
                    "the stored Bright Data response is not the one the proposal summarises",
                    proposal.response_fingerprint.short(16),
                    actual.short(16),
                ));
            }
        }
        // A proposal on disk is itself the claim that a response existed, so the
        // response is required whenever the proposal parses.
        (Evidence::Present(_), None) => checks.push(VerificationCheck::failed(
            CheckId::HealResponseFingerprint,
            "a proposal was recorded but the response it summarises is missing",
            "heal-response.json",
            "missing",
        )),
        (parsed, _) => checks.push(parsed.unusable(
            CheckId::HealResponseFingerprint,
            receipt.heal_proposal_fingerprint.is_some(),
            "this run received no proposal",
        )),
    }

    match (&heal_proposal, receipt.heal_proposal_fingerprint) {
        (Evidence::Present(proposal), Some(recorded)) => {
            let actual = proposal.fingerprint();
            if actual == recorded {
                checks.push(VerificationCheck::passed(
                    CheckId::HealProposalFingerprint,
                    actual.short(16),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::HealProposalFingerprint,
                    "the stored proposal does not re-derive its recorded fingerprint",
                    recorded.short(16),
                    actual.short(16),
                ));
            }
        }
        (parsed, recorded) => checks.push(parsed.unusable(
            CheckId::HealProposalFingerprint,
            recorded.is_some(),
            "this run received no proposal",
        )),
    }

    // The proposal must answer the request that was actually sent — otherwise
    // an approval could be bound to a proposal for some other repair.
    match (&heal_request, &heal_proposal) {
        (Evidence::Present(request), Evidence::Present(proposal)) => {
            let expected = request.fingerprint();
            if proposal.request_fingerprint == expected {
                checks.push(VerificationCheck::passed(
                    CheckId::HealProposalAnswersRequest,
                    expected.short(16),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::HealProposalAnswersRequest,
                    "the proposal answers a different request",
                    expected.short(16),
                    proposal.request_fingerprint.short(16),
                ));
            }
        }
        (request, proposal) => {
            // Either half missing is only benign when neither exists.
            let claimed = receipt.heal_request_fingerprint.is_some()
                || receipt.heal_proposal_fingerprint.is_some();
            checks.push(unusable_evidence(
                CheckId::HealProposalAnswersRequest,
                weaker(request.state(), proposal.state()),
                claimed,
                "this run has no request/proposal pair",
            ));
        }
    }

    match (&approval, &heal_proposal) {
        (Evidence::Present(record), Evidence::Present(proposal)) => {
            let expected = proposal.fingerprint();
            if record.proposal_fingerprint == expected {
                checks.push(VerificationCheck::passed(
                    CheckId::ApprovalBinding,
                    format!(
                        "{} at {}{}",
                        expected.short(16),
                        record.decided_at,
                        if record.auto_approved {
                            " (auto-approved, unattended)"
                        } else {
                            ""
                        }
                    ),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::ApprovalBinding,
                    "the approval names a proposal that is not the one on record",
                    expected.short(16),
                    record.proposal_fingerprint.short(16),
                ));
            }
        }
        (record, proposal) => {
            let claimed = receipt.approval.is_some();
            checks.push(unusable_evidence(
                CheckId::ApprovalBinding,
                weaker(record.state(), proposal.state()),
                claimed,
                "this run approved nothing",
            ));
        }
    }

    // The budget comes from the receipt, not from the value being checked.
    if receipt.heal_rounds <= receipt.max_heal_rounds {
        checks.push(VerificationCheck::passed(
            CheckId::HealRoundBudget,
            format!(
                "{} of {} round(s)",
                receipt.heal_rounds, receipt.max_heal_rounds
            ),
        ));
    } else {
        checks.push(VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "more repair rounds than the budget allows",
            receipt.max_heal_rounds.to_string(),
            receipt.heal_rounds.to_string(),
        ));
    }

    // --- the repaired collection --------------------------------------
    match (evidence.collect_2, receipt.final_validation.as_ref()) {
        (Some(bytes), Some(summary)) => {
            let actual = Fingerprint::sha256(bytes);
            if actual == summary.payload_fingerprint {
                checks.push(VerificationCheck::passed(
                    CheckId::Collect2Fingerprint,
                    actual.short(16),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::Collect2Fingerprint,
                    "the stored repaired payload does not hash to the recorded value",
                    summary.payload_fingerprint.short(16),
                    actual.short(16),
                ));
            }
            checks.push(determinism_check(
                CheckId::Validation2Determinism,
                bytes,
                evidence.validation_2,
                true,
                contract,
                now,
            ));
        }
        (bytes, summary) => {
            let claimed = summary.is_some();
            checks.push(missing_bytes(
                CheckId::Collect2Fingerprint,
                bytes.is_some(),
                claimed,
                "this run never re-collected",
            ));
            checks.push(determinism_check(
                CheckId::Validation2Determinism,
                bytes.unwrap_or_default(),
                evidence.validation_2,
                claimed,
                contract,
                now,
            ));
        }
    }

    // --- the promise downstream depends on ------------------------------
    match (
        receipt.initial_validation.as_ref(),
        receipt.final_validation.as_ref(),
    ) {
        (Some(initial), Some(final_validation)) => {
            if initial.contract_id == final_validation.contract_id {
                checks.push(VerificationCheck::passed(
                    CheckId::SchemaStability,
                    initial.contract_id.clone(),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::SchemaStability,
                    "the repaired result was judged against a different contract",
                    initial.contract_id.clone(),
                    final_validation.contract_id.clone(),
                ));
            }
        }
        _ => checks.push(VerificationCheck::skipped(
            CheckId::SchemaStability,
            "this run has no before/after pair",
        )),
    }

    match (evidence.document, receipt.document_fingerprint) {
        (Some(bytes), Some(recorded)) => {
            let actual = Fingerprint::sha256(bytes);
            if actual == recorded {
                checks.push(VerificationCheck::passed(
                    CheckId::DocumentFingerprint,
                    actual.short(16),
                ));
            } else {
                checks.push(VerificationCheck::failed(
                    CheckId::DocumentFingerprint,
                    "the accepted document does not hash to the recorded value",
                    recorded.short(16),
                    actual.short(16),
                ));
            }
        }
        (bytes, recorded) => checks.push(missing_bytes(
            CheckId::DocumentFingerprint,
            bytes.is_some(),
            recorded.is_some(),
            "no document fingerprint was recorded",
        )),
    }

    VerificationReport {
        schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
        run_id: receipt.run_id.as_str().to_owned(),
        mode: receipt.mode,
        checks,
        verified_at: now,
    }
}

/// One evidence artifact, in one of the three states that matter.
///
/// The distinction is load-bearing. Collapsing "the run never produced this"
/// into "the bytes are gone" is what let a deleted file downgrade its check to
/// *not applicable* — and deletion is the easiest tamper there is.
enum Evidence<T> {
    /// The run legitimately never wrote it.
    Absent,
    /// It is on disk and does not parse.
    Unreadable,
    Present(T),
}

impl<T: serde::de::DeserializeOwned> Evidence<T> {
    fn parse(bytes: Option<&[u8]>) -> Self {
        match bytes {
            None => Self::Absent,
            Some(raw) => serde_json::from_slice(raw).map_or(Self::Unreadable, Self::Present),
        }
    }
}

/// [`Evidence`] without its payload, so two artifacts of different types can be
/// reasoned about together.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EvidenceState {
    Absent,
    Unreadable,
    Present,
}

impl<T> Evidence<T> {
    fn state(&self) -> EvidenceState {
        match self {
            Self::Absent => EvidenceState::Absent,
            Self::Unreadable => EvidenceState::Unreadable,
            Self::Present(_) => EvidenceState::Present,
        }
    }

    /// The check to emit when this artifact cannot be used.
    fn unusable(&self, id: CheckId, claimed: bool, nothing_to_check: &str) -> VerificationCheck {
        unusable_evidence(id, self.state(), claimed, nothing_to_check)
    }
}

/// `claimed` is whether the receipt records an identity for this artifact. A
/// receipt that names something it can no longer show is not "not applicable" —
/// it is a claim that failed to verify.
fn unusable_evidence(
    id: CheckId,
    state: EvidenceState,
    claimed: bool,
    nothing_to_check: &str,
) -> VerificationCheck {
    match state {
        EvidenceState::Unreadable => VerificationCheck::failed(
            id,
            "the stored evidence could not be parsed",
            "a readable artifact",
            "unreadable",
        ),
        EvidenceState::Absent if claimed => VerificationCheck::failed(
            id,
            "the receipt records this identity but the artifact is missing",
            "the artifact on disk",
            "missing",
        ),
        _ => VerificationCheck::skipped(id, nothing_to_check),
    }
}

/// Of a pair that must both be present, the state that explains the failure.
fn weaker(first: EvidenceState, second: EvidenceState) -> EvidenceState {
    if first == EvidenceState::Present {
        second
    } else {
        first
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
    use crate::receipt::{RunMode, ValidationSummary};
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
        for check in &report.checks {
            assert!(!check.id.as_str().is_empty());
            assert!(!check.title.is_empty());
            assert!(!check.detail.is_empty());
        }
        assert!(report.headline().contains("verified"));
    }
}
