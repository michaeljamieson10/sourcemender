//! Strict calendar and timestamp parsing for normalized opportunities.

use std::{fmt, str::FromStr};

use serde::{de::Visitor, Deserialize, Serialize};
use sourcemender_foundation::UtcTimestamp;
use time::{format_description::well_known::Rfc3339, Date, Month, OffsetDateTime};

/// A date field was not a strict `YYYY-MM-DD` calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateParseError;

impl fmt::Display for DateParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("expected a valid YYYY-MM-DD calendar date")
    }
}

impl std::error::Error for DateParseError {}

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
    ///
    /// # Errors
    ///
    /// Returns [`DateParseError`] when the spelling or calendar date is not
    /// valid—for example, `2026-8-1` or `2026-02-30`.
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
        self.to_string()
    }

    /// Midnight UTC on this date, for ordering against RFC 3339 deadlines.
    #[must_use]
    pub fn at_utc_midnight(self) -> OffsetDateTime {
        self.0.midnight().assume_utc()
    }
}

impl fmt::Display for CalendarDate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:04}-{:02}-{:02}",
            self.0.year(),
            u8::from(self.0.month()),
            self.0.day()
        )
    }
}

impl FromStr for CalendarDate {
    type Err = DateParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for CalendarDate {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CalendarDate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_str(CalendarDateVisitor)
    }
}

/// Parse a date from borrowed canonical JSON when the decoder permits it.
struct CalendarDateVisitor;

impl Visitor<'_> for CalendarDateVisitor {
    type Value = CalendarDate;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        CalendarDate::parse(value).map_err(|DateParseError| E::custom("expected YYYY-MM-DD"))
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
    // offset still names one real instant, so convert it to the typed UTC value
    // rather than rejecting a timestamp that is not ambiguous — persisted
    // output stays canonical either way.
    let parsed = OffsetDateTime::parse(trimmed, &Rfc3339).ok()?;
    let utc = parsed.to_offset(time::UtcOffset::UTC);
    UtcTimestamp::try_from(utc).ok()
}
