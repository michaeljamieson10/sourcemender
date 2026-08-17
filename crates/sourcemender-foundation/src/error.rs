use thiserror::Error;

/// Validation failures for SourceMender's portable value types.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FoundationError {
    #[error("fingerprint must contain exactly 64 hexadecimal characters")]
    InvalidFingerprint,
    #[error("project-relative path must not be absolute: {value:?}")]
    AbsolutePath { value: String },
    #[error("project-relative path is unsafe: {value:?}")]
    UnsafePath { value: String },
    #[error("timestamp must be an RFC 3339 UTC timestamp: {value:?}")]
    InvalidTimestamp { value: String },
}
