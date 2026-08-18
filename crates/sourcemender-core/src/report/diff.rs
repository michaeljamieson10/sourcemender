//! The before/after record diff.
//!
//! Everything else in the evidence page is *about* the repair. This is the
//! repair: the same opportunity as the collector returned it before and after,
//! field by field, with the fields the contract demanded marked and the ones
//! the heal recovered called out.
//!
//! Records are matched by title rather than by position, because a repaired
//! collector is free to return the same opportunities in a different order.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::contract::{ExtractionContract, FieldName};

/// A value long enough to need trimming before it reaches a table cell.
const MAX_CELL_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffState {
    /// Absent before, present after — what the heal recovered.
    Repaired,
    /// Present in both, unchanged. The promise that nothing else moved.
    Unchanged,
    /// Present in both, but the value differs.
    Changed,
    /// Absent in both.
    StillMissing,
    /// Present before, gone after. A repair should never do this.
    Lost,
}

impl DiffState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Repaired => "repaired",
            Self::Unchanged => "unchanged",
            Self::Changed => "changed",
            Self::StillMissing => "still missing",
            Self::Lost => "lost",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffRow {
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Whether the configured contract requires this field.
    pub required: bool,
    pub state: DiffState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordDiff {
    /// The record's title, used to identify it across the two payloads.
    pub title: String,
    pub rows: Vec<DiffRow>,
    /// How many required fields the repair recovered.
    pub repaired_count: usize,
    /// Records present in the repaired payload.
    pub after_record_count: usize,
}

impl RecordDiff {
    /// True when no field regressed — the promise a repair has to keep.
    #[must_use]
    pub fn nothing_lost(&self) -> bool {
        !self
            .rows
            .iter()
            .any(|row| matches!(row.state, DiffState::Lost))
    }

    /// How many fields the contract requires of this record.
    #[must_use]
    pub fn required_total(&self) -> usize {
        self.rows.iter().filter(|row| row.required).count()
    }

    /// Required fields the collector satisfied before the repair.
    #[must_use]
    pub fn required_present_before(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.required && row.before.is_some())
            .count()
    }

    /// Required fields the collector satisfied after the repair.
    #[must_use]
    pub fn required_present_after(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.required && row.after.is_some())
            .count()
    }
}

/// Build the diff from the two raw collector payloads.
///
/// Returns `None` when either payload cannot be read as records, which is not
/// an error: a run that failed structurally has no record to compare.
#[must_use]
pub fn build_record_diff(
    before: &[u8],
    after: &[u8],
    contract: &ExtractionContract,
) -> Option<RecordDiff> {
    let before_records = records(before)?;
    let after_records = records(after)?;
    let after_count = after_records.len();

    // Prefer the record the heal actually fixed: the first `after` record whose
    // title matches something in `before`.
    let (before_record, after_record) = after_records
        .iter()
        .find_map(|candidate| {
            let title = title_of(candidate)?;
            let matching = before_records
                .iter()
                .find(|other| title_of(other).is_some_and(|other| same_title(&other, &title)))?;
            Some((matching.clone(), candidate.clone()))
        })
        .or_else(|| {
            // No title match — fall back to comparing the first of each, which
            // is still honest as long as the page says so.
            Some((
                before_records.first()?.clone(),
                after_records.first()?.clone(),
            ))
        })?;

    let title = title_of(&after_record)
        .or_else(|| title_of(&before_record))
        .unwrap_or_else(|| "(untitled record)".to_owned());

    // Walk the schema in its declared order so the table reads consistently,
    // then append anything the collector returned that the schema does not name.
    let mut rows = Vec::new();
    let mut seen = Vec::new();
    for field in FieldName::all() {
        let key = field.as_str();
        seen.push(key.to_owned());
        let before_value = cell(before_record.get(key));
        let after_value = cell(after_record.get(key));
        if before_value.is_none() && after_value.is_none() {
            // Never rendered, so an absent optional field does not add noise.
            if !contract.requires(*field) {
                continue;
            }
        }
        rows.push(DiffRow {
            field: key.to_owned(),
            state: state_of(before_value.as_deref(), after_value.as_deref()),
            before: before_value,
            after: after_value,
            required: contract.requires(*field),
        });
    }
    for key in after_record.keys().chain(before_record.keys()) {
        if seen.iter().any(|known| known == key) {
            continue;
        }
        seen.push(key.clone());
        let before_value = cell(before_record.get(key));
        let after_value = cell(after_record.get(key));
        rows.push(DiffRow {
            field: key.clone(),
            state: state_of(before_value.as_deref(), after_value.as_deref()),
            before: before_value,
            after: after_value,
            required: false,
        });
    }

    let repaired_count = rows
        .iter()
        .filter(|row| matches!(row.state, DiffState::Repaired))
        .count();

    Some(RecordDiff {
        title,
        rows,
        repaired_count,
        after_record_count: after_count,
    })
}

fn state_of(before: Option<&str>, after: Option<&str>) -> DiffState {
    match (before, after) {
        (None, Some(_)) => DiffState::Repaired,
        (Some(_), None) => DiffState::Lost,
        (None, None) => DiffState::StillMissing,
        (Some(before), Some(after)) if before == after => DiffState::Unchanged,
        (Some(_), Some(_)) => DiffState::Changed,
    }
}

/// Render a URL-shaped value as something safe to put in a table cell.
///
/// Two reasons this is not just the raw string. The evidence page is meant to
/// be inert — one file with nothing to fetch — so no live-looking URL belongs
/// in it. And a query string is exactly where a token ends up, so it is cut
/// rather than trimmed. The host and path survive, which is the part a reader
/// is comparing. A non-https scheme is kept visible (as `http:host/path`) so a
/// downgrade still shows up as a change.
pub(super) fn strip_url(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once("://")?;
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let visible = rest.split(['?', '#']).next().unwrap_or_default();
    let elided = if visible.len() < rest.len() {
        "…"
    } else {
        ""
    };
    let prefix = if scheme.eq_ignore_ascii_case("https") {
        String::new()
    } else {
        format!("{}:", scheme.to_ascii_lowercase())
    };
    Some(format!("{prefix}{visible}{elided}"))
}

/// The inert form of a URL for display: host and path, no scheme, no query.
///
/// `None` when the text is not URL-shaped at all.
pub(super) fn inert_url(text: &str) -> Option<String> {
    strip_url(text)
}

/// An excerpt is longer than a cell but bound by the same rules.
const MAX_EXCERPT_CHARS: usize = 240;

/// Make a source excerpt safe for the evidence page.
///
/// Whitespace collapses, control characters are dropped, any URL-shaped token
/// loses its scheme and query string (a query string is exactly where a token
/// ends up), and the result is bounded. The final scrub guarantees the page's
/// no-fetchable-URL invariant even for a token `strip_url` cannot parse, such
/// as one wrapped in punctuation.
pub(super) fn sanitize_excerpt(text: &str) -> String {
    let collapsed = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>();
    let cleaned = collapsed
        .split(' ')
        .map(|token| {
            strip_url(token)
                .unwrap_or_else(|| scrub_scheme(token).unwrap_or_else(|| token.to_owned()))
        })
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.chars().count() > MAX_EXCERPT_CHARS {
        cleaned
            .chars()
            .take(MAX_EXCERPT_CHARS.saturating_sub(1))
            .chain(std::iter::once('…'))
            .collect()
    } else {
        cleaned
    }
}

/// Remove `scheme://` and any query string from a token that carries a URL
/// inside other characters, e.g. `(https://x.test/a?t=1).`
///
/// `None` when the token holds no URL, so the caller keeps the original.
fn scrub_scheme(token: &str) -> Option<String> {
    let position = token.find("://")?;
    let scheme_start = token[..position]
        .rfind(|c: char| !c.is_ascii_alphanumeric())
        .map_or(0, |index| index + 1);
    let rest = &token[position + 3..];
    let cut = rest.find(['?', '#']).unwrap_or(rest.len());
    let elided = if cut < rest.len() { "…" } else { "" };
    let scheme = &token[scheme_start..position];
    let prefix = if scheme.eq_ignore_ascii_case("https") {
        String::new()
    } else {
        format!("{}:", scheme.to_ascii_lowercase())
    };
    Some(format!(
        "{}{}{}{}",
        &token[..scheme_start],
        prefix,
        &rest[..cut],
        elided
    ))
}

/// Render one JSON value as a single bounded table cell.
///
/// `None` means "absent or empty", which is exactly the condition the gate
/// rejects — so a present-but-blank field reads as missing here too.
fn cell(value: Option<&Value>) -> Option<String> {
    let text = match value? {
        Value::Null => return None,
        Value::String(text) => {
            let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
            strip_url(&collapsed).unwrap_or(collapsed)
        }
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Array(items) if items.is_empty() => return None,
        Value::Array(items) => format!(
            "{} entr{}",
            items.len(),
            if items.len() == 1 { "y" } else { "ies" }
        ),
        Value::Object(object) if object.is_empty() => return None,
        Value::Object(object) => format!("{} field(s)", object.len()),
    };
    if text.trim().is_empty() {
        return None;
    }
    Some(if text.chars().count() > MAX_CELL_CHARS {
        text.chars()
            .take(MAX_CELL_CHARS.saturating_sub(1))
            .chain(std::iter::once('…'))
            .collect()
    } else {
        text
    })
}

fn records(raw: &[u8]) -> Option<Vec<Map<String, Value>>> {
    let value: Value = serde_json::from_slice(raw).ok()?;
    let mut output = Vec::new();
    collect_records(value, &mut output);
    (!output.is_empty()).then_some(output)
}

/// Unwrap the same explicit Scraper Studio envelopes accepted by validation.
///
/// Live per-input responses have the shape `[{ "hackathons": [...],
/// "input": {...} }]`. Recursing only through known envelope keys prevents a
/// record's `source_evidence` array from being mistaken for another record set.
fn collect_records(value: Value, output: &mut Vec<Map<String, Value>>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_records(item, output);
            }
        }
        Value::Object(object) => {
            for key in [
                "data",
                "results",
                "records",
                "items",
                "rows",
                "events",
                "hackathons",
                "opportunities",
            ] {
                if let Some(Value::Array(items)) = object.get(key) {
                    for item in items.clone() {
                        collect_records(item, output);
                    }
                    return;
                }
            }
            output.push(object);
        }
        _ => {}
    }
}

fn title_of(record: &Map<String, Value>) -> Option<String> {
    record
        .get(FieldName::Title.as_str())
        .and_then(Value::as_str)
        .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|title| !title.is_empty())
}

fn same_title(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn contract() -> ExtractionContract {
        ExtractionContract::hardware_grade()
    }

    fn before() -> Vec<u8> {
        serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T11:59:00Z"
        }]))
        .unwrap()
    }

    fn after() -> Vec<u8> {
        serde_json::to_vec(&json!([
            {
                "title": "Some Other Event",
                "organizer": "Someone",
                "event_url": "https://example.com/other",
                "source_url": "https://example.com/other",
                "extracted_at": "2026-08-17T12:14:00Z"
            },
            {
                "title": "Into the Scrape-Verse",
                "organizer": "WeMakeDevs",
                "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                "submission_deadline": "2026-08-23T23:59:59Z",
                "prize_type": "hardware",
                "hardware_prize": "NVIDIA DGX Spark",
                "source_evidence": [{"field": "hardware_prize", "source_url": "https://x.test/a", "source_excerpt": "DGX"}],
                "extracted_at": "2026-08-17T12:14:00Z"
            }
        ]))
        .unwrap()
    }

    fn row<'a>(diff: &'a RecordDiff, field: &str) -> &'a DiffRow {
        diff.rows
            .iter()
            .find(|row| row.field == field)
            .unwrap_or_else(|| panic!("{field} is not in the diff"))
    }

    #[test]
    fn the_repaired_fields_are_the_ones_the_contract_demanded() {
        let diff = build_record_diff(&before(), &after(), &contract()).unwrap();
        assert_eq!(diff.title, "Into the Scrape-Verse");
        assert_eq!(row(&diff, "hardware_prize").state, DiffState::Repaired);
        assert_eq!(row(&diff, "submission_deadline").state, DiffState::Repaired);
        assert_eq!(row(&diff, "source_evidence").state, DiffState::Repaired);
        assert!(row(&diff, "hardware_prize").required);
        assert_eq!(diff.repaired_count, 4);
    }

    #[test]
    fn records_are_matched_by_title_not_position() {
        // The repaired payload returns the fixed record second.
        let diff = build_record_diff(&before(), &after(), &contract()).unwrap();
        assert_eq!(diff.title, "Into the Scrape-Verse");
        assert_eq!(diff.after_record_count, 2);
    }

    #[test]
    fn live_per_input_envelopes_show_the_real_repair() {
        let wrap = |record: Value| {
            serde_json::to_vec(&json!([{
                "hackathons": [record],
                "input": {"url": "https://www.wemakedevs.org/hackathons/scrape-verse"}
            }]))
            .unwrap()
        };
        let before = wrap(json!({
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T11:59:00Z"
        }));
        let after = wrap(json!({
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T12:14:00Z",
            "submission_deadline": "2026-08-23T23:59:59Z",
            "prize_type": "hardware",
            "hardware_prize": "NVIDIA DGX Spark",
            "source_evidence": [{
                "field": "hardware_prize",
                "source_url": "https://example.com/rules",
                "source_excerpt": "DGX"
            }]
        }));

        let diff = build_record_diff(&before, &after, &contract()).unwrap();
        assert_eq!(diff.title, "Into the Scrape-Verse");
        assert_eq!(diff.repaired_count, 4);
        assert_eq!(row(&diff, "hardware_prize").state, DiffState::Repaired);
        assert_eq!(row(&diff, "source_evidence").state, DiffState::Repaired);
        assert!(diff.nothing_lost());
    }

    #[test]
    fn fields_that_already_worked_are_shown_as_unchanged() {
        let diff = build_record_diff(&before(), &after(), &contract()).unwrap();
        assert_eq!(row(&diff, "title").state, DiffState::Unchanged);
        assert_eq!(row(&diff, "organizer").state, DiffState::Unchanged);
        assert!(diff.nothing_lost());
    }

    #[test]
    fn a_repair_that_dropped_a_working_field_is_visible_as_lost() {
        let broken_repair = serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "hardware_prize": "NVIDIA DGX Spark",
            "extracted_at": "2026-08-17T12:14:00Z"
        }]))
        .unwrap();
        let diff = build_record_diff(&before(), &broken_repair, &contract()).unwrap();
        assert_eq!(row(&diff, "organizer").state, DiffState::Lost);
        assert!(!diff.nothing_lost());
    }

    #[test]
    fn a_present_but_blank_field_reads_as_missing() {
        let blank = serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "hardware_prize": "   ",
            "source_evidence": [],
            "extracted_at": "2026-08-17T12:14:00Z"
        }]))
        .unwrap();
        let diff = build_record_diff(&blank, &after(), &contract()).unwrap();
        // Blank before, filled after — the gate treats both as absent, so the
        // diff must agree with the gate rather than with the raw JSON.
        assert_eq!(row(&diff, "hardware_prize").state, DiffState::Repaired);
    }

    #[test]
    fn long_values_are_bounded_for_the_table() {
        let long = serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "requirements_summary": "x".repeat(5_000),
            "extracted_at": "2026-08-17T12:14:00Z"
        }]))
        .unwrap();
        let diff = build_record_diff(&before(), &long, &contract()).unwrap();
        let summary = row(&diff, "requirements_summary");
        assert!(summary.after.as_ref().unwrap().chars().count() <= MAX_CELL_CHARS);
    }

    #[test]
    fn collections_are_summarised_rather_than_dumped() {
        let diff = build_record_diff(&before(), &after(), &contract()).unwrap();
        assert_eq!(
            row(&diff, "source_evidence").after.as_deref(),
            Some("1 entry")
        );
    }

    #[test]
    fn a_structurally_broken_payload_yields_no_diff_rather_than_an_error() {
        assert!(build_record_diff(b"<html>nope</html>", &after(), &contract()).is_none());
        assert!(build_record_diff(&before(), b"42", &contract()).is_none());
    }

    #[test]
    fn unknown_fields_the_collector_added_still_appear() {
        let extra = serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "surprise_column": "appeared after a redesign",
            "extracted_at": "2026-08-17T12:14:00Z"
        }]))
        .unwrap();
        let diff = build_record_diff(&before(), &extra, &contract()).unwrap();
        let surprise = row(&diff, "surprise_column");
        assert_eq!(surprise.state, DiffState::Repaired);
        assert!(!surprise.required);
    }

    #[test]
    fn url_cells_carry_no_fetchable_link_and_no_query_string() {
        let diff = build_record_diff(&before(), &after(), &contract()).unwrap();
        let cells: String = diff
            .rows
            .iter()
            .flat_map(|r| [r.before.clone(), r.after.clone()])
            .flatten()
            .collect();
        assert!(!cells.contains("://"), "a live URL reached a table cell");
        assert!(cells.contains("www.wemakedevs.org/hackathons/scrape-verse"));
    }

    #[test]
    fn a_query_string_is_cut_rather_than_shown() {
        // Tokens live in query strings; the host and path are what a reader
        // is actually comparing.
        assert_eq!(
            strip_url("https://example.com/a/b?token=secret123").unwrap(),
            "example.com/a/b…"
        );
        assert!(!strip_url("https://example.com/a?t=secret123")
            .unwrap()
            .contains("secret123"));
    }

    #[test]
    fn a_scheme_downgrade_is_still_visible_as_a_change() {
        assert_eq!(strip_url("https://example.com/a").unwrap(), "example.com/a");
        assert_eq!(
            strip_url("http://example.com/a").unwrap(),
            "http:example.com/a"
        );
        assert_ne!(
            strip_url("http://example.com/a"),
            strip_url("https://example.com/a")
        );
    }

    #[test]
    fn ordinary_prose_containing_a_colon_is_left_alone() {
        assert!(strip_url("Prize: an NVIDIA DGX Spark").is_none());
        assert!(strip_url("no scheme here").is_none());
        assert!(strip_url("://missing-scheme").is_none());
    }

    #[test]
    fn completeness_counts_only_required_fields() {
        let diff = build_record_diff(&before(), &after(), &contract()).unwrap();
        assert_eq!(diff.required_total(), 9);
        assert_eq!(diff.required_present_before(), 5);
        assert_eq!(diff.required_present_after(), 9);
    }

    #[test]
    fn excerpts_are_collapsed_bounded_and_inert() {
        // Whitespace collapses; a bare URL token loses scheme and query.
        assert_eq!(
            sanitize_excerpt("Register  at\n https://x.test/form?token=abc now"),
            "Register at x.test/form… now"
        );
        // A URL wrapped in punctuation still loses its scheme and query.
        let wrapped = sanitize_excerpt("deadline (https://x.test/a?t=1) applies");
        assert!(!wrapped.contains("://"), "{wrapped}");
        assert!(!wrapped.contains("t=1"), "{wrapped}");
        // Length is bounded like every other rendered value.
        let long = sanitize_excerpt(&"word ".repeat(200));
        assert!(long.chars().count() <= MAX_EXCERPT_CHARS);
        // Control characters cannot reach the page.
        assert_eq!(sanitize_excerpt("a\u{7}b"), "ab");
    }

    #[test]
    fn a_non_https_scheme_stays_visible_when_scrubbed() {
        let scrubbed = sanitize_excerpt("see (http://x.test/a) here");
        assert!(scrubbed.contains("http:x.test/a"), "{scrubbed}");
        assert!(!scrubbed.contains("://"), "{scrubbed}");
    }
}
