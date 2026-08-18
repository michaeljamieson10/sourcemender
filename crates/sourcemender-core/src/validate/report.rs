//! Typed verdicts emitted by the deterministic extraction gate.

use std::{collections::BTreeMap, fmt::Write as _};

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::contract::FieldName;
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::ResearchDocument;

/// Binary admission result for one payload against one contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStatus {
    /// No deterministic validation issue was found.
    Passed,
    /// At least one deterministic validation issue was found.
    Failed,
}

impl ValidationStatus {
    /// Whether this status admits the normalized document downstream.
    #[must_use]
    pub const fn passed(self) -> bool {
        matches!(self, Self::Passed)
    }
}

/// The deterministic verdict, safe to persist verbatim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationReport {
    /// Version of the persisted validation-report shape.
    pub schema_version: String,
    /// Extraction contract used to judge the payload.
    pub contract_id: String,
    /// Binary admission result derived from `issues`.
    pub status: ValidationStatus,
    /// Number of records observed before per-record admission.
    pub record_count: usize,
    /// Size of the exact raw payload in bytes.
    pub payload_bytes: usize,
    /// SHA-256 identity of the exact raw payload.
    pub payload_fingerprint: Fingerprint,
    /// Bounded deterministic reasons the payload was rejected.
    pub issues: Vec<ValidationIssue>,
    /// Injected UTC instant used for freshness and date checks.
    pub validated_at: UtcTimestamp,
}

impl ValidationReport {
    /// Distinct issue codes in deterministic first-occurrence order.
    ///
    /// Preserving the validator's staged issue order keeps the first diagnosis
    /// aligned with the earliest actionable failure in the payload.
    #[must_use]
    pub fn codes(&self) -> Vec<IssueCode> {
        let mut seen = Vec::with_capacity(self.issues.len().min(IssueCode::all().len()));
        for issue in &self.issues {
            if !seen.contains(&issue.code) {
                seen.push(issue.code);
            }
        }
        seen
    }

    /// The fields a heal request should ask the collector to recover.
    #[must_use]
    pub fn failing_fields(&self) -> Vec<FieldName> {
        let mut fields = Vec::with_capacity(self.issues.len().min(FieldName::all().len()));
        for issue in &self.issues {
            let Some(name) = issue.field.as_deref().and_then(FieldName::from_wire) else {
                continue;
            };
            if !fields.contains(&name) {
                fields.push(name);
            }
        }
        fields
    }

    /// One-line verdict with counts for each distinct problem.
    #[must_use]
    pub fn headline(&self) -> String {
        if self.status.passed() {
            return format!(
                "{} record(s) satisfied contract `{}`",
                self.record_count, self.contract_id
            );
        }
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for issue in &self.issues {
            *counts.entry(issue.code.as_str()).or_default() += 1;
        }
        let mut summary = String::new();
        for (index, (code, count)) in counts.iter().enumerate() {
            if index != 0 {
                summary.push_str(", ");
            }
            let _ = write!(summary, "{code} x{count}");
        }
        format!(
            "rejected against contract `{}`: {summary}",
            self.contract_id
        )
    }
}

/// A verdict plus, when it passed, the normalized document.
#[derive(Clone, Debug)]
pub struct ValidationOutcome {
    /// Persistable verdict for both passing and failing payloads.
    pub report: ValidationReport,
    /// Present only when `report.status` is [`ValidationStatus::Passed`].
    pub document: Option<ResearchDocument>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_headlines_retain_sorted_counts_without_intermediate_rows() {
        let report = ValidationReport {
            schema_version: "validation.v1".to_owned(),
            contract_id: "opportunity.v1".to_owned(),
            status: ValidationStatus::Failed,
            record_count: 2,
            payload_bytes: 10,
            payload_fingerprint: Fingerprint::sha256(b"rejected"),
            issues: vec![
                ValidationIssue::new(IssueCode::ResearchUnexpectedShape, "wrong envelope"),
                ValidationIssue::new(IssueCode::ResearchNotJson, "not JSON"),
                ValidationIssue::new(IssueCode::ResearchNotJson, "still not JSON"),
            ],
            validated_at: UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
        };

        assert_eq!(
            report.headline(),
            "rejected against contract `opportunity.v1`: RESEARCH_NOT_JSON x2, \
             RESEARCH_UNEXPECTED_SHAPE x1"
        );
    }
}
