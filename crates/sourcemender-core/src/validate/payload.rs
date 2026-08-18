//! Admission of untrusted collector bytes into a list of record objects.

use serde_json::{Map, Value};
use sourcemender_foundation::{contains_private_path, secret_prefix_is_inside_url};

use super::{json_kind, MAX_PAYLOAD_BYTES};
use crate::contract::FieldName;
use crate::issue::{IssueCode, ValidationIssue};

/// Pull the record list out of whatever envelope the collector used.
///
/// Returns `None` when the payload could not be reduced to records at all; the
/// reason is already pushed onto `issues`.
pub(super) fn extract_records(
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
