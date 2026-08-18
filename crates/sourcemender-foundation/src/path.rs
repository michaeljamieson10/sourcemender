//! Portable project-relative paths and shared private-path detection.

use std::{fmt, path::PathBuf, str::FromStr};

use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};

use crate::FoundationError;

mod privacy;

pub use privacy::{contains_private_path, secret_prefix_is_inside_url};

/// A canonical project-local path using `/` separators and no traversal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectRelativePath(String);

impl ProjectRelativePath {
    /// Admit a canonical, traversal-free path relative to a project root.
    ///
    /// # Errors
    ///
    /// Returns [`FoundationError::AbsolutePath`] for private or absolute paths,
    /// and [`FoundationError::UnsafePath`] for empty, traversing, or
    /// non-canonical relative paths.
    pub fn new(value: impl AsRef<str>) -> Result<Self, FoundationError> {
        Self::from_owned(value.as_ref().to_owned())
    }

    /// Admit an owned spelling without copying its allocation.
    ///
    /// # Errors
    ///
    /// Returns the same validation errors as [`Self::new`].
    pub fn from_string(value: String) -> Result<Self, FoundationError> {
        Self::from_owned(value)
    }

    fn from_owned(value: String) -> Result<Self, FoundationError> {
        if contains_private_path(&value) {
            return Err(FoundationError::AbsolutePath { value });
        }
        if value.is_empty()
            || value.contains('\0')
            || value.contains('\\')
            || value
                .split('/')
                .any(|part| part.is_empty() || matches!(part, "." | ".."))
        {
            return Err(FoundationError::UnsafePath { value });
        }
        Ok(Self(value))
    }

    /// Borrow the canonical `/`-separated spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Convert the portable spelling to the host's path type.
    #[must_use]
    pub fn to_path_buf(&self) -> PathBuf {
        PathBuf::from(&self.0)
    }

    /// Append one relative child path and validate the combined result.
    ///
    /// # Errors
    ///
    /// Returns the same validation errors as [`Self::new`] when `child` would
    /// make the combined path private, absolute, traversing, or non-canonical.
    pub fn join(&self, child: impl AsRef<str>) -> Result<Self, FoundationError> {
        let child = child.as_ref();
        let mut joined = String::with_capacity(self.as_str().len() + 1 + child.len());
        joined.push_str(self.as_str());
        joined.push('/');
        joined.push_str(child);
        Self::from_owned(joined)
    }
}

impl AsRef<str> for ProjectRelativePath {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ProjectRelativePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ProjectRelativePath {
    type Err = FoundationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl Serialize for ProjectRelativePath {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ProjectRelativePath {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_owned(value).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests;
