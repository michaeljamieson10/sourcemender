//! Closed error vocabulary for the shared validated primitives.

use thiserror::Error;

/// Validation failures for `SourceMender`'s portable value types.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FoundationError {
    /// A SHA-256 fingerprint was not exactly 64 hexadecimal characters.
    #[error("fingerprint must contain exactly 64 hexadecimal characters")]
    InvalidFingerprint,
    /// A path that must stay project-relative was absolute.
    #[error("project-relative path must not be absolute: {value:?}")]
    AbsolutePath {
        /// The refused path text.
        value: String,
    },
    /// A relative path contained traversal, empty components, or unsafe syntax.
    #[error("project-relative path is unsafe: {value:?}")]
    UnsafePath {
        /// The refused path text.
        value: String,
    },
    /// A timestamp was malformed, outside RFC 3339's year range, or non-UTC.
    #[error("timestamp must be an RFC 3339 UTC timestamp: {value:?}")]
    InvalidTimestamp {
        /// The refused timestamp text.
        value: String,
    },
}
