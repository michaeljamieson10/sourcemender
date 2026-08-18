use super::*;
use crate::contract::ExtractionContract;
use crate::issue::IssueCode;
use crate::opportunity::SourceUrl;
use crate::validate::{validate_payload, ValidationStatus};
use serde_json::json;

fn at(value: &str) -> UtcTimestamp {
    UtcTimestamp::parse(value).unwrap()
}

fn url() -> SourceUrl {
    SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap()
}

fn journal() -> RunJournal {
    RunJournal::new(
        RunId::parse("run-20260817-0001").unwrap(),
        "opportunity-hardware-grade",
        &url(),
        false,
        at("2026-08-17T12:00:00Z"),
    )
}

fn failed_summary() -> ValidationSummary {
    let payload = serde_json::to_vec(&json!([{
        "title": "Into the Scrape-Verse",
        "organizer": "WeMakeDevs",
        "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
        "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
        "extracted_at": "2026-08-17T11:59:00Z"
    }]))
    .unwrap();
    let report = validate_payload(
        &payload,
        &ExtractionContract::hardware_grade(),
        at("2026-08-17T12:00:00Z"),
    )
    .report;
    ValidationSummary::from_report(&report)
}

fn passed_summary() -> ValidationSummary {
    ValidationSummary {
        status: ValidationStatus::Passed,
        contract_id: "opportunity-hardware-grade".to_owned(),
        record_count: 3,
        payload_fingerprint: Fingerprint::sha256(b"repaired"),
        issue_codes: Vec::new(),
        failing_fields: Vec::new(),
    }
}

fn healed_receipt() -> RunReceipt {
    let mut receipt = RunReceipt::from_journal(&journal(), RunMode::Live, BinarySource::Npx);
    receipt.brightdata_cli_version = Some("0.3.3".to_owned());
    receipt.collector_id =
        Some(crate::brightdata::CollectorId::parse("c_mpohus372o5tmid1jk").unwrap());
    receipt.initial_validation = Some(failed_summary());
    receipt.heal_request_fingerprint = Some(Fingerprint::sha256(b"request"));
    receipt.heal_proposal_fingerprint = Some(Fingerprint::sha256(b"proposal"));
    receipt.approval = Some(ApprovalRecord {
        decision: ApprovalDecision::Approve,
        proposal_fingerprint: Fingerprint::sha256(b"proposal"),
        decided_at: at("2026-08-17T12:15:00Z"),
        auto_approved: false,
    });
    receipt.final_validation = Some(passed_summary());
    receipt.heal_rounds = 1;
    receipt.final_state = RunState::Accepted;
    receipt.document_fingerprint = Some(Fingerprint::sha256(b"document"));
    receipt.completed_at = at("2026-08-17T12:20:00Z");
    receipt.durations = RunDurations {
        collect_ms: Some(31_000),
        validate_ms: Some(4),
        heal_ms: Some(413_000),
        approve_ms: Some(52_000),
        recollect_ms: Some(29_000),
        ..RunDurations::default()
    };
    receipt
}

fn assert_shape_problem(receipt: &RunReceipt, expected: &str) {
    assert_eq!(receipt.shape_problem(), Some(expected));
}

// Execution mode and conservative self-heal claims.

#[test]
fn execution_modes_have_stable_wire_and_banner_text() {
    let modes = [
        (
            RunMode::Live,
            "live",
            "LIVE — real Bright Data Scraper Studio",
        ),
        (
            RunMode::Fixture,
            "fixture",
            "FIXTURE — replayed offline, no Bright Data call",
        ),
        (
            RunMode::Unknown,
            "unknown",
            "UNKNOWN — the receipt does not say",
        ),
    ];
    assert_eq!(modes.len(), RUN_MODE_SPECS.len());
    for (mode, wire, banner) in modes {
        assert_eq!(mode.as_str(), wire);
        assert_eq!(mode.banner(), banner);
        assert_eq!(serde_json::to_value(mode).unwrap(), json!(wire));
    }
}

#[test]
fn a_fixture_journal_cannot_seed_a_live_receipt() {
    let mut fixture_journal = journal();
    fixture_journal.fixture_mode = true;

    let receipt =
        RunReceipt::from_journal(&fixture_journal, RunMode::Live, BinarySource::Configured);

    assert_eq!(receipt.mode, RunMode::Fixture);

    let conservative =
        RunReceipt::from_journal(&journal(), RunMode::Fixture, BinarySource::Configured);
    assert_eq!(conservative.mode, RunMode::Fixture);
}

#[test]
fn a_receipt_only_claims_a_live_heal_for_a_complete_consistent_chain() {
    let receipt = healed_receipt();
    assert!(receipt.proves_live_self_heal());

    // Fixture mode is never evidence of live sponsor functionality.
    let mut fixture = receipt.clone();
    fixture.mode = RunMode::Fixture;
    assert!(!fixture.proves_live_self_heal());

    // No repair happened.
    let mut unhealed = receipt.clone();
    unhealed.heal_rounds = 0;
    assert!(!unhealed.proves_live_self_heal());

    // Rejected repairs are not successes.
    let mut rejected = receipt.clone();
    rejected.approval.as_mut().unwrap().decision = ApprovalDecision::Reject;
    assert!(!rejected.proves_live_self_heal());

    // A repair that did not actually fix it is not a success either.
    let mut still_broken = receipt.clone();
    still_broken.final_validation.as_mut().unwrap().status = ValidationStatus::Failed;
    assert!(!still_broken.proves_live_self_heal());

    // There must be a failed state to repair in the first place.
    let mut never_failed = receipt.clone();
    never_failed.initial_validation.as_mut().unwrap().status = ValidationStatus::Passed;
    assert!(!never_failed.proves_live_self_heal());

    // A bare failed label is not a diagnosis that could drive a repair.
    let mut unnamed_failure = receipt.clone();
    unnamed_failure
        .initial_validation
        .as_mut()
        .unwrap()
        .issue_codes
        .clear();
    assert!(!unnamed_failure.proves_live_self_heal());

    // A passing summary cannot retain contradictory failure residue.
    let mut passing_with_issues = receipt.clone();
    passing_with_issues
        .final_validation
        .as_mut()
        .unwrap()
        .issue_codes
        .push(IssueCode::ResearchNotJson);
    assert!(!passing_with_issues.proves_live_self_heal());

    let mut passing_with_failing_fields = receipt.clone();
    passing_with_failing_fields
        .final_validation
        .as_mut()
        .unwrap()
        .failing_fields
        .push("hardware_prize".to_owned());
    assert!(!passing_with_failing_fields.proves_live_self_heal());

    let mut passing_without_records = receipt.clone();
    passing_without_records
        .final_validation
        .as_mut()
        .unwrap()
        .record_count = 0;
    assert!(!passing_without_records.proves_live_self_heal());

    // A complete content-identity chain is required.
    let mut missing_request = receipt.clone();
    missing_request.heal_request_fingerprint = None;
    assert!(!missing_request.proves_live_self_heal());

    let mut stale_approval = receipt.clone();
    stale_approval
        .approval
        .as_mut()
        .unwrap()
        .proposal_fingerprint = Fingerprint::sha256(b"a different proposal");
    assert!(!stale_approval.proves_live_self_heal());

    // A repair cannot earn the label by exceeding its declared budget.
    let mut over_budget = receipt.clone();
    over_budget.heal_rounds = over_budget.max_heal_rounds + 1;
    assert!(!over_budget.proves_live_self_heal());

    // V1 has one complete request/proposal/decision/result proof slot. A
    // larger integer cannot stand in for evidence from an unrepresented round.
    let mut unrepresented_round = receipt.clone();
    unrepresented_round.max_heal_rounds = MAX_RECEIPT_HEAL_ROUNDS + 1;
    assert!(!unrepresented_round.proves_live_self_heal());

    let mut not_accepted = receipt.clone();
    not_accepted.final_state = RunState::Validated;
    assert!(!not_accepted.proves_live_self_heal());

    // Re-labelling the same bytes is not evidence that extraction changed.
    let mut unchanged_payload = receipt.clone();
    let initial_fingerprint = unchanged_payload
        .initial_validation
        .as_ref()
        .unwrap()
        .payload_fingerprint;
    unchanged_payload
        .final_validation
        .as_mut()
        .unwrap()
        .payload_fingerprint = initial_fingerprint;
    assert!(!unchanged_payload.proves_live_self_heal());

    let mut decision_outside_run = receipt.clone();
    decision_outside_run.approval.as_mut().unwrap().decided_at = at("2026-08-17T12:21:00Z");
    assert!(!decision_outside_run.proves_live_self_heal());

    // Changing the acceptance contract is not repairing the collector.
    let mut contract_drift = receipt;
    contract_drift
        .final_validation
        .as_mut()
        .unwrap()
        .contract_id = "an-easier-contract".to_owned();
    assert!(!contract_drift.proves_live_self_heal());
}

#[test]
fn schema_stability_across_the_repair_is_asserted_not_assumed() {
    let receipt = healed_receipt();
    assert!(receipt.schema_remained_stable());

    let mut drifted = receipt.clone();
    drifted.final_validation.as_mut().unwrap().contract_id = "something-else".to_owned();
    assert!(!drifted.schema_remained_stable());

    let mut no_initial_verdict = receipt.clone();
    no_initial_verdict.initial_validation = None;
    assert!(!no_initial_verdict.schema_remained_stable());

    let mut no_final_verdict = receipt;
    no_final_verdict.final_validation = None;
    assert!(!no_final_verdict.schema_remained_stable());

    let mut receipt_drifted = healed_receipt();
    receipt_drifted.contract_id = "a-different-contract".to_owned();
    assert!(!receipt_drifted.schema_remained_stable());
}

// Privacy admission for encoded receipts.

#[test]
fn a_receipt_refuses_to_encode_a_private_path() {
    let mut receipt = healed_receipt();
    receipt.source_origin = "/home/operator/projects/secret".to_owned();
    assert_eq!(
        receipt.to_canonical_json().unwrap_err(),
        ReceiptError::PrivatePath
    );
}

#[test]
fn a_receipt_refuses_to_encode_credential_shaped_text() {
    let mut receipt = healed_receipt();
    receipt.brightdata_cli_version = Some(format!("0.3.3 {}{}", "sk-live", "A".repeat(16)));
    assert_eq!(
        receipt.to_canonical_json().unwrap_err(),
        ReceiptError::SecretLeak
    );
}

#[test]
fn receipt_privacy_accepts_prose_and_public_url_slugs() {
    for text in [
        b"Bearer of good news".as_slice(),
        b"Bearer short".as_slice(),
        b"https://example.com/news/sk-group-and-nvidia-partnership".as_slice(),
        b"worker emitted \xff but no private material".as_slice(),
    ] {
        RunReceipt::verify_privacy(text).unwrap();
    }
}

#[test]
fn receipt_privacy_rejects_every_shared_secret_shape() {
    for prefix in crate::brightdata::SECRET_TOKEN_PREFIXES {
        let text = format!("worker output: {prefix}abcdefghijklmnop");
        assert_eq!(
            RunReceipt::verify_privacy(text.as_bytes()).unwrap_err(),
            ReceiptError::SecretLeak,
            "admitted secret prefix {prefix}",
        );
    }
    assert_eq!(
        RunReceipt::verify_privacy(b"Authorization: Bearer abcdef123456").unwrap_err(),
        ReceiptError::SecretLeak,
    );
}

#[test]
fn a_public_slug_does_not_hide_a_later_secret() {
    let text = format!(
        "https://example.com/news/sk-group-and-nvidia token {}{}",
        "sk-live",
        "A".repeat(16)
    );

    assert_eq!(
        RunReceipt::verify_privacy(text.as_bytes()).unwrap_err(),
        ReceiptError::SecretLeak,
    );
}

#[test]
fn json_escapes_cannot_hide_receipt_secrets_or_private_paths() {
    for (text, expected) in [
        (
            r#"{"metadata":"\u0073k-abcdefghijklmnop"}"#,
            ReceiptError::SecretLeak,
        ),
        (
            r#"{"metadata":"\u002fhome/michael/private.json"}"#,
            ReceiptError::PrivatePath,
        ),
        (
            r#"{"\u0073k-abcdefghijklmnop":"ordinary"}"#,
            ReceiptError::SecretLeak,
        ),
    ] {
        assert_eq!(
            RunReceipt::verify_privacy(text.as_bytes()).unwrap_err(),
            expected,
            "privacy scan admitted {text}",
        );
    }
}

#[test]
fn receipt_privacy_keeps_private_path_precedence_after_decoding() {
    let text = r#"{"secret":"\u0073k-abcdefghijklmnop","path":"\u002fhome/michael/private"}"#;

    assert_eq!(
        RunReceipt::verify_privacy(text.as_bytes()).unwrap_err(),
        ReceiptError::PrivatePath,
    );
}

// Persisted envelope, artifact, and metadata admission.

#[test]
fn an_ordinary_receipt_encodes_and_round_trips() {
    let receipt = healed_receipt();
    let bytes = receipt.to_canonical_json().unwrap();
    assert_eq!(
        bytes,
        serde_json::to_vec_pretty(&receipt).unwrap(),
        "the bounded writer must preserve the established receipt wire bytes"
    );
    let decoded: RunReceipt = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(decoded, receipt);
    assert_eq!(decoded.schema_version, RECEIPT_SCHEMA_VERSION);
}

#[test]
fn persisted_artifact_references_are_bounded_and_unique() {
    let receipt = serde_json::to_value(healed_receipt()).unwrap();

    let mut duplicate = receipt.clone();
    duplicate["artifacts"] = json!([
        {"kind": "document", "path": "outputs/result.json"},
        {"kind": "render", "path": "outputs/result.json"}
    ]);
    assert!(serde_json::from_value::<RunReceipt>(duplicate).is_err());

    let artifact = |index: usize| {
        json!({
            "kind": "document",
            "path": format!("outputs/result-{index}.json")
        })
    };
    let mut at_limit = receipt.clone();
    at_limit["artifacts"] = serde_json::Value::Array(
        (0..persistence::MAX_RECEIPT_ARTIFACTS)
            .map(&artifact)
            .collect(),
    );
    assert!(serde_json::from_value::<RunReceipt>(at_limit).is_ok());

    let mut excess = receipt.clone();
    excess["artifacts"] = serde_json::Value::Array(
        (0..=persistence::MAX_RECEIPT_ARTIFACTS)
            .map(artifact)
            .collect(),
    );
    assert!(serde_json::from_value::<RunReceipt>(excess).is_err());

    let mut long_kind = receipt.clone();
    long_kind["artifacts"] = json!([{
        "kind": "x".repeat(65),
        "path": "outputs/result.json"
    }]);
    assert!(serde_json::from_value::<RunReceipt>(long_kind).is_err());

    let mut long_path = receipt;
    long_path["artifacts"] = json!([{
        "kind": "document",
        "path": format!("outputs/{}", "x".repeat(505))
    }]);
    assert!(serde_json::from_value::<RunReceipt>(long_path).is_err());
}

#[test]
fn persisted_validation_summaries_use_the_registered_vocabulary() {
    let receipt = serde_json::to_value(healed_receipt()).unwrap();

    let mut duplicate_code = receipt.clone();
    let code = duplicate_code["initial_validation"]["issue_codes"][0].clone();
    duplicate_code["initial_validation"]["issue_codes"]
        .as_array_mut()
        .unwrap()
        .push(code);
    assert!(serde_json::from_value::<RunReceipt>(duplicate_code).is_err());

    let mut duplicate_field = receipt.clone();
    let field = duplicate_field["initial_validation"]["failing_fields"][0].clone();
    duplicate_field["initial_validation"]["failing_fields"]
        .as_array_mut()
        .unwrap()
        .push(field);
    assert!(serde_json::from_value::<RunReceipt>(duplicate_field).is_err());

    let mut unknown_field = receipt.clone();
    unknown_field["initial_validation"]["failing_fields"] = json!(["future_field"]);
    assert!(serde_json::from_value::<RunReceipt>(unknown_field).is_err());

    let mut long_contract = receipt;
    long_contract["initial_validation"]["contract_id"] = json!("x".repeat(129));
    assert!(serde_json::from_value::<RunReceipt>(long_contract).is_err());
}

#[test]
fn persisted_receipt_metadata_is_bounded_and_canonical() {
    let receipt = serde_json::to_value(healed_receipt()).unwrap();
    let cases = [
        (
            "schema_version",
            json!("x".repeat(crate::text::MAX_SCHEMA_VERSION_CHARS + 1)),
        ),
        (
            "source_commit",
            json!("a".repeat(persistence::MAX_SOURCE_COMMIT_CHARS + 1)),
        ),
        ("source_commit", json!("not-a-commit")),
        (
            "brightdata_cli_version",
            json!("x".repeat(persistence::MAX_CLI_VERSION_CHARS + 1)),
        ),
        ("brightdata_cli_version", json!("0.3.3\nforged")),
        (
            "source_origin",
            json!("x".repeat(persistence::MAX_SOURCE_ORIGIN_CHARS + 1)),
        ),
        ("source_origin", json!("example.com\nforged")),
        ("contract_id", json!("x".repeat(129))),
    ];

    for (field, value) in cases {
        let mut changed = receipt.clone();
        changed[field] = value;
        assert!(
            serde_json::from_value::<RunReceipt>(changed).is_err(),
            "admitted invalid {field}"
        );
    }
}

#[test]
fn canonical_encoding_reapplies_replay_admission() {
    let mut receipt = healed_receipt();
    receipt.source_commit = Some("a".repeat(persistence::MAX_SOURCE_COMMIT_CHARS + 1));
    assert!(matches!(
        receipt.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));

    let mut impossible_state = healed_receipt();
    impossible_state.final_state = RunState::ValidationFailed;
    assert!(matches!(
        impossible_state.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));

    let mut noncanonical_origin = healed_receipt();
    noncanonical_origin.source_origin = "example.com/one/two".to_owned();
    assert!(matches!(
        noncanonical_origin.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));

    let mut contradictory_verdict = healed_receipt();
    contradictory_verdict
        .final_validation
        .as_mut()
        .unwrap()
        .issue_codes
        .push(IssueCode::ResearchNotJson);
    assert!(matches!(
        contradictory_verdict.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));

    let mut unnamed_failure = healed_receipt();
    unnamed_failure
        .initial_validation
        .as_mut()
        .unwrap()
        .issue_codes
        .clear();
    assert!(matches!(
        unnamed_failure.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));

    let mut missing_request = healed_receipt();
    missing_request.heal_request_fingerprint = None;
    assert!(matches!(
        missing_request.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));

    let mut stale_decision = healed_receipt();
    stale_decision
        .approval
        .as_mut()
        .unwrap()
        .proposal_fingerprint = Fingerprint::sha256(b"another proposal");
    assert!(matches!(
        stale_decision.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));

    let mut rejected_result = healed_receipt();
    rejected_result.approval.as_mut().unwrap().decision = ApprovalDecision::Reject;
    assert!(matches!(
        rejected_result.to_canonical_json().unwrap_err(),
        ReceiptError::InvalidShape(_)
    ));
}

// Cross-field receipt-shape contradictions.

#[test]
fn receipt_shape_admission_names_envelope_and_verdict_contradictions() {
    let baseline = healed_receipt();
    assert_eq!(baseline.shape_problem(), None);

    let mut wrong_schema = baseline.clone();
    wrong_schema.schema_version = "future".to_owned();
    assert_shape_problem(
        &wrong_schema,
        "schema version is not the one this build reads",
    );

    let mut unknown_mode = baseline.clone();
    unknown_mode.mode = RunMode::Unknown;
    assert_shape_problem(
        &unknown_mode,
        "persisted receipts must name live or fixture execution",
    );

    let mut reversed_time = baseline.clone();
    reversed_time.started_at = at("2026-08-17T12:21:00Z");
    assert_shape_problem(
        &reversed_time,
        "receipt completion time predates the start of the run",
    );

    let mut private_origin = baseline.clone();
    private_origin.source_origin = "https://example.com/private?q=secret".to_owned();
    assert_shape_problem(
        &private_origin,
        "receipt source origin is not the canonical public projection",
    );

    let mut wrong_contract = baseline.clone();
    wrong_contract
        .initial_validation
        .as_mut()
        .unwrap()
        .contract_id = "opportunity-baseline".to_owned();
    assert_shape_problem(
        &wrong_contract,
        "receipt validation summary names a different contract",
    );

    let mut empty_pass = baseline.clone();
    empty_pass.final_validation.as_mut().unwrap().record_count = 0;
    assert_shape_problem(
        &empty_pass,
        "passing validation summary records no admitted data",
    );

    let mut pass_with_issue = baseline.clone();
    pass_with_issue
        .final_validation
        .as_mut()
        .unwrap()
        .issue_codes
        .push(IssueCode::ResearchNotJson);
    assert_shape_problem(
        &pass_with_issue,
        "passing validation summary retains failure residue",
    );

    let mut unnamed_failure = baseline;
    unnamed_failure
        .initial_validation
        .as_mut()
        .unwrap()
        .issue_codes
        .clear();
    assert_shape_problem(
        &unnamed_failure,
        "failed validation summary carries no named diagnosis",
    );
}

#[test]
fn receipt_shape_admission_names_repair_chain_contradictions() {
    let baseline = healed_receipt();

    let mut unrepresented_round = baseline.clone();
    unrepresented_round.max_heal_rounds = MAX_RECEIPT_HEAL_ROUNDS + 1;
    assert_shape_problem(
        &unrepresented_round,
        "receipt v1 cannot represent more than one repair chain",
    );
    assert!(matches!(
        unrepresented_round.to_canonical_json(),
        Err(ReceiptError::InvalidShape(_))
    ));

    let mut over_budget = baseline.clone();
    over_budget.max_heal_rounds = 0;
    assert_shape_problem(
        &over_budget,
        "receipt repair count exceeds its recorded budget",
    );

    let mut zero_rounds = baseline.clone();
    zero_rounds.heal_rounds = 0;
    assert_shape_problem(
        &zero_rounds,
        "receipt claims repair evidence but records zero repair rounds",
    );

    let mut missing_request = baseline.clone();
    missing_request.heal_request_fingerprint = None;
    assert_shape_problem(
        &missing_request,
        "receipt records a repair round without its request identity",
    );

    let mut missing_proposal = baseline.clone();
    missing_proposal.heal_proposal_fingerprint = None;
    assert_shape_problem(
        &missing_proposal,
        "receipt records a decision without its proposal identity",
    );

    let mut request_after_pass = baseline.clone();
    request_after_pass.initial_validation = Some(passed_summary());
    assert_shape_problem(
        &request_after_pass,
        "receipt records a repair request without a failed initial verdict",
    );

    let mut wrong_proposal = baseline.clone();
    wrong_proposal
        .approval
        .as_mut()
        .unwrap()
        .proposal_fingerprint = Fingerprint::sha256(b"other proposal");
    assert_shape_problem(
        &wrong_proposal,
        "receipt decision names a different repair proposal",
    );

    let mut late_decision = baseline.clone();
    late_decision.approval.as_mut().unwrap().decided_at = at("2026-08-17T12:21:00Z");
    assert_shape_problem(
        &late_decision,
        "receipt decision time falls outside the run",
    );

    let mut rejected_result = baseline.clone();
    rejected_result.approval.as_mut().unwrap().decision = ApprovalDecision::Reject;
    assert_shape_problem(
        &rejected_result,
        "receipt records a repaired result after rejecting the proposal",
    );

    let mut result_without_approval = baseline;
    result_without_approval.approval = None;
    assert_shape_problem(
        &result_without_approval,
        "receipt records a repaired result without an approval",
    );
}

#[test]
fn receipt_shape_admission_names_product_stage_contradictions() {
    let baseline = healed_receipt();

    let mut premature_document = baseline.clone();
    premature_document.final_state = RunState::ValidationFailed;
    assert_shape_problem(
        &premature_document,
        "receipt records a document before the lifecycle could accept one",
    );

    let mut missing_document = baseline.clone();
    missing_document.document_fingerprint = None;
    assert_shape_problem(
        &missing_document,
        "accepted-or-later receipt is missing its document identity",
    );

    let mut premature_analysis = baseline.clone();
    premature_analysis.analysis = Some(AnalysisIdentity {
        model: "open-model/briefing".to_owned(),
        model_revision: None,
        request_fingerprint: Fingerprint::sha256(b"request"),
        response_fingerprint: Fingerprint::sha256(b"response"),
        queue_ms: None,
        execute_ms: None,
    });
    assert_shape_problem(
        &premature_analysis,
        "receipt records analysis before the lifecycle could produce it",
    );

    let mut missing_analysis = baseline;
    missing_analysis.final_state = RunState::Analyzed;
    assert_shape_problem(
        &missing_analysis,
        "analyzed-or-later receipt is missing its analysis identity",
    );

    let mut orphaned_analysis = healed_receipt();
    orphaned_analysis.final_state = RunState::Exhausted;
    orphaned_analysis.document_fingerprint = None;
    orphaned_analysis.analysis = Some(AnalysisIdentity {
        model: "open-model/briefing".to_owned(),
        model_revision: None,
        request_fingerprint: Fingerprint::sha256(b"request"),
        response_fingerprint: Fingerprint::sha256(b"response"),
        queue_ms: None,
        execute_ms: None,
    });
    assert_shape_problem(
        &orphaned_analysis,
        "receipt records analysis without its accepted document identity",
    );

    let mut unvalidated_document = healed_receipt();
    unvalidated_document.final_state = RunState::Exhausted;
    unvalidated_document.final_validation = None;
    assert_shape_problem(
        &unvalidated_document,
        "receipt records a document without a passing validation frontier",
    );
}

#[test]
fn receipt_shape_binds_lifecycle_progress_to_retained_evidence() {
    let sparse = RunReceipt::from_journal(&journal(), RunMode::Live, BinarySource::Npx);
    assert_eq!(sparse.shape_problem(), None);

    let expected = "final lifecycle state is ahead of its retained validation and repair evidence";

    let mut invented_approval = sparse.clone();
    invented_approval.final_state = RunState::HealApproved;
    invented_approval.collector_id =
        Some(crate::CollectorId::parse("c_sourcemenderdemo01").unwrap());
    assert_shape_problem(&invented_approval, expected);

    let mut anonymous_collection = healed_receipt();
    anonymous_collection.collector_id = None;
    assert_shape_problem(
        &anonymous_collection,
        "collector activity is missing its custom collector identity",
    );

    let mut anonymous_exhaustion = healed_receipt();
    anonymous_exhaustion.final_state = RunState::Exhausted;
    anonymous_exhaustion.collector_id = None;
    assert_shape_problem(
        &anonymous_exhaustion,
        "collector activity is missing its custom collector identity",
    );

    let mut pre_collection_exhaustion = sparse;
    pre_collection_exhaustion.final_state = RunState::Exhausted;
    assert_eq!(pre_collection_exhaustion.shape_problem(), None);

    let mut premature_decision = healed_receipt();
    premature_decision.final_state = RunState::AwaitingApproval;
    premature_decision.final_validation = None;
    premature_decision.document_fingerprint = None;
    assert_shape_problem(&premature_decision, expected);

    let mut wrong_decision = healed_receipt();
    wrong_decision.final_state = RunState::HealRejected;
    wrong_decision.final_validation = None;
    wrong_decision.document_fingerprint = None;
    assert_shape_problem(&wrong_decision, expected);

    let mut accepted_failure = healed_receipt();
    let final_validation = accepted_failure.final_validation.as_mut().unwrap();
    final_validation.status = ValidationStatus::Failed;
    final_validation
        .issue_codes
        .push(IssueCode::ResearchFieldMissing);
    assert_shape_problem(
        &accepted_failure,
        "receipt records a document without a passing validation frontier",
    );
}

// Outer size, model provenance, defaults, and deterministic bytes.

#[test]
fn canonical_encoding_has_an_outer_byte_ceiling() {
    let mut receipt = healed_receipt();
    receipt.source_origin = "x".repeat(MAX_RECEIPT_BYTES + 1);
    let error = receipt.to_canonical_json().unwrap_err();
    assert!(matches!(error, ReceiptError::InvalidShape(_)));
    assert!(error.to_string().contains("encoded receipt exceeds"));
}

#[test]
fn receipt_analysis_identity_reuses_model_provenance_admission() {
    let identity = AnalysisIdentity {
        model: "open-model/briefing".to_owned(),
        model_revision: Some("sha-abcdef".to_owned()),
        request_fingerprint: Fingerprint::sha256(b"request"),
        response_fingerprint: Fingerprint::sha256(b"response"),
        queue_ms: Some(4),
        execute_ms: Some(900),
    };
    let baseline = serde_json::to_value(identity).unwrap();

    let mut blank_model = baseline.clone();
    blank_model["model"] = json!("   ");
    assert!(serde_json::from_value::<AnalysisIdentity>(blank_model).is_err());

    let mut oversized_model = baseline.clone();
    oversized_model["model"] = json!("x".repeat(257));
    assert!(serde_json::from_value::<AnalysisIdentity>(oversized_model).is_err());

    let mut multiline_model = baseline.clone();
    multiline_model["model"] = json!("model\nforged");
    assert!(serde_json::from_value::<AnalysisIdentity>(multiline_model).is_err());

    let mut oversized_revision = baseline;
    oversized_revision["model_revision"] = json!("x".repeat(129));
    assert!(serde_json::from_value::<AnalysisIdentity>(oversized_revision).is_err());
}

#[test]
fn receipts_without_a_heal_budget_receive_the_v1_default() {
    let mut value = serde_json::to_value(healed_receipt()).unwrap();
    value.as_object_mut().unwrap().remove("max_heal_rounds");

    let decoded: RunReceipt = serde_json::from_value(value).unwrap();
    assert_eq!(decoded.max_heal_rounds, DEFAULT_MAX_HEAL_ROUNDS);
}

#[test]
fn encoding_is_deterministic_for_the_same_run() {
    let receipt = healed_receipt();
    assert_eq!(
        receipt.to_canonical_json().unwrap(),
        receipt.to_canonical_json().unwrap()
    );
}

#[test]
fn the_receipt_never_contains_the_full_source_url() {
    let bytes = healed_receipt().to_canonical_json().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("https://www.wemakedevs.org/hackathons/scrape-verse"));
    assert!(text.contains("wemakedevs.org/hackathons"));
}

// Duration accounting and human narrative.

#[test]
fn total_recovery_time_sums_the_repair_phases() {
    let receipt = healed_receipt();
    // heal + approve + recollect + validate
    assert_eq!(
        receipt.durations.total_recovery_ms(),
        Some(413_000 + 52_000 + 29_000 + 4)
    );
    // A run that never healed has no recovery time to report.
    assert_eq!(RunDurations::default().total_recovery_ms(), None);
}

#[test]
fn every_duration_field_participates_in_incremental_updates() {
    // Keep every field explicit. Adding a phase should fail this test at
    // compile time until its merge behavior is consciously included.
    let mut accumulated = RunDurations {
        collect_ms: Some(1),
        validate_ms: None,
        heal_ms: Some(3),
        approve_ms: None,
        recollect_ms: Some(5),
        analysis_ms: None,
        narration_ms: Some(7),
        render_ms: None,
    };
    accumulated.merge_from(&RunDurations {
        collect_ms: None,
        validate_ms: Some(2),
        heal_ms: None,
        approve_ms: Some(4),
        recollect_ms: None,
        analysis_ms: Some(6),
        narration_ms: None,
        render_ms: Some(8),
    });

    assert_eq!(
        accumulated,
        RunDurations {
            collect_ms: Some(1),
            validate_ms: Some(2),
            heal_ms: Some(3),
            approve_ms: Some(4),
            recollect_ms: Some(5),
            analysis_ms: Some(6),
            narration_ms: Some(7),
            render_ms: Some(8),
        }
    );
}

#[test]
fn the_narrative_tells_the_before_failure_heal_success_story() {
    let lines = healed_receipt().narrative();
    let joined = lines.join("\n");
    assert!(joined.contains("LIVE"));
    assert!(joined.contains("REJECTED"));
    assert!(joined.contains("hardware_prize"));
    assert!(joined.contains("Self-healing requested"));
    assert!(joined.contains("APPROVED"));
    assert!(joined.contains("PASSED"));
    assert!(joined.contains("Total recovery time"));
}

#[test]
fn an_auto_approved_repair_says_so_out_loud() {
    let mut receipt = healed_receipt();
    receipt.approval.as_mut().unwrap().auto_approved = true;
    assert!(receipt
        .narrative()
        .join("\n")
        .contains("auto-approved, unattended"));
}

#[test]
fn an_unchanged_success_is_not_narrated_as_a_repair() {
    let mut receipt = healed_receipt();
    receipt.initial_validation = Some(passed_summary());
    receipt.heal_rounds = 0;
    receipt.approval = None;
    receipt.final_validation = None;
    receipt.durations = RunDurations::default();

    let narrative = receipt.narrative().join("\n");
    assert!(narrative.contains("First run passed with 3 record(s)"));
    assert!(!narrative.contains("Self-healing requested"));
    assert!(!narrative.contains("Repaired run"));
    assert!(!narrative.contains("Total recovery time"));
}

#[test]
fn rejected_and_unsuccessful_repairs_are_narrated_honestly() {
    let mut receipt = healed_receipt();
    receipt.approval.as_mut().unwrap().decision = ApprovalDecision::Reject;
    receipt.final_validation.as_mut().unwrap().status = ValidationStatus::Failed;

    let narrative = receipt.narrative().join("\n");
    assert!(narrative.contains("Repair REJECTED"));
    assert!(narrative.contains("Repaired run still failed"));
    assert!(!narrative.contains("Repaired run PASSED"));
}

#[test]
fn an_issue_code_explains_a_failure_without_field_names() {
    let mut receipt = healed_receipt();
    let initial = receipt.initial_validation.as_mut().unwrap();
    initial.failing_fields.clear();
    let expected_reason = initial.issue_codes[0].summary();

    assert!(receipt
        .narrative()
        .join("\n")
        .contains(&format!("First run REJECTED: {expected_reason}")));
}

#[test]
fn a_failure_without_diagnostics_uses_a_conservative_reason() {
    let mut receipt = healed_receipt();
    let initial = receipt.initial_validation.as_mut().unwrap();
    initial.failing_fields.clear();
    initial.issue_codes.clear();

    assert!(receipt
        .narrative()
        .join("\n")
        .contains("First run REJECTED: unusable output"));
}

#[test]
fn a_receipt_without_validation_still_identifies_its_producer_and_source() {
    let mut receipt = healed_receipt();
    receipt.initial_validation = None;
    receipt.final_validation = None;

    let narrative = receipt.narrative().join("\n");
    assert!(narrative.contains("Bright Data CLI 0.3.3 (npx)"));
    assert!(narrative.contains("Collector c_mpohus372o5tmid1jk"));
    assert!(narrative.contains("Source www.wemakedevs.org/hackathons"));
    assert!(!narrative.contains("First run"));
    assert!(!narrative.contains("Repaired run"));
}

#[test]
fn fixture_mode_is_labelled_unmistakably() {
    let mut receipt = healed_receipt();
    receipt.mode = RunMode::Fixture;
    assert!(receipt.narrative()[0].contains("FIXTURE"));
    assert!(receipt.narrative()[0].contains("no Bright Data call"));
}
