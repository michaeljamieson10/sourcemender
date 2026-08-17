use std::{fmt, str::FromStr};

use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

use crate::FoundationError;

/// A parsed UTC RFC 3339 timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcTimestamp(OffsetDateTime);

impl UtcTimestamp {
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

    pub fn now() -> Self {
        let now = OffsetDateTime::now_utc();
        Self(
            now.replace_nanosecond(0)
                .expect("zero nanoseconds are valid"),
        )
    }

    pub const fn as_datetime(self) -> OffsetDateTime {
        self.0
    }

    pub fn to_rfc3339(self) -> String {
        self.0
            .format(&Rfc3339)
            .expect("an OffsetDateTime always formats as RFC 3339")
    }

    /// Emit the UTC offset spelling used by the existing Python-v1 learning
    /// records. Parsing treats `Z` and `+00:00` as the same instant, while
    /// canonical learning output retains this compatibility spelling.
    pub fn to_python_v1(self) -> String {
        self.to_rfc3339()
            .strip_suffix('Z')
            .map_or_else(|| self.to_rfc3339(), |value| format!("{value}+00:00"))
    }
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_rfc3339())
    }
}

impl FromStr for UtcTimestamp {
    type Err = FoundationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for UtcTimestamp {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_rfc3339())
    }
}

impl<'de> Deserialize<'de> for UtcTimestamp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_python_and_zulu_utc_forms() {
        let python = UtcTimestamp::parse("2026-07-25T12:30:00+00:00").unwrap();
        let zulu = UtcTimestamp::parse("2026-07-25T12:30:00Z").unwrap();
        assert_eq!(python, zulu);
    }

    #[test]
    fn rejects_non_utc_offsets() {
        assert!(UtcTimestamp::parse("2026-07-25T08:30:00-04:00").is_err());
    }

    #[test]
    fn emits_python_v1_utc_offset_spelling() {
        let timestamp = UtcTimestamp::parse("2026-07-25T12:30:00Z").unwrap();
        assert_eq!(timestamp.to_python_v1(), "2026-07-25T12:30:00+00:00");
    }
}
