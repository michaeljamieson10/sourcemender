//! Stable reasons a local-model response cannot become admitted analysis.

use super::MAX_RANKED_ENTRIES;

/// Why a model response was rejected.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AnalysisError {
    /// The model response exceeded the parser's outer byte boundary.
    #[error("the model response is {actual} bytes; the bounded limit is {max}")]
    ResponseTooLarge {
        /// Raw response size observed before parsing.
        actual: usize,
        /// Maximum size this build admits.
        max: usize,
    },
    /// The response was not valid JSON.
    #[error("the model did not return JSON: {0}")]
    NotJson(String),
    /// A required response member was absent.
    #[error("the model response is missing {field}")]
    MissingField {
        /// Required member name.
        field: &'static str,
    },
    /// A response member used the wrong JSON shape for its role.
    #[error("the model response {field} must be {expected}")]
    WrongType {
        /// Required member or structural position.
        field: &'static str,
        /// Plain-language shape required at that position.
        expected: &'static str,
    },
    /// The model returned an empty ranking.
    #[error("the model returned no ranked opportunities")]
    EmptyRanking,
    /// The ranking exceeded the bounded entry count.
    #[error("the model returned {actual} ranked entries; the limit is {MAX_RANKED_ENTRIES}")]
    TooManyRanked {
        /// Number of entries returned.
        actual: usize,
    },
    /// A ranked title did not match any validated record.
    #[error(
        "the model ranked {title:?}, which was never collected -- refusing a hallucinated opportunity"
    )]
    HallucinatedTitle {
        /// Unrecognized model-authored title.
        title: String,
    },
    /// The model repeated one admitted title in the same ranking.
    #[error("the model ranked {title:?} more than once")]
    DuplicateTitle {
        /// Repeated model-authored title.
        title: String,
    },
    /// A text field exceeded its character ceiling.
    #[error("{field} is {actual} characters; the limit is {max}")]
    TooLong {
        /// Text field that exceeded its ceiling.
        field: &'static str,
        /// Maximum admitted character count.
        max: usize,
        /// Character count that was returned.
        actual: usize,
    },
    /// A ranking score fell outside the admitted 0–100 range.
    #[error("score {actual} for {title:?} is outside 0..=100")]
    ScoreOutOfRange {
        /// Title whose ranking carried the invalid score.
        title: String,
        /// Score returned by the model.
        actual: u64,
    },
    /// A required text field contained only whitespace.
    #[error("{field} must not be blank")]
    Blank {
        /// Blank response or provenance member name.
        field: &'static str,
    },
    /// Model-authored text or persisted provenance was not canonical and
    /// terminal-safe.
    #[error("{field} must be one canonical printable line")]
    NonCanonical {
        /// Text member carrying whitespace or control ambiguity.
        field: &'static str,
    },
}
