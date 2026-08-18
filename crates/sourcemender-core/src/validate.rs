//! The deterministic extraction gate.
//!
//! Nothing in this module calls a model, a network, or a clock it was not
//! given. Given the same bytes, the same contract, and the same instant, it
//! returns the same verdict — which is the whole point: "reliability and
//! self-healing" is a claim you can only make if the detector is reproducible.
//!
//! An LLM may rank, summarize, or explain records *after* this returns
//! [`ValidationStatus::Passed`]. It may never decide whether extraction worked.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::contract::{ExtractionContract, FieldName};
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::{ResearchDocument, ResearchOpportunity};

mod payload;
mod persistence;
mod record;

use payload::extract_records;
use record::validate_record;

/// The report schema, versioned independently of the record schema.
pub const REPORT_SCHEMA_VERSION: &str = "sourcemender.research-validation.v1";

/// How far ahead of `now` an extraction timestamp may sit before it is refused.
///
/// A remote clock can be slightly fast; it cannot be five minutes fast and
/// honest.
const CLOCK_SKEW_TOLERANCE_SECONDS: i64 = 300;

/// A payload larger than this is refused before parsing.
///
/// A malformed or hostile collector result must not be able to exhaust memory
/// on the controller.
pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;

/// Maximum diagnostics retained for one validation report.
///
/// The earliest failures are the most actionable and preserve deterministic
/// payload order. Once this budget is full, more detail cannot change the
/// binary verdict and must not let hostile input dictate controller memory.
pub const MAX_VALIDATION_ISSUES: usize = 1_024;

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
        let mut seen = Vec::new();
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
        let mut fields = Vec::new();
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
        let summary = counts
            .iter()
            .map(|(code, count)| format!("{code} x{count}"))
            .collect::<Vec<_>>()
            .join(", ");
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

/// Validate a raw collector payload against an extraction contract.
///
/// `now` is injected rather than read so staleness checks are testable and the
/// whole function stays a pure function of its inputs.
#[must_use]
pub fn validate_payload(
    raw: &[u8],
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> ValidationOutcome {
    let mut issues = Vec::new();
    let fingerprint = Fingerprint::sha256(raw);

    let records = extract_records(raw, &mut issues);
    validate_records(records, raw.len(), fingerprint, issues, contract, now)
}

/// Finish validation after the outer byte/value admission boundary.
fn validate_records(
    records: Option<Vec<serde_json::Map<String, Value>>>,
    payload_bytes: usize,
    payload_fingerprint: Fingerprint,
    mut issues: Vec<ValidationIssue>,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> ValidationOutcome {
    let record_count = records.as_ref().map_or(0, Vec::len);

    // Carry each record's index in the *payload* alongside its normalized form.
    // Reporting a position in the surviving subset would name a different record
    // than the one the collector actually sent whenever an earlier record failed.
    let mut normalized: Vec<(usize, ResearchOpportunity)> = Vec::new();
    if let Some(records) = records {
        check_record_count(record_count, contract, &mut issues);
        // Beyond the contract's ceiling the run is already rejected, so further
        // per-record issues cannot change the verdict — and a large payload of
        // junk records would otherwise build an issue list far bigger than the
        // payload the bound exists to limit.
        let examined = records.len().min(contract.max_records);
        for (index, record) in records.iter().take(examined).enumerate() {
            if issues.len() >= MAX_VALIDATION_ISSUES {
                break;
            }
            if let Some(opportunity) = validate_record(record, index, contract, now, &mut issues) {
                normalized.push((index, opportunity));
            }
            issues.truncate(MAX_VALIDATION_ISSUES);
        }
        if issues.len() < MAX_VALIDATION_ISSUES {
            check_duplicates(&normalized, &mut issues);
        }
    }
    issues.truncate(MAX_VALIDATION_ISSUES);
    let normalized: Vec<ResearchOpportunity> =
        normalized.into_iter().map(|(_, record)| record).collect();

    let status = if issues.is_empty() {
        ValidationStatus::Passed
    } else {
        ValidationStatus::Failed
    };
    let report = ValidationReport {
        schema_version: REPORT_SCHEMA_VERSION.to_owned(),
        contract_id: contract.contract_id.clone(),
        status,
        record_count,
        payload_bytes,
        payload_fingerprint,
        issues,
        validated_at: now,
    };
    let document = status.passed().then(|| ResearchDocument {
        schema_version: crate::opportunity::SCHEMA_VERSION.to_owned(),
        contract_id: contract.contract_id.clone(),
        collected_at: now,
        records: normalized,
    });
    ValidationOutcome { report, document }
}

/// Re-validate an already-persisted document.
///
/// This is the path that enforces "invalid or missing schema version": a raw
/// collector payload has no envelope identity to check, but a persisted
/// `SourceMender` document must carry both the schema version this build
/// understands and the contract the caller asked it to revalidate.
#[must_use]
pub fn validate_document_bytes(
    raw: &[u8],
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> ValidationOutcome {
    let fingerprint = Fingerprint::sha256(raw);
    let mut issues = Vec::new();
    let failed = |issues: Vec<ValidationIssue>| ValidationOutcome {
        report: ValidationReport {
            schema_version: REPORT_SCHEMA_VERSION.to_owned(),
            contract_id: contract.contract_id.clone(),
            status: ValidationStatus::Failed,
            record_count: 0,
            payload_bytes: raw.len(),
            payload_fingerprint: fingerprint,
            issues,
            validated_at: now,
        },
        document: None,
    };

    if raw.len() > MAX_PAYLOAD_BYTES {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            format!(
                "persisted document is {} bytes; the bounded limit is {MAX_PAYLOAD_BYTES}",
                raw.len()
            ),
        ));
        return failed(issues);
    }

    let Ok(text) = std::str::from_utf8(raw) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "persisted document is not valid UTF-8",
        ));
        return failed(issues);
    };
    let Ok(mut value) = serde_json::from_str::<Value>(text) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "persisted document is not valid JSON",
        ));
        return failed(issues);
    };
    // Scan the complete envelope, not only `records`: provenance metadata or
    // an unknown top-level member must not become a place to hide private data.
    payload::scan_for_leaks(text, &mut issues);
    let Some(object) = value.as_object_mut() else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "persisted document must be a JSON object",
        ));
        return failed(issues);
    };
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "schema_version" | "contract_id" | "collected_at" | "records"
        )
    }) {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "document has unknown top-level members",
        ));
        return failed(issues);
    }
    match object.get("schema_version").and_then(Value::as_str) {
        None => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchSchemaVersionMissing,
                "document has no schema_version",
            ));
            return failed(issues);
        }
        Some(version) if version != crate::opportunity::SCHEMA_VERSION => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchSchemaVersionInvalid,
                format!(
                    "expected {} but found {version}",
                    crate::opportunity::SCHEMA_VERSION
                ),
            ));
            return failed(issues);
        }
        Some(_) => {}
    }
    match object.get("contract_id").and_then(Value::as_str) {
        Some(contract_id) if contract_id == contract.contract_id => {}
        Some(contract_id) => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                format!(
                    "document declares contract `{contract_id}` but `{}` was requested",
                    contract.contract_id
                ),
            ));
            return failed(issues);
        }
        None => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                "document has no contract_id",
            ));
            return failed(issues);
        }
    }
    let collected_at = match object.get("collected_at").and_then(Value::as_str) {
        Some(value) => match UtcTimestamp::parse(value) {
            Ok(timestamp) => timestamp,
            Err(_) => {
                issues.push(ValidationIssue::new(
                    IssueCode::ResearchUnexpectedShape,
                    "document collected_at is not an RFC 3339 UTC timestamp",
                ));
                return failed(issues);
            }
        },
        None => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                "document has no collected_at timestamp",
            ));
            return failed(issues);
        }
    };
    let records_value = object.remove("records").unwrap_or(Value::Null);
    let Ok(payload) = serde_json::to_string(&records_value) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "persisted records could not be normalized as JSON",
        ));
        return failed(issues);
    };
    let payload_fingerprint = Fingerprint::sha256(payload.as_bytes());
    let payload_bytes = payload.len();
    let records =
        payload::extract_records_from_serialized_value(records_value, &payload, &mut issues);
    drop(payload);
    let mut outcome = validate_records(
        records,
        payload_bytes,
        payload_fingerprint,
        issues,
        contract,
        now,
    );
    if let Some(document) = outcome.document.as_mut() {
        document.collected_at = collected_at;
    }
    outcome
}

fn check_record_count(
    count: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) {
    if count < contract.min_records {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchRecordCountCollapse,
            format!(
                "returned {count} record(s); contract `{}` requires at least {}",
                contract.contract_id, contract.min_records
            ),
        ));
    }
    if count > contract.max_records {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchRecordCountExcess,
            format!(
                "returned {count} record(s); contract `{}` allows at most {}",
                contract.contract_id, contract.max_records
            ),
        ));
    }
}

/// `records` carries each survivor's index in the original payload.
fn check_duplicates(records: &[(usize, ResearchOpportunity)], issues: &mut Vec<ValidationIssue>) {
    let mut seen = BTreeMap::new();
    for (index, record) in records {
        let identity = record.identity();
        if let Some(first) = seen.get(&identity) {
            issues.push(ValidationIssue::record(
                IssueCode::ResearchDuplicateRecord,
                *index,
                format!("duplicates record {first}"),
            ));
        } else {
            seen.insert(identity, *index);
        }
    }
}

const fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// Whether another diagnostic can be constructed and retained.
const fn has_issue_capacity(issues: &[ValidationIssue]) -> bool {
    issues.len() < MAX_VALIDATION_ISSUES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_reports_cannot_exceed_the_runtime_issue_budget() {
        let issue = ValidationIssue::new(IssueCode::ResearchNotJson, "not JSON");
        let report = ValidationReport {
            schema_version: REPORT_SCHEMA_VERSION.to_owned(),
            contract_id: "opportunity-baseline".to_owned(),
            status: ValidationStatus::Failed,
            record_count: 0,
            payload_bytes: 8,
            payload_fingerprint: Fingerprint::sha256(b"not JSON"),
            issues: vec![issue; MAX_VALIDATION_ISSUES + 1],
            validated_at: UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
        };

        let encoded = serde_json::to_vec(&report).unwrap();
        assert!(serde_json::from_slice::<ValidationReport>(&encoded).is_err());

        let baseline: Value = serde_json::from_slice(&encoded).unwrap();
        let mut unsafe_contract = baseline.clone();
        unsafe_contract["contract_id"] = serde_json::json!("x".repeat(129));
        assert!(serde_json::from_value::<ValidationReport>(unsafe_contract).is_err());

        let mut passed_with_issues = baseline.clone();
        passed_with_issues["issues"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        passed_with_issues["status"] = serde_json::json!("passed");
        assert!(serde_json::from_value::<ValidationReport>(passed_with_issues).is_err());

        let mut failed_without_issues = baseline;
        failed_without_issues["issues"] = serde_json::json!([]);
        assert!(serde_json::from_value::<ValidationReport>(failed_without_issues).is_err());
    }
}
