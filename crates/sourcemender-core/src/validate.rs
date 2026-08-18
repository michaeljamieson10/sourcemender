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
use serde_json::{Map, Value};
use sourcemender_foundation::{
    contains_private_path, secret_prefix_is_inside_url, Fingerprint, UtcTimestamp,
};

use crate::contract::{ExtractionContract, FieldName};
use crate::issue::{IssueCode, ValidationIssue};
use crate::opportunity::{
    parse_timestamp, CalendarDate, LocationType, PrizeType, ResearchDocument, ResearchOpportunity,
    SourceEvidence, SourceUrl, UrlProblem, MAX_EVIDENCE_ENTRIES, MAX_EXCERPT_CHARS,
    MAX_HARDWARE_PRIZE_CHARS, MAX_LOCATION_CHARS, MAX_ORGANIZER_CHARS, MAX_PRIZE_VALUE_USD,
    MAX_SUMMARY_CHARS, MAX_TEAM_SIZE, MAX_TITLE_CHARS,
};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStatus {
    Passed,
    Failed,
}

impl ValidationStatus {
    #[must_use]
    pub const fn passed(self) -> bool {
        matches!(self, Self::Passed)
    }
}

/// The deterministic verdict, safe to persist verbatim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    pub schema_version: String,
    pub contract_id: String,
    pub status: ValidationStatus,
    pub record_count: usize,
    pub payload_bytes: usize,
    pub payload_fingerprint: Fingerprint,
    pub issues: Vec<ValidationIssue>,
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

/// Validate one record and normalize it. Returns `None` when the record is too
/// broken to normalize; every reason is recorded in `issues` either way.
fn validate_record(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    now: UtcTimestamp,
    issues: &mut Vec<ValidationIssue>,
) -> Option<ResearchOpportunity> {
    let before = issues.len();
    check_unknown_fields(record, index, contract, issues);

    let title = text_field(
        record,
        FieldName::Title,
        MAX_TITLE_CHARS,
        index,
        contract,
        issues,
    );
    let organizer = text_field(
        record,
        FieldName::Organizer,
        MAX_ORGANIZER_CHARS,
        index,
        contract,
        issues,
    );
    let event_url = url_field(record, FieldName::EventUrl, index, contract, issues);
    let source_url = url_field(record, FieldName::SourceUrl, index, contract, issues);

    let announcement_date =
        date_field(record, FieldName::AnnouncementDate, index, contract, issues);
    let submission_deadline = timestamp_field(
        record,
        FieldName::SubmissionDeadline,
        index,
        contract,
        issues,
    );
    let extracted_at = timestamp_field(record, FieldName::ExtractedAt, index, contract, issues);

    check_timeline(
        Timeline {
            announcement_date,
            submission_deadline,
            extracted_at,
        },
        index,
        contract,
        now,
        issues,
    );

    let location_type = location_type_field(record, index, contract, issues);
    let location_name = optional_text(
        record,
        FieldName::LocationName,
        MAX_LOCATION_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();

    let prize_type = prize_type_field(record, index, contract, issues);

    let hardware_prize = text_field(
        record,
        FieldName::HardwarePrize,
        MAX_HARDWARE_PRIZE_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();
    // A hardware prize that names no hardware is the exact failure mode this
    // project exists to catch: structurally present, semantically empty.
    if prize_type.requires_hardware_description() && hardware_prize.trim().is_empty() {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchHardwarePrizeUndescribed,
            index,
            FieldName::HardwarePrize.as_str(),
            format!("prize_type is {prize_type:?} but no hardware is named"),
        ));
    }

    let estimated_prize_value_usd = prize_value_field(record, index, contract, issues);

    let team_minimum = number_field(record, FieldName::TeamMinimum, index, contract, issues)
        .map(|value| u32::try_from(value).unwrap_or(u32::MAX));
    let team_maximum = number_field(record, FieldName::TeamMaximum, index, contract, issues)
        .map(|value| u32::try_from(value).unwrap_or(u32::MAX));
    check_team_bounds(team_minimum, team_maximum, index, issues);

    let solo_allowed = solo_allowed_field(record, index, contract, issues);

    let requirements_summary = optional_text(
        record,
        FieldName::RequirementsSummary,
        MAX_SUMMARY_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();
    let eligibility_summary = optional_text(
        record,
        FieldName::EligibilitySummary,
        MAX_SUMMARY_CHARS,
        index,
        contract,
        issues,
    )
    .unwrap_or_default();

    let source_evidence = evidence_field(record, index, contract, issues);

    ensure_structural_fields(
        [
            (title.is_some(), FieldName::Title),
            (organizer.is_some(), FieldName::Organizer),
            (event_url.is_some(), FieldName::EventUrl),
            (source_url.is_some(), FieldName::SourceUrl),
            (extracted_at.is_some(), FieldName::ExtractedAt),
        ],
        index,
        contract,
        issues,
    );

    if issues.len() != before {
        return None;
    }
    Some(ResearchOpportunity {
        title: title?,
        organizer: organizer?,
        event_url: event_url?,
        source_url: source_url?,
        announcement_date,
        submission_deadline,
        location_type,
        location_name,
        solo_allowed,
        team_minimum,
        team_maximum,
        prize_type,
        hardware_prize,
        estimated_prize_value_usd,
        requirements_summary,
        eligibility_summary,
        source_evidence,
        extracted_at: extracted_at?,
    })
}

fn check_unknown_fields(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) {
    if contract.allow_unknown_fields {
        return;
    }
    for key in record.keys() {
        if FieldName::from_wire(key).is_none() {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchSchemaDrift,
                index,
                key.clone(),
                "field is not part of the contract",
            ));
        }
    }
}

/// Check relationships between individually valid dates and timestamps.
#[derive(Clone, Copy)]
struct Timeline {
    announcement_date: Option<CalendarDate>,
    submission_deadline: Option<UtcTimestamp>,
    extracted_at: Option<UtcTimestamp>,
}

fn check_timeline(
    timeline: Timeline,
    index: usize,
    contract: &ExtractionContract,
    now: UtcTimestamp,
    issues: &mut Vec<ValidationIssue>,
) {
    if let (Some(announced), Some(deadline)) =
        (timeline.announcement_date, timeline.submission_deadline)
    {
        if announced.at_utc_midnight() > deadline.as_datetime() {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchDateOrderImpossible,
                index,
                FieldName::AnnouncementDate.as_str(),
                format!(
                    "announced {} but the deadline is {}",
                    announced.to_iso(),
                    deadline.to_rfc3339()
                ),
            ));
        }
    }

    let Some(extracted) = timeline.extracted_at else {
        return;
    };
    let age = now.as_datetime() - extracted.as_datetime();
    if let Some(age_limit) = contract.max_extraction_age_seconds {
        if age.whole_seconds() > age_limit.min(i64::MAX as u64) as i64 {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchStaleExtraction,
                index,
                FieldName::ExtractedAt.as_str(),
                format!(
                    "extracted {} seconds ago; contract allows {age_limit}",
                    age.whole_seconds()
                ),
            ));
        }
    }
    // A timestamp in the future is as untrustworthy as a stale one, and it
    // would sail through any age limit. Checked for every contract, not just
    // those that set a maximum age, because no contract wants it.
    if age.whole_seconds() < -CLOCK_SKEW_TOLERANCE_SECONDS {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchStaleExtraction,
            index,
            FieldName::ExtractedAt.as_str(),
            format!("extracted {} seconds in the future", -age.whole_seconds()),
        ));
    }
}

fn location_type_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> LocationType {
    let field = FieldName::LocationType;
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!("contract `{}` requires this field", contract.contract_id),
                ));
            }
            LocationType::Unknown
        }
        Some(Value::String(value)) => LocationType::from_text(value),
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            LocationType::Unknown
        }
    }
}

fn prize_type_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> PrizeType {
    let field = FieldName::PrizeType;
    let prize_type = record
        .get(field.as_str())
        .and_then(Value::as_str)
        .map_or(PrizeType::Unknown, PrizeType::from_text);
    if contract.requires(field) {
        match prize_type {
            PrizeType::Unknown => issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldMissing,
                index,
                field.as_str(),
                "contract requires a recognised prize type",
            )),
            // `Other` means "a non-empty string we do not recognise". Letting it
            // through would satisfy the required-field check and quietly switch
            // off the hardware-description rule. The vocabulary is closed.
            PrizeType::Other => issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                "prize_type must be one of hardware, cash, credits, or mixed",
            )),
            _ => {}
        }
    }
    prize_type
}

fn prize_value_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<u64> {
    let field = FieldName::EstimatedPrizeValueUsd;
    let value = number_field(record, field, index, contract, issues)?;
    if value > MAX_PRIZE_VALUE_USD {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchPrizeValueInvalid,
            index,
            field.as_str(),
            format!("{value} exceeds the plausible maximum {MAX_PRIZE_VALUE_USD}"),
        ));
        None
    } else {
        Some(value)
    }
}

fn solo_allowed_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<bool> {
    let field = FieldName::SoloAllowed;
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!("contract `{}` requires this field", contract.contract_id),
                ));
            }
            None
        }
        Some(Value::Bool(value)) => Some(*value),
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a boolean, found {}", json_kind(other)),
            ));
            None
        }
    }
}

/// Report missing identity fields even when a custom contract forgot them.
fn ensure_structural_fields(
    fields: [(bool, FieldName); 5],
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) {
    for (present, field) in fields {
        if !present && !contract.requires(field) {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldMissing,
                index,
                field.as_str(),
                "a record cannot be recorded without this field",
            ));
        }
    }
}

fn check_team_bounds(
    minimum: Option<u32>,
    maximum: Option<u32>,
    index: usize,
    issues: &mut Vec<ValidationIssue>,
) {
    for (value, field) in [
        (minimum, FieldName::TeamMinimum),
        (maximum, FieldName::TeamMaximum),
    ] {
        if let Some(value) = value {
            if value == 0 || value > MAX_TEAM_SIZE {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchTeamSizeInvalid,
                    index,
                    field.as_str(),
                    format!("{value} is outside 1..={MAX_TEAM_SIZE}"),
                ));
            }
        }
    }
    if let (Some(minimum), Some(maximum)) = (minimum, maximum) {
        if minimum > maximum {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchTeamSizeInvalid,
                index,
                FieldName::TeamMinimum.as_str(),
                format!("minimum {minimum} exceeds maximum {maximum}"),
            ));
        }
    }
}

/// A required, non-blank, bounded string.
fn text_field(
    record: &Map<String, Value>,
    field: FieldName,
    max_chars: usize,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<String> {
    let required = contract.requires(field);
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) => {
            let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
            if normalized.is_empty() {
                if required {
                    issues.push(ValidationIssue::field(
                        IssueCode::ResearchFieldEmpty,
                        index,
                        field.as_str(),
                        "field is present but blank",
                    ));
                }
                return None;
            }
            if normalized.chars().count() > max_chars {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldTooLong,
                    index,
                    field.as_str(),
                    format!(
                        "{} characters exceeds the {max_chars} limit",
                        normalized.chars().count()
                    ),
                ));
                return None;
            }
            Some(normalized)
        }
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

/// An optional bounded string. Absence is fine; a wrong type or overlong value is not.
/// Read a text field that most contracts do not demand.
///
/// It still has to honour `requires`: a contract that lists a field and then
/// sees it silently accepted as absent would make `ExtractionContract::requires`
/// a suggestion rather than a rule.
fn optional_text(
    record: &Map<String, Value>,
    field: FieldName,
    max_chars: usize,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<String> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!("contract `{}` requires this field", contract.contract_id),
                ));
            }
            None
        }
        Some(Value::String(value)) => {
            let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
            if normalized.chars().count() > max_chars {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldTooLong,
                    index,
                    field.as_str(),
                    format!(
                        "{} characters exceeds the {max_chars} limit",
                        normalized.chars().count()
                    ),
                ));
                return None;
            }
            Some(normalized)
        }
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn url_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<SourceUrl> {
    let required = contract.requires(field);
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) if value.trim().is_empty() => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldEmpty,
                    index,
                    field.as_str(),
                    "URL is present but blank",
                ));
            }
            None
        }
        Some(Value::String(value)) => match SourceUrl::parse(value) {
            Ok(url) => Some(url),
            Err(problem) => {
                let code = match problem {
                    UrlProblem::SchemeDisallowed => IssueCode::ResearchUrlSchemeDisallowed,
                    UrlProblem::Malformed | UrlProblem::TooLong => IssueCode::ResearchUrlMalformed,
                };
                issues.push(ValidationIssue::field(
                    code,
                    index,
                    field.as_str(),
                    match problem {
                        UrlProblem::SchemeDisallowed => "scheme is not https or http".to_owned(),
                        UrlProblem::TooLong => "URL exceeds the bounded length".to_owned(),
                        UrlProblem::Malformed => {
                            "not an absolute URL with a usable host".to_owned()
                        }
                    },
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a URL string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn date_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<CalendarDate> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) if value.trim().is_empty() => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldEmpty,
                    index,
                    field.as_str(),
                    "date is present but blank",
                ));
            }
            None
        }
        Some(Value::String(value)) => match CalendarDate::parse(value) {
            Ok(date) => Some(date),
            Err(_) => {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchDateMalformed,
                    index,
                    field.as_str(),
                    "expected YYYY-MM-DD",
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a date string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn timestamp_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<UtcTimestamp> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::String(value)) if value.trim().is_empty() => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldEmpty,
                    index,
                    field.as_str(),
                    "timestamp is present but blank",
                ));
            }
            None
        }
        Some(Value::String(value)) => match parse_timestamp(value) {
            Some(timestamp) => Some(timestamp),
            None => {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchDateMalformed,
                    index,
                    field.as_str(),
                    "expected an RFC 3339 UTC timestamp",
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a timestamp string, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn number_field(
    record: &Map<String, Value>,
    field: FieldName,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Option<u64> {
    match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if contract.requires(field) {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchFieldMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            None
        }
        Some(Value::Number(number)) => match number.as_u64() {
            Some(value) => Some(value),
            None => {
                issues.push(ValidationIssue::field(
                    if field == FieldName::EstimatedPrizeValueUsd {
                        IssueCode::ResearchPrizeValueInvalid
                    } else {
                        IssueCode::ResearchFieldType
                    },
                    index,
                    field.as_str(),
                    "expected a non-negative whole number",
                ));
                None
            }
        },
        Some(other) => {
            issues.push(ValidationIssue::field(
                if field == FieldName::EstimatedPrizeValueUsd {
                    IssueCode::ResearchPrizeValueInvalid
                } else {
                    IssueCode::ResearchFieldType
                },
                index,
                field.as_str(),
                format!("expected a number, found {}", json_kind(other)),
            ));
            None
        }
    }
}

fn evidence_field(
    record: &Map<String, Value>,
    index: usize,
    contract: &ExtractionContract,
    issues: &mut Vec<ValidationIssue>,
) -> Vec<SourceEvidence> {
    let field = FieldName::SourceEvidence;
    let required = contract.requires(field);
    let raw = match record.get(field.as_str()) {
        None | Some(Value::Null) => {
            if required {
                issues.push(ValidationIssue::field(
                    IssueCode::ResearchSourceEvidenceMissing,
                    index,
                    field.as_str(),
                    format!(
                        "contract `{}` requires {}",
                        contract.contract_id,
                        field.description()
                    ),
                ));
            }
            return Vec::new();
        }
        Some(Value::Array(items)) => items,
        Some(other) => {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                format!("expected a list, found {}", json_kind(other)),
            ));
            return Vec::new();
        }
    };
    if raw.is_empty() {
        if required {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchSourceEvidenceMissing,
                index,
                field.as_str(),
                "evidence list is empty",
            ));
        }
        return Vec::new();
    }
    if raw.len() > MAX_EVIDENCE_ENTRIES {
        issues.push(ValidationIssue::field(
            IssueCode::ResearchFieldTooLong,
            index,
            field.as_str(),
            format!(
                "{} entries exceeds the {MAX_EVIDENCE_ENTRIES} limit",
                raw.len()
            ),
        ));
        return Vec::new();
    }
    let mut evidence = Vec::with_capacity(raw.len());
    for entry in raw {
        let Some(object) = entry.as_object() else {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchFieldType,
                index,
                field.as_str(),
                "each evidence entry must be an object",
            ));
            continue;
        };
        // Bounded by the schema rather than by a length: an entry citing a field
        // this build does not know is evidence for nothing.
        let cited_field = object
            .get("field")
            .and_then(Value::as_str)
            .and_then(FieldName::from_wire)
            .map(FieldName::as_str)
            .unwrap_or_default();
        let excerpt = object
            .get("source_excerpt")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = object
            .get("source_url")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if cited_field.trim().is_empty() || excerpt.trim().is_empty() {
            issues.push(ValidationIssue::field(
                IssueCode::ResearchSourceEvidenceMissing,
                index,
                field.as_str(),
                "an evidence entry names no field or carries no excerpt",
            ));
            continue;
        }
        match SourceUrl::parse(url) {
            Ok(parsed) => evidence.push(SourceEvidence {
                field: cited_field.to_owned(),
                source_url: parsed,
                source_excerpt: excerpt.chars().take(MAX_EXCERPT_CHARS).collect(),
            }),
            // Tagged with the contract field, not the sub-path: `failing_fields`
            // matches issue fields against `FieldName`, and a sub-path it cannot
            // recognise is dropped — which turns a heal request for a broken
            // evidence URL into a false "the scraper returns no usable structured
            // data" complaint.
            Err(problem) => issues.push(ValidationIssue::field(
                match problem {
                    UrlProblem::SchemeDisallowed => IssueCode::ResearchUrlSchemeDisallowed,
                    UrlProblem::Malformed | UrlProblem::TooLong => IssueCode::ResearchUrlMalformed,
                },
                index,
                field.as_str(),
                "an evidence entry cites an unusable URL (source_url)",
            )),
        }
    }
    evidence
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
