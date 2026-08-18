//! The versioned structured contract SourceMender extracts and proves.
//!
//! This is SourceMender's schema, not Bright Data's. A Scraper Studio collector
//! returns whatever fields its description asked for; SourceMender normalizes that
//! into this bounded, hashable, source-grounded shape and stamps the schema
//! version itself. That separation is what lets the extraction contract change
//! (triggering a heal) without the downstream shape ever moving.

#![deny(missing_docs)]

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};
use time::{format_description::well_known::Rfc3339, Date, Month, OffsetDateTime};

/// The only document schema this build can read or write.
pub const SCHEMA_VERSION: &str = "sourcemender.research-opportunity.v1";

/// URL schemes an extracted record may reference.
///
/// `file:`, `data:`, and `javascript:` are the interesting exclusions: a
/// collector that starts emitting them is either misconfigured or being fed
/// hostile markup, and either way the record must not reach a renderer.
pub const ALLOWED_URL_SCHEMES: [&str; 2] = ["https", "http"];

/// Maximum Unicode scalar values accepted in an opportunity title.
pub const MAX_TITLE_CHARS: usize = 200;
/// Maximum Unicode scalar values accepted in an organizer name.
pub const MAX_ORGANIZER_CHARS: usize = 120;
/// Maximum Unicode scalar values accepted in a location name.
pub const MAX_LOCATION_CHARS: usize = 120;
/// Maximum Unicode scalar values accepted in a hardware-prize description.
pub const MAX_HARDWARE_PRIZE_CHARS: usize = 200;
/// Maximum Unicode scalar values accepted in either prose summary.
pub const MAX_SUMMARY_CHARS: usize = 1_000;
/// Maximum Unicode scalar values accepted in a source or event URL.
pub const MAX_URL_CHARS: usize = 2_048;
/// Maximum Unicode scalar values accepted in a source-evidence excerpt.
pub const MAX_EXCERPT_CHARS: usize = 500;
/// Maximum field-level citations retained for one opportunity.
pub const MAX_EVIDENCE_ENTRIES: usize = 32;
/// A prize larger than this is a parsing error, not a prize.
pub const MAX_PRIZE_VALUE_USD: u64 = 10_000_000;
/// Above this a "team" is a conference.
pub const MAX_TEAM_SIZE: u32 = 1_000;

/// Why a candidate URL was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlProblem {
    /// Not an absolute `scheme://host` URL, or the host is unusable.
    Malformed,
    /// Well formed but the scheme is outside [`ALLOWED_URL_SCHEMES`].
    SchemeDisallowed,
    /// Longer than the 2,048-character safety limit.
    TooLong,
}

/// An absolute public URL with an allowlisted scheme and no embedded userinfo.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct SourceUrl(String);

impl SourceUrl {
    /// Validate a candidate URL.
    ///
    /// Deliberately hand-rolled and strict rather than permissive: this runs on
    /// data from a remote worker, and the checks it makes (scheme allowlist,
    /// no userinfo, host must look like a host) are exactly the ones a
    /// general-purpose parser would happily accept.
    pub fn parse(value: &str) -> Result<Self, UrlProblem> {
        let trimmed = value.trim();
        if trimmed.chars().count() > MAX_URL_CHARS {
            return Err(UrlProblem::TooLong);
        }
        let Some((scheme, rest)) = trimmed.split_once("://") else {
            return Err(UrlProblem::Malformed);
        };
        if scheme.is_empty()
            || !scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        {
            return Err(UrlProblem::Malformed);
        }
        let scheme_lower = scheme.to_ascii_lowercase();
        if !ALLOWED_URL_SCHEMES.contains(&scheme_lower.as_str()) {
            return Err(UrlProblem::SchemeDisallowed);
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.is_empty() {
            return Err(UrlProblem::Malformed);
        }
        // `https://user:token@host/` is a credential smuggled into a URL. It is
        // never legitimate in extracted public-web data and must never be
        // persisted into a receipt.
        if authority.contains('@') {
            return Err(UrlProblem::Malformed);
        }
        let host = authority.split(':').next().unwrap_or_default();
        if host.is_empty()
            || !host.contains('.')
            || host.starts_with('.')
            || host.ends_with('.')
            || host
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '\\' | '"' | '\'' | '<' | '>'))
        {
            return Err(UrlProblem::Malformed);
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Borrow the validated URL spelling exactly as supplied.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A privacy-safe stand-in for receipts.
    ///
    /// Receipts record *which* source a run used without pinning the exact
    /// query string, which can carry tracking or session material.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::sha256(self.0.as_bytes())
    }

    /// `host/first-path-segment` — enough to recognise a source on screen,
    /// not enough to leak a query string.
    #[must_use]
    pub fn display_origin(&self) -> String {
        let rest = self.0.split_once("://").map_or("", |(_, rest)| rest);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let path = rest
            .get(authority.len()..)
            .unwrap_or_default()
            .split(['?', '#'])
            .next()
            .unwrap_or_default();
        let first_segment = path.split('/').find(|segment| !segment.is_empty());
        first_segment.map_or_else(
            || authority.to_owned(),
            |segment| format!("{authority}/{segment}"),
        )
    }
}

impl<'de> Deserialize<'de> for SourceUrl {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(|problem| D::Error::custom(format!("invalid url: {problem:?}")))
    }
}

/// A date field was not a strict `YYYY-MM-DD` calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateParseError;

/// A `YYYY-MM-DD` calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarDate(Date);

impl CalendarDate {
    /// Parse a strict `YYYY-MM-DD` date.
    ///
    /// Hand-rolled rather than using a format description so the crate does not
    /// need the `time` crate's `macros` feature, which the workspace does not
    /// enable. Strictness is deliberate: `17/08/2026` and `2026-8-1` are
    /// rejected, because a collector that starts emitting a different date
    /// format has drifted and we want to hear about it.
    pub fn parse(value: &str) -> Result<Self, DateParseError> {
        let trimmed = value.trim();
        let bytes = trimmed.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return Err(DateParseError);
        }
        if !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
        {
            return Err(DateParseError);
        }
        let year: i32 = trimmed[0..4].parse().map_err(|_| DateParseError)?;
        let month: u8 = trimmed[5..7].parse().map_err(|_| DateParseError)?;
        let day: u8 = trimmed[8..10].parse().map_err(|_| DateParseError)?;
        let month = Month::try_from(month).map_err(|_| DateParseError)?;
        Date::from_calendar_date(year, month, day)
            .map(Self)
            .map_err(|_| DateParseError)
    }

    /// Return the underlying calendar date for comparisons and arithmetic.
    #[must_use]
    pub const fn as_date(self) -> Date {
        self.0
    }

    /// Format the date in its canonical `YYYY-MM-DD` representation.
    #[must_use]
    pub fn to_iso(self) -> String {
        format!(
            "{:04}-{:02}-{:02}",
            self.0.year(),
            u8::from(self.0.month()),
            self.0.day()
        )
    }

    /// Midnight UTC on this date, for ordering against RFC 3339 deadlines.
    #[must_use]
    pub fn at_utc_midnight(self) -> OffsetDateTime {
        self.0.midnight().assume_utc()
    }
}

impl Serialize for CalendarDate {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_iso())
    }
}

impl<'de> Deserialize<'de> for CalendarDate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(|DateParseError| D::Error::custom("expected YYYY-MM-DD"))
    }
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

impl LocationType {
    /// Normalize common source spellings into the stable location vocabulary.
    #[must_use]
    pub fn from_text(value: &str) -> Self {
        let normalized = value.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        match normalized.as_str() {
            "remote" | "online" | "virtual" => Self::Remote,
            "in_person" | "onsite" | "on_site" | "offline" | "physical" => Self::InPerson,
            "hybrid" => Self::Hybrid,
            _ => Self::Unknown,
        }
    }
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
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "hardware" | "device" | "gpu" => Self::Hardware,
            "cash" | "money" | "prize_money" => Self::Cash,
            "credits" | "credit" | "cloud_credits" => Self::Credits,
            "mixed" | "combination" => Self::Mixed,
            "" | "unknown" | "none" => Self::Unknown,
            _ => Self::Other,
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
pub struct SourceEvidence {
    /// Canonical opportunity field supported by this citation.
    pub field: String,
    /// Public page from which the supporting text was extracted.
    pub source_url: SourceUrl,
    /// Bounded verbatim context supporting the normalized value.
    pub source_excerpt: String,
}

/// One validated, source-grounded opportunity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchOpportunity {
    /// Human-readable opportunity name.
    pub title: String,
    /// Organization running the opportunity.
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
    pub location_name: String,
    /// Whether a one-person team is explicitly allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solo_allowed: Option<bool>,
    /// Smallest permitted team, when the rules specify one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_minimum: Option<u32>,
    /// Largest permitted team, when the rules specify one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_maximum: Option<u32>,
    /// Normalized primary form of the prize.
    pub prize_type: PrizeType,
    /// Physical award named by the source; empty when none is established.
    pub hardware_prize: String,
    /// Conservative US-dollar prize estimate, when one can be established.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_prize_value_usd: Option<u64>,
    /// Bounded summary of the submission requirements.
    pub requirements_summary: String,
    /// Bounded summary of who may participate.
    pub eligibility_summary: String,
    /// Field-level citations grounding normalized values in source text.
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
        let normalized_title = self
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        let url = self
            .event_url
            .as_str()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        Fingerprint::sha256_namespaced("research-opportunity", format!("{normalized_title}\n{url}"))
    }
}

/// The persisted, versioned envelope. This is what downstream stages read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    #[must_use]
    /// `collected_at` is injected, never read from the ambient clock — this
    /// crate is pure by contract, and a constructor that quietly reads the time
    /// would be the single exception.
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
    pub fn to_canonical_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Content identity of the byte-stable canonical document.
    pub fn fingerprint(&self) -> Result<Fingerprint, serde_json::Error> {
        Ok(Fingerprint::sha256(self.to_canonical_json()?))
    }
}

/// Parse an RFC 3339 UTC timestamp the way `sourcemender-core` expects.
pub(crate) fn parse_timestamp(value: &str) -> Option<UtcTimestamp> {
    let trimmed = value.trim();
    if let Ok(parsed) = UtcTimestamp::parse(trimmed) {
        return Some(parsed);
    }
    // `UtcTimestamp::parse` accepts only a UTC spelling, but a collector may
    // legitimately report a local offset such as `-04:00`. RFC 3339 with any
    // offset still names one real instant, so convert it to UTC and re-parse
    // through the core type rather than rejecting a timestamp that is not
    // ambiguous — persisted output stays canonical either way.
    let parsed = OffsetDateTime::parse(trimmed, &Rfc3339).ok()?;
    let utc = parsed.to_offset(time::UtcOffset::UTC);
    UtcTimestamp::parse(&utc.format(&Rfc3339).ok()?).ok()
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
    }

    #[test]
    fn urls_carrying_credentials_are_rejected_outright() {
        assert_eq!(
            SourceUrl::parse("https://user:sk-secret@example.com/data").unwrap_err(),
            UrlProblem::Malformed
        );
    }

    #[test]
    fn overlong_urls_are_bounded() {
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_CHARS));
        assert_eq!(SourceUrl::parse(&long).unwrap_err(), UrlProblem::TooLong);
    }

    #[test]
    fn display_origin_hides_query_strings() {
        let url = SourceUrl::parse("https://example.com/hackathons/x?token=abc123").unwrap();
        assert_eq!(url.display_origin(), "example.com/hackathons");
        assert!(!url.display_origin().contains("abc123"));
    }

    #[test]
    fn calendar_dates_round_trip() {
        let date = CalendarDate::parse("2026-08-17").unwrap();
        assert_eq!(date.to_iso(), "2026-08-17");
        assert!(CalendarDate::parse("17/08/2026").is_err());
        assert!(CalendarDate::parse("2026-13-01").is_err());
    }

    #[test]
    fn prize_type_knows_when_hardware_must_be_named() {
        assert!(PrizeType::from_text("hardware").requires_hardware_description());
        assert!(PrizeType::from_text("Mixed").requires_hardware_description());
        assert!(!PrizeType::from_text("cash").requires_hardware_description());
        assert_eq!(PrizeType::from_text("bragging rights"), PrizeType::Other);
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
    fn documents_fingerprint_deterministically() {
        let document = ResearchDocument::new(
            "opportunity.v1",
            vec![sample()],
            UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap(),
        );
        let first = document.fingerprint().unwrap();
        let round_tripped: ResearchDocument =
            serde_json::from_slice(&document.to_canonical_json().unwrap()).unwrap();
        assert_eq!(round_tripped.fingerprint().unwrap(), first);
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
