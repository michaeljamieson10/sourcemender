//! Turning a deterministic failure into a bounded, reviewable repair request.
//!
//! The heal prompt is *derived* from the validation report, never hand-written
//! at the call site. That matters for two reasons: the request can only ever
//! ask for fields the validator actually rejected, and the same failure always
//! produces the same prompt — so the request has a stable fingerprint that an
//! approval can be bound to.

use serde::Serialize;
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::brightdata::{AdapterError, BoundedPrompt, CollectorId, MAX_HEAL_PROMPT_CHARS};
use crate::contract::{ExtractionContract, FieldName};
use crate::issue::IssueCode;
use crate::opportunity::SourceUrl;
use crate::validate::ValidationReport;

mod persistence;
pub(crate) mod proposal;

pub use proposal::HealProposal;
pub(crate) use proposal::{PROPOSAL_NEXT_STEP_FIELD, PROPOSAL_STATUS_FIELD};

/// Fixed protocol used when the validator could not reduce output to fields.
const STRUCTURAL_REPAIR_PREFIX: &str = "The scraper is not returning usable structured data: ";
const STRUCTURAL_REPAIR_SUFFIX: &str = ". Return a JSON array of objects, one per opportunity, using the existing output field names. \
             Do not return HTML, an error page, or an empty result.";

/// Fixed protocol surrounding a validator-derived field repair scope.
const FIELD_REPAIR_PREFIX: &str =
    "The scraper output is incomplete. Recover these fields for every record, \
         using the values visible on the page: ";
// The suffix is the load-bearing half: a repair that renames or drops working
// fields could satisfy the requested additions while breaking every consumer.
const FIELD_REPAIR_SUFFIX: &str = ". Keep every field that already works exactly as it is, \
     keep the existing output field names, and do not remove fields from the schema.";
const FIELD_SEPARATOR: &str = "; ";
const FIELD_SEPARATOR_CHARS: usize = FIELD_SEPARATOR.len();
/// Characters contributed by ` (`, then `)` around one field description.
const FIELD_DESCRIPTION_WRAPPER_CHARS: usize = 3;
/// Compatibility headroom retained by the established v1 prompt budget.
const FIELD_PROMPT_HEADROOM_CHARS: usize = 8;

/// A bounded repair request, derived from a rejection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HealRequest {
    /// Custom Scraper Studio collector to repair.
    pub collector_id: CollectorId,
    /// Extraction contract whose rejection triggered this request.
    pub contract_id: String,
    /// The fields the validator named. Empty when the failure was structural.
    pub failing_fields: Vec<FieldName>,
    /// Stable validation reasons that explain the rejection.
    pub issue_codes: Vec<IssueCode>,
    /// Normalized, size-bounded instruction sent to Scraper Studio.
    pub prompt: BoundedPrompt,
    /// Public page used to verify the repaired collector.
    pub verify_url: SourceUrl,
    /// UTC time at which the request was prepared.
    pub requested_at: UtcTimestamp,
}

impl HealRequest {
    /// Build the request from a failed report.
    ///
    /// Returns `None` when the report passed — there is deliberately no way to
    /// request a repair for something that validated.
    ///
    /// # Errors
    ///
    /// Returns [`AdapterError::InvalidRepairDiagnosis`] when the failed report
    /// uses another schema or contract, carries no named issue, or postdates
    /// the request. Returns another [`AdapterError`] if the deterministic
    /// repair prompt does not satisfy the Bright Data text boundary.
    pub fn from_report(
        report: &ValidationReport,
        contract: &ExtractionContract,
        collector_id: CollectorId,
        verify_url: SourceUrl,
        requested_at: UtcTimestamp,
    ) -> Result<Option<Self>, AdapterError> {
        if report.status.passed() {
            return Ok(None);
        }
        let invalid_diagnosis = |reason| AdapterError::InvalidRepairDiagnosis { reason };
        if report.schema_version != crate::validate::REPORT_SCHEMA_VERSION {
            return Err(invalid_diagnosis("validation schema is not supported"));
        }
        if report.contract_id != contract.contract_id {
            return Err(invalid_diagnosis(
                "verdict contract does not match the requested repair contract",
            ));
        }
        if report.issues.is_empty() {
            return Err(invalid_diagnosis("failed verdict carries no named issue"));
        }
        if report.validated_at > requested_at {
            return Err(invalid_diagnosis(
                "validation verdict is newer than the repair request",
            ));
        }
        let diagnosis = report.diagnosis();
        let prompt = BoundedPrompt::heal_prompt_from_string(build_prompt(
            diagnosis.issue_codes.first().copied(),
            &diagnosis.failing_fields,
        ))?;
        Ok(Some(Self {
            collector_id,
            contract_id: contract.contract_id.clone(),
            failing_fields: diagnosis.failing_fields,
            issue_codes: diagnosis.issue_codes,
            prompt,
            verify_url,
            requested_at,
        }))
    }

    /// Stable identity for this request.
    ///
    /// Scope, stated exactly because a fingerprint is only as good as what it
    /// covers: the collector, the contract, the fields the validator named, and
    /// the prompt actually sent to Bright Data. Editing any of those in a stored
    /// request breaks this identity.
    ///
    /// Three fields sit outside the v1 wire identity. `requested_at`
    /// stays situational, so retrying the same repair for the same failure keeps
    /// one identity across a resume. `issue_codes` carry the stable diagnosis
    /// alongside field scope and may also name a structural failure when
    /// `failing_fields` is empty; the v1 identity did not include them.
    /// `verify_url` travels separately as `--url` context rather than inside the
    /// AI repair prompt. Widening the definition would invalidate v1 receipts,
    /// so independent verification binds the codes and URL back to the recorded
    /// rejection and source and confines the timestamp to the run's recorded
    /// lifetime.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let prefix: [&[u8]; 4] = [
            self.collector_id.as_str().as_bytes(),
            b"\n",
            self.contract_id.as_bytes(),
            b"\n",
        ];
        let fields = self
            .failing_fields
            .iter()
            .flat_map(|field| [field.as_str().as_bytes(), &b","[..]]);
        let suffix: [&[u8]; 2] = [b"\n", self.prompt.as_str().as_bytes()];

        Fingerprint::sha256_namespaced_parts(
            "research-heal-request",
            prefix.into_iter().chain(fields).chain(suffix),
        )
    }

    /// Whether the persisted prompt is exactly the instruction implied by its
    /// named diagnosis.
    ///
    /// The request fingerprint proves that prompt bytes were not changed in
    /// isolation. Independent verification also needs this semantic check so a
    /// coordinated edit cannot replace both the prompt and its receipt hash.
    pub(crate) fn prompt_is_derived_from_diagnosis(&self) -> bool {
        self.prompt.as_str()
            == build_prompt(self.issue_codes.first().copied(), &self.failing_fields)
    }
}

/// Compose the natural-language repair instruction.
///
/// Bounded by construction: the field list is truncated before the prompt can
/// exceed Bright Data's documented 1000-character limit, and structural
/// failures fall back to a short description of what came back instead.
fn build_prompt(first_issue: Option<IssueCode>, failing_fields: &[FieldName]) -> String {
    let mut prompt = String::with_capacity(MAX_HEAL_PROMPT_CHARS);

    if failing_fields.is_empty() {
        // Nothing field-scoped failed, so the result was structurally wrong.
        // Describe the observed shape rather than inventing a field to blame.
        let observed = first_issue.map_or("the result was unusable", IssueCode::summary);
        prompt.push_str(STRUCTURAL_REPAIR_PREFIX);
        prompt.push_str(observed);
        prompt.push_str(STRUCTURAL_REPAIR_SUFFIX);
        return prompt;
    }

    prompt.push_str(FIELD_REPAIR_PREFIX);

    let fixed_chars =
        prompt.chars().count() + FIELD_REPAIR_SUFFIX.chars().count() + FIELD_PROMPT_HEADROOM_CHARS;
    let mut described_any = false;
    let mut budgeted_clause_chars = 0;
    for field in failing_fields {
        let name = field.as_str();
        let description = field.description();
        let clause_chars =
            name.chars().count() + description.chars().count() + FIELD_DESCRIPTION_WRAPPER_CHARS;
        // Reserve room for the trailing instruction so the prompt can never
        // exceed the documented limit. Reserving one separator per accepted
        // clause preserves the established conservative allowance, including
        // for the first clause where no separator is emitted.
        let projected = fixed_chars + budgeted_clause_chars + clause_chars;
        if projected > MAX_HEAL_PROMPT_CHARS {
            break;
        }
        if described_any {
            prompt.push_str(FIELD_SEPARATOR);
        }
        prompt.push_str(name);
        prompt.push_str(" (");
        prompt.push_str(description);
        prompt.push(')');
        described_any = true;
        budgeted_clause_chars += clause_chars + FIELD_SEPARATOR_CHARS;
    }
    prompt.push_str(FIELD_REPAIR_SUFFIX);
    prompt
}

#[cfg(test)]
mod tests;
