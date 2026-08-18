//! The versioned structured contract `SourceMender` extracts and proves.
//!
//! This is `SourceMender`'s schema, not Bright Data's. A Scraper Studio collector
//! returns whatever fields its description asked for; `SourceMender` normalizes
//! that into this bounded, hashable, source-grounded shape and stamps the schema
//! version itself. That separation is what lets the extraction contract change
//! (triggering a heal) without the downstream shape ever moving.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, FingerprintWriter, UtcTimestamp};

use crate::text::{
    equals_any_ascii_case, is_lowercase_registry_key, string_sets_are_pairwise_disjoint,
    strings_are_unique,
};

mod date;
mod persistence;
mod url;

pub use date::{CalendarDate, DateParseError};
pub(crate) use url::{deserialize_source_origin, source_origin_is_canonical};
pub use url::{SourceUrl, UrlProblem};

pub(crate) use date::parse_timestamp;

/// The only document schema this build can read or write.
pub const SCHEMA_VERSION: &str = "sourcemender.research-opportunity.v1";

/// URL schemes an extracted record may reference.
///
/// `file:`, `data:`, and `javascript:` are the interesting exclusions: a
/// collector that starts emitting them is either misconfigured or being fed
/// hostile markup, and either way the record must not reach a downstream
/// consumer.
pub const ALLOWED_URL_SCHEMES: [&str; 2] = ["https", "http"];

const _: () = {
    assert!(strings_are_unique(&ALLOWED_URL_SCHEMES));
    assert!(strings_are_unique(&SOURCE_EVIDENCE_KEYS));
    let mut index = 0;
    while index < SOURCE_EVIDENCE_KEYS.len() {
        assert!(is_lowercase_registry_key(SOURCE_EVIDENCE_KEYS[index]));
        index += 1;
    }
};

/// Maximum Unicode scalar values accepted in an opportunity title.
pub(crate) const MAX_TITLE_CHARS: usize = 200;
/// Maximum Unicode scalar values accepted in an organizer name.
pub(crate) const MAX_ORGANIZER_CHARS: usize = 120;
/// Maximum Unicode scalar values accepted in a location name.
pub(crate) const MAX_LOCATION_CHARS: usize = 120;
/// Maximum Unicode scalar values accepted in a hardware-prize description.
pub(crate) const MAX_HARDWARE_PRIZE_CHARS: usize = 200;
/// Maximum Unicode scalar values accepted in either prose summary.
pub(crate) const MAX_SUMMARY_CHARS: usize = 1_000;
/// Maximum Unicode scalar values accepted in a source or event URL.
pub(crate) const MAX_URL_CHARS: usize = 2_048;
/// Maximum Unicode scalar values accepted in a source-evidence excerpt.
pub(crate) const MAX_EXCERPT_CHARS: usize = 500;
/// Maximum field-level citations retained for one opportunity.
pub(crate) const MAX_EVIDENCE_ENTRIES: usize = 32;
/// Nested JSON member naming the canonical field supported by a citation.
pub(crate) const SOURCE_EVIDENCE_FIELD_KEY: &str = "field";
/// Nested JSON member naming the public page supporting a citation.
pub(crate) const SOURCE_EVIDENCE_URL_KEY: &str = "source_url";
/// Nested JSON member carrying the bounded supporting excerpt.
pub(crate) const SOURCE_EVIDENCE_EXCERPT_KEY: &str = "source_excerpt";
/// Complete closed member vocabulary for one field-level citation.
pub(crate) const SOURCE_EVIDENCE_KEYS: [&str; 3] = [
    SOURCE_EVIDENCE_FIELD_KEY,
    SOURCE_EVIDENCE_URL_KEY,
    SOURCE_EVIDENCE_EXCERPT_KEY,
];
/// A prize larger than this is a parsing error, not a prize.
pub(crate) const MAX_PRIZE_VALUE_USD: u64 = 10_000_000;
/// Above this a "team" is a conference.
pub(crate) const MAX_TEAM_SIZE: u32 = 1_000;

/// Check the citation rule shared by live admission and persisted replay.
pub(crate) fn evidence_excerpt_is_admissible(excerpt: &str) -> bool {
    let mut has_content = false;
    let mut count = 0_usize;
    for character in excerpt.chars().take(MAX_EXCERPT_CHARS + 1) {
        if character.is_control() && !character.is_whitespace() {
            return false;
        }
        count += 1;
        has_content |= !character.is_whitespace();
    }
    has_content && count <= MAX_EXCERPT_CHARS
}

/// How participants can attend an opportunity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationType {
    /// Fully online participation.
    Remote,
    /// Physical attendance at a named venue.
    InPerson,
    /// Both online and physical participation are supported.
    Hybrid,
    /// The source did not establish a location mode.
    #[default]
    Unknown,
}

const REMOTE_LOCATION_ALIASES: [&str; 3] = ["remote", "online", "virtual"];
const IN_PERSON_LOCATION_ALIASES: [&str; 5] =
    ["in_person", "onsite", "on_site", "offline", "physical"];
const HYBRID_LOCATION_ALIASES: [&str; 1] = ["hybrid"];
const LOCATION_ALIAS_GROUPS: [&[&str]; 3] = [
    &REMOTE_LOCATION_ALIASES,
    &IN_PERSON_LOCATION_ALIASES,
    &HYBRID_LOCATION_ALIASES,
];

const _: () = {
    assert!(strings_are_unique(&REMOTE_LOCATION_ALIASES));
    assert!(strings_are_unique(&IN_PERSON_LOCATION_ALIASES));
    assert!(strings_are_unique(&HYBRID_LOCATION_ALIASES));
    assert!(string_sets_are_pairwise_disjoint(&LOCATION_ALIAS_GROUPS));
};

impl LocationType {
    /// Normalize common source spellings into the stable location vocabulary.
    #[must_use]
    pub fn from_text(value: &str) -> Self {
        let value = value.trim();
        if equals_any_location_alias(value, &REMOTE_LOCATION_ALIASES) {
            Self::Remote
        } else if equals_any_location_alias(value, &IN_PERSON_LOCATION_ALIASES) {
            Self::InPerson
        } else if equals_any_location_alias(value, &HYBRID_LOCATION_ALIASES) {
            Self::Hybrid
        } else {
            Self::Unknown
        }
    }
}

/// Compare a source spelling with a closed alias without materializing a token.
fn equals_any_location_alias(value: &str, aliases: &[&str]) -> bool {
    aliases.iter().any(|alias| {
        value
            .chars()
            .map(|character| match character {
                '-' | ' ' => '_',
                character => character.to_ascii_lowercase(),
            })
            .eq(alias.chars())
    })
}

/// Primary form in which an opportunity awards its prize.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrizeType {
    /// A physical device or other hardware.
    Hardware,
    /// Money paid directly to the winner.
    Cash,
    /// Service, cloud, or platform credits.
    Credits,
    /// More than one prize form, potentially including hardware.
    Mixed,
    /// A known prize form outside the normalized categories.
    Other,
    /// The source did not establish a prize form.
    #[default]
    Unknown,
}

const HARDWARE_PRIZE_ALIASES: [&str; 3] = ["hardware", "device", "gpu"];
const CASH_PRIZE_ALIASES: [&str; 3] = ["cash", "money", "prize_money"];
const CREDIT_PRIZE_ALIASES: [&str; 3] = ["credits", "credit", "cloud_credits"];
const MIXED_PRIZE_ALIASES: [&str; 2] = ["mixed", "combination"];
const UNKNOWN_PRIZE_ALIASES: [&str; 3] = ["", "unknown", "none"];
const PRIZE_ALIAS_GROUPS: [&[&str]; 5] = [
    &HARDWARE_PRIZE_ALIASES,
    &CASH_PRIZE_ALIASES,
    &CREDIT_PRIZE_ALIASES,
    &MIXED_PRIZE_ALIASES,
    &UNKNOWN_PRIZE_ALIASES,
];

const _: () = {
    assert!(strings_are_unique(&HARDWARE_PRIZE_ALIASES));
    assert!(strings_are_unique(&CASH_PRIZE_ALIASES));
    assert!(strings_are_unique(&CREDIT_PRIZE_ALIASES));
    assert!(strings_are_unique(&MIXED_PRIZE_ALIASES));
    assert!(strings_are_unique(&UNKNOWN_PRIZE_ALIASES));
    assert!(string_sets_are_pairwise_disjoint(&PRIZE_ALIAS_GROUPS));
};

impl PrizeType {
    /// Normalize common source spellings into the stable prize vocabulary.
    #[must_use]
    pub fn from_text(value: &str) -> Self {
        let trimmed = value.trim();
        if equals_any_ascii_case(trimmed, &HARDWARE_PRIZE_ALIASES) {
            Self::Hardware
        } else if equals_any_ascii_case(trimmed, &CASH_PRIZE_ALIASES) {
            Self::Cash
        } else if equals_any_ascii_case(trimmed, &CREDIT_PRIZE_ALIASES) {
            Self::Credits
        } else if equals_any_ascii_case(trimmed, &MIXED_PRIZE_ALIASES) {
            Self::Mixed
        } else if equals_any_ascii_case(trimmed, &UNKNOWN_PRIZE_ALIASES) {
            Self::Unknown
        } else {
            Self::Other
        }
    }

    /// Whether the record must also name the physical hardware.
    #[must_use]
    pub const fn requires_hardware_description(self) -> bool {
        matches!(self, Self::Hardware | Self::Mixed)
    }
}

/// A field-level citation proving where a value came from.
///
/// Source grounding is not decoration. It is what makes a validated record
/// defensible when the underlying page has already changed again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceEvidence {
    /// Canonical opportunity field supported by this citation.
    #[serde(deserialize_with = "persistence::deserialize_evidence_field")]
    pub field: String,
    /// Public page from which the supporting text was extracted.
    pub source_url: SourceUrl,
    /// Bounded verbatim context supporting the normalized value.
    #[serde(deserialize_with = "persistence::deserialize_evidence_excerpt")]
    pub source_excerpt: String,
}

/// One validated, source-grounded opportunity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchOpportunity {
    /// Human-readable opportunity name.
    #[serde(deserialize_with = "persistence::deserialize_title")]
    pub title: String,
    /// Organization running the opportunity.
    #[serde(deserialize_with = "persistence::deserialize_organizer")]
    pub organizer: String,
    /// Canonical public page for entering or learning about the event.
    pub event_url: SourceUrl,
    /// Public page from which this record was extracted.
    pub source_url: SourceUrl,
    /// Date the opportunity was announced, when established by the source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announcement_date: Option<CalendarDate>,
    /// Absolute submission cutoff, when established by the source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submission_deadline: Option<UtcTimestamp>,
    /// Normalized online, physical, hybrid, or unknown participation mode.
    pub location_type: LocationType,
    /// Venue or locality named by the source; empty when not applicable.
    #[serde(deserialize_with = "persistence::deserialize_location")]
    pub location_name: String,
    /// Whether a one-person team is explicitly allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solo_allowed: Option<bool>,
    /// Smallest permitted team, when the rules specify one.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "persistence::deserialize_optional_team_size"
    )]
    pub team_minimum: Option<u32>,
    /// Largest permitted team, when the rules specify one.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "persistence::deserialize_optional_team_size"
    )]
    pub team_maximum: Option<u32>,
    /// Normalized primary form of the prize.
    pub prize_type: PrizeType,
    /// Physical award named by the source; empty when none is established.
    #[serde(deserialize_with = "persistence::deserialize_hardware_prize")]
    pub hardware_prize: String,
    /// Conservative US-dollar prize estimate, when one can be established.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "persistence::deserialize_optional_prize_value"
    )]
    pub estimated_prize_value_usd: Option<u64>,
    /// Bounded summary of the submission requirements.
    #[serde(deserialize_with = "persistence::deserialize_summary")]
    pub requirements_summary: String,
    /// Bounded summary of who may participate.
    #[serde(deserialize_with = "persistence::deserialize_summary")]
    pub eligibility_summary: String,
    /// Field-level citations grounding normalized values in source text.
    #[serde(deserialize_with = "persistence::deserialize_evidence")]
    pub source_evidence: Vec<SourceEvidence>,
    /// UTC time at which the collector observed the source.
    pub extracted_at: UtcTimestamp,
}

impl ResearchOpportunity {
    /// Stable identity for duplicate detection.
    ///
    /// Two records are the same opportunity when they share a normalized title
    /// and event URL — organizer spelling and prize wording drift between page
    /// revisions, so they are deliberately excluded from identity.
    #[must_use]
    pub fn identity(&self) -> Fingerprint {
        let mut writer = FingerprintWriter::namespaced("research-opportunity");
        update_collapsed_ascii_lowercase(&mut writer, &self.title);
        writer.update(b"\n");
        update_ascii_lowercase(&mut writer, self.event_url.as_str().trim_end_matches('/'));
        writer.finish()
    }
}

/// Feed a whitespace-collapsed, ASCII-lowercase view into an existing digest.
fn update_collapsed_ascii_lowercase(writer: &mut FingerprintWriter, value: &str) {
    for (index, word) in value.split_whitespace().enumerate() {
        if index != 0 {
            writer.update(b" ");
        }
        update_ascii_lowercase(writer, word);
    }
}

/// Feed an ASCII-lowercase view while preserving every non-ASCII scalar.
fn update_ascii_lowercase(writer: &mut FingerprintWriter, value: &str) {
    // Hash the same byte stream in bounded batches. Calling the digest once per
    // scalar makes a maximum-length URL pay thousands of hasher dispatches.
    let mut batch = [0_u8; 256];
    let mut batch_len = 0_usize;
    let mut encoded = [0_u8; 4];
    for character in value.chars() {
        let lowered = character.to_ascii_lowercase();
        let bytes = lowered.encode_utf8(&mut encoded).as_bytes();
        if bytes.len() > batch.len() - batch_len {
            writer.update(&batch[..batch_len]);
            batch_len = 0;
        }
        batch[batch_len..batch_len + bytes.len()].copy_from_slice(bytes);
        batch_len += bytes.len();
    }
    if batch_len != 0 {
        writer.update(&batch[..batch_len]);
    }
}

/// The persisted, versioned envelope. This is what downstream stages read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResearchDocument {
    /// Version of the stable downstream document shape.
    pub schema_version: String,
    /// Extraction contract that produced and validated these records.
    pub contract_id: String,
    /// UTC time assigned to the completed collection.
    pub collected_at: UtcTimestamp,
    /// Validated, normalized opportunities in source order.
    pub records: Vec<ResearchOpportunity>,
}

impl ResearchDocument {
    /// Wrap records that have already passed the selected contract.
    ///
    /// This constructor does not revalidate caller-built records. Untrusted
    /// collector bytes must enter through [`crate::validate_payload`], and
    /// persisted document bytes through [`crate::validate_document_bytes`].
    ///
    /// `collected_at` is injected, never read from the ambient clock — this
    /// crate is pure by contract, and a constructor that quietly reads the time
    /// would be the single exception.
    #[must_use]
    pub fn new(
        contract_id: impl Into<String>,
        records: Vec<ResearchOpportunity>,
        collected_at: UtcTimestamp,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_owned(),
            contract_id: contract_id.into(),
            collected_at,
            records,
        }
    }

    /// Byte-stable canonical JSON, so a document fingerprint is reproducible.
    ///
    /// `serde_json` preserves struct field declaration order, and every nested
    /// map in this type is a struct rather than a free-form object, so encoding
    /// the same document twice always yields the same bytes.
    ///
    /// # Errors
    ///
    /// Returns a JSON serialization error if a document member cannot be
    /// encoded.
    pub fn to_canonical_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Content identity of the byte-stable canonical document.
    ///
    /// # Errors
    ///
    /// Returns the serialization error rather than fingerprinting incomplete
    /// bytes.
    pub fn fingerprint(&self) -> Result<Fingerprint, serde_json::Error> {
        let mut writer = FingerprintWriter::new();
        serde_json::to_writer(&mut writer, self)?;
        Ok(writer.finish())
    }
}

#[cfg(test)]
mod tests;
