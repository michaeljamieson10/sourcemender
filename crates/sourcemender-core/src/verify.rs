//! Independent verification of a persisted run.
//!
//! A receipt that only its own author can check is a claim, not evidence. This
//! module re-reads the bytes a run left behind and re-derives every registered
//! identity in the collection, repair, and accepted-document chain: each
//! payload is re-hashed, each heal fingerprint is recomputed from its own
//! contents, and the approval is re-checked against the proposal it names.
//!
//! The load-bearing check is [`CheckId::Validation1Determinism`]: the stored
//! collector payload is fed back through the *same* deterministic validator,
//! and the verdict must come out byte-identical to the one recorded at the
//! time. That is what makes "the gate is deterministic" a demonstrable
//! property rather than a sentence in a README — anyone can run it, and
//! editing any artifact the receipt claims makes a named check fail.

use sourcemender_foundation::UtcTimestamp;

use crate::contract::ExtractionContract;
use crate::receipt::{RunMode, RunReceipt};

mod check;
mod collection;
mod document;
mod repair;
mod report;

use check::CHECK_COUNT;
pub use check::{CheckId, CheckStatus, VerificationCheck};
use collection::{verify_initial, verify_repaired, CollectionEvidence};
use document::verify_document;
use repair::verify_repair_chain;
pub use report::{VerificationReport, VERIFICATION_SCHEMA_VERSION};

#[cfg(test)]
use document::compare_canonical_json;

/// Largest structured proof artifact admitted to JSON parsing.
///
/// Raw collector payloads retain the validator's separate 16 MiB ceiling. The
/// Bright Data response is hashed exactly, then only its bounded envelope
/// metadata is parsed to bind it to the admitted proposal.
pub const MAX_VERIFICATION_METADATA_BYTES: usize = 4 * 1024 * 1024;

const _: () = assert!(
    crate::receipt::MAX_RECEIPT_BYTES <= MAX_VERIFICATION_METADATA_BYTES,
    "receipt encoding must never exceed the verifier's admission ceiling"
);

/// The bytes a run left on disk. The caller reads files; this module stays pure.
#[derive(Clone, Copy, Debug, Default)]
pub struct RunEvidence<'a> {
    /// Serialized receipt that states the run's claims.
    pub receipt_bytes: &'a [u8],
    /// Initial collector payload, when the run recorded one.
    pub collect_1: Option<&'a [u8]>,
    /// Stored deterministic verdict for the initial payload.
    pub validation_1: Option<&'a [u8]>,
    /// Repair request derived from the initial rejection.
    pub heal_request: Option<&'a [u8]>,
    /// Raw envelope stored as the Bright Data heal response.
    pub heal_response: Option<&'a [u8]>,
    /// Admitted proposal derived from the Bright Data response.
    pub heal_proposal: Option<&'a [u8]>,
    /// Operator decision bound to the proposal.
    pub approval: Option<&'a [u8]>,
    /// Collector payload returned after an approved repair.
    pub collect_2: Option<&'a [u8]>,
    /// Stored deterministic verdict for the repaired payload.
    pub validation_2: Option<&'a [u8]>,
    /// Accepted canonical document, when the run produced one.
    pub document: Option<&'a [u8]>,
}

/// Re-derive every identity in a run from the bytes it left behind.
///
/// `contract` must be the contract the run declared; the caller resolves it
/// from the receipt so a mismatched contract cannot silently "verify".
/// An unreadable or oversized receipt becomes a failed `receipt.schema` report
/// rather than an exception; the report pass predicate also requires the full
/// registered check sequence, so that diagnostic-only report cannot pass.
#[must_use]
pub fn verify_run(
    evidence: &RunEvidence<'_>,
    contract: &ExtractionContract,
    now: UtcTimestamp,
) -> VerificationReport {
    if evidence.receipt_bytes.len() > MAX_VERIFICATION_METADATA_BYTES {
        return unreadable_receipt_report(
            now,
            "the receipt exceeds the bounded verification metadata limit",
            format!("{} bytes", evidence.receipt_bytes.len()),
        );
    }
    let Some(receipt) = serde_json::from_slice::<RunReceipt>(evidence.receipt_bytes).ok() else {
        return unreadable_receipt_report(now, "the receipt could not be parsed", "unreadable");
    };

    VerificationReport {
        schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
        run_id: receipt.run_id.as_str().to_owned(),
        mode: receipt.mode,
        checks: verify_checks(evidence, &receipt, contract).into(),
        verified_at: now,
    }
}

/// Build the complete readable-receipt proof in registry order.
///
/// The fixed-size return type is deliberate: adding a registered obligation
/// or accidentally omitting a row makes this function fail to compile. The
/// diagnostic-only unreadable-receipt path remains intentionally partial and
/// can never pass [`VerificationReport::passed`].
fn verify_checks(
    evidence: &RunEvidence<'_>,
    receipt: &RunReceipt,
    contract: &ExtractionContract,
) -> [VerificationCheck; CHECK_COUNT] {
    let receipt_checks = verify_receipt(receipt, evidence.receipt_bytes);
    let initial_collection = verify_initial(
        CollectionEvidence {
            payload: evidence.collect_1,
            stored_validation: evidence.validation_1,
            summary: receipt.initial_validation.as_ref(),
        },
        contract,
    );
    let repair = verify_repair_chain(evidence, receipt);
    let repaired_collection = verify_repaired(
        CollectionEvidence {
            payload: evidence.collect_2,
            stored_validation: evidence.validation_2,
            summary: receipt.final_validation.as_ref(),
        },
        contract,
    );

    [
        receipt_checks.schema,
        receipt_checks.privacy,
        initial_collection.fingerprint,
        initial_collection.determinism,
        repair.request_fingerprint,
        repair.response_fingerprint,
        repair.proposal_fingerprint,
        repair.proposal_answers_request,
        repair.approval_binding,
        verify_heal_round_budget(receipt),
        repaired_collection.fingerprint,
        repaired_collection.determinism,
        verify_schema_stability(receipt),
        verify_document(evidence, receipt, contract),
    ]
}

fn unreadable_receipt_report(
    now: UtcTimestamp,
    detail: impl AsRef<str>,
    actual: impl AsRef<str>,
) -> VerificationReport {
    VerificationReport {
        schema_version: VERIFICATION_SCHEMA_VERSION.to_owned(),
        run_id: String::new(),
        mode: RunMode::Unknown,
        checks: vec![VerificationCheck::failed(
            CheckId::ReceiptSchema,
            detail.as_ref(),
            format!(
                "{} (at most {MAX_VERIFICATION_METADATA_BYTES} bytes)",
                crate::receipt::RECEIPT_SCHEMA_VERSION
            ),
            actual.as_ref(),
        )],
        verified_at: now,
    }
}

/// Proof rows emitted while admitting the receipt that seeds every later check.
struct ReceiptChecks {
    schema: VerificationCheck,
    privacy: VerificationCheck,
}

fn verify_receipt(receipt: &RunReceipt, receipt_bytes: &[u8]) -> ReceiptChecks {
    let schema = if let Some(problem) = receipt.shape_problem() {
        VerificationCheck::failed(
            CheckId::ReceiptSchema,
            problem,
            "a current, internally coherent receipt",
            &receipt.schema_version,
        )
    } else {
        VerificationCheck::passed(CheckId::ReceiptSchema, receipt.schema_version.as_str())
    };

    let privacy = match RunReceipt::verify_privacy(receipt_bytes) {
        Ok(()) => VerificationCheck::passed(
            CheckId::ReceiptPrivacy,
            "no credential-shaped text and no private absolute path",
        ),
        Err(error) => VerificationCheck::failed(
            CheckId::ReceiptPrivacy,
            error.to_string(),
            "clean",
            "leaked",
        ),
    };

    ReceiptChecks { schema, privacy }
}

fn verify_heal_round_budget(receipt: &RunReceipt) -> VerificationCheck {
    if receipt.max_heal_rounds > crate::receipt::MAX_RECEIPT_HEAL_ROUNDS {
        return VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "the receipt budget exceeds the repair lineage its schema can represent",
            format!("at most {} round", crate::receipt::MAX_RECEIPT_HEAL_ROUNDS),
            format!("{} rounds", receipt.max_heal_rounds),
        );
    }
    if receipt.heal_rounds > receipt.max_heal_rounds {
        return VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "more repair rounds than the budget allows",
            receipt.max_heal_rounds.to_string(),
            receipt.heal_rounds.to_string(),
        );
    }
    let claims_repair = receipt.heal_request_fingerprint.is_some()
        || receipt.heal_proposal_fingerprint.is_some()
        || receipt.approval.is_some()
        || receipt.final_validation.is_some();
    if receipt.heal_rounds == 0 && claims_repair {
        return VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "the receipt claims repair evidence but records zero repair rounds",
            "at least 1 round",
            "0 rounds",
        );
    }
    if receipt.heal_rounds > 0 && receipt.heal_request_fingerprint.is_none() {
        return VerificationCheck::failed(
            CheckId::HealRoundBudget,
            "the receipt records a repair round without its request identity",
            "a heal request fingerprint",
            "missing",
        );
    }

    VerificationCheck::passed(
        CheckId::HealRoundBudget,
        format!(
            "{} of {} round(s)",
            receipt.heal_rounds, receipt.max_heal_rounds
        ),
    )
}

fn verify_schema_stability(receipt: &RunReceipt) -> VerificationCheck {
    match (
        receipt.initial_validation.as_ref(),
        receipt.final_validation.as_ref(),
    ) {
        (Some(initial), Some(final_validation)) => {
            if initial.contract_id == receipt.contract_id
                && final_validation.contract_id == receipt.contract_id
            {
                VerificationCheck::passed(CheckId::SchemaStability, receipt.contract_id.as_str())
            } else {
                VerificationCheck::failed(
                    CheckId::SchemaStability,
                    "the receipt and before/after verdicts do not name one contract",
                    &receipt.contract_id,
                    format!(
                        "initial={}, final={}",
                        initial.contract_id, final_validation.contract_id
                    ),
                )
            }
        }
        _ => VerificationCheck::skipped(
            CheckId::SchemaStability,
            "this run has no before/after pair",
        ),
    }
}

#[cfg(test)]
mod tests;
