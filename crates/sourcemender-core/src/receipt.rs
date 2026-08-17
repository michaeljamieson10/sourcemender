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
use sourcemender_foundation::{
    contains_private_path, Fingerprint, ProjectRelativePath, UtcTimestamp,
};

use crate::brightdata::{ApprovalDecision, BinarySource, CollectorId};
use crate::issue::IssueCode;
use crate::run::{RunId, RunJournal, RunState, DEFAULT_MAX_HEAL_ROUNDS};
use crate::validate::{ValidationReport, ValidationStatus};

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
pub struct ValidationSummary {
    pub status: ValidationStatus,
    pub contract_id: String,
    pub record_count: usize,
    pub payload_fingerprint: Fingerprint,
    /// Codes only. The detail text stays in the per-run validation file.
    pub issue_codes: Vec<IssueCode>,
    /// The fields a repair had to recover, when the failure was field-scoped.
    pub failing_fields: Vec<String>,
}

impl ValidationSummary {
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
}

/// Who decided what, against which proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub decision: ApprovalDecision,
    pub proposal_fingerprint: Fingerprint,
    pub decided_at: UtcTimestamp,
    /// True when `--auto-approve-heal` was used instead of a human decision.
    ///
    /// Recorded explicitly so an unattended rehearsal is never presented as a
    /// reviewed repair.
    pub auto_approved: bool,
}

/// Identity of the DGX-local analysis step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisIdentity {
    pub model: String,
    /// Immutable revision, so the analysis is reproducible.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_revision: Option<String>,
    pub request_fingerprint: Fingerprint,
    pub response_fingerprint: Fingerprint,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execute_ms: Option<u64>,
}

/// A produced file, referenced by a project-relative locator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// `narration`, `render`, `document`, ...
    pub kind: String,
    pub path: ProjectRelativePath,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Fingerprint>,
}

/// Measured wall-clock cost of each phase, for the reliability report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunDurations {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collect_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validate_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approve_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recollect_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narration_ms: Option<u64>,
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
    #[error("receipt would persist a private absolute path")]
    PrivatePath,
    #[error("receipt would persist credential-shaped text")]
    SecretLeak,
    #[error("receipt could not be encoded: {0}")]
    Encoding(String),
}

/// The complete, privacy-safe evidence trail for one run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunReceipt {
    pub schema_version: String,
    pub run_id: RunId,
    pub mode: RunMode,
    pub final_state: RunState,

    // --- what produced it ---------------------------------------------
    /// Repository commit the run executed from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_commit: Option<String>,
    /// Bright Data CLI version, exactly as reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightdata_cli_version: Option<String>,
    pub brightdata_binary_source: BinarySource,

    // --- what it collected --------------------------------------------
    pub contract_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collector_id: Option<CollectorId>,
    pub source_url_fingerprint: Fingerprint,
    pub source_origin: String,

    // --- the before/failure/heal/success sequence -----------------------
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_validation: Option<ValidationSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal_request_fingerprint: Option<Fingerprint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal_proposal_fingerprint: Option<Fingerprint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_validation: Option<ValidationSummary>,
    pub heal_rounds: u32,
    /// The budget `heal_rounds` was allowed to spend.
    ///
    /// Recorded rather than assumed: a verifier that re-derives the budget from
    /// the value it is checking cannot fail, which is no check at all. Older
    /// receipts predate the field and fall back to the default.
    #[serde(default = "default_max_heal_rounds")]
    pub max_heal_rounds: u32,

    // --- what it produced ----------------------------------------------
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_fingerprint: Option<Fingerprint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis: Option<AnalysisIdentity>,
    pub artifacts: Vec<ArtifactRef>,

    pub durations: RunDurations,
    pub started_at: UtcTimestamp,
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

    /// Whether this run is evidence of a genuine Bright Data self-heal.
    ///
    /// Requires all four: live mode, a real repair round, an approval, and a
    /// final verdict that passed. Anything less is not the claim.
    #[must_use]
    pub fn proves_live_self_heal(&self) -> bool {
        matches!(self.mode, RunMode::Live)
            && self.heal_rounds > 0
            && self
                .approval
                .as_ref()
                .is_some_and(|approval| matches!(approval.decision, ApprovalDecision::Approve))
            && self
                .final_validation
                .as_ref()
                .is_some_and(|validation| validation.status.passed())
    }

    /// Whether the repaired output kept the same contract as the failed one.
    ///
    /// Schema stability is the promise that lets downstream stages stay
    /// oblivious to the repair, so it is asserted rather than assumed.
    #[must_use]
    pub fn schema_remained_stable(&self) -> bool {
        match (&self.initial_validation, &self.final_validation) {
            (Some(initial), Some(final_validation)) => {
                initial.contract_id == final_validation.contract_id
            }
            _ => false,
        }
    }

    /// Encode, refusing to emit anything that would leak.
    pub fn to_canonical_json(&self) -> Result<Vec<u8>, ReceiptError> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| ReceiptError::Encoding(error.to_string()))?;
        Self::verify_privacy(&bytes)?;
        Ok(bytes)
    }

    /// Reject encoded receipt bytes that carry private or credential-shaped text.
    ///
    /// Runs over the *encoded* form rather than the struct so a field added
    /// later is covered automatically instead of needing a new check.
    pub fn verify_privacy(bytes: &[u8]) -> Result<(), ReceiptError> {
        let text = String::from_utf8_lossy(bytes);
        if contains_private_path(&text) {
            return Err(ReceiptError::PrivatePath);
        }
        // The shared list, plus the one shape that is a header rather than a
        // token prefix.
        for prefix in crate::brightdata::SECRET_TOKEN_PREFIXES
            .iter()
            .copied()
            .chain(std::iter::once("Bearer "))
        {
            let mut from = 0;
            while let Some(offset) = text[from..].find(prefix) {
                let start = from + offset;
                if !sourcemender_foundation::secret_prefix_is_inside_url(&text, start) {
                    return Err(ReceiptError::SecretLeak);
                }
                from = start + prefix.len();
            }
        }
        Ok(())
    }

    /// The human-facing before/failure/heal/success summary for the demo.
    #[must_use]
    pub fn narrative(&self) -> Vec<String> {
        let mut lines = vec![format!("Mode: {}", self.mode.banner())];
        if let Some(version) = &self.brightdata_cli_version {
            lines.push(format!(
                "Bright Data CLI {version} ({})",
                self.brightdata_binary_source.as_str()
            ));
        }
        if let Some(collector) = &self.collector_id {
            lines.push(format!("Collector {}", collector.as_str()));
        }
        lines.push(format!("Source {}", self.source_origin));
        if let Some(initial) = &self.initial_validation {
            if initial.status.passed() {
                lines.push(format!(
                    "First run passed with {} record(s)",
                    initial.record_count
                ));
            } else {
                lines.push(format!(
                    "First run REJECTED: {}",
                    if initial.failing_fields.is_empty() {
                        initial.issue_codes.first().map_or_else(
                            || "unusable output".to_owned(),
                            |code| code.summary().to_owned(),
                        )
                    } else {
                        format!("missing {}", initial.failing_fields.join(", "))
                    }
                ));
            }
        }
        if self.heal_rounds > 0 {
            lines.push(format!(
                "Self-healing requested ({} round(s))",
                self.heal_rounds
            ));
        }
        if let Some(approval) = &self.approval {
            lines.push(format!(
                "Repair {} at {}{}",
                match approval.decision {
                    ApprovalDecision::Approve => "APPROVED",
                    ApprovalDecision::Reject => "REJECTED",
                },
                approval.decided_at,
                if approval.auto_approved {
                    " (auto-approved, unattended)"
                } else {
                    ""
                }
            ));
        }
        if let Some(final_validation) = &self.final_validation {
            lines.push(format!(
                "Repaired run {} with {} record(s) against the same contract `{}`",
                if final_validation.status.passed() {
                    "PASSED"
                } else {
                    "still failed"
                },
                final_validation.record_count,
                final_validation.contract_id
            ));
        }
        if let Some(recovery) = self.durations.total_recovery_ms() {
            lines.push(format!(
                "Total recovery time {:.1}s",
                recovery as f64 / 1000.0
            ));
        }
        lines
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
    fn a_receipt_only_claims_a_live_heal_when_all_four_conditions_hold() {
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
    }

    #[test]
    fn schema_stability_across_the_repair_is_asserted_not_assumed() {
        let receipt = healed_receipt();
        assert!(receipt.schema_remained_stable());

        let mut drifted = receipt;
        drifted.final_validation.as_mut().unwrap().contract_id = "something-else".to_owned();
        assert!(!drifted.schema_remained_stable());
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
    fn an_ordinary_receipt_encodes_and_round_trips() {
        let receipt = healed_receipt();
        let bytes = receipt.to_canonical_json().unwrap();
        let decoded: RunReceipt = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded, receipt);
        assert_eq!(decoded.schema_version, RECEIPT_SCHEMA_VERSION);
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
    fn fixture_mode_is_labelled_unmistakably() {
        let mut receipt = healed_receipt();
        receipt.mode = RunMode::Fixture;
        assert!(receipt.narrative()[0].contains("FIXTURE"));
        assert!(receipt.narrative()[0].contains("no Bright Data call"));
    }
}
