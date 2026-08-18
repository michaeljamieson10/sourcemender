//! The deterministic extraction gate.
//!
//! Nothing in this module calls a model, a network, or a clock it was not
//! given. Given the same bytes, the same contract, and the same instant, it
//! returns the same verdict — which is the whole point: "reliability and
//! self-healing" is a claim you can only make if the detector is reproducible.
//!
//! An LLM may rank, summarize, or explain records *after* this returns
//! [`ValidationStatus::Passed`]. It may never decide whether extraction worked.

use std::collections::HashMap;

use serde_json::Value;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::contract::ExtractionContract;
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::{ResearchDocument, ResearchOpportunity};

mod document;
mod payload;
mod persistence;
mod record;
mod report;

pub use document::validate_document_bytes;
use payload::extract_records;
use record::validate_record;
pub use report::{ValidationOutcome, ValidationReport, ValidationStatus};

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

/// Size and SHA-256 identity of the exact serialized payload being judged.
#[derive(Clone, Copy)]
struct PayloadIdentity {
    bytes: usize,
    fingerprint: Fingerprint,
}

impl PayloadIdentity {
    fn from_bytes(raw: &[u8]) -> Self {
        Self {
            bytes: raw.len(),
            fingerprint: Fingerprint::sha256(raw),
        }
    }
}

/// Validate a raw collector payload against an extraction contract.
///
/// `now` is injected rather than read so staleness checks are testable and the
/// whole function stays a pure function of its inputs.
///
/// Every outcome, including an oversized or malformed rejection, records the
/// length and SHA-256 identity of the exact bytes supplied by the caller.
#[must_use]
pub fn validate_payload(
    raw: &[u8],
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> ValidationOutcome {
    let mut issues = Vec::new();
    let payload = PayloadIdentity::from_bytes(raw);

    let records = extract_records(raw, &mut issues);
    validate_records(records, payload, issues, contract, now)
}

/// Finish validation after the outer byte/value admission boundary.
fn validate_records(
    records: Option<Vec<serde_json::Map<String, Value>>>,
    payload: PayloadIdentity,
    mut issues: Vec<ValidationIssue>,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> ValidationOutcome {
    let record_count = records.as_ref().map_or(0, Vec::len);

    // Carry each record's index in the *payload* alongside its normalized form.
    // Reporting a position in the surviving subset would name a different record
    // than the one the collector actually sent whenever an earlier record failed.
    let normalized_capacity = records
        .as_ref()
        .map_or(0, |records| records.len().min(contract.max_records));
    let mut normalized = Vec::with_capacity(normalized_capacity);
    if let Some(records) = records {
        check_record_count(record_count, contract, &mut issues);
        // Beyond the contract's ceiling the run is already rejected, so further
        // per-record issues cannot change the verdict — and a large payload of
        // junk records would otherwise build an issue list far bigger than the
        // payload the bound exists to limit.
        let examined = records.len().min(contract.max_records);
        for (index, record) in records.into_iter().take(examined).enumerate() {
            if issues.len() >= MAX_VALIDATION_ISSUES {
                break;
            }
            if let Some(opportunity) = validate_record(&record, index, contract, now, &mut issues) {
                normalized.push((index, opportunity));
            }
            issues.truncate(MAX_VALIDATION_ISSUES);
        }
        if issues.len() < MAX_VALIDATION_ISSUES {
            check_duplicates(&normalized, &mut issues);
        }
    }
    issues.truncate(MAX_VALIDATION_ISSUES);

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
        payload_bytes: payload.bytes,
        payload_fingerprint: payload.fingerprint,
        issues,
        validated_at: now,
    };
    let document = if status.passed() {
        let records = normalized.into_iter().map(|(_, record)| record).collect();
        Some(ResearchDocument {
            schema_version: crate::opportunity::SCHEMA_VERSION.to_owned(),
            contract_id: contract.contract_id.clone(),
            collected_at: now,
            records,
        })
    } else {
        None
    };
    ValidationOutcome { report, document }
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
    let mut seen = HashMap::with_capacity(records.len());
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
mod tests;
