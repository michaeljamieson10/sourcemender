//! Stable reasons a Bright Data discovery response cannot be admitted.

use crate::brightdata::AdapterError;

/// Why a remote discovery response could not become a report.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    /// The remote response exceeded the controller's bounded output envelope.
    #[error("discovery response is {actual} bytes; the bounded limit is {max}")]
    ResponseTooLarge {
        /// Raw response size observed before parsing.
        actual: usize,
        /// Maximum size this build admits.
        max: usize,
    },
    /// The query or ranking intent was not safe to send to Bright Data.
    #[error("discovery request is invalid: {0}")]
    InvalidRequest(#[from] AdapterError),
    /// The response was not valid JSON.
    #[error("discovery did not return JSON: {0}")]
    NotJson(String),
    /// Every returned candidate was absent, invalid, or a duplicate.
    #[error("discovery returned no usable public sources")]
    Empty,
    /// The JSON used no supported discovery envelope.
    #[error("discovery returned a shape this build does not recognise")]
    UnexpectedShape,
}
