use super::*;
use crate::validate::validate_payload;
use serde_json::json;

fn now() -> UtcTimestamp {
    UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()
}

fn url() -> SourceUrl {
    SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap()
}

fn collector() -> CollectorId {
    CollectorId::parse("c_mpohus372o5tmid1jk").unwrap()
}

fn baseline_shaped_payload() -> Vec<u8> {
    serde_json::to_vec(&json!([{
        "title": "Into the Scrape-Verse",
        "organizer": "WeMakeDevs",
        "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
        "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
        "extracted_at": "2026-08-17T11:59:00Z"
    }]))
    .unwrap()
}

fn failed_report() -> (ValidationReport, ExtractionContract) {
    let contract = ExtractionContract::hardware_grade();
    let report = validate_payload(&baseline_shaped_payload(), &contract, now()).report;
    assert!(!report.status.passed());
    (report, contract)
}

// --- Repair eligibility and diagnosis lineage ----------------------------

#[test]
fn a_passing_report_can_never_request_a_repair() {
    let contract = ExtractionContract::baseline();
    let report = validate_payload(&baseline_shaped_payload(), &contract, now()).report;
    assert!(report.status.passed());
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now()).unwrap();
    assert!(request.is_none());
}

#[test]
fn a_repair_requires_a_current_matching_named_diagnosis() {
    let (report, contract) = failed_report();

    let mut wrong_schema = report.clone();
    wrong_schema.schema_version = "sourcemender.research-validation.v999".to_owned();
    assert!(matches!(
        HealRequest::from_report(&wrong_schema, &contract, collector(), url(), now()),
        Err(AdapterError::InvalidRepairDiagnosis { .. })
    ));

    let mut wrong_contract = report.clone();
    wrong_contract.contract_id = "opportunity-baseline".to_owned();
    assert!(matches!(
        HealRequest::from_report(&wrong_contract, &contract, collector(), url(), now()),
        Err(AdapterError::InvalidRepairDiagnosis { .. })
    ));

    let mut unnamed = report;
    unnamed.issues.clear();
    assert!(matches!(
        HealRequest::from_report(&unnamed, &contract, collector(), url(), now()),
        Err(AdapterError::InvalidRepairDiagnosis { .. })
    ));

    let (mut future, contract) = failed_report();
    future.validated_at = UtcTimestamp::parse("2026-08-17T12:00:01Z").unwrap();
    assert!(matches!(
        HealRequest::from_report(&future, &contract, collector(), url(), now()),
        Err(AdapterError::InvalidRepairDiagnosis { .. })
    ));
}

// --- Deterministic bounded repair prompt ----------------------------------

#[test]
fn the_prompt_names_exactly_the_fields_the_validator_rejected() {
    let (report, contract) = failed_report();
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .expect("a failed report yields a request");
    let prompt = request.prompt.as_str();
    assert!(prompt.contains("hardware_prize"));
    assert!(prompt.contains("submission_deadline"));
    assert!(prompt.contains("source_evidence"));
    // Fields that were fine must not be dragged into the repair.
    assert!(!prompt.contains("organizer"));
}

#[test]
fn the_prompt_always_demands_schema_stability() {
    let (report, contract) = failed_report();
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();
    let prompt = request.prompt.as_str();
    assert!(prompt.contains("keep the existing output field names"));
    assert!(prompt.contains("do not remove fields"));
}

#[test]
fn the_prompt_stays_within_the_documented_limit_even_with_every_field_failing() {
    let mut contract = ExtractionContract::hardware_grade();
    contract.required_fields = FieldName::all().to_vec();
    let report = validate_payload(b"[{}]", &contract, now()).report;
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();
    assert!(request.prompt.as_str().chars().count() <= MAX_HEAL_PROMPT_CHARS);
    assert!(request.prompt.as_str().contains("Keep every field"));
}

#[test]
fn a_structural_failure_asks_for_structure_rather_than_a_field() {
    let contract = ExtractionContract::hardware_grade();
    let report = validate_payload(b"<html><body>hi</body></html>", &contract, now()).report;
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();
    let prompt = request.prompt.as_str();
    assert!(prompt.contains("JSON array of objects"));
    assert!(prompt.contains("Do not return HTML"));
    assert!(request.failing_fields.is_empty());
}

// --- Repair request identity protocol ------------------------------------

#[test]
fn the_same_failure_always_fingerprints_the_same_way() {
    let (report, contract) = failed_report();
    let first = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();
    // A later retry of the same repair, at a different instant.
    let later = UtcTimestamp::parse("2026-08-17T13:30:00Z").unwrap();
    let second = HealRequest::from_report(&report, &contract, collector(), url(), later)
        .unwrap()
        .unwrap();
    assert_eq!(
        first.fingerprint(),
        second.fingerprint(),
        "an approval must survive a resume at a different time"
    );
}

#[test]
fn request_fingerprints_retain_the_established_field_protocol() {
    let (report, contract) = failed_report();
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();
    let mut reference_payload = format!(
        "{}\n{}\n",
        request.collector_id.as_str(),
        request.contract_id
    );
    for field in &request.failing_fields {
        reference_payload.push_str(field.as_str());
        reference_payload.push(',');
    }
    reference_payload.push('\n');
    reference_payload.push_str(request.prompt.as_str());

    assert_eq!(
        request.fingerprint(),
        Fingerprint::sha256_namespaced("research-heal-request", reference_payload)
    );
}

/// Pins the documented scope in both directions, so neither half can drift
/// without a test noticing.
#[test]
fn the_identity_covers_what_was_sent_and_nothing_situational() {
    let (report, contract) = failed_report();
    let base = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();

    // Inside identity: the prompt Bright Data was actually given.
    let mut rewritten = base.clone();
    rewritten.prompt = BoundedPrompt::heal_prompt("do something else entirely").unwrap();
    assert_ne!(base.fingerprint(), rewritten.fingerprint());

    // Inside identity: the fields the validator named.
    let mut narrowed = base.clone();
    narrowed.failing_fields = vec![FieldName::Title];
    assert_ne!(base.fingerprint(), narrowed.fingerprint());

    // Outside identity, on purpose: a resume at a different instant must
    // still match the approval that was issued.
    let mut later = base.clone();
    later.requested_at = UtcTimestamp::parse("2026-08-17T18:00:00Z").unwrap();
    assert_eq!(base.fingerprint(), later.fingerprint());
}

#[test]
fn a_different_failure_fingerprints_differently() {
    let (report, contract) = failed_report();
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();

    let structural = validate_payload(b"<html><body>hi</body></html>", &contract, now()).report;
    let other = HealRequest::from_report(&structural, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();
    assert_ne!(request.fingerprint(), other.fingerprint());
}

// --- Proposal identity protocol ------------------------------------------

#[test]
fn a_proposal_fingerprint_binds_both_the_request_and_the_response() {
    let base = HealProposal {
        collector_id: collector(),
        status: "awaiting_approval".to_owned(),
        next_step: Some("verify with scraper run".to_owned()),
        response_fingerprint: Fingerprint::sha256(b"response-a"),
        request_fingerprint: Fingerprint::sha256(b"request-a"),
        proposed_at: now(),
    };
    let mut different_response = base.clone();
    different_response.response_fingerprint = Fingerprint::sha256(b"response-b");
    let mut different_request = base.clone();
    different_request.request_fingerprint = Fingerprint::sha256(b"request-b");

    assert_ne!(base.fingerprint(), different_response.fingerprint());
    assert_ne!(base.fingerprint(), different_request.fingerprint());
    // The timestamp is not part of identity, so a resume still matches.
    let mut later = base.clone();
    later.proposed_at = UtcTimestamp::parse("2026-08-17T14:00:00Z").unwrap();
    assert_eq!(base.fingerprint(), later.fingerprint());
}

#[test]
fn proposal_fingerprints_retain_the_established_wire_protocol() {
    let proposal = HealProposal {
        collector_id: collector(),
        status: "awaiting_approval".to_owned(),
        next_step: None,
        response_fingerprint: Fingerprint::sha256(b"response"),
        request_fingerprint: Fingerprint::sha256(b"request"),
        proposed_at: now(),
    };
    let reference_payload = format!(
        "{}\n{}\n{}\n{}",
        proposal.collector_id.as_str(),
        proposal.status,
        proposal.request_fingerprint.to_hex(),
        proposal.response_fingerprint.to_hex()
    );

    assert_eq!(
        proposal.fingerprint(),
        Fingerprint::sha256_namespaced("research-heal-proposal", reference_payload)
    );
}

// --- Persisted request and proposal admission ----------------------------

#[test]
fn persisted_proposal_text_must_be_bounded_and_terminal_safe() {
    let proposal = HealProposal {
        collector_id: collector(),
        status: "awaiting_approval".to_owned(),
        next_step: Some("verify with scraper run".to_owned()),
        response_fingerprint: Fingerprint::sha256(b"response"),
        request_fingerprint: Fingerprint::sha256(b"request"),
        proposed_at: now(),
    };
    let baseline = serde_json::to_value(&proposal).unwrap();
    assert_eq!(baseline[PROPOSAL_STATUS_FIELD], proposal.status);
    assert_eq!(
        baseline[PROPOSAL_NEXT_STEP_FIELD],
        serde_json::to_value(&proposal.next_step).unwrap()
    );

    let mut long_status = baseline.clone();
    long_status[PROPOSAL_STATUS_FIELD] =
        serde_json::json!("x".repeat(proposal::MAX_PROPOSAL_STATUS_CHARS + 1));
    assert!(serde_json::from_value::<HealProposal>(long_status).is_err());

    let mut multiline_hint = baseline;
    multiline_hint[PROPOSAL_NEXT_STEP_FIELD] = serde_json::json!("first\nsecond");
    assert!(serde_json::from_value::<HealProposal>(multiline_hint).is_err());
}

#[test]
fn persisted_requests_reapply_diagnosis_bounds() {
    let (report, contract) = failed_report();
    let request = HealRequest::from_report(&report, &contract, collector(), url(), now())
        .unwrap()
        .unwrap();
    let baseline = serde_json::to_value(&request).unwrap();

    let mut duplicate_field = baseline.clone();
    let field = duplicate_field["failing_fields"][0].clone();
    duplicate_field["failing_fields"]
        .as_array_mut()
        .unwrap()
        .push(field);
    assert!(serde_json::from_value::<HealRequest>(duplicate_field).is_err());

    let mut duplicate_code = baseline.clone();
    let code = duplicate_code["issue_codes"][0].clone();
    duplicate_code["issue_codes"]
        .as_array_mut()
        .unwrap()
        .push(code);
    assert!(serde_json::from_value::<HealRequest>(duplicate_code).is_err());

    let mut no_diagnosis = baseline.clone();
    no_diagnosis["issue_codes"] = serde_json::json!([]);
    assert!(serde_json::from_value::<HealRequest>(no_diagnosis).is_err());

    let mut unsafe_contract = baseline;
    unsafe_contract["contract_id"] = serde_json::json!("contract\nforged");
    assert!(serde_json::from_value::<HealRequest>(unsafe_contract).is_err());
}
