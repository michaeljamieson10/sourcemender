//! The deterministic extraction gate.
//!
//! Nothing in this module calls a model, a network, or a clock it was not
//! given. Given the same bytes, the same contract, and the same instant, it
//! returns the same verdict — which is the whole point: "reliability and
//! self-healing" is a claim you can only make if the detector is reproducible.
//!
//! An LLM may rank, summarize, or explain records *after* this returns
//! [`ValidationStatus::Passed`]. It may never decide whether extraction worked.

#![deny(missing_docs)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sourcemender_foundation::{
    contains_private_path, secret_prefix_is_inside_url, Fingerprint, UtcTimestamp,
};

use crate::contract::{ExtractionContract, FieldName};
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::{ResearchDocument, ResearchOpportunity};

mod record;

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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Distinct issue codes, most severe first by declaration order.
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

    /// One line per distinct problem, for the demo progress view.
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
            if let Some(opportunity) = validate_record(record, index, contract, now, &mut issues) {
                normalized.push((index, opportunity));
            }
        }
        check_duplicates(&normalized, &mut issues);
    }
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
        payload_bytes: raw.len(),
        payload_fingerprint: fingerprint,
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
/// collector payload has no schema version to check, but a persisted SourceMender
/// document must carry the exact one this build understands.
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

    let Ok(value) = serde_json::from_slice::<Value>(raw) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "persisted document is not valid JSON",
        ));
        return failed(issues);
    };
    let Some(object) = value.as_object() else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "persisted document must be a JSON object",
        ));
        return failed(issues);
    };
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
    let records = object.get("records").cloned().unwrap_or(Value::Null);
    let payload = serde_json::to_vec(&records).unwrap_or_default();
    validate_payload(&payload, contract, now)
}

/// Pull the record list out of whatever envelope the collector used.
///
/// Returns `None` when the payload could not be reduced to records at all; the
/// reason is already pushed onto `issues`.
fn extract_records(
    raw: &[u8],
    issues: &mut Vec<ValidationIssue>,
) -> Option<Vec<Map<String, Value>>> {
    if raw.len() > MAX_PAYLOAD_BYTES {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            format!(
                "payload is {} bytes; the bounded limit is {MAX_PAYLOAD_BYTES}",
                raw.len()
            ),
        ));
        return None;
    }
    if raw.iter().all(u8::is_ascii_whitespace) {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchEmptyResult,
            "the collector returned no bytes",
        ));
        return None;
    }
    let Ok(text) = std::str::from_utf8(raw) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "payload is not valid UTF-8",
        ));
        return None;
    };

    if let Some(code) = classify_non_structured(text) {
        issues.push(ValidationIssue::new(code, non_structured_detail(code)));
        return None;
    }
    scan_for_leaks(text, issues);

    let Ok(value) = serde_json::from_str::<Value>(text) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "payload did not parse as JSON",
        ));
        return None;
    };

    match value {
        Value::Array(items) => {
            if items.is_empty() {
                issues.push(ValidationIssue::new(
                    IssueCode::ResearchEmptyResult,
                    "the collector returned an empty list",
                ));
                return None;
            }
            let mut records = Vec::with_capacity(items.len());
            for (index, item) in items.into_iter().enumerate() {
                match item {
                    Value::Object(map) => {
                        // Scraper Studio returns one result per input URL. For
                        // list-shaped extractions that can mean an outer array
                        // whose item is itself an envelope such as
                        // `{ "hackathons": [...], "input": {...} }`.
                        // Reduce that transport layer before treating the item
                        // as a domain record. The exact live bytes remain
                        // untouched and fingerprinted; only validation's view
                        // of the records is normalized.
                        if let Some(nested) = known_record_envelope(&map) {
                            let wrapped = Value::Array(nested.clone());
                            let bytes = serde_json::to_vec(&wrapped).unwrap_or_default();
                            if let Some(mut extracted) = extract_records(&bytes, issues) {
                                records.append(&mut extracted);
                            }
                        } else {
                            records.push(map);
                        }
                    }
                    other => {
                        issues.push(ValidationIssue::record(
                            IssueCode::ResearchUnexpectedShape,
                            index,
                            format!("expected an object, found {}", json_kind(&other)),
                        ));
                    }
                }
            }
            (!records.is_empty()).then_some(records)
        }
        Value::Object(object) => {
            // A collector may wrap its rows in an envelope. Accept the common
            // spellings, then fall back to treating the object as one record.
            if let Some(items) = known_record_envelope(&object) {
                let wrapped = Value::Array(items.clone());
                let bytes = serde_json::to_vec(&wrapped).unwrap_or_default();
                return extract_records(&bytes, issues);
            }
            if object.is_empty() {
                issues.push(ValidationIssue::new(
                    IssueCode::ResearchEmptyResult,
                    "the collector returned an empty object",
                ));
                return None;
            }
            let looks_like_record = FieldName::all()
                .iter()
                .any(|field| object.contains_key(field.as_str()));
            if looks_like_record {
                Some(vec![object])
            } else {
                issues.push(ValidationIssue::new(
                    IssueCode::ResearchUnexpectedShape,
                    "object is neither a record nor a known record envelope",
                ));
                None
            }
        }
        other => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                format!("expected records, found {}", json_kind(&other)),
            ));
            None
        }
    }
}

/// Return rows from a known collector envelope.
///
/// `events`, `hackathons`, and `opportunities` are the list names observed from
/// live Scraper Studio collectors for this domain. The transport may place one
/// of them either at the root or inside its per-input result array. Keeping the
/// allowlist explicit avoids interpreting an arbitrary array-valued field such
/// as `source_evidence` as another record set.
fn known_record_envelope(object: &Map<String, Value>) -> Option<&Vec<Value>> {
    [
        "data",
        "results",
        "records",
        "items",
        "rows",
        "events",
        "hackathons",
        "opportunities",
    ]
    .into_iter()
    .find_map(|key| object.get(key).and_then(Value::as_array))
}

/// Recognise the "success page instead of data" family of failures.
fn classify_non_structured(text: &str) -> Option<IssueCode> {
    let head: String = text.trim_start().chars().take(4_096).collect();
    let lower = head.to_ascii_lowercase();
    let looks_like_html = lower.starts_with("<!doctype html")
        || lower.starts_with("<html")
        || (head.trim_start().starts_with('<') && lower.contains("<body"));
    if !looks_like_html {
        return None;
    }
    const BLOCK_MARKERS: [&str; 10] = [
        "captcha",
        "are you a robot",
        "access denied",
        "403 forbidden",
        "verify you are human",
        "unusual traffic",
        "sign in to continue",
        "log in to continue",
        "please enable javascript",
        "checking your browser",
    ];
    if BLOCK_MARKERS.iter().any(|marker| lower.contains(marker)) {
        return Some(IssueCode::ResearchBlockedPage);
    }
    Some(IssueCode::ResearchHtmlResponse)
}

const fn non_structured_detail(code: IssueCode) -> &'static str {
    match code {
        IssueCode::ResearchBlockedPage => {
            "the collector received a bot-check, login, or access-denied page"
        }
        _ => "the collector returned an HTML document instead of structured data",
    }
}

/// Refuse to persist a payload that carries credential-shaped or private text.
fn scan_for_leaks(text: &str, issues: &mut Vec<ValidationIssue>) {
    for prefix in crate::brightdata::SECRET_TOKEN_PREFIXES {
        let mut from = 0;
        while let Some(offset) = text[from..].find(prefix) {
            let start = from + offset;
            // A news slug like `.../sk-group-and-nvidia/` is a dictionary word,
            // not a credential. `sourcemender-core` owns that exemption so every
            // privacy scanner in the repository agrees on it.
            if !secret_prefix_is_inside_url(text, start) {
                issues.push(ValidationIssue::new(
                    IssueCode::ResearchSecretLeak,
                    format!("payload contains a `{prefix}` credential-shaped token"),
                ));
                return;
            }
            from = start + prefix.len();
        }
    }
    if contains_private_path(text) {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchPrivatePath,
            "payload contains a private absolute filesystem path",
        ));
    }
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
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (index, record) in records {
        let identity = record.identity().to_hex();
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
