//! Bounded, content-bound repair proposal admitted from Bright Data.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::CollectorId;
use crate::text::bounded_single_line;

/// Maximum Bright Data status text retained in a proposal.
pub(crate) const MAX_PROPOSAL_STATUS_CHARS: usize = 128;
/// Maximum operator-facing next-step hint retained in a proposal.
pub(crate) const MAX_PROPOSAL_NEXT_STEP_CHARS: usize = 512;

/// What Bright Data proposed in response to a heal request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealProposal {
    /// Collector whose pending repair this proposal describes.
    pub collector_id: CollectorId,
    /// The status Bright Data reported, verbatim.
    #[serde(deserialize_with = "deserialize_proposal_status")]
    pub status: String,
    /// Redacted next-step hint from the CLI envelope, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_next_step"
    )]
    pub next_step: Option<String>,
    /// Fingerprint of the redacted response envelope.
    pub response_fingerprint: Fingerprint,
    /// Fingerprint of the request this answers.
    pub request_fingerprint: Fingerprint,
    /// UTC time at which `SourceMender` admitted the proposal.
    pub proposed_at: UtcTimestamp,
}

impl HealProposal {
    /// Return the first proposal text member that is not safe to persist or show.
    pub(crate) fn invalid_text_field(&self) -> Option<(&'static str, usize)> {
        if !proposal_text_is_canonical(&self.status, MAX_PROPOSAL_STATUS_CHARS) {
            return Some(("status", MAX_PROPOSAL_STATUS_CHARS));
        }
        self.next_step.as_deref().and_then(|next_step| {
            (!proposal_text_is_canonical(next_step, MAX_PROPOSAL_NEXT_STEP_CHARS))
                .then_some(("next_step", MAX_PROPOSAL_NEXT_STEP_CHARS))
        })
    }

    /// The identity an approval must match.
    ///
    /// Binds the request *and* the response: approving a proposal you reviewed
    /// must not silently apply to a different one produced later.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let request = self.request_fingerprint.to_hex();
        let response = self.response_fingerprint.to_hex();
        let parts: [&[u8]; 7] = [
            self.collector_id.as_str().as_bytes(),
            b"\n",
            self.status.as_bytes(),
            b"\n",
            request.as_bytes(),
            b"\n",
            response.as_bytes(),
        ];
        Fingerprint::sha256_namespaced_parts("research-heal-proposal", parts)
    }
}

fn proposal_text_is_canonical(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && bounded_single_line(value, max, "") == value
}

fn deserialize_proposal_status<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_proposal_text(deserializer, "status", MAX_PROPOSAL_STATUS_CHARS)
}

fn deserialize_optional_next_step<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let next_step = Option::<String>::deserialize(deserializer)?;
    if next_step
        .as_deref()
        .is_some_and(|value| !proposal_text_is_canonical(value, MAX_PROPOSAL_NEXT_STEP_CHARS))
    {
        return Err(D::Error::custom(
            "proposal next_step must be one bounded printable line",
        ));
    }
    Ok(next_step)
}

fn deserialize_proposal_text<'de, D>(
    deserializer: D,
    field: &'static str,
    max: usize,
) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let value = String::deserialize(deserializer)?;
    if !proposal_text_is_canonical(&value, max) {
        return Err(D::Error::custom(format_args!(
            "proposal {field} must be one bounded printable line"
        )));
    }
    Ok(value)
}
