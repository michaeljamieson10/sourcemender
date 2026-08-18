//! Admission and deterministic re-validation of persisted documents.

use serde_json::Value;
use sourcemender_foundation::{FingerprintWriter, UtcTimestamp};

use super::{payload, validate_records, PayloadIdentity, ValidationOutcome, ValidationReport};
use super::{ValidationStatus, MAX_PAYLOAD_BYTES, REPORT_SCHEMA_VERSION};
use crate::contract::ExtractionContract;
use crate::issue::{IssueCode, ValidationIssue};
use crate::text::strings_are_unique;

/// Closed field vocabulary for the persisted research-document envelope.
///
/// Keeping these names together makes the durable schema reviewable in one
/// place. Individual admission steps reuse the same constants, so adding a
/// field requires an explicit envelope-policy change rather than only a new
/// lookup elsewhere in the function.
const SCHEMA_VERSION_FIELD: &str = "schema_version";
const CONTRACT_ID_FIELD: &str = "contract_id";
const COLLECTED_AT_FIELD: &str = "collected_at";
const RECORDS_FIELD: &str = "records";
const DOCUMENT_ENVELOPE_FIELDS: [&str; 4] = [
    SCHEMA_VERSION_FIELD,
    CONTRACT_ID_FIELD,
    COLLECTED_AT_FIELD,
    RECORDS_FIELD,
];

const _: () = assert!(strings_are_unique(&DOCUMENT_ENVELOPE_FIELDS));

/// Re-validate an already-persisted document.
///
/// This is the path that enforces "invalid or missing schema version": a raw
/// collector payload has no envelope identity to check, but a persisted
/// `SourceMender` document must carry both the schema version this build
/// understands and the contract the caller asked it to revalidate.
///
/// Before the envelope is readable, the rejection report identifies the exact
/// document bytes it refused. After envelope admission, the report identifies
/// the canonical `records` subtree, matching the payload identity used by live
/// collection validation; `collected_at` remains document provenance rather
/// than part of the collector payload.
#[must_use]
pub fn validate_document_bytes(
    raw: &[u8],
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> ValidationOutcome {
    let document_identity = PayloadIdentity::from_bytes(raw);
    let mut issues = Vec::new();

    if raw.len() > MAX_PAYLOAD_BYTES {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            format!(
                "persisted document is {} bytes; the bounded limit is {MAX_PAYLOAD_BYTES}",
                raw.len()
            ),
        ));
        return rejected_document(document_identity, issues, contract, now);
    }

    let Ok(text) = std::str::from_utf8(raw) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "persisted document is not valid UTF-8",
        ));
        return rejected_document(document_identity, issues, contract, now);
    };
    let Ok(mut value) = serde_json::from_str::<Value>(text) else {
        payload::scan_for_leaks(text, None, &mut issues);
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "persisted document is not valid JSON",
        ));
        return rejected_document(document_identity, issues, contract, now);
    };
    // Scan the complete envelope, not only `records`: provenance metadata or
    // an unknown top-level member must not become a place to hide private data.
    payload::scan_for_leaks(text, Some(&value), &mut issues);
    let Some(AdmittedDocumentEnvelope {
        records: records_value,
        collected_at,
    }) = admit_document_envelope(&mut value, contract, &mut issues)
    else {
        return rejected_document(document_identity, issues, contract, now);
    };

    let mut payload_identity = FingerprintWriter::new();
    if serde_json::to_writer(&mut payload_identity, &records_value).is_err() {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "persisted records could not be normalized as JSON",
        ));
        return rejected_document(document_identity, issues, contract, now);
    }
    let records_payload = PayloadIdentity {
        bytes: payload_identity.bytes_written(),
        fingerprint: payload_identity.finish(),
    };
    let records = payload::extract_records_from_serialized_value(
        records_value,
        records_payload.bytes,
        &mut issues,
    );
    let mut outcome = validate_records(records, records_payload, issues, contract, now);
    if let Some(document) = outcome.document.as_mut() {
        document.collected_at = collected_at;
    }
    outcome
}

/// Versioned document members retained after outer-envelope admission.
struct AdmittedDocumentEnvelope {
    records: Value,
    collected_at: UtcTimestamp,
}

/// Admit the versioned envelope and move out only its records subtree.
fn admit_document_envelope(
    value: &mut Value,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<AdmittedDocumentEnvelope> {
    let Some(object) = value.as_object_mut() else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "persisted document must be a JSON object",
        ));
        return None;
    };
    if object
        .keys()
        .any(|key| !DOCUMENT_ENVELOPE_FIELDS.contains(&key.as_str()))
    {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "document has unknown top-level members",
        ));
        return None;
    }
    match object.get(SCHEMA_VERSION_FIELD).and_then(Value::as_str) {
        None => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchSchemaVersionMissing,
                "document has no schema_version",
            ));
            return None;
        }
        Some(version) if version != crate::opportunity::SCHEMA_VERSION => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchSchemaVersionInvalid,
                format!(
                    "expected {} but found {version}",
                    crate::opportunity::SCHEMA_VERSION
                ),
            ));
            return None;
        }
        Some(_) => {}
    }
    match object.get(CONTRACT_ID_FIELD).and_then(Value::as_str) {
        Some(contract_id) if contract_id == contract.contract_id => {}
        Some(contract_id) => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                format!(
                    "document declares contract `{contract_id}` but `{}` was requested",
                    contract.contract_id
                ),
            ));
            return None;
        }
        None => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                "document has no contract_id",
            ));
            return None;
        }
    }
    let Some(collected_at) = object.get(COLLECTED_AT_FIELD).and_then(Value::as_str) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "document has no collected_at timestamp",
        ));
        return None;
    };
    let Ok(collected_at) = UtcTimestamp::parse(collected_at) else {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            "document collected_at is not an RFC 3339 UTC timestamp",
        ));
        return None;
    };
    Some(AdmittedDocumentEnvelope {
        records: object.remove(RECORDS_FIELD).unwrap_or(Value::Null),
        collected_at,
    })
}

fn rejected_document(
    payload: PayloadIdentity,
    issues: Vec<ValidationIssue>,
    contract: &ExtractionContract,
    validated_at: UtcTimestamp,
) -> ValidationOutcome {
    ValidationOutcome {
        report: ValidationReport {
            schema_version: REPORT_SCHEMA_VERSION.to_owned(),
            contract_id: contract.contract_id.clone(),
            status: ValidationStatus::Failed,
            record_count: 0,
            payload_bytes: payload.bytes,
            payload_fingerprint: payload.fingerprint,
            issues,
            validated_at,
        },
        document: None,
    }
}
