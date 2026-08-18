//! Admission of untrusted collector bytes into a list of record objects.

use serde_json::{Map, Value};

use super::{has_issue_capacity, json_kind, MAX_PAYLOAD_BYTES};
use crate::brightdata::LeakScan;
use crate::contract::{FieldName, MAX_CONTRACT_RECORDS};
use crate::issue::{IssueCode, ValidationIssue};
use crate::text::{
    char_prefix, contains_ascii_case_insensitive, starts_with_ascii_case_insensitive,
    strings_are_unique,
};

/// Maximum Unicode scalar values inspected when classifying an HTML response.
///
/// Access-control markers belong near the start of a response. Bounding this
/// scan keeps classification work independent of an attacker-controlled page's
/// full length while retaining the exact historical 4 Ki-character policy.
const HTML_INSPECTION_CHARS: usize = 4_096;

/// Markers that distinguish an access-control page from ordinary HTML.
const BLOCK_PAGE_MARKERS: [&str; 10] = [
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

const _: () = assert!(strings_are_unique(&BLOCK_PAGE_MARKERS));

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
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        scan_for_leaks(text, None, issues);
        issues.push(ValidationIssue::new(
            IssueCode::ResearchNotJson,
            "payload did not parse as JSON",
        ));
        return None;
    };
    scan_for_leaks(text, Some(&value), issues);

    records_from_value(value, issues)
}

/// Admit a value whose canonical byte count and fingerprint were already
/// streamed at the outer document boundary and whose envelope was privacy-scanned.
///
/// Persisted-document validation needs the encoded form for the established
/// byte-count and fingerprint protocol, but it already owns the parsed `Value`.
/// Reusing that value avoids both a second JSON tree and a full serialized copy
/// while retaining the ordinary payload path's shape checks.
pub(super) fn extract_records_from_serialized_value(
    value: Value,
    encoded_bytes: usize,
    issues: &mut Vec<ValidationIssue>,
) -> Option<Vec<Map<String, Value>>> {
    if encoded_bytes > MAX_PAYLOAD_BYTES {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchUnexpectedShape,
            format!("payload is {encoded_bytes} bytes; the bounded limit is {MAX_PAYLOAD_BYTES}"),
        ));
        return None;
    }
    records_from_value(value, issues)
}

/// Interpret one parsed JSON value as collector records.
fn records_from_value(
    value: Value,
    issues: &mut Vec<ValidationIssue>,
) -> Option<Vec<Map<String, Value>>> {
    match value {
        Value::Array(items) => records_from_array(items, issues),
        Value::Object(object) => records_from_object(object, issues),
        other => {
            issues.push(ValidationIssue::new(
                IssueCode::ResearchUnexpectedShape,
                format!("expected records, found {}", json_kind(&other)),
            ));
            None
        }
    }
}

/// Interpret a collector result list, unwrapping per-input envelopes in place.
fn records_from_array(
    items: Vec<Value>,
    issues: &mut Vec<ValidationIssue>,
) -> Option<Vec<Map<String, Value>>> {
    // The parsed input already owns every item. Reserving another pointer slot
    // for an attacker-sized root array would amplify peak memory before the
    // contract can reject its count. Start at the compiled contract ceiling;
    // nested envelopes can still grow the vector so record counts and
    // diagnostics remain historically exact.
    let mut records = Vec::with_capacity(items.len().min(MAX_CONTRACT_RECORDS));
    append_array_records(items, issues, &mut records);
    (!records.is_empty()).then_some(records)
}

/// Flatten one owned result array directly into the final record storage.
fn append_array_records(
    items: Vec<Value>,
    issues: &mut Vec<ValidationIssue>,
    records: &mut Vec<Map<String, Value>>,
) {
    if items.is_empty() {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchEmptyResult,
            "the collector returned an empty list",
        ));
        return;
    }
    for (index, item) in items.into_iter().enumerate() {
        match item {
            Value::Object(map) => append_object_records(map, issues, records),
            other => {
                if has_issue_capacity(issues) {
                    issues.push(ValidationIssue::record(
                        IssueCode::ResearchUnexpectedShape,
                        index,
                        format!("expected an object, found {}", json_kind(&other)),
                    ));
                }
            }
        }
    }
}

/// Append either one domain record or the rows inside a per-input envelope.
fn append_object_records(
    mut object: Map<String, Value>,
    issues: &mut Vec<ValidationIssue>,
    records: &mut Vec<Map<String, Value>>,
) {
    // Scraper Studio returns one result per input URL. For list-shaped
    // extractions that can mean an outer array whose item is itself an envelope
    // such as `{ "hackathons": [...], "input": {...} }`. The exact live bytes
    // remain untouched and fingerprinted; only validation's view is normalized.
    // Root admission already bounded, leak-scanned, and parsed these bytes, so
    // moving the nested array avoids a clone/serialize/parse cycle without
    // skipping a trust boundary.
    let Some(nested) = take_known_record_envelope(&mut object) else {
        records.push(object);
        return;
    };
    append_array_records(nested, issues, records);
}

/// Interpret a root object as a known envelope or one domain record.
fn records_from_object(
    mut object: Map<String, Value>,
    issues: &mut Vec<ValidationIssue>,
) -> Option<Vec<Map<String, Value>>> {
    // A collector may wrap its rows in an envelope. Accept the common
    // spellings, then fall back to treating the object as one record. Taking
    // ownership keeps peak memory proportional to the admitted payload.
    if let Some(items) = take_known_record_envelope(&mut object) {
        return records_from_array(items, issues);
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

/// Return rows from a known collector envelope.
///
/// `events`, `hackathons`, and `opportunities` are the list names observed from
/// live Scraper Studio collectors for this domain. The transport may place one
/// of them either at the root or inside its per-input result array. Keeping the
/// allowlist explicit avoids interpreting an arbitrary array-valued field such
/// as `source_evidence` as another record set.
const RECORD_ENVELOPE_KEYS: [&str; 8] = [
    "data",
    "results",
    "records",
    "items",
    "rows",
    "events",
    "hackathons",
    "opportunities",
];

fn take_known_record_envelope(object: &mut Map<String, Value>) -> Option<Vec<Value>> {
    let key = RECORD_ENVELOPE_KEYS
        .into_iter()
        .find(|key| object.get(*key).is_some_and(Value::is_array))?;
    match object.remove(key)? {
        Value::Array(items) => Some(items),
        _ => None,
    }
}

/// Recognise the "success page instead of data" family of failures.
fn classify_non_structured(text: &str) -> Option<IssueCode> {
    let trimmed = text.trim_start();
    if !trimmed.starts_with('<') {
        return None;
    }
    let head = char_prefix(trimmed, HTML_INSPECTION_CHARS);
    let looks_like_html = starts_with_ascii_case_insensitive(head, "<!doctype html")
        || starts_with_ascii_case_insensitive(head, "<html")
        || contains_ascii_case_insensitive(head, "<body");
    if !looks_like_html {
        return None;
    }
    if BLOCK_PAGE_MARKERS
        .iter()
        .any(|marker| contains_ascii_case_insensitive(head, marker))
    {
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
///
/// Raw text covers malformed JSON. The decoded tree closes the equivalent
/// valid-JSON path where `\u` escapes hide a prefix or absolute path until
/// after parsing.
pub(super) fn scan_for_leaks(
    text: &str,
    decoded: Option<&Value>,
    issues: &mut Vec<ValidationIssue>,
) {
    let mut scan = LeakScan::default();
    scan.inspect_text(text);
    if let Some(value) = decoded {
        scan.inspect_json(value);
    }
    if let Some(prefix) = scan.secret_prefix() {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchSecretLeak,
            format!("payload contains a `{prefix}` credential-shaped token"),
        ));
    } else if scan.contains_private_path() {
        issues.push(ValidationIssue::new(
            IssueCode::ResearchPrivatePath,
            "payload contains a private absolute filesystem path",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_access_control_marker_classifies_a_block_page() {
        for marker in BLOCK_PAGE_MARKERS {
            let page = format!("<html><body>{marker}</body></html>");
            assert_eq!(
                classify_non_structured(&page),
                Some(IssueCode::ResearchBlockedPage),
                "marker: {marker}"
            );
        }
    }

    #[test]
    fn block_page_classification_obeys_its_inspection_budget() {
        let marker = BLOCK_PAGE_MARKERS[0];
        let prefix = "<html>";
        let inside_padding = HTML_INSPECTION_CHARS - prefix.len() - marker.len();
        let inside = format!("{prefix}{}{marker}", "x".repeat(inside_padding));
        assert_eq!(
            classify_non_structured(&inside),
            Some(IssueCode::ResearchBlockedPage)
        );

        let outside = format!("{prefix}{}{marker}", "x".repeat(inside_padding + 1));
        assert_eq!(
            classify_non_structured(&outside),
            Some(IssueCode::ResearchHtmlResponse)
        );
    }
}
