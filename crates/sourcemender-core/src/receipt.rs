//! The one content-bound summary that ties a whole run together.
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

mod claim;
mod duration;
mod error;
mod narrative;
mod persistence;
mod privacy;
mod shape;
mod summary;

pub use duration::RunDurations;
pub use error::ReceiptError;
pub(crate) use shape::RepairClaims;
pub use summary::ValidationSummary;

use crate::brightdata::{ApprovalDecision, BinarySource, CollectorId};
use crate::run::{RunId, RunJournal, RunState, DEFAULT_MAX_HEAL_ROUNDS};
use crate::text::{is_lowercase_registry_key, strings_equal};

/// Schema identifier written into each run receipt.
pub const RECEIPT_SCHEMA_VERSION: &str = "sourcemender.research-receipt.v1";
/// Absolute ceiling for one encoded receipt before it reaches disk.
pub const MAX_RECEIPT_BYTES: usize = 4 * 1024 * 1024;
/// Repair chains the v1 receipt can represent with complete artifact lineage.
///
/// The run journal can model a deliberately raised operating budget, but this
/// receipt schema has one request/proposal/decision/result slot. A future
/// multi-round receipt must version those singleton fields into a bounded
/// ordered sequence before a larger value can become independently provable.
pub const MAX_RECEIPT_HEAL_ROUNDS: u32 = 1;

const _: () = assert!(
    DEFAULT_MAX_HEAL_ROUNDS == MAX_RECEIPT_HEAL_ROUNDS,
    "the default run budget must fit the current receipt proof shape"
);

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

/// One authoritative row for each execution mode's machine and human meaning.
struct RunModeSpec {
    mode: RunMode,
    wire_name: &'static str,
    banner: &'static str,
}

macro_rules! run_mode_spec {
    ($mode:ident, $wire:literal => $banner:literal) => {
        RunModeSpec {
            mode: RunMode::$mode,
            wire_name: $wire,
            banner: $banner,
        }
    };
}

const RUN_MODE_COUNT: usize = RunMode::Unknown as usize + 1;
const RUN_MODE_SPECS: [RunModeSpec; RUN_MODE_COUNT] = [
    run_mode_spec!(Live, "live" => "LIVE — real Bright Data Scraper Studio"),
    run_mode_spec!(Fixture, "fixture" => "FIXTURE — replayed offline, no Bright Data call"),
    run_mode_spec!(Unknown, "unknown" => "UNKNOWN — the receipt does not say"),
];

const _: () = {
    let mut index = 0;
    while index < RUN_MODE_SPECS.len() {
        assert!(RUN_MODE_SPECS[index].mode as usize == index);
        assert!(is_lowercase_registry_key(RUN_MODE_SPECS[index].wire_name));
        assert!(!RUN_MODE_SPECS[index].banner.is_empty());
        let mut prior = 0;
        while prior < index {
            assert!(!strings_equal(
                RUN_MODE_SPECS[prior].wire_name,
                RUN_MODE_SPECS[index].wire_name
            ));
            assert!(!strings_equal(
                RUN_MODE_SPECS[prior].banner,
                RUN_MODE_SPECS[index].banner
            ));
            prior += 1;
        }
        index += 1;
    }
};

impl RunMode {
    const fn spec(self) -> &'static RunModeSpec {
        let spec = &RUN_MODE_SPECS[self as usize];
        debug_assert!(spec.mode as usize == self as usize);
        spec
    }

    /// Stable execution-mode spelling persisted in JSON output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.spec().wire_name
    }

    /// The banner shown in human output so the mode is never ambiguous.
    #[must_use]
    pub const fn banner(self) -> &'static str {
        self.spec().banner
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
    /// Model revision reported by the local service, when supplied.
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

/// The complete, privacy-safe evidence trail for one run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunReceipt {
    /// Version of the persisted receipt shape.
    #[serde(deserialize_with = "crate::text::deserialize_schema_version")]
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
    /// the value it is checking cannot fail, which is no check at all. V1
    /// receipts that omit the field fall back to the default.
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
    ///
    /// A fixture journal always produces a fixture receipt, even if a caller
    /// supplies a less conservative mode by mistake. A live journal may still
    /// be labelled fixture or unknown for conservative reporting.
    #[must_use]
    pub fn from_journal(journal: &RunJournal, mode: RunMode, binary_source: BinarySource) -> Self {
        let mode = if journal.fixture_mode {
            RunMode::Fixture
        } else {
            mode
        };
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
        shape::problem(self)
    }

    /// Encode, refusing to emit anything that would leak.
    ///
    /// # Errors
    ///
    /// Returns [`ReceiptError::Encoding`] if JSON encoding fails,
    /// [`ReceiptError::InvalidShape`] when the in-memory claims exceed their
    /// bounds or would be refused on replay, or a privacy error if the encoded
    /// receipt contains a secret-shaped token or private filesystem path.
    pub fn to_canonical_json(&self) -> Result<Vec<u8>, ReceiptError> {
        let bytes = persistence::encode_pretty(self)?;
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
    /// Scans both raw bytes and decoded JSON strings/keys so escaped spellings
    /// cannot hide a leak. Inspecting the complete encoded form rather than a
    /// field list also covers fields added later without needing a new check.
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
mod tests;
