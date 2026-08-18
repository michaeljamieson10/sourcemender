//! Validated public URLs used by normalized opportunity records.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use sourcemender_foundation::Fingerprint;

use super::{ALLOWED_URL_SCHEMES, MAX_URL_CHARS};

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

impl fmt::Display for UrlProblem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => formatter.write_str("expected an absolute public URL"),
            Self::SchemeDisallowed => formatter.write_str("URL scheme is not allowlisted"),
            Self::TooLong => write!(formatter, "URL exceeds the {MAX_URL_CHARS}-character limit"),
        }
    }
}

impl std::error::Error for UrlProblem {}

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
    /// general-purpose parser would happily accept. Surrounding whitespace is
    /// ignored; whitespace inside the URL is refused.
    ///
    /// # Errors
    ///
    /// Returns [`UrlProblem::Malformed`] for an unusable absolute URL,
    /// [`UrlProblem::SchemeDisallowed`] for a non-HTTP scheme, or
    /// [`UrlProblem::TooLong`] when the bounded URL length is exceeded.
    pub fn parse(value: &str) -> Result<Self, UrlProblem> {
        Self::validate(value).map(|admitted| Self(admitted.to_owned()))
    }

    /// Validate without deciding how the admitted spelling is stored.
    fn validate(value: &str) -> Result<&str, UrlProblem> {
        let trimmed = value.trim();
        let mut character_count = 0_usize;
        let mut contains_forbidden_character = false;
        for character in trimmed.chars().take(MAX_URL_CHARS + 1) {
            character_count += 1;
            contains_forbidden_character |= character.is_control()
                || character.is_whitespace()
                || matches!(character, '\\' | '"' | '\'' | '<' | '>');
        }
        if character_count > MAX_URL_CHARS {
            return Err(UrlProblem::TooLong);
        }
        if contains_forbidden_character {
            return Err(UrlProblem::Malformed);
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
        if !ALLOWED_URL_SCHEMES
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        {
            return Err(UrlProblem::SchemeDisallowed);
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if !authority_is_usable(authority) {
            return Err(UrlProblem::Malformed);
        }
        Ok(trimmed)
    }

    /// Admit a serde-owned string without copying the common canonical case.
    fn from_owned(value: String) -> Result<Self, UrlProblem> {
        let admitted = Self::validate(&value)?;
        if admitted.len() == value.len() {
            Ok(Self(value))
        } else {
            Ok(Self(admitted.to_owned()))
        }
    }

    /// Borrow the validated URL spelling, after outer whitespace is removed.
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
        let parts = self.display_origin_parts();
        let segment_bytes = parts.first_segment.map_or(0, |segment| segment.len() + 1);
        let mut origin = String::with_capacity(parts.authority.len() + segment_bytes);
        origin.push_str(parts.authority);
        if let Some(segment) = parts.first_segment {
            origin.push('/');
            origin.push_str(segment);
        }
        origin
    }

    /// Append the privacy-safe origin without allocating a stand-alone label.
    pub(crate) fn write_display_origin(&self, output: &mut impl fmt::Write) -> fmt::Result {
        let parts = self.display_origin_parts();
        fmt::Write::write_str(output, parts.authority)?;
        if let Some(segment) = parts.first_segment {
            fmt::Write::write_char(output, '/')?;
            fmt::Write::write_str(output, segment)?;
        }
        Ok(())
    }

    /// Compare with the privacy-safe projection without allocating its label.
    pub(crate) fn display_origin_matches(&self, expected: &str) -> bool {
        display_origin_matches(self.as_str(), expected)
    }

    /// Compare two privacy-safe origin projections without allocating either.
    pub(crate) fn shares_display_origin(&self, other: &Self) -> bool {
        self.display_origin_parts() == other.display_origin_parts()
    }

    /// Borrow the two slices that make up the privacy-safe projection.
    fn display_origin_parts(&self) -> DisplayOriginParts<'_> {
        display_origin_parts(self.as_str())
    }
}

/// Borrowed components of the privacy-safe source label.
#[derive(Clone, Copy, PartialEq, Eq)]
struct DisplayOriginParts<'a> {
    authority: &'a str,
    first_segment: Option<&'a str>,
}

/// Borrow the URL slices that form its privacy-safe display projection.
fn display_origin_parts(value: &str) -> DisplayOriginParts<'_> {
    let rest = value.split_once("://").map_or("", |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let path = rest
        .get(authority.len()..)
        .unwrap_or_default()
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let first_segment = path.split('/').find(|segment| !segment.is_empty());
    DisplayOriginParts {
        authority,
        first_segment,
    }
}

/// Compare a stored origin with the URL projection without building that label.
fn display_origin_matches(value: &str, expected: &str) -> bool {
    let parts = display_origin_parts(value);
    match parts.first_segment {
        Some(segment) => expected
            .strip_prefix(parts.authority)
            .and_then(|suffix| suffix.strip_prefix('/'))
            .is_some_and(|suffix| suffix == segment),
        None => expected == parts.authority,
    }
}

/// Admit the exact privacy-safe `host/first-segment` projection persisted by a
/// journal or receipt. The projection reuses [`SourceUrl`]'s authority rule
/// directly and admits no query, fragment, second path segment, or unsafe
/// character.
pub(crate) fn deserialize_source_origin<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let origin = String::deserialize(deserializer)?;
    if !source_origin_is_canonical(&origin) {
        return Err(D::Error::custom(
            "source origin must be exactly host/first-path-segment",
        ));
    }
    Ok(origin)
}

/// Whether text is exactly the privacy-safe projection of a public URL.
pub(crate) fn source_origin_is_canonical(origin: &str) -> bool {
    const PREFIX: &str = "https://";
    const MAX_ORIGIN_CHARS: usize = MAX_URL_CHARS - PREFIX.len();

    let mut character_count = 0_usize;
    for character in origin.chars().take(MAX_ORIGIN_CHARS + 1) {
        character_count += 1;
        if character.is_control()
            || character.is_whitespace()
            || matches!(character, '\\' | '"' | '\'' | '<' | '>' | '?' | '#')
        {
            return false;
        }
    }
    if character_count > MAX_ORIGIN_CHARS {
        return false;
    }
    let (authority, first_segment) = origin
        .split_once('/')
        .map_or((origin, None), |(authority, segment)| {
            (authority, Some(segment))
        });
    authority_is_usable(authority)
        && first_segment.is_none_or(|segment| !segment.is_empty() && !segment.contains('/'))
}

/// Shared authority rule for full URLs and their privacy-safe projections.
fn authority_is_usable(authority: &str) -> bool {
    // `https://user:token@host/` is a credential smuggled into a URL. It is
    // never legitimate in extracted public-web data and must never be
    // persisted into a receipt.
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = authority
        .split_once(':')
        .map_or((authority, None), |(host, port)| (host, Some(port)));
    if port.is_some_and(|port| port.is_empty() || port.parse::<u16>().is_err()) {
        return false;
    }
    !host.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.')
}

impl fmt::Display for SourceUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for SourceUrl {
    type Err = UrlProblem;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl<'de> Deserialize<'de> for SourceUrl {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = String::deserialize(deserializer)?;
        Self::from_owned(value)
            .map_err(|problem| D::Error::custom(format!("invalid url: {problem:?}")))
    }
}
