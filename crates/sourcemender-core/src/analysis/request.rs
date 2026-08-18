//! Construction of the bounded prompt sent to the local analysis model.

use std::fmt::Write as _;

use serde::Serialize;
use sourcemender_foundation::Fingerprint;

use crate::opportunity::{ResearchDocument, ResearchOpportunity};
use crate::text::push_collapsed_whitespace_bounded;

/// Fixed role and authority boundary supplied to the local model.
const ANALYST_SYSTEM_PROMPT: &str =
    "You are a research analyst for a solo developer who builds AI video \
             tooling on local hardware. Rank opportunities by how worth entering they are. \
             Weigh prize value, whether a solo entrant can win, how close the deadline is, and \
             how well the requirements match local-AI and web-data engineering. Answer with JSON \
             only. Never invent an opportunity that is not in the list.";

/// Closed response protocol appended after the admitted record transcript.
const RESPONSE_INSTRUCTIONS: &str = "\nReturn JSON with exactly this shape:\n\
             {\"ranked\": [{\"title\": \"<must match a title above exactly>\", \"score\": <0-100>, \
             \"why\": \"<one or two sentences>\"}], \
             \"briefing\": \"<a short sourced paragraph a busy developer can act on>\", \
             \"narration\": \"<the same briefing written to be read aloud in about 45 seconds, \
             in complete spoken sentences, with no bullet points, no markdown, and no URLs>\"}\n\
             Rank every opportunity. Use the titles exactly as written above.";

/// The instruction handed to the local model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AnalysisRequest {
    /// Fixed role and output constraints supplied to the model.
    pub system_prompt: String,
    /// Bounded description of the validated records to rank.
    pub user_prompt: String,
    /// Titles the model is allowed to rank. Anything else is a hallucination.
    pub permitted_titles: Vec<String>,
    /// SHA-256 identity of the validated document behind the prompt.
    pub document_fingerprint: Fingerprint,
}

impl AnalysisRequest {
    /// Build the request from a validated document.
    ///
    /// Only validated records are ever described to the model — the DGX never
    /// sees a rejected payload, a raw page, or a filesystem path.
    ///
    /// # Errors
    ///
    /// Returns a JSON serialization error if the admitted document cannot be
    /// canonically serialized for its request fingerprint.
    pub fn from_document(document: &ResearchDocument) -> Result<Self, serde_json::Error> {
        // Assemble directly in the final prompt buffer. A separate record
        // transcript would coexist with the complete prompt at peak memory.
        // Build the title allowlist in the same traversal so it cannot drift
        // from the exact records described to the model.
        let mut permitted_titles = Vec::with_capacity(document.records.len());
        let mut user_prompt = String::new();
        let _ = writeln!(
            user_prompt,
            "Here are {} verified opportunities:",
            document.records.len()
        );
        for (index, record) in document.records.iter().enumerate() {
            permitted_titles.push(record.title.clone());
            append_record_description(&mut user_prompt, index, record);
        }
        user_prompt.push_str(RESPONSE_INSTRUCTIONS);

        Ok(Self {
            system_prompt: ANALYST_SYSTEM_PROMPT.to_owned(),
            user_prompt,
            permitted_titles,
            document_fingerprint: document.fingerprint()?,
        })
    }

    /// Stable identity of the exact prompt pair sent to the model.
    ///
    /// The local title allowlist and source-document fingerprint remain typed
    /// validation context; they are not model input and do not enter this
    /// established prompt protocol.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let prompt_parts: [&[u8]; 3] = [
            self.system_prompt.as_bytes(),
            b"\n",
            self.user_prompt.as_bytes(),
        ];
        Fingerprint::sha256_namespaced_parts("research-analysis-request", prompt_parts)
    }
}

/// Append one admitted record without allocating optional-field fragments.
fn append_record_description(prompt: &mut String, index: usize, record: &ResearchOpportunity) {
    // Formatting into `String` is infallible. Append directly so one large
    // analysis does not allocate a temporary block per record.
    let hardware_prize = if record.hardware_prize.is_empty() {
        "not specified"
    } else {
        record.hardware_prize.as_str()
    };
    let _ = write!(
        prompt,
        "\n{}. title: {}\n   organizer: {}\n   prize: {} ({:?}",
        index + 1,
        record.title,
        record.organizer,
        hardware_prize,
        record.prize_type,
    );
    if let Some(value) = record.estimated_prize_value_usd {
        let _ = write!(prompt, ", about ${value} USD");
    }

    prompt.push_str(")\n   deadline: ");
    match record.submission_deadline {
        Some(deadline) => {
            let _ = write!(prompt, "{deadline}");
        }
        None => prompt.push_str("unknown"),
    }
    prompt.push_str("\n   solo allowed: ");
    prompt.push_str(match record.solo_allowed {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    });
    prompt.push_str("\n   requirements: ");
    let _ = push_collapsed_whitespace_bounded(prompt, &record.requirements_summary, 240);
    prompt.push_str("\n   source: ");
    let _ = record.source_url.write_display_origin(prompt);
    prompt.push('\n');
}
