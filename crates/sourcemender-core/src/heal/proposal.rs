//! Bounded, content-bound repair proposal admitted from Bright Data.

use serde::{Deserialize, Serialize};
use sourcemender_foundation::{Fingerprint, FingerprintWriter, UtcTimestamp};

use crate::brightdata::CollectorId;
use crate::text::{
    deserialize_canonical_single_line, deserialize_optional_canonical_single_line,
    is_canonical_single_line, strings_equal,
};

pub(crate) const PROPOSAL_STATUS_FIELD: &str = "status";
pub(crate) const PROPOSAL_NEXT_STEP_FIELD: &str = "next_step";

const _: () = assert!(!strings_equal(
    PROPOSAL_STATUS_FIELD,
    PROPOSAL_NEXT_STEP_FIELD
));

/// Maximum Bright Data status text retained in a proposal.
pub(crate) const MAX_PROPOSAL_STATUS_CHARS: usize = 128;
/// Maximum operator-facing next-step hint retained in a proposal.
pub(crate) const MAX_PROPOSAL_NEXT_STEP_CHARS: usize = 512;

/// The first proposal text member that crossed its persistence boundary.
pub(crate) struct ProposalTextViolation {
    /// Stable proposal member name used in the refusal.
    pub(crate) field: &'static str,
    /// Character ceiling that the member crossed.
    pub(crate) max_chars: usize,
}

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
    pub(crate) fn text_violation(&self) -> Option<ProposalTextViolation> {
        if !proposal_text_is_canonical(&self.status, MAX_PROPOSAL_STATUS_CHARS) {
            return Some(ProposalTextViolation {
                field: PROPOSAL_STATUS_FIELD,
                max_chars: MAX_PROPOSAL_STATUS_CHARS,
            });
        }
        self.next_step.as_deref().and_then(|next_step| {
            (!proposal_text_is_canonical(next_step, MAX_PROPOSAL_NEXT_STEP_CHARS)).then_some(
                ProposalTextViolation {
                    field: PROPOSAL_NEXT_STEP_FIELD,
                    max_chars: MAX_PROPOSAL_NEXT_STEP_CHARS,
                },
            )
        })
    }

    /// The identity an approval must match.
    ///
    /// Binds the request *and* the response: approving a proposal you reviewed
    /// must not silently apply to a different one produced later.
    ///
    /// Scope, stated exactly: the digest covers collector, status, request
    /// fingerprint, and response fingerprint. The v1 receipt protocol leaves the
    /// operator hint and admission time outside this identity. Independent
    /// verification therefore re-derives `next_step` from the hashed response
    /// and checks `proposed_at` against the request, approval, and run clocks.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let mut writer = FingerprintWriter::namespaced("research-heal-proposal");
        writer.update(self.collector_id.as_str());
        writer.update(b"\n");
        writer.update(&self.status);
        writer.update(b"\n");
        writer.update_hex(self.request_fingerprint);
        writer.update(b"\n");
        writer.update_hex(self.response_fingerprint);
        writer.finish()
    }
}

fn proposal_text_is_canonical(value: &str, max: usize) -> bool {
    is_canonical_single_line(value, max)
}

fn deserialize_proposal_status<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_canonical_single_line(
        deserializer,
        MAX_PROPOSAL_STATUS_CHARS,
        "proposal status must be one bounded printable line",
    )
}

fn deserialize_optional_next_step<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_optional_canonical_single_line(
        deserializer,
        MAX_PROPOSAL_NEXT_STEP_CHARS,
        "proposal next_step must be one bounded printable line",
    )
}
