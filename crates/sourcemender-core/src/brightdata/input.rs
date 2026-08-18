//! Validated values that are safe to place in Bright Data argument vectors.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use super::{MAX_DESCRIPTION_CHARS, MAX_HEAL_PROMPT_CHARS};
use crate::text::{collapse_whitespace, is_canonical_single_line};

const COLLECTOR_ID_PREFIX: &str = "c_";
const MIN_COLLECTOR_ID_SUFFIX_BYTES: usize = 4;
const MAX_COLLECTOR_ID_SUFFIX_BYTES: usize = 64;
const MAX_SCRAPER_NAME_BYTES: usize = 64;

/// Why an operation could not be constructed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AdapterError {
    /// Collector identifier did not satisfy the closed argv-safe shape.
    #[error("collector id {value:?} is not a Bright Data collector id (expected `c_` followed by 4-64 alphanumeric characters)")]
    InvalidCollectorId {
        /// Refused identifier text.
        value: String,
    },
    /// A required prompt or description contained only whitespace.
    #[error("{field} must not be blank")]
    Blank {
        /// Human-readable input field name.
        field: &'static str,
    },
    /// A bounded input exceeded Bright Data's documented character limit.
    #[error("{field} is {actual} characters; the Bright Data limit is {max}")]
    TooLong {
        /// Human-readable input field name.
        field: &'static str,
        /// Maximum admitted character count.
        max: usize,
        /// Character count supplied by the caller.
        actual: usize,
    },
    /// A free-text argument retained a non-whitespace control character after
    /// whitespace normalization.
    #[error("{field} must not contain non-whitespace control characters")]
    ControlCharacters {
        /// Human-readable input field name.
        field: &'static str,
    },
    /// A positional free-text argument could be interpreted as another flag.
    #[error("{field} must not begin with a dash")]
    OptionShaped {
        /// Human-readable input field name.
        field: &'static str,
    },
    /// Scraper name was blank, option-shaped, too long, or used unsafe syntax.
    #[error("scraper name {value:?} must be 1-64 characters of letters, digits, dot, dash, or underscore")]
    InvalidScraperName {
        /// Refused scraper name.
        value: String,
    },
    /// A stored validation verdict was not safe to turn into a repair request.
    #[error("repair diagnosis is not trustworthy: {reason}")]
    InvalidRepairDiagnosis {
        /// Stable explanation of the violated evidence invariant.
        reason: &'static str,
    },
}

/// A validated Bright Data collector id.
///
/// Validation is a boundary control, not politeness: the id lands in argv, so
/// anything that is not `c_`+alphanumeric is refused before it can become an
/// extra flag.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CollectorId(String);

impl CollectorId {
    /// Admit a `c_`-prefixed, alphanumeric Bright Data collector identifier.
    /// Surrounding whitespace is ignored.
    ///
    /// # Errors
    ///
    /// Returns [`AdapterError::InvalidCollectorId`] unless `value` contains
    /// `c_` followed by 4–64 ASCII alphanumeric characters.
    pub fn parse(value: &str) -> Result<Self, AdapterError> {
        Self::from_owned(value.trim().to_owned())
    }

    fn from_owned(value: String) -> Result<Self, AdapterError> {
        let trimmed = value.trim();
        let valid = collector_id_is_valid(trimmed);
        let already_canonical = trimmed.len() == value.len();
        match (valid, already_canonical) {
            (true, true) => Ok(Self(value)),
            (false, true) => Err(AdapterError::InvalidCollectorId { value }),
            (true, false) => Ok(Self(trimmed.to_owned())),
            (false, false) => Err(AdapterError::InvalidCollectorId {
                value: trimmed.to_owned(),
            }),
        }
    }

    /// Borrow the validated identifier spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for CollectorId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for CollectorId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for CollectorId {
    type Err = AdapterError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl<'de> Deserialize<'de> for CollectorId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = String::deserialize(deserializer)?;
        Self::from_owned(value).map_err(D::Error::custom)
    }
}

fn collector_id_is_valid(value: &str) -> bool {
    value
        .strip_prefix(COLLECTOR_ID_PREFIX)
        .is_some_and(|suffix| {
            (MIN_COLLECTOR_ID_SUFFIX_BYTES..=MAX_COLLECTOR_ID_SUFFIX_BYTES).contains(&suffix.len())
                && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

/// Bounded free text handed to Bright Data's AI (a description or heal prompt).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct BoundedPrompt(String);

impl BoundedPrompt {
    /// Normalize and admit free text against a named character ceiling.
    ///
    /// # Errors
    ///
    /// Returns [`AdapterError`] when the normalized value is blank, too long,
    /// contains non-whitespace control characters, or begins with an
    /// option-shaped dash. A caller-supplied `max` above Bright Data's largest
    /// supported prompt field is tightened to [`MAX_HEAL_PROMPT_CHARS`]; the
    /// generic constructor cannot widen the adapter's absolute boundary.
    pub fn new(value: &str, field: &'static str, max: usize) -> Result<Self, AdapterError> {
        let max = max.min(MAX_HEAL_PROMPT_CHARS);
        let mut words = value.split_whitespace();
        let Some(first_word) = words.next() else {
            return Err(AdapterError::Blank { field });
        };

        // Measure the normalized form and reject retained controls in one
        // allocation-free pass. Separating these checks would scan every long
        // rejected prompt twice before discovering it cannot enter argv.
        let mut actual = 0_usize;
        for (word_index, word) in std::iter::once(first_word).chain(words).enumerate() {
            if word_index != 0 {
                actual = actual.saturating_add(1);
            }
            for character in word.chars() {
                if character.is_control() {
                    return Err(AdapterError::ControlCharacters { field });
                }
                actual = actual.saturating_add(1);
            }
        }

        // Same rule as `ScraperName`: a leading dash makes the value
        // indistinguishable from an option once it reaches argv. Bright Data
        // takes these as bare positionals, so the guard belongs here rather than
        // relying on the remote parser.
        if first_word.starts_with('-') {
            return Err(AdapterError::OptionShaped { field });
        }
        if actual > max {
            return Err(AdapterError::TooLong { field, max, actual });
        }
        Ok(Self(collapse_whitespace(value)))
    }

    /// Admit a collector description at Bright Data's 500-character limit.
    ///
    /// # Errors
    ///
    /// Returns the same input errors as [`Self::new`] when `value` is unsafe or
    /// exceeds the description limit.
    pub fn description(value: &str) -> Result<Self, AdapterError> {
        Self::new(value, "scraper description", MAX_DESCRIPTION_CHARS)
    }

    /// Admit a repair prompt at Bright Data's 1,000-character limit.
    ///
    /// # Errors
    ///
    /// Returns the same input errors as [`Self::new`] when `value` is unsafe or
    /// exceeds the heal-prompt limit.
    pub fn heal_prompt(value: &str) -> Result<Self, AdapterError> {
        Self::new(value, "heal prompt", MAX_HEAL_PROMPT_CHARS)
    }

    /// Admit an owned repair prompt, retaining its buffer when already canonical.
    pub(crate) fn heal_prompt_from_string(value: String) -> Result<Self, AdapterError> {
        if is_canonical_single_line(&value, MAX_HEAL_PROMPT_CHARS) && !value.starts_with('-') {
            Ok(Self(value))
        } else {
            Self::heal_prompt(&value)
        }
    }

    /// Borrow the normalized prompt text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Transfer admitted text into a durable artifact without copying it.
    pub(crate) fn into_string(self) -> String {
        self.0
    }
}

impl<'de> Deserialize<'de> for BoundedPrompt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        // Read back at the heal-prompt bound: persisted evidence is re-parsed
        // by `signal verify`, and a prompt longer than Bright Data accepts
        // could never have produced the receipt being checked.
        let value = String::deserialize(deserializer)?;
        if is_canonical_single_line(&value, MAX_HEAL_PROMPT_CHARS) && !value.starts_with('-') {
            Ok(Self(value))
        } else {
            Self::new(&value, "heal prompt", MAX_HEAL_PROMPT_CHARS).map_err(D::Error::custom)
        }
    }
}

/// A validated `--name` for a created scraper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ScraperName(String);

impl ScraperName {
    /// Admit an argv-safe scraper name of at most 64 characters.
    /// Surrounding whitespace is ignored.
    ///
    /// # Errors
    ///
    /// Returns [`AdapterError::InvalidScraperName`] when `value` is blank,
    /// option-shaped, overlong, or contains characters outside the closed
    /// name alphabet.
    pub fn parse(value: &str) -> Result<Self, AdapterError> {
        let trimmed = value.trim();
        // A leading dash would make the name indistinguishable from a flag once
        // it reaches argv, so names must start with an alphanumeric character.
        let starts_safely = trimmed
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric);
        if !starts_safely
            || trimmed.len() > MAX_SCRAPER_NAME_BYTES
            || !trimmed
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        {
            return Err(AdapterError::InvalidScraperName {
                value: trimmed.to_owned(),
            });
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Borrow the validated scraper name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for ScraperName {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ScraperName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ScraperName {
    type Err = AdapterError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}
