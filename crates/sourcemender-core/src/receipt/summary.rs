//! Privacy-safe projection of a full deterministic validation report.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::Fingerprint;

use super::persistence;
use crate::issue::IssueCode;
use crate::validate::{ValidationReport, ValidationStatus};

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
        let diagnosis = report.diagnosis();
        Self {
            status: report.status,
            contract_id: report.contract_id.clone(),
            record_count: report.record_count,
            payload_fingerprint: report.payload_fingerprint,
            issue_codes: diagnosis.issue_codes,
            failing_fields: diagnosis
                .failing_fields
                .into_iter()
                .map(|field| field.as_str().to_owned())
                .collect(),
        }
    }
}
