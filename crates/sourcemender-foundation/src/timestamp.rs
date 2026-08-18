use std::{fmt, str::FromStr};

use serde::{de::Visitor, Deserialize, Deserializer, Serialize, Serializer};
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

use crate::FoundationError;

/// A parsed UTC RFC 3339 timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcTimestamp(OffsetDateTime);

impl UtcTimestamp {
    /// Parse an RFC 3339 timestamp whose offset is exactly UTC.
    ///
    /// # Errors
    ///
    /// Returns [`FoundationError::InvalidTimestamp`] if `value` is not RFC
    /// 3339 or identifies a non-UTC offset.
    pub fn parse(value: &str) -> Result<Self, FoundationError> {
        let parsed = OffsetDateTime::parse(value, &Rfc3339).map_err(|_| {
            FoundationError::InvalidTimestamp {
                value: value.to_owned(),
            }
        })?;
        if parsed.offset() != UtcOffset::UTC {
            return Err(FoundationError::InvalidTimestamp {
                value: value.to_owned(),
            });
        }
        Ok(Self(parsed))
    }

    /// Read the current UTC time, normally truncated to whole seconds.
    #[must_use]
    pub fn now() -> Self {
        let now = OffsetDateTime::now_utc();
        Self(now.replace_nanosecond(0).unwrap_or(now))
    }

    /// Expose the validated timestamp to callers using the `time` crate.
    #[must_use]
    pub const fn as_datetime(self) -> OffsetDateTime {
        self.0
    }

    /// Format the timestamp in canonical RFC 3339 UTC form.
    #[must_use]
    pub fn to_rfc3339(self) -> String {
        self.to_string()
    }

    /// Write the canonical representation into the caller's formatter.
    fn fmt_rfc3339(self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.0.year(),
            u8::from(self.0.month()),
            self.0.day(),
            self.0.hour(),
            self.0.minute(),
            self.0.second(),
        )?;
        let mut fraction = self.0.nanosecond();
        if fraction != 0 {
            let mut width = 9_usize;
            loop {
                let shortened = fraction / 10;
                if shortened * 10 != fraction {
                    break;
                }
                fraction = shortened;
                width -= 1;
            }
            write!(formatter, ".{fraction:0width$}")?;
        }
        formatter.write_str("Z")
    }

    /// Format UTC with the explicit `+00:00` offset accepted by RFC 3339.
    ///
    /// This is the same instant as the canonical `Z` form, for consumers that
    /// require a numeric offset.
    #[must_use]
    pub fn to_rfc3339_with_numeric_offset(self) -> String {
        let mut canonical = self.to_rfc3339();
        if canonical.ends_with('Z') {
            canonical.pop();
            canonical.push_str("+00:00");
        }
        canonical
    }
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fmt_rfc3339(formatter)
    }
}

impl FromStr for UtcTimestamp {
    type Err = FoundationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<OffsetDateTime> for UtcTimestamp {
    type Error = FoundationError;

    fn try_from(value: OffsetDateTime) -> Result<Self, Self::Error> {
        if value.offset() != UtcOffset::UTC {
            return Err(FoundationError::InvalidTimestamp {
                value: value.to_string(),
            });
        }
        Ok(Self(value))
    }
}

impl Serialize for UtcTimestamp {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for UtcTimestamp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_str(UtcTimestampVisitor)
    }
}

/// Parse a timestamp from borrowed canonical JSON when the decoder permits it.
struct UtcTimestampVisitor;

impl Visitor<'_> for UtcTimestampVisitor {
    type Value = UtcTimestamp;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        UtcTimestamp::parse(value).map_err(E::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_numeric_and_zulu_utc_forms() {
        let numeric = UtcTimestamp::parse("2026-07-25T12:30:00+00:00").unwrap();
        let zulu = UtcTimestamp::parse("2026-07-25T12:30:00Z").unwrap();
        assert_eq!(numeric, zulu);
    }

    #[test]
    fn rejects_non_utc_offsets() {
        assert!(UtcTimestamp::parse("2026-07-25T08:30:00-04:00").is_err());
    }

    #[test]
    fn typed_conversion_requires_utc_and_preserves_the_instant() {
        let local = OffsetDateTime::parse("2026-07-25T08:30:00.125-04:00", &Rfc3339).unwrap();
        assert!(UtcTimestamp::try_from(local).is_err());

        let utc = UtcTimestamp::try_from(local.to_offset(UtcOffset::UTC)).unwrap();
        assert_eq!(utc.to_rfc3339(), "2026-07-25T12:30:00.125Z");
    }

    #[test]
    fn rejects_malformed_timestamps() {
        for value in ["", "2026-08-17", "not-a-time", "2026-13-40T99:00:00Z"] {
            assert!(UtcTimestamp::parse(value).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn emits_numeric_utc_offset_spelling() {
        let timestamp = UtcTimestamp::parse("2026-07-25T12:30:00Z").unwrap();
        assert_eq!(
            timestamp.to_rfc3339_with_numeric_offset(),
            "2026-07-25T12:30:00+00:00"
        );
    }

    #[test]
    fn total_formatter_matches_the_rfc3339_formatter() {
        for value in [
            "2026-07-25T12:30:00Z",
            "2026-07-25T12:30:00.1Z",
            "2026-07-25T12:30:00.123456789Z",
            "1999-12-31T23:59:59.001Z",
        ] {
            let timestamp = UtcTimestamp::parse(value).unwrap();
            assert_eq!(
                timestamp.to_rfc3339(),
                timestamp.as_datetime().format(&Rfc3339).unwrap()
            );
        }
    }

    #[test]
    fn timestamps_round_trip_through_text_and_json() {
        let timestamp: UtcTimestamp = "2026-08-17T12:30:00.125Z".parse().unwrap();
        let encoded = serde_json::to_string(&timestamp).unwrap();
        let decoded: UtcTimestamp = serde_json::from_str(&encoded).unwrap();
        let escaped: UtcTimestamp =
            serde_json::from_str(r#""\u0032026-08-17T12:30:00.125Z""#).unwrap();

        assert_eq!(timestamp.to_string(), "2026-08-17T12:30:00.125Z");
        assert_eq!(encoded, r#""2026-08-17T12:30:00.125Z""#);
        assert_eq!(decoded, timestamp);
        assert_eq!(escaped, timestamp);
        assert!(serde_json::from_str::<UtcTimestamp>(r#""2026-08-17""#).is_err());
    }

    #[test]
    fn now_is_canonical_utc_without_subseconds() {
        let now = UtcTimestamp::now();
        let text = now.to_rfc3339();

        assert!(text.ends_with('Z'));
        assert!(!text.contains('.'));
        assert_eq!(UtcTimestamp::parse(&text).unwrap(), now);
    }
}
