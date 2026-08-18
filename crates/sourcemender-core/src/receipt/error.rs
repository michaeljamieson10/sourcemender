//! Stable reasons a run receipt cannot be safely encoded.

/// Something in a receipt would be unsafe or structurally invalid.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReceiptError {
    /// Serialized receipt contained a private absolute path.
    #[error("receipt would persist a private absolute path")]
    PrivatePath,
    /// Serialized receipt contained credential-shaped text.
    #[error("receipt would persist credential-shaped text")]
    SecretLeak,
    /// Receipt could not be serialized as canonical JSON.
    #[error("receipt could not be encoded: {0}")]
    Encoding(String),
    /// A public receipt value violated the same shape enforced during replay.
    #[error("receipt shape is invalid: {0}")]
    InvalidShape(String),
}
