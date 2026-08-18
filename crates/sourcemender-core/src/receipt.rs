//! The one signed summary that binds a whole run together.
//!
//! A receipt is what makes "Bright Data healed the scraper and the data came
//! back clean" checkable rather than merely claimed. It records the identities
//! of every step — what was collected, why it was rejected, what repair was
//! asked for, what was approved, what came back, and what was produced — and
//! deliberately records *only* identities.
//!
//! Privacy is enforced, not intended: [`RunReceipt::verify_privacy`] runs over
//! the encoded bytes before anything is written, and rejects a receipt that
//! carries a private absolute path or credential-shaped text.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, ProjectRelativePath, UtcTimestamp};

mod narrative;
mod persistence;
mod privacy;

use crate::brightdata::{ApprovalDecision, BinarySource, CollectorId};
use crate::issue::IssueCode;
use crate::run::{RunId, RunJournal, RunState, DEFAULT_MAX_HEAL_ROUNDS};
use crate::validate::{ValidationReport, ValidationStatus};

/// Schema identifier written into each run receipt.
pub const RECEIPT_SCHEMA_VERSION: &str = "sourcemender.research-receipt.v1";

/// Whether a run actually talked to Bright Data.
///
/// Recorded on every receipt so a fixture rehearsal can never be mistaken for
/// evidence of live sponsor functionality.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    /// Real Bright Data Scraper Studio calls.
    Live,
    /// Checked-in fixtures replayed offline. Never a substitute for live.
    Fixture,
    /// The mode could not be read — an unparseable receipt, for instance.
    ///
    /// Never written by a run; reporting such a receipt as `Fixture` would state
    /// something about it that nobody established.
    Unknown,
}

impl RunMode {
    /// Stable execution-mode spelling persisted in JSON output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Fixture => "fixture",
            Self::Unknown => "unknown",
        }
    }

    /// The banner shown in human output so the mode is never ambiguous.
    #[must_use]
    pub const fn banner(self) -> &'static str {
        match self {
            Self::Live => "LIVE — real Bright Data Scraper Studio",
            Self::Fixture => "FIXTURE — replayed offline, no Bright Data call",
            Self::Unknown => "UNKNOWN — the receipt does not say",
        }
    }
}

/// A compact, privacy-safe restatement of a validation verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationSummary {
    /// Pass/fail result of the deterministic gate.
    pub status: ValidationStatus,
    /// Extraction contract used for the verdict.
    #[serde(deserialize_with = "crate::contract::deserialize_contract_id")]
    pub contract_id: String,
    /// Number of records observed in the payload.
    pub record_count: usize,
    /// SHA-256 identity of the exact payload bytes.
    pub payload_fingerprint: Fingerprint,
    /// Codes only. The detail text stays in the per-run validation file.
    #[serde(deserialize_with = "crate::issue::deserialize_issue_codes")]
    pub issue_codes: Vec<IssueCode>,
    /// The fields a repair had to recover, when the failure was field-scoped.
    #[serde(deserialize_with = "persistence::deserialize_failing_fields")]
    pub failing_fields: Vec<String>,
}

impl ValidationSummary {
    /// Reduce a full validation report to its privacy-safe receipt identity.
    #[must_use]
    pub fn from_report(report: &ValidationReport) -> Self {
        Self {
            status: report.status,
            contract_id: report.contract_id.clone(),
            record_count: report.record_count,
            payload_fingerprint: report.payload_fingerprint,
            issue_codes: report.codes(),
            failing_fields: report
                .failing_fields()
                .into_iter()
                .map(|field| field.as_str().to_owned())
                .collect(),
        }
    }

    /// Explain a binary verdict that contradicts its compact diagnosis.
    fn shape_problem(&self) -> Option<&'static str> {
        if self.status.passed() {
            if self.record_count == 0 {
                return Some("passing validation summary records no admitted data");
            }
            if !self.issue_codes.is_empty() || !self.failing_fields.is_empty() {
                return Some("passing validation summary retains failure residue");
            }
        } else if self.issue_codes.is_empty() {
            return Some("failed validation summary carries no named diagnosis");
        }
        None
    }
}

/// Who decided what, against which proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRecord {
    /// Operator's explicit approve or reject decision.
    pub decision: ApprovalDecision,
    /// Exact proposal identity presented for review.
    pub proposal_fingerprint: Fingerprint,
    /// UTC time at which the decision was made.
    pub decided_at: UtcTimestamp,
    /// True when `--auto-approve-heal` was used instead of a human decision.
    ///
    /// Recorded explicitly so an unattended rehearsal is never presented as a
    /// reviewed repair.
    pub auto_approved: bool,
}

/// Identity of the DGX-local analysis step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisIdentity {
    /// Local model identifier reported by the analysis service.
    #[serde(deserialize_with = "crate::analysis::deserialize_model")]
    pub model: String,
    /// Immutable revision, so the analysis is reproducible.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "crate::analysis::deserialize_optional_model_revision"
    )]
    pub model_revision: Option<String>,
    /// SHA-256 identity of the exact prompt pair.
    pub request_fingerprint: Fingerprint,
    /// SHA-256 identity of the exact model response bytes.
    pub response_fingerprint: Fingerprint,
    /// Time spent waiting for local analysis capacity, when measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_ms: Option<u64>,
    /// Time spent executing local analysis, when measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execute_ms: Option<u64>,
}

/// A produced file, referenced by a project-relative locator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    /// `narration`, `render`, `document`, ...
    #[serde(deserialize_with = "persistence::deserialize_artifact_kind")]
    pub kind: String,
    /// Portable locator relative to the project root.
    #[serde(deserialize_with = "persistence::deserialize_artifact_path")]
    pub path: ProjectRelativePath,
    /// Content identity when the producer recorded one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Fingerprint>,
}

/// Measured wall-clock cost of each phase, for the reliability report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunDurations {
    /// Initial collector execution time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collect_ms: Option<u64>,
    /// Most recently recorded deterministic validation time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validate_ms: Option<u64>,
    /// Time spent obtaining the repair proposal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal_ms: Option<u64>,
    /// Time between proposal and operator decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approve_ms: Option<u64>,
    /// Repaired collector execution time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recollect_ms: Option<u64>,
    /// Model-analysis execution time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis_ms: Option<u64>,
    /// Narration synthesis time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narration_ms: Option<u64>,
    /// Final presentation render time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_ms: Option<u64>,
}

impl RunDurations {
    /// Fold in newly measured timings without erasing earlier ones.
    ///
    /// Each verb measures only its own stage, so a whole-run figure only exists
    /// if the verbs accumulate. Replacing the struct wholesale is what made the
    /// headline recovery time permanently blank: `approve` overwrote the
    /// `heal_ms` that `heal` had just recorded.
    pub fn merge_from(&mut self, other: &Self) {
        let fields: [(&mut Option<u64>, Option<u64>); 8] = [
            (&mut self.collect_ms, other.collect_ms),
            (&mut self.validate_ms, other.validate_ms),
            (&mut self.heal_ms, other.heal_ms),
            (&mut self.approve_ms, other.approve_ms),
            (&mut self.recollect_ms, other.recollect_ms),
            (&mut self.analysis_ms, other.analysis_ms),
            (&mut self.narration_ms, other.narration_ms),
            (&mut self.render_ms, other.render_ms),
        ];
        for (slot, measured) in fields {
            if let Some(value) = measured {
                *slot = Some(value);
            }
        }
    }

    /// Time from the first rejection to a passing revalidation.
    ///
    /// This is the number the submission actually cares about: how long the
    /// system took to notice it was broken and get itself working again.
    #[must_use]
    pub fn total_recovery_ms(&self) -> Option<u64> {
        let heal = self.heal_ms?;
        Some(
            heal.saturating_add(self.approve_ms.unwrap_or(0))
                .saturating_add(self.recollect_ms.unwrap_or(0))
                .saturating_add(self.validate_ms.unwrap_or(0)),
        )
    }
}

/// Something in a receipt would have leaked.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReceiptError {
    /// Serialized receipt contained a private absolute path.
    #[error("receipt would persist a private absolute path")]
    PrivatePath,
    /// Serialized receipt contained credential-shaped text.
    #[error("receipt would persist credential-shaped text")]
    SecretLeak,
    /// Receipt could not be serialized as canonical JSON.
    #[error("receipt could not be encoded: {0}")]
    Encoding(String),
    /// A public receipt value violated the same shape enforced during replay.
    #[error("receipt shape is invalid: {0}")]
    InvalidShape(String),
}

/// The complete, privacy-safe evidence trail for one run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunReceipt {
    /// Version of the persisted receipt shape.
    #[serde(deserialize_with = "persistence::deserialize_schema_version")]
    pub schema_version: String,
    /// Path-safe identity of the run.
    pub run_id: RunId,
    /// Whether the run used live Scraper Studio or offline fixtures.
    pub mode: RunMode,
    /// Last lifecycle state recorded by the run.
    pub final_state: RunState,

    // --- what produced it ---------------------------------------------
    /// Repository commit the run executed from.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "persistence::deserialize_optional_source_commit"
    )]
    pub source_commit: Option<String>,
    /// Bright Data CLI version, exactly as reported.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "persistence::deserialize_optional_cli_version"
    )]
    pub brightdata_cli_version: Option<String>,
    /// How the Bright Data executable was resolved.
    pub brightdata_binary_source: BinarySource,

    // --- what it collected --------------------------------------------
    /// Extraction contract applied throughout the run.
    #[serde(deserialize_with = "crate::contract::deserialize_contract_id")]
    pub contract_id: String,
    /// Custom collector used by the run, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collector_id: Option<CollectorId>,
    /// SHA-256 identity of the full source URL.
    pub source_url_fingerprint: Fingerprint,
    /// Recognizable host/path prefix with no query string.
    #[serde(deserialize_with = "persistence::deserialize_source_origin")]
    pub source_origin: String,

    // --- the before/failure/heal/success sequence -----------------------
    /// Deterministic verdict for the initial collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_validation: Option<ValidationSummary>,
    /// Identity of the repair request derived from the rejection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal_request_fingerprint: Option<Fingerprint>,
    /// Identity of the repair proposal returned for review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal_proposal_fingerprint: Option<Fingerprint>,
    /// Content-bound operator decision, when one occurred.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalRecord>,
    /// Deterministic verdict for the repaired collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_validation: Option<ValidationSummary>,
    /// Number of repair requests issued during the run.
    pub heal_rounds: u32,
    /// The budget `heal_rounds` was allowed to spend.
    ///
    /// Recorded rather than assumed: a verifier that re-derives the budget from
    /// the value it is checking cannot fail, which is no check at all. Older
    /// receipts predate the field and fall back to the default.
    #[serde(default = "default_max_heal_rounds")]
    pub max_heal_rounds: u32,

    // --- what it produced ----------------------------------------------
    /// Identity of the accepted canonical document, when produced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_fingerprint: Option<Fingerprint>,
    /// Local model provenance, when analysis completed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis: Option<AnalysisIdentity>,
    /// Portable references to additional products of the run.
    #[serde(deserialize_with = "persistence::deserialize_artifacts")]
    pub artifacts: Vec<ArtifactRef>,

    /// Measured wall-clock costs by lifecycle phase.
    pub durations: RunDurations,
    /// UTC time at which the run journal was created.
    pub started_at: UtcTimestamp,
    /// UTC time of the final receipt update.
    pub completed_at: UtcTimestamp,
}

/// Serde fallback for receipts written before the budget was recorded.
const fn default_max_heal_rounds() -> u32 {
    DEFAULT_MAX_HEAL_ROUNDS
}

impl RunReceipt {
    /// Seed a receipt from the journal, then fill in the produced identities.
    #[must_use]
    pub fn from_journal(journal: &RunJournal, mode: RunMode, binary_source: BinarySource) -> Self {
        Self {
            schema_version: RECEIPT_SCHEMA_VERSION.to_owned(),
            run_id: journal.run_id.clone(),
            mode,
            final_state: journal.state,
            source_commit: None,
            brightdata_cli_version: None,
            brightdata_binary_source: binary_source,
            contract_id: journal.contract_id.clone(),
            collector_id: journal.collector_id.clone(),
            source_url_fingerprint: journal.source_url_fingerprint,
            source_origin: journal.source_origin.clone(),
            initial_validation: None,
            heal_request_fingerprint: None,
            heal_proposal_fingerprint: None,
            approval: None,
            final_validation: None,
            heal_rounds: journal.heal_rounds,
            max_heal_rounds: journal.max_heal_rounds,
            document_fingerprint: None,
            analysis: None,
            artifacts: Vec::new(),
            durations: RunDurations::default(),
            started_at: journal.created_at,
            completed_at: journal.updated_at,
        }
    }

    /// Explain the first contradiction in this receipt's top-level claims.
    pub(crate) fn shape_problem(&self) -> Option<&'static str> {
        if self.schema_version != RECEIPT_SCHEMA_VERSION {
            return Some("schema version is not the one this build reads");
        }
        if matches!(self.mode, RunMode::Unknown) {
            return Some("persisted receipts must name live or fixture execution");
        }
        if self.started_at > self.completed_at {
            return Some("receipt completion time predates the start of the run");
        }
        if !crate::opportunity::source_origin_is_canonical(&self.source_origin) {
            return Some("receipt source origin is not the canonical public projection");
        }
        if let Some(problem) = self
            .initial_validation
            .as_ref()
            .and_then(ValidationSummary::shape_problem)
            .or_else(|| {
                self.final_validation
                    .as_ref()
                    .and_then(ValidationSummary::shape_problem)
            })
        {
            return Some(problem);
        }
        if let Some(problem) = self.repair_claim_problem() {
            return Some(problem);
        }

        let document_state = matches!(
            self.final_state,
            RunState::Accepted | RunState::Analyzed | RunState::Produced | RunState::Exhausted
        );
        if self.document_fingerprint.is_some() && !document_state {
            return Some("receipt records a document before the lifecycle could accept one");
        }
        if self.document_fingerprint.is_none()
            && matches!(
                self.final_state,
                RunState::Accepted | RunState::Analyzed | RunState::Produced
            )
        {
            return Some("accepted-or-later receipt is missing its document identity");
        }

        let analysis_state = matches!(
            self.final_state,
            RunState::Analyzed | RunState::Produced | RunState::Exhausted
        );
        if self.analysis.is_some() && !analysis_state {
            return Some("receipt records analysis before the lifecycle could produce it");
        }
        if self.analysis.is_none()
            && matches!(self.final_state, RunState::Analyzed | RunState::Produced)
        {
            return Some("analyzed-or-later receipt is missing its analysis identity");
        }
        None
    }

    /// Check the staged request → proposal → decision → result claim.
    fn repair_claim_problem(&self) -> Option<&'static str> {
        let has_request = self.heal_request_fingerprint.is_some();
        let has_proposal = self.heal_proposal_fingerprint.is_some();
        let has_approval = self.approval.is_some();
        let has_result = self.final_validation.is_some();
        let claims_repair = has_request || has_proposal || has_approval || has_result;

        if self.heal_rounds > self.max_heal_rounds {
            return Some("receipt repair count exceeds its recorded budget");
        }
        if self.heal_rounds == 0 && claims_repair {
            return Some("receipt claims repair evidence but records zero repair rounds");
        }
        if self.heal_rounds > 0 && !has_request {
            return Some("receipt records a repair round without its request identity");
        }
        if has_proposal && !has_request {
            return Some("receipt records a proposal without its repair request");
        }
        if has_approval && !has_proposal {
            return Some("receipt records a decision without its proposal identity");
        }
        if has_request
            && self
                .initial_validation
                .as_ref()
                .is_none_or(|summary| summary.status.passed())
        {
            return Some("receipt records a repair request without a failed initial verdict");
        }

        if let Some(approval) = self.approval.as_ref() {
            if self.heal_proposal_fingerprint != Some(approval.proposal_fingerprint) {
                return Some("receipt decision names a different repair proposal");
            }
            if !(self.started_at..=self.completed_at).contains(&approval.decided_at) {
                return Some("receipt decision time falls outside the run");
            }
            if has_result && !matches!(approval.decision, ApprovalDecision::Approve) {
                return Some("receipt records a repaired result after rejecting the proposal");
            }
        }
        if has_result && !has_approval {
            return Some("receipt records a repaired result without an approval");
        }
        None
    }

    /// Whether this receipt carries an internally consistent live self-heal claim.
    ///
    /// The claim requires live mode, a failed first verdict, a bounded repair,
    /// the request/proposal identities, an approval bound to that exact
    /// proposal, and a passing verdict against the unchanged contract. This is
    /// deliberately stricter than merely seeing a successful final status.
    /// Independent evidence still has to pass [`crate::verify_run`] before a
    /// presentation can call the claim verified.
    #[must_use]
    pub fn proves_live_self_heal(&self) -> bool {
        self.schema_version == RECEIPT_SCHEMA_VERSION
            && matches!(self.mode, RunMode::Live)
            && matches!(
                self.final_state,
                RunState::Accepted | RunState::Analyzed | RunState::Produced
            )
            && self.collector_id.is_some()
            && self.started_at <= self.completed_at
            && self.heal_rounds > 0
            && self.heal_rounds <= self.max_heal_rounds
            && self.heal_request_fingerprint.is_some()
            && self.has_consistent_approval()
            && self.validation_chain_proves_recovery()
    }

    /// Whether the recorded approval belongs to this run and exact proposal.
    fn has_consistent_approval(&self) -> bool {
        self.approval.as_ref().is_some_and(|approval| {
            matches!(approval.decision, ApprovalDecision::Approve)
                && self.heal_proposal_fingerprint == Some(approval.proposal_fingerprint)
                && approval.decided_at >= self.started_at
                && approval.decided_at <= self.completed_at
        })
    }

    /// Whether the compact before/after summaries describe a real recovery.
    fn validation_chain_proves_recovery(&self) -> bool {
        self.initial_validation
            .as_ref()
            .zip(self.final_validation.as_ref())
            .is_some_and(|(initial, final_validation)| {
                !initial.status.passed()
                    && !initial.issue_codes.is_empty()
                    && final_validation.status.passed()
                    && final_validation.record_count > 0
                    && final_validation.issue_codes.is_empty()
                    && final_validation.failing_fields.is_empty()
                    && initial.payload_fingerprint != final_validation.payload_fingerprint
                    && self.schema_remained_stable()
            })
    }

    /// Whether the repaired output kept the same contract as the failed one.
    ///
    /// Schema stability is the promise that lets downstream stages stay
    /// oblivious to the repair, so it is asserted rather than assumed.
    #[must_use]
    pub fn schema_remained_stable(&self) -> bool {
        match (&self.initial_validation, &self.final_validation) {
            (Some(initial), Some(final_validation)) => {
                initial.contract_id == self.contract_id
                    && final_validation.contract_id == self.contract_id
            }
            _ => false,
        }
    }

    /// Encode, refusing to emit anything that would leak.
    ///
    /// # Errors
    ///
    /// Returns [`ReceiptError::Encoding`] if JSON encoding fails, or a privacy
    /// error if the encoded receipt contains a secret-shaped token or private
    /// filesystem path.
    pub fn to_canonical_json(&self) -> Result<Vec<u8>, ReceiptError> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| ReceiptError::Encoding(error.to_string()))?;
        serde_json::from_slice::<Self>(&bytes)
            .map_err(|error| ReceiptError::InvalidShape(error.to_string()))?;
        Self::verify_privacy(&bytes)?;
        if let Some(problem) = self.shape_problem() {
            return Err(ReceiptError::InvalidShape(problem.to_owned()));
        }
        Ok(bytes)
    }

    /// Reject encoded receipt bytes that carry private or credential-shaped text.
    ///
    /// Runs over the *encoded* form rather than the struct so a field added
    /// later is covered automatically instead of needing a new check.
    ///
    /// # Errors
    ///
    /// Returns a [`ReceiptError`] identifying the first prohibited secret shape
    /// or private path found in `bytes`.
    pub fn verify_privacy(bytes: &[u8]) -> Result<(), ReceiptError> {
        privacy::verify(bytes)
    }

    /// The human-facing before/failure/heal/success summary for the demo.
    #[must_use]
    pub fn narrative(&self) -> Vec<String> {
        narrative::lines(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::ExtractionContract;
    use crate::opportunity::SourceUrl;
    use crate::validate::validate_payload;
    use serde_json::json;

    fn at(value: &str) -> UtcTimestamp {
        UtcTimestamp::parse(value).unwrap()
    }

    fn url() -> SourceUrl {
        SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap()
    }

    fn journal() -> RunJournal {
        RunJournal::new(
            RunId::parse("run-20260817-0001").unwrap(),
            "opportunity-hardware-grade",
            &url(),
            false,
            at("2026-08-17T12:00:00Z"),
        )
    }

    fn failed_summary() -> ValidationSummary {
        let payload = serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T11:59:00Z"
        }]))
        .unwrap();
        let report = validate_payload(
            &payload,
            &ExtractionContract::hardware_grade(),
            at("2026-08-17T12:00:00Z"),
        )
        .report;
        ValidationSummary::from_report(&report)
    }

    fn passed_summary() -> ValidationSummary {
        ValidationSummary {
            status: ValidationStatus::Passed,
            contract_id: "opportunity-hardware-grade".to_owned(),
            record_count: 3,
            payload_fingerprint: Fingerprint::sha256(b"repaired"),
            issue_codes: Vec::new(),
            failing_fields: Vec::new(),
        }
    }

    fn healed_receipt() -> RunReceipt {
        let mut receipt = RunReceipt::from_journal(&journal(), RunMode::Live, BinarySource::Npx);
        receipt.brightdata_cli_version = Some("0.3.3".to_owned());
        receipt.collector_id =
            Some(crate::brightdata::CollectorId::parse("c_mpohus372o5tmid1jk").unwrap());
        receipt.initial_validation = Some(failed_summary());
        receipt.heal_request_fingerprint = Some(Fingerprint::sha256(b"request"));
        receipt.heal_proposal_fingerprint = Some(Fingerprint::sha256(b"proposal"));
        receipt.approval = Some(ApprovalRecord {
            decision: ApprovalDecision::Approve,
            proposal_fingerprint: Fingerprint::sha256(b"proposal"),
            decided_at: at("2026-08-17T12:15:00Z"),
            auto_approved: false,
        });
        receipt.final_validation = Some(passed_summary());
        receipt.heal_rounds = 1;
        receipt.final_state = RunState::Accepted;
        receipt.document_fingerprint = Some(Fingerprint::sha256(b"document"));
        receipt.completed_at = at("2026-08-17T12:20:00Z");
        receipt.durations = RunDurations {
            collect_ms: Some(31_000),
            validate_ms: Some(4),
            heal_ms: Some(413_000),
            approve_ms: Some(52_000),
            recollect_ms: Some(29_000),
            ..RunDurations::default()
        };
        receipt
    }

    #[test]
    fn execution_modes_have_stable_wire_and_banner_text() {
        for (mode, wire, banner) in [
            (
                RunMode::Live,
                "live",
                "LIVE — real Bright Data Scraper Studio",
            ),
            (
                RunMode::Fixture,
                "fixture",
                "FIXTURE — replayed offline, no Bright Data call",
            ),
            (
                RunMode::Unknown,
                "unknown",
                "UNKNOWN — the receipt does not say",
            ),
        ] {
            assert_eq!(mode.as_str(), wire);
            assert_eq!(mode.banner(), banner);
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(wire));
        }
    }

    #[test]
    fn a_receipt_only_claims_a_live_heal_for_a_complete_consistent_chain() {
        let receipt = healed_receipt();
        assert!(receipt.proves_live_self_heal());

        // Fixture mode is never evidence of live sponsor functionality.
        let mut fixture = receipt.clone();
        fixture.mode = RunMode::Fixture;
        assert!(!fixture.proves_live_self_heal());

        // No repair happened.
        let mut unhealed = receipt.clone();
        unhealed.heal_rounds = 0;
        assert!(!unhealed.proves_live_self_heal());

        // Rejected repairs are not successes.
        let mut rejected = receipt.clone();
        rejected.approval.as_mut().unwrap().decision = ApprovalDecision::Reject;
        assert!(!rejected.proves_live_self_heal());

        // A repair that did not actually fix it is not a success either.
        let mut still_broken = receipt.clone();
        still_broken.final_validation.as_mut().unwrap().status = ValidationStatus::Failed;
        assert!(!still_broken.proves_live_self_heal());

        // There must be a failed state to repair in the first place.
        let mut never_failed = receipt.clone();
        never_failed.initial_validation.as_mut().unwrap().status = ValidationStatus::Passed;
        assert!(!never_failed.proves_live_self_heal());

        // A bare failed label is not a diagnosis that could drive a repair.
        let mut unnamed_failure = receipt.clone();
        unnamed_failure
            .initial_validation
            .as_mut()
            .unwrap()
            .issue_codes
            .clear();
        assert!(!unnamed_failure.proves_live_self_heal());

        // A passing summary cannot retain contradictory failure residue.
        let mut passing_with_issues = receipt.clone();
        passing_with_issues
            .final_validation
            .as_mut()
            .unwrap()
            .issue_codes
            .push(IssueCode::ResearchNotJson);
        assert!(!passing_with_issues.proves_live_self_heal());

        let mut passing_with_failing_fields = receipt.clone();
        passing_with_failing_fields
            .final_validation
            .as_mut()
            .unwrap()
            .failing_fields
            .push("hardware_prize".to_owned());
        assert!(!passing_with_failing_fields.proves_live_self_heal());

        let mut passing_without_records = receipt.clone();
        passing_without_records
            .final_validation
            .as_mut()
            .unwrap()
            .record_count = 0;
        assert!(!passing_without_records.proves_live_self_heal());

        // A complete content-identity chain is required.
        let mut missing_request = receipt.clone();
        missing_request.heal_request_fingerprint = None;
        assert!(!missing_request.proves_live_self_heal());

        let mut stale_approval = receipt.clone();
        stale_approval
            .approval
            .as_mut()
            .unwrap()
            .proposal_fingerprint = Fingerprint::sha256(b"a different proposal");
        assert!(!stale_approval.proves_live_self_heal());

        // A repair cannot earn the label by exceeding its declared budget.
        let mut over_budget = receipt.clone();
        over_budget.heal_rounds = over_budget.max_heal_rounds + 1;
        assert!(!over_budget.proves_live_self_heal());

        let mut not_accepted = receipt.clone();
        not_accepted.final_state = RunState::Validated;
        assert!(!not_accepted.proves_live_self_heal());

        // Re-labelling the same bytes is not evidence that extraction changed.
        let mut unchanged_payload = receipt.clone();
        let initial_fingerprint = unchanged_payload
            .initial_validation
            .as_ref()
            .unwrap()
            .payload_fingerprint;
        unchanged_payload
            .final_validation
            .as_mut()
            .unwrap()
            .payload_fingerprint = initial_fingerprint;
        assert!(!unchanged_payload.proves_live_self_heal());

        let mut decision_outside_run = receipt.clone();
        decision_outside_run.approval.as_mut().unwrap().decided_at = at("2026-08-17T12:21:00Z");
        assert!(!decision_outside_run.proves_live_self_heal());

        // Changing the acceptance contract is not repairing the collector.
        let mut contract_drift = receipt;
        contract_drift
            .final_validation
            .as_mut()
            .unwrap()
            .contract_id = "an-easier-contract".to_owned();
        assert!(!contract_drift.proves_live_self_heal());
    }

    #[test]
    fn schema_stability_across_the_repair_is_asserted_not_assumed() {
        let receipt = healed_receipt();
        assert!(receipt.schema_remained_stable());

        let mut drifted = receipt.clone();
        drifted.final_validation.as_mut().unwrap().contract_id = "something-else".to_owned();
        assert!(!drifted.schema_remained_stable());

        let mut no_initial_verdict = receipt.clone();
        no_initial_verdict.initial_validation = None;
        assert!(!no_initial_verdict.schema_remained_stable());

        let mut no_final_verdict = receipt;
        no_final_verdict.final_validation = None;
        assert!(!no_final_verdict.schema_remained_stable());

        let mut receipt_drifted = healed_receipt();
        receipt_drifted.contract_id = "a-different-contract".to_owned();
        assert!(!receipt_drifted.schema_remained_stable());
    }

    #[test]
    fn a_receipt_refuses_to_encode_a_private_path() {
        let mut receipt = healed_receipt();
        receipt.source_origin = "/home/operator/projects/secret".to_owned();
        assert_eq!(
            receipt.to_canonical_json().unwrap_err(),
            ReceiptError::PrivatePath
        );
    }

    #[test]
    fn a_receipt_refuses_to_encode_credential_shaped_text() {
        let mut receipt = healed_receipt();
        receipt.brightdata_cli_version = Some(format!("0.3.3 {}{}", "sk-live", "A".repeat(16)));
        assert_eq!(
            receipt.to_canonical_json().unwrap_err(),
            ReceiptError::SecretLeak
        );
    }

    #[test]
    fn receipt_privacy_accepts_prose_and_public_url_slugs() {
        for text in [
            b"Bearer of good news".as_slice(),
            b"Bearer short".as_slice(),
            b"https://example.com/news/sk-group-and-nvidia-partnership".as_slice(),
            b"worker emitted \xff but no private material".as_slice(),
        ] {
            RunReceipt::verify_privacy(text).unwrap();
        }
    }

    #[test]
    fn receipt_privacy_rejects_every_shared_secret_shape() {
        for prefix in crate::brightdata::SECRET_TOKEN_PREFIXES {
            let text = format!("worker output: {prefix}abcdefghijklmnop");
            assert_eq!(
                RunReceipt::verify_privacy(text.as_bytes()).unwrap_err(),
                ReceiptError::SecretLeak,
                "admitted secret prefix {prefix}",
            );
        }
        assert_eq!(
            RunReceipt::verify_privacy(b"Authorization: Bearer abcdef123456").unwrap_err(),
            ReceiptError::SecretLeak,
        );
    }

    #[test]
    fn a_public_slug_does_not_hide_a_later_secret() {
        let text = format!(
            "https://example.com/news/sk-group-and-nvidia token {}{}",
            "sk-live",
            "A".repeat(16)
        );

        assert_eq!(
            RunReceipt::verify_privacy(text.as_bytes()).unwrap_err(),
            ReceiptError::SecretLeak,
        );
    }

    #[test]
    fn an_ordinary_receipt_encodes_and_round_trips() {
        let receipt = healed_receipt();
        let bytes = receipt.to_canonical_json().unwrap();
        let decoded: RunReceipt = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded, receipt);
        assert_eq!(decoded.schema_version, RECEIPT_SCHEMA_VERSION);
    }

    #[test]
    fn persisted_artifact_references_are_bounded_and_unique() {
        let receipt = serde_json::to_value(healed_receipt()).unwrap();

        let mut duplicate = receipt.clone();
        duplicate["artifacts"] = json!([
            {"kind": "document", "path": "outputs/result.json"},
            {"kind": "render", "path": "outputs/result.json"}
        ]);
        assert!(serde_json::from_value::<RunReceipt>(duplicate).is_err());

        let artifact = |index: usize| {
            json!({
                "kind": "document",
                "path": format!("outputs/result-{index}.json")
            })
        };
        let mut at_limit = receipt.clone();
        at_limit["artifacts"] = serde_json::Value::Array(
            (0..persistence::MAX_RECEIPT_ARTIFACTS)
                .map(&artifact)
                .collect(),
        );
        assert!(serde_json::from_value::<RunReceipt>(at_limit).is_ok());

        let mut excess = receipt.clone();
        excess["artifacts"] = serde_json::Value::Array(
            (0..=persistence::MAX_RECEIPT_ARTIFACTS)
                .map(artifact)
                .collect(),
        );
        assert!(serde_json::from_value::<RunReceipt>(excess).is_err());

        let mut long_kind = receipt.clone();
        long_kind["artifacts"] = json!([{
            "kind": "x".repeat(65),
            "path": "outputs/result.json"
        }]);
        assert!(serde_json::from_value::<RunReceipt>(long_kind).is_err());

        let mut long_path = receipt;
        long_path["artifacts"] = json!([{
            "kind": "document",
            "path": format!("outputs/{}", "x".repeat(505))
        }]);
        assert!(serde_json::from_value::<RunReceipt>(long_path).is_err());
    }

    #[test]
    fn persisted_validation_summaries_use_the_registered_vocabulary() {
        let receipt = serde_json::to_value(healed_receipt()).unwrap();

        let mut duplicate_code = receipt.clone();
        let code = duplicate_code["initial_validation"]["issue_codes"][0].clone();
        duplicate_code["initial_validation"]["issue_codes"]
            .as_array_mut()
            .unwrap()
            .push(code);
        assert!(serde_json::from_value::<RunReceipt>(duplicate_code).is_err());

        let mut duplicate_field = receipt.clone();
        let field = duplicate_field["initial_validation"]["failing_fields"][0].clone();
        duplicate_field["initial_validation"]["failing_fields"]
            .as_array_mut()
            .unwrap()
            .push(field);
        assert!(serde_json::from_value::<RunReceipt>(duplicate_field).is_err());

        let mut unknown_field = receipt.clone();
        unknown_field["initial_validation"]["failing_fields"] = json!(["future_field"]);
        assert!(serde_json::from_value::<RunReceipt>(unknown_field).is_err());

        let mut long_contract = receipt;
        long_contract["initial_validation"]["contract_id"] = json!("x".repeat(129));
        assert!(serde_json::from_value::<RunReceipt>(long_contract).is_err());
    }

    #[test]
    fn persisted_receipt_metadata_is_bounded_and_canonical() {
        let receipt = serde_json::to_value(healed_receipt()).unwrap();
        let cases = [
            (
                "schema_version",
                json!("x".repeat(persistence::MAX_RECEIPT_SCHEMA_CHARS + 1)),
            ),
            (
                "source_commit",
                json!("a".repeat(persistence::MAX_SOURCE_COMMIT_CHARS + 1)),
            ),
            ("source_commit", json!("not-a-commit")),
            (
                "brightdata_cli_version",
                json!("x".repeat(persistence::MAX_CLI_VERSION_CHARS + 1)),
            ),
            ("brightdata_cli_version", json!("0.3.3\nforged")),
            (
                "source_origin",
                json!("x".repeat(persistence::MAX_SOURCE_ORIGIN_CHARS + 1)),
            ),
            ("source_origin", json!("example.com\nforged")),
            ("contract_id", json!("x".repeat(129))),
        ];

        for (field, value) in cases {
            let mut changed = receipt.clone();
            changed[field] = value;
            assert!(
                serde_json::from_value::<RunReceipt>(changed).is_err(),
                "admitted invalid {field}"
            );
        }
    }

    #[test]
    fn canonical_encoding_reapplies_replay_admission() {
        let mut receipt = healed_receipt();
        receipt.source_commit = Some("a".repeat(persistence::MAX_SOURCE_COMMIT_CHARS + 1));
        assert!(matches!(
            receipt.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));

        let mut impossible_state = healed_receipt();
        impossible_state.final_state = RunState::ValidationFailed;
        assert!(matches!(
            impossible_state.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));

        let mut noncanonical_origin = healed_receipt();
        noncanonical_origin.source_origin = "example.com/one/two".to_owned();
        assert!(matches!(
            noncanonical_origin.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));

        let mut contradictory_verdict = healed_receipt();
        contradictory_verdict
            .final_validation
            .as_mut()
            .unwrap()
            .issue_codes
            .push(IssueCode::ResearchNotJson);
        assert!(matches!(
            contradictory_verdict.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));

        let mut unnamed_failure = healed_receipt();
        unnamed_failure
            .initial_validation
            .as_mut()
            .unwrap()
            .issue_codes
            .clear();
        assert!(matches!(
            unnamed_failure.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));

        let mut missing_request = healed_receipt();
        missing_request.heal_request_fingerprint = None;
        assert!(matches!(
            missing_request.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));

        let mut stale_decision = healed_receipt();
        stale_decision
            .approval
            .as_mut()
            .unwrap()
            .proposal_fingerprint = Fingerprint::sha256(b"another proposal");
        assert!(matches!(
            stale_decision.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));

        let mut rejected_result = healed_receipt();
        rejected_result.approval.as_mut().unwrap().decision = ApprovalDecision::Reject;
        assert!(matches!(
            rejected_result.to_canonical_json().unwrap_err(),
            ReceiptError::InvalidShape(_)
        ));
    }

    #[test]
    fn receipt_analysis_identity_reuses_model_provenance_admission() {
        let identity = AnalysisIdentity {
            model: "open-model/briefing".to_owned(),
            model_revision: Some("sha-abcdef".to_owned()),
            request_fingerprint: Fingerprint::sha256(b"request"),
            response_fingerprint: Fingerprint::sha256(b"response"),
            queue_ms: Some(4),
            execute_ms: Some(900),
        };
        let baseline = serde_json::to_value(identity).unwrap();

        let mut blank_model = baseline.clone();
        blank_model["model"] = json!("   ");
        assert!(serde_json::from_value::<AnalysisIdentity>(blank_model).is_err());

        let mut oversized_model = baseline.clone();
        oversized_model["model"] = json!("x".repeat(257));
        assert!(serde_json::from_value::<AnalysisIdentity>(oversized_model).is_err());

        let mut oversized_revision = baseline;
        oversized_revision["model_revision"] = json!("x".repeat(129));
        assert!(serde_json::from_value::<AnalysisIdentity>(oversized_revision).is_err());
    }

    #[test]
    fn legacy_receipts_receive_the_original_heal_budget() {
        let mut value = serde_json::to_value(healed_receipt()).unwrap();
        value.as_object_mut().unwrap().remove("max_heal_rounds");

        let decoded: RunReceipt = serde_json::from_value(value).unwrap();
        assert_eq!(decoded.max_heal_rounds, DEFAULT_MAX_HEAL_ROUNDS);
    }

    #[test]
    fn encoding_is_deterministic_for_the_same_run() {
        let receipt = healed_receipt();
        assert_eq!(
            receipt.to_canonical_json().unwrap(),
            receipt.to_canonical_json().unwrap()
        );
    }

    #[test]
    fn the_receipt_never_contains_the_full_source_url() {
        let bytes = healed_receipt().to_canonical_json().unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("https://www.wemakedevs.org/hackathons/scrape-verse"));
        assert!(text.contains("wemakedevs.org/hackathons"));
    }

    #[test]
    fn total_recovery_time_sums_the_repair_phases() {
        let receipt = healed_receipt();
        // heal + approve + recollect + validate
        assert_eq!(
            receipt.durations.total_recovery_ms(),
            Some(413_000 + 52_000 + 29_000 + 4)
        );
        // A run that never healed has no recovery time to report.
        assert_eq!(RunDurations::default().total_recovery_ms(), None);
    }

    #[test]
    fn every_duration_field_participates_in_incremental_updates() {
        // Keep every field explicit. Adding a phase should fail this test at
        // compile time until its merge behavior is consciously included.
        let mut accumulated = RunDurations {
            collect_ms: Some(1),
            validate_ms: None,
            heal_ms: Some(3),
            approve_ms: None,
            recollect_ms: Some(5),
            analysis_ms: None,
            narration_ms: Some(7),
            render_ms: None,
        };
        accumulated.merge_from(&RunDurations {
            collect_ms: None,
            validate_ms: Some(2),
            heal_ms: None,
            approve_ms: Some(4),
            recollect_ms: None,
            analysis_ms: Some(6),
            narration_ms: None,
            render_ms: Some(8),
        });

        assert_eq!(
            accumulated,
            RunDurations {
                collect_ms: Some(1),
                validate_ms: Some(2),
                heal_ms: Some(3),
                approve_ms: Some(4),
                recollect_ms: Some(5),
                analysis_ms: Some(6),
                narration_ms: Some(7),
                render_ms: Some(8),
            }
        );
    }

    #[test]
    fn the_narrative_tells_the_before_failure_heal_success_story() {
        let lines = healed_receipt().narrative();
        let joined = lines.join("\n");
        assert!(joined.contains("LIVE"));
        assert!(joined.contains("REJECTED"));
        assert!(joined.contains("hardware_prize"));
        assert!(joined.contains("Self-healing requested"));
        assert!(joined.contains("APPROVED"));
        assert!(joined.contains("PASSED"));
        assert!(joined.contains("Total recovery time"));
    }

    #[test]
    fn an_auto_approved_repair_says_so_out_loud() {
        let mut receipt = healed_receipt();
        receipt.approval.as_mut().unwrap().auto_approved = true;
        assert!(receipt
            .narrative()
            .join("\n")
            .contains("auto-approved, unattended"));
    }

    #[test]
    fn an_unchanged_success_is_not_narrated_as_a_repair() {
        let mut receipt = healed_receipt();
        receipt.initial_validation = Some(passed_summary());
        receipt.heal_rounds = 0;
        receipt.approval = None;
        receipt.final_validation = None;
        receipt.durations = RunDurations::default();

        let narrative = receipt.narrative().join("\n");
        assert!(narrative.contains("First run passed with 3 record(s)"));
        assert!(!narrative.contains("Self-healing requested"));
        assert!(!narrative.contains("Repaired run"));
        assert!(!narrative.contains("Total recovery time"));
    }

    #[test]
    fn rejected_and_unsuccessful_repairs_are_narrated_honestly() {
        let mut receipt = healed_receipt();
        receipt.approval.as_mut().unwrap().decision = ApprovalDecision::Reject;
        receipt.final_validation.as_mut().unwrap().status = ValidationStatus::Failed;

        let narrative = receipt.narrative().join("\n");
        assert!(narrative.contains("Repair REJECTED"));
        assert!(narrative.contains("Repaired run still failed"));
        assert!(!narrative.contains("Repaired run PASSED"));
    }

    #[test]
    fn an_issue_code_explains_a_failure_without_field_names() {
        let mut receipt = healed_receipt();
        let initial = receipt.initial_validation.as_mut().unwrap();
        initial.failing_fields.clear();
        let expected_reason = initial.issue_codes[0].summary();

        assert!(receipt
            .narrative()
            .join("\n")
            .contains(&format!("First run REJECTED: {expected_reason}")));
    }

    #[test]
    fn a_failure_without_diagnostics_uses_a_conservative_reason() {
        let mut receipt = healed_receipt();
        let initial = receipt.initial_validation.as_mut().unwrap();
        initial.failing_fields.clear();
        initial.issue_codes.clear();

        assert!(receipt
            .narrative()
            .join("\n")
            .contains("First run REJECTED: unusable output"));
    }

    #[test]
    fn a_receipt_without_validation_still_identifies_its_producer_and_source() {
        let mut receipt = healed_receipt();
        receipt.initial_validation = None;
        receipt.final_validation = None;

        let narrative = receipt.narrative().join("\n");
        assert!(narrative.contains("Bright Data CLI 0.3.3 (npx)"));
        assert!(narrative.contains("Collector c_mpohus372o5tmid1jk"));
        assert!(narrative.contains("Source www.wemakedevs.org/hackathons"));
        assert!(!narrative.contains("First run"));
        assert!(!narrative.contains("Repaired run"));
    }

    #[test]
    fn fixture_mode_is_labelled_unmistakably() {
        let mut receipt = healed_receipt();
        receipt.mode = RunMode::Fixture;
        assert!(receipt.narrative()[0].contains("FIXTURE"));
        assert!(receipt.narrative()[0].contains("no Bright Data call"));
    }
}
