//! The versioned structured contract `SourceMender` extracts and proves.
//!
//! This is `SourceMender`'s schema, not Bright Data's. A Scraper Studio collector
//! returns whatever fields its description asked for; `SourceMender` normalizes
//! that into this bounded, hashable, source-grounded shape and stamps the schema
//! version itself. That separation is what lets the extraction contract change
//! (triggering a heal) without the downstream shape ever moving.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, FingerprintWriter, UtcTimestamp};

use crate::text::equals_any_ascii_case;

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
/// A prize larger than this is a parsing error, not a prize.
pub(crate) const MAX_PRIZE_VALUE_USD: u64 = 10_000_000;
/// Above this a "team" is a conference.
pub(crate) const MAX_TEAM_SIZE: u32 = 1_000;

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

impl LocationType {
    /// Normalize common source spellings into the stable location vocabulary.
    #[must_use]
    pub fn from_text(value: &str) -> Self {
        let value = value.trim();
        if equals_any_location_alias(value, &["remote", "online", "virtual"]) {
            Self::Remote
        } else if equals_any_location_alias(
            value,
            &["in_person", "onsite", "on_site", "offline", "physical"],
        ) {
            Self::InPerson
        } else if equals_any_location_alias(value, &["hybrid"]) {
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

impl PrizeType {
    /// Normalize common source spellings into the stable prize vocabulary.
    #[must_use]
    pub fn from_text(value: &str) -> Self {
        let trimmed = value.trim();
        if equals_any_ascii_case(trimmed, &["hardware", "device", "gpu"]) {
            Self::Hardware
        } else if equals_any_ascii_case(trimmed, &["cash", "money", "prize_money"]) {
            Self::Cash
        } else if equals_any_ascii_case(trimmed, &["credits", "credit", "cloud_credits"]) {
            Self::Credits
        } else if equals_any_ascii_case(trimmed, &["mixed", "combination"]) {
            Self::Mixed
        } else if equals_any_ascii_case(trimmed, &["", "unknown", "none"]) {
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
mod tests {
    use super::*;

    #[test]
    fn a_local_offset_names_the_same_instant_as_its_utc_spelling() {
        assert_eq!(
            parse_timestamp("2026-08-23T19:59:59-04:00").unwrap(),
            UtcTimestamp::parse("2026-08-23T23:59:59Z").unwrap()
        );
    }

    #[test]
    fn urls_require_an_allowlisted_scheme_and_a_real_host() {
        assert!(SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").is_ok());
        assert!(SourceUrl::parse("http://example.com/a").is_ok());
        assert_eq!(
            SourceUrl::parse("file:///etc/passwd").unwrap_err(),
            UrlProblem::SchemeDisallowed
        );
        assert_eq!(
            SourceUrl::parse("javascript:alert(1)").unwrap_err(),
            UrlProblem::Malformed
        );
        assert_eq!(
            SourceUrl::parse("data:text/html,<h1>hi").unwrap_err(),
            UrlProblem::Malformed
        );
        assert_eq!(
            SourceUrl::parse("https://localhost/x").unwrap_err(),
            UrlProblem::Malformed
        );
        assert_eq!(
            SourceUrl::parse("not a url").unwrap_err(),
            UrlProblem::Malformed
        );
        for value in ["ht*tp://example.com", "https:///event"] {
            assert_eq!(
                SourceUrl::parse(value).unwrap_err(),
                UrlProblem::Malformed,
                "admitted {value:?}"
            );
        }
    }

    #[test]
    fn urls_carrying_credentials_are_rejected_outright() {
        assert_eq!(
            SourceUrl::parse("https://user:sk-secret@example.com/data").unwrap_err(),
            UrlProblem::Malformed
        );
    }

    #[test]
    fn url_ports_are_numeric_and_within_the_protocol_range() {
        for value in [
            "https://example.com:443/events",
            "http://example.com:65535/events",
        ] {
            assert!(SourceUrl::parse(value).is_ok(), "refused {value}");
        }
        for value in [
            "https://example.com:/events",
            "https://example.com:https/events",
            "https://example.com:65536/events",
            "https://example.com:443:80/events",
        ] {
            assert_eq!(
                SourceUrl::parse(value).unwrap_err(),
                UrlProblem::Malformed,
                "admitted {value}"
            );
        }
    }

    #[test]
    fn control_whitespace_and_markup_cannot_hide_inside_a_url() {
        for value in [
            "https://example.com/a path",
            "https://example.com/a\npath",
            "https://example.com/a\\path",
            "https://example.com/<script>",
            "https://example.com/?q=\"quoted\"",
        ] {
            assert_eq!(
                SourceUrl::parse(value).unwrap_err(),
                UrlProblem::Malformed,
                "admitted {value:?}"
            );
        }
    }

    #[test]
    fn urls_round_trip_through_json_admission() {
        let url: SourceUrl = "https://example.com:443/events?id=7".parse().unwrap();
        let encoded = serde_json::to_string(&url).unwrap();
        let decoded: SourceUrl = serde_json::from_str(&encoded).unwrap();

        assert_eq!(decoded, url);
        assert_eq!(url.to_string(), "https://example.com:443/events?id=7");
        assert!(serde_json::from_str::<SourceUrl>(r#""file:///etc/passwd""#).is_err());
    }

    #[test]
    fn url_rejections_have_operator_facing_explanations() {
        assert_eq!(
            SourceUrl::parse("not a url").unwrap_err().to_string(),
            "expected an absolute public URL"
        );
        assert_eq!(
            SourceUrl::parse("file:///tmp/data")
                .unwrap_err()
                .to_string(),
            "URL scheme is not allowlisted"
        );
    }

    #[test]
    fn url_scheme_admission_is_ascii_case_insensitive() {
        let url = SourceUrl::parse("HTTPS://example.com/event").unwrap();

        assert_eq!(url.as_str(), "HTTPS://example.com/event");
        assert_eq!(url.display_origin(), "example.com/event");
    }

    #[test]
    fn overlong_urls_are_bounded() {
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_CHARS));
        assert_eq!(SourceUrl::parse(&long).unwrap_err(), UrlProblem::TooLong);

        let long_and_malformed =
            format!("https://example.com/a path/{}", "a".repeat(MAX_URL_CHARS));
        assert_eq!(
            SourceUrl::parse(&long_and_malformed).unwrap_err(),
            UrlProblem::TooLong
        );
    }

    #[test]
    fn display_origin_hides_query_strings() {
        let url = SourceUrl::parse("https://example.com/hackathons/x?token=abc123").unwrap();
        assert_eq!(url.display_origin(), "example.com/hackathons");
        assert!(!url.display_origin().contains("abc123"));

        let origin_only = SourceUrl::parse("https://example.com?token=abc123").unwrap();
        assert_eq!(origin_only.display_origin(), "example.com");
    }

    #[test]
    fn display_origin_appends_the_same_privacy_safe_projection() {
        let url =
            SourceUrl::parse("https://example.com/hackathons/final?id=secret#private").unwrap();
        let mut output = "source: ".to_owned();

        url.write_display_origin(&mut output).unwrap();

        assert_eq!(output, "source: example.com/hackathons");
        assert!(url.display_origin_matches("example.com/hackathons"));
        assert!(!url.display_origin_matches("example.com/final"));
        assert!(url.shares_display_origin(
            &SourceUrl::parse("https://example.com/hackathons/another").unwrap()
        ));
        assert!(!url.shares_display_origin(
            &SourceUrl::parse("https://example.com/events/another").unwrap()
        ));
        assert_eq!(
            output.strip_prefix("source: ").unwrap(),
            url.display_origin()
        );
    }

    #[test]
    fn persisted_origins_are_exact_privacy_safe_url_projections() {
        #[derive(Deserialize)]
        struct StoredOrigin {
            #[serde(deserialize_with = "deserialize_source_origin")]
            value: String,
        }

        let admitted: StoredOrigin =
            serde_json::from_value(serde_json::json!({"value": "example.com/events"})).unwrap();
        assert_eq!(admitted.value, "example.com/events");
        assert!(source_origin_is_canonical("example.com"));
        assert!(source_origin_is_canonical("example.com:443/events"));
        assert!(source_origin_is_canonical("sub.example.com/event%2Ffinal"));

        for value in [
            "https://example.com/events",
            "example.com/events/too-specific",
            "example.com/events?token=secret",
            "example.com/events#private",
            "example.com/",
            "example.com//events",
            "user@example.com/events",
            "example.com:not-a-port/events",
            "localhost/events",
        ] {
            assert!(
                serde_json::from_value::<StoredOrigin>(serde_json::json!({"value": value}))
                    .is_err(),
                "admitted {value:?}"
            );
        }
        assert!(!source_origin_is_canonical(&"x".repeat(MAX_URL_CHARS)));
    }

    #[test]
    fn calendar_dates_round_trip() {
        let date: CalendarDate = "2026-08-17".parse().unwrap();
        assert_eq!(date.to_iso(), "2026-08-17");
        assert_eq!(date.to_string(), "2026-08-17");
        assert_eq!(date.as_date(), date.at_utc_midnight().date());
        assert!(CalendarDate::parse("17/08/2026").is_err());
        assert!(CalendarDate::parse("2026-13-01").is_err());
        for value in ["202a-08-17", "2026-0x-17", "2026-08-xy"] {
            assert!(CalendarDate::parse(value).is_err(), "admitted {value:?}");
        }
    }

    #[test]
    fn calendar_dates_round_trip_through_json_with_useful_errors() {
        let date = CalendarDate::parse("2026-08-17").unwrap();
        let encoded = serde_json::to_string(&date).unwrap();

        assert_eq!(encoded, r#""2026-08-17""#);
        assert_eq!(
            serde_json::from_str::<CalendarDate>(&encoded).unwrap(),
            date
        );
        assert_eq!(
            serde_json::from_str::<CalendarDate>(r#""\u0032026-08-17""#).unwrap(),
            date
        );
        assert_eq!(
            CalendarDate::parse("2026-02-30").unwrap_err().to_string(),
            "expected a valid YYYY-MM-DD calendar date"
        );
    }

    #[test]
    fn prize_type_knows_when_hardware_must_be_named() {
        assert!(PrizeType::from_text("hardware").requires_hardware_description());
        assert!(PrizeType::from_text("Mixed").requires_hardware_description());
        assert!(!PrizeType::from_text("cash").requires_hardware_description());
        assert_eq!(PrizeType::from_text("bragging rights"), PrizeType::Other);
    }

    #[test]
    fn prize_type_normalizes_every_supported_source_spelling() {
        let cases = [
            ("hardware", PrizeType::Hardware),
            (" DEVICE ", PrizeType::Hardware),
            ("Gpu", PrizeType::Hardware),
            ("cash", PrizeType::Cash),
            ("Money", PrizeType::Cash),
            ("PRIZE_MONEY", PrizeType::Cash),
            ("credits", PrizeType::Credits),
            ("Credit", PrizeType::Credits),
            ("CLOUD_CREDITS", PrizeType::Credits),
            ("mixed", PrizeType::Mixed),
            ("Combination", PrizeType::Mixed),
            ("", PrizeType::Unknown),
            ("unknown", PrizeType::Unknown),
            ("None", PrizeType::Unknown),
            ("bragging rights", PrizeType::Other),
        ];

        for (source, expected) in cases {
            assert_eq!(PrizeType::from_text(source), expected, "source: {source:?}");
        }
    }

    #[test]
    fn location_type_normalizes_every_supported_source_spelling() {
        let cases = [
            ("remote", LocationType::Remote),
            (" ONLINE ", LocationType::Remote),
            ("Virtual", LocationType::Remote),
            ("in person", LocationType::InPerson),
            ("IN-PERSON", LocationType::InPerson),
            ("in_person", LocationType::InPerson),
            ("onsite", LocationType::InPerson),
            ("on site", LocationType::InPerson),
            ("on-site", LocationType::InPerson),
            ("offline", LocationType::InPerson),
            ("physical", LocationType::InPerson),
            ("hybrid", LocationType::Hybrid),
            ("somewhere", LocationType::Unknown),
            ("on  site", LocationType::Unknown),
        ];

        for (source, expected) in cases {
            assert_eq!(
                LocationType::from_text(source),
                expected,
                "source: {source:?}"
            );
        }
    }

    #[test]
    fn identity_ignores_cosmetic_drift_but_not_a_different_event() {
        let base = sample();
        let mut restyled = base.clone();
        restyled.title = "  into   the SCRAPE-VERSE ".to_owned();
        restyled.organizer = "We Make Devs".to_owned();
        restyled.hardware_prize = "DGX Spark".to_owned();
        assert_eq!(base.identity(), restyled.identity());

        let mut other = base.clone();
        other.event_url = SourceUrl::parse("https://example.com/other").unwrap();
        assert_ne!(base.identity(), other.identity());
    }

    #[test]
    fn identity_retains_the_established_fingerprint_protocol() {
        let mut opportunity = sample();
        opportunity.title = "  ÉCLAIR\u{2003}GPU Challenge  ".to_owned();
        opportunity.event_url = SourceUrl::parse("https://example.com/Event/Final/").unwrap();
        let normalized_title = crate::text::collapse_whitespace_ascii_lowercase(&opportunity.title);
        let url = opportunity
            .event_url
            .as_str()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let reference_payload = format!("{normalized_title}\n{url}");

        assert_eq!(
            opportunity.identity(),
            Fingerprint::sha256_namespaced("research-opportunity", reference_payload)
        );
    }

    #[test]
    fn documents_fingerprint_deterministically() {
        let document = ResearchDocument::new(
            "opportunity.v1",
            vec![sample()],
            UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
        );
        let first = document.fingerprint().unwrap();
        assert_eq!(
            first,
            Fingerprint::sha256(document.to_canonical_json().unwrap()),
            "streaming must preserve the established canonical-byte identity"
        );
        let round_tripped: ResearchDocument =
            serde_json::from_slice(&document.to_canonical_json().unwrap()).unwrap();
        assert_eq!(round_tripped.fingerprint().unwrap(), first);
    }

    #[test]
    fn persisted_documents_bound_their_versioned_record_envelope() {
        let document = ResearchDocument::new(
            "opportunity-hardware-grade",
            vec![sample()],
            UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
        );
        let baseline = serde_json::to_value(document).unwrap();

        let mut empty = baseline.clone();
        empty["records"] = serde_json::json!([]);
        assert!(serde_json::from_value::<ResearchDocument>(empty).is_err());

        let mut future_schema = baseline.clone();
        future_schema["schema_version"] = serde_json::json!("sourcemender.research-opportunity.v2");
        assert!(serde_json::from_value::<ResearchDocument>(future_schema).is_err());

        let mut long_title = baseline.clone();
        long_title["records"][0]["title"] = serde_json::json!("x".repeat(MAX_TITLE_CHARS + 1));
        assert!(serde_json::from_value::<ResearchDocument>(long_title).is_err());

        let mut noncanonical_organizer = baseline.clone();
        noncanonical_organizer["records"][0]["organizer"] = serde_json::json!("We\nMake Devs");
        assert!(serde_json::from_value::<ResearchDocument>(noncanonical_organizer).is_err());

        let mut blank_title = baseline.clone();
        blank_title["records"][0]["title"] = serde_json::json!("");
        assert!(serde_json::from_value::<ResearchDocument>(blank_title).is_err());

        let mut invalid_team = baseline.clone();
        invalid_team["records"][0]["team_maximum"] = serde_json::json!(MAX_TEAM_SIZE + 1);
        assert!(serde_json::from_value::<ResearchDocument>(invalid_team).is_err());

        let mut inverted_team = baseline.clone();
        inverted_team["records"][0]["team_minimum"] = serde_json::json!(5);
        inverted_team["records"][0]["team_maximum"] = serde_json::json!(4);
        assert!(serde_json::from_value::<ResearchDocument>(inverted_team).is_err());

        let mut invalid_prize = baseline.clone();
        invalid_prize["records"][0]["estimated_prize_value_usd"] =
            serde_json::json!(MAX_PRIZE_VALUE_USD + 1);
        assert!(serde_json::from_value::<ResearchDocument>(invalid_prize).is_err());

        let mut unnamed_hardware = baseline.clone();
        unnamed_hardware["records"][0]["hardware_prize"] = serde_json::json!("");
        assert!(serde_json::from_value::<ResearchDocument>(unnamed_hardware).is_err());

        let mut impossible_dates = baseline.clone();
        impossible_dates["records"][0]["announcement_date"] = serde_json::json!("2026-08-24");
        assert!(serde_json::from_value::<ResearchDocument>(impossible_dates).is_err());

        let mut unknown_evidence_field = baseline.clone();
        unknown_evidence_field["records"][0]["source_evidence"][0]["field"] =
            serde_json::json!("future_field");
        assert!(serde_json::from_value::<ResearchDocument>(unknown_evidence_field).is_err());

        let mut long_excerpt = baseline.clone();
        long_excerpt["records"][0]["source_evidence"][0]["source_excerpt"] =
            serde_json::json!("x".repeat(MAX_EXCERPT_CHARS + 1));
        assert!(serde_json::from_value::<ResearchDocument>(long_excerpt).is_err());

        let mut excess_evidence = baseline.clone();
        let evidence = excess_evidence["records"][0]["source_evidence"][0].clone();
        excess_evidence["records"][0]["source_evidence"] = serde_json::Value::Array(
            (0..=MAX_EVIDENCE_ENTRIES)
                .map(|_| evidence.clone())
                .collect(),
        );
        assert!(serde_json::from_value::<ResearchDocument>(excess_evidence).is_err());

        let record = baseline["records"][0].clone();
        let mut duplicate = baseline.clone();
        duplicate["records"] = serde_json::json!([record.clone(), record.clone()]);
        assert!(serde_json::from_value::<ResearchDocument>(duplicate).is_err());

        let unique_record = |index: usize| {
            let mut unique = record.clone();
            unique["title"] = serde_json::json!(format!("Opportunity {index}"));
            unique["event_url"] = serde_json::json!(format!("https://example.com/events/{index}"));
            unique
        };
        let mut at_limit = baseline.clone();
        at_limit["records"] = serde_json::Value::Array(
            (0..crate::contract::MAX_CONTRACT_RECORDS)
                .map(&unique_record)
                .collect(),
        );
        assert!(serde_json::from_value::<ResearchDocument>(at_limit).is_ok());

        let mut excess = baseline;
        excess["records"] = serde_json::Value::Array(
            (0..=crate::contract::MAX_CONTRACT_RECORDS)
                .map(unique_record)
                .collect(),
        );
        assert!(serde_json::from_value::<ResearchDocument>(excess).is_err());
    }

    #[test]
    fn timestamps_accept_both_utc_spellings() {
        assert!(parse_timestamp("2026-08-23T23:59:59Z").is_some());
        assert!(parse_timestamp("2026-08-23T23:59:59+00:00").is_some());
        assert!(parse_timestamp("not-a-time").is_none());
    }

    pub(super) fn sample() -> ResearchOpportunity {
        ResearchOpportunity {
            title: "Into the Scrape-Verse".to_owned(),
            organizer: "WeMakeDevs".to_owned(),
            event_url: SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse")
                .unwrap(),
            source_url: SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse")
                .unwrap(),
            announcement_date: CalendarDate::parse("2026-08-01").ok(),
            submission_deadline: parse_timestamp("2026-08-23T23:59:59Z"),
            location_type: LocationType::Remote,
            location_name: String::new(),
            solo_allowed: Some(true),
            team_minimum: Some(1),
            team_maximum: Some(4),
            prize_type: PrizeType::Hardware,
            hardware_prize: "NVIDIA DGX Spark".to_owned(),
            estimated_prize_value_usd: Some(5_000),
            requirements_summary: "Build a self-healing web-data application.".to_owned(),
            eligibility_summary: "Open to developers worldwide.".to_owned(),
            source_evidence: vec![SourceEvidence {
                field: "hardware_prize".to_owned(),
                source_url: SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse")
                    .unwrap(),
                source_excerpt: "NVIDIA DGX Spark".to_owned(),
            }],
            extracted_at: UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
        }
    }
}
