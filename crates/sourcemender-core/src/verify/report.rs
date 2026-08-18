//! Persisted result of replaying the complete proof registry.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::UtcTimestamp;

use super::{CheckId, CheckStatus, VerificationCheck};
use crate::receipt::RunMode;
use crate::run::RunId;
use crate::text::is_canonical_single_line;

/// Schema identifier written into each verification report.
pub const VERIFICATION_SCHEMA_VERSION: &str = "sourcemender.research-verification.v1";
const MAX_VERIFICATION_SCHEMA_CHARS: usize = 128;

/// Complete independent replay result for one persisted run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationReport {
    /// Version of the persisted verification-report shape.
    #[serde(deserialize_with = "deserialize_schema_version")]
    pub schema_version: String,
    /// Run identity read from the receipt, empty only when unreadable.
    #[serde(deserialize_with = "deserialize_report_run_id")]
    pub run_id: String,
    /// Whether the receipt claims live or fixture execution.
    pub mode: RunMode,
    /// Ordered proof results emitted from the stable check registry.
    #[serde(deserialize_with = "super::check::deserialize_checks")]
    pub checks: Vec<VerificationCheck>,
    /// Injected UTC instant at which verification ran.
    pub verified_at: UtcTimestamp,
}

fn deserialize_schema_version<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let schema = String::deserialize(deserializer)?;
    if !is_canonical_single_line(&schema, MAX_VERIFICATION_SCHEMA_CHARS) {
        return Err(D::Error::custom(
            "verification schema must be one bounded printable line",
        ));
    }
    Ok(schema)
}

fn deserialize_report_run_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let run_id = String::deserialize(deserializer)?;
    if !run_id.is_empty() && !RunId::text_is_canonical(&run_id) {
        return Err(D::Error::custom(
            "verification run_id must be empty or one canonical run identity",
        ));
    }
    Ok(run_id)
}

impl VerificationReport {
    /// True when the report names a run and mode, carries the complete current
    /// registry, and nothing failed.
    ///
    /// A persisted report can be truncated or edited independently of the
    /// evidence it summarizes. Requiring the schema and every registered check
    /// in canonical order prevents an empty or partial report from succeeding
    /// vacuously. Skipped checks remain honest non-failures only when their
    /// proof obligations are present in that complete registry.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.has_complete_registry()
            && !self
                .checks
                .iter()
                .any(|check| matches!(check.status, CheckStatus::Failed))
    }

    /// `(passed, failed, skipped)`, including structural incompleteness.
    ///
    /// When no row explicitly failed but the report schema or check registry is
    /// incomplete, the failure count is one. This keeps count-based badges and
    /// headlines from presenting a truncated report as green.
    #[must_use]
    pub fn counts(&self) -> (usize, usize, usize) {
        let (passed, mut failed, skipped) =
            self.checks
                .iter()
                .fold((0, 0, 0), |(p, f, s), check| match check.status {
                    CheckStatus::Passed => (p + 1, f, s),
                    CheckStatus::Failed => (p, f + 1, s),
                    CheckStatus::Skipped => (p, f, s + 1),
                });
        if failed == 0 && !self.has_complete_registry() {
            failed = 1;
        }
        (passed, failed, skipped)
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

    fn has_complete_registry(&self) -> bool {
        self.schema_version == VERIFICATION_SCHEMA_VERSION
            && !matches!(self.mode, RunMode::Unknown)
            && crate::run::RunId::text_is_canonical(&self.run_id)
            && self
                .checks
                .iter()
                .zip(CheckId::all())
                .all(|(check, expected_id)| check.id == *expected_id && check.is_well_formed())
            && self.checks.len() == CheckId::all().len()
    }
}
