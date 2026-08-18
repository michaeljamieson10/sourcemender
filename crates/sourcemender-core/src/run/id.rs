//! Validated path-safe identity for one run directory.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use super::RunError;

/// A validated run identifier, safe to use as a directory name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct RunId(String);

impl RunId {
    /// Admit a lowercase, path-safe run identifier.
    /// Surrounding whitespace is ignored.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::InvalidRunId`] unless `value` is 8–64 ASCII
    /// lowercase letters, digits, or dashes and starts with a letter or digit.
    pub fn parse(value: &str) -> Result<Self, RunError> {
        Self::from_owned(value.trim().to_owned())
    }

    fn from_owned(value: String) -> Result<Self, RunError> {
        let trimmed = value.trim();
        let valid = run_id_is_valid(trimmed);
        let already_canonical = trimmed.len() == value.len();
        match (valid, already_canonical) {
            (true, true) => Ok(Self(value)),
            (false, true) => Err(RunError::InvalidRunId { value }),
            (true, false) => Ok(Self(trimmed.to_owned())),
            (false, false) => Err(RunError::InvalidRunId {
                value: trimmed.to_owned(),
            }),
        }
    }

    /// Borrow the validated identifier spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the public parser would admit this text, without storing it.
    pub(crate) fn text_is_admissible(value: &str) -> bool {
        run_id_is_valid(value.trim())
    }
}

impl AsRef<str> for RunId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for RunId {
    type Err = RunError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl<'de> Deserialize<'de> for RunId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = String::deserialize(deserializer)?;
        Self::from_owned(value).map_err(D::Error::custom)
    }
}

fn run_id_is_valid(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && (8..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}
