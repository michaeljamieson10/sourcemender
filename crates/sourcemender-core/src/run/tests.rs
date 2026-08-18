use super::*;
use crate::brightdata::BoundedPrompt;
use crate::contract::FieldName;
use crate::heal::{HealProposal, HealRequest};
use crate::issue::IssueCode;

fn at(value: &str) -> UtcTimestamp {
    UtcTimestamp::parse(value).unwrap()
}

fn url() -> SourceUrl {
    SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap()
}

fn collector() -> CollectorId {
    CollectorId::parse("c_mpohus372o5tmid1jk").unwrap()
}

fn unassigned_journal() -> RunJournal {
    RunJournal::new(
        RunId::parse("run-20260817-0001").unwrap(),
        "opportunity-hardware-grade",
        &url(),
        false,
        at("2026-08-17T12:00:00Z"),
    )
}

fn journal() -> RunJournal {
    let mut journal = unassigned_journal();
    journal.collector_id = Some(collector());
    journal
}

fn heal_request() -> HealRequest {
    HealRequest {
        collector_id: collector(),
        contract_id: "opportunity-hardware-grade".to_owned(),
        failing_fields: vec![FieldName::HardwarePrize],
        issue_codes: vec![IssueCode::ResearchFieldMissing],
        prompt: BoundedPrompt::heal_prompt("recover hardware_prize").unwrap(),
        verify_url: url(),
        requested_at: at("2026-08-17T12:01:00Z"),
    }
}

fn proposal(request: &HealRequest, response: &[u8]) -> HealProposal {
    HealProposal {
        collector_id: collector(),
        status: "awaiting_approval".to_owned(),
        next_step: None,
        response_fingerprint: Fingerprint::sha256(response),
        request_fingerprint: request.fingerprint(),
        proposed_at: at("2026-08-17T12:10:00Z"),
    }
}

/// Drive a journal to the point where a repair request awaits a proposal.
fn awaiting_proposal() -> (RunJournal, HealRequest) {
    let mut journal = journal();
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
    journal
        .transition(
            RunState::ValidationFailed,
            at("2026-08-17T12:00:31Z"),
            "hardware_prize missing",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
    let request = heal_request();
    journal
        .request_heal(&request, at("2026-08-17T12:01:00Z"))
        .unwrap();
    (journal, request)
}

/// Drive a journal to the point where a repair is awaiting approval.
fn awaiting_approval() -> (RunJournal, HealProposal) {
    let (mut journal, request) = awaiting_proposal();
    let proposal = proposal(&request, b"response-bytes");
    journal
        .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
        .unwrap();
    (journal, proposal)
}

/// Build a legal journal exactly at the event ceiling.
fn full_journal() -> RunJournal {
    // Two collection events plus 85 six-event repair cycles = 512.
    let mut journal = journal();
    journal.max_heal_rounds = 85;
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
    journal
        .transition(
            RunState::ValidationFailed,
            at("2026-08-17T12:00:31Z"),
            "failed",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
    let request = heal_request();
    let proposal = proposal(&request, b"response-bytes");
    for _ in 0..85 {
        journal
            .request_heal(&request, at("2026-08-17T12:10:00Z"))
            .unwrap();
        journal
            .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
            .unwrap();
        journal
            .approve(proposal.fingerprint(), at("2026-08-17T12:10:00Z"))
            .unwrap();
        journal
            .transition(
                RunState::Recollected,
                at("2026-08-17T12:10:00Z"),
                "reran",
                Some(Fingerprint::sha256(b"recollection")),
            )
            .unwrap();
        journal
            .transition(
                RunState::ValidationFailed,
                at("2026-08-17T12:10:00Z"),
                "still failed",
                Some(Fingerprint::sha256(b"recollection")),
            )
            .unwrap();
    }
    assert_eq!(journal.events.len(), MAX_JOURNAL_EVENTS);
    journal
}

// Lifecycle graph and content-identity policy.

#[test]
fn a_repair_can_never_be_applied_without_passing_through_approval() {
    // This is the load-bearing invariant of the whole feature.
    assert!(!RunState::ValidationFailed.allows(RunState::Recollected));
    assert!(!RunState::ValidationFailed.allows(RunState::HealApproved));
    assert!(!RunState::HealRequested.allows(RunState::HealApproved));
    assert!(!RunState::HealProposed.allows(RunState::HealApproved));
    assert!(RunState::AwaitingApproval.allows(RunState::HealApproved));
    assert!(RunState::HealApproved.allows(RunState::Recollected));
}

#[test]
fn generic_transitions_cannot_impersonate_content_bound_repair_operations() {
    let mut journal = journal();
    let collection = Fingerprint::sha256(b"collection");
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(collection),
        )
        .unwrap();
    journal
        .transition(
            RunState::ValidationFailed,
            at("2026-08-17T12:00:31Z"),
            "failed",
            Some(collection),
        )
        .unwrap();
    let request = heal_request();
    let identity = request.fingerprint();

    let before = journal.clone();
    assert_eq!(
        journal
            .transition(
                RunState::HealRequested,
                at("2026-08-17T12:01:00Z"),
                "pretend request",
                Some(identity),
            )
            .unwrap_err(),
        RunError::ContentBoundTransition {
            state: "heal_requested"
        }
    );
    assert_eq!(journal, before);

    journal
        .request_heal(&request, at("2026-08-17T12:01:00Z"))
        .unwrap();
    let before = journal.clone();
    assert_eq!(
        journal
            .transition(
                RunState::HealProposed,
                at("2026-08-17T12:10:00Z"),
                "pretend proposal",
                Some(identity),
            )
            .unwrap_err(),
        RunError::ContentBoundTransition {
            state: "heal_proposed"
        }
    );
    assert_eq!(journal, before);

    let proposal = proposal(&request, b"response-bytes");
    journal
        .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
        .unwrap();
    let before = journal.clone();
    for state in [RunState::HealApproved, RunState::HealRejected] {
        assert_eq!(
            journal
                .transition(
                    state,
                    at("2026-08-17T12:15:00Z"),
                    "pretend decision",
                    Some(proposal.fingerprint()),
                )
                .unwrap_err(),
            RunError::ContentBoundTransition {
                state: state.as_str()
            }
        );
        assert_eq!(journal, before);
    }
}

#[test]
fn live_transitions_require_the_same_evidence_identity_as_resume() {
    let mut journal = journal();
    let before = journal.clone();
    assert_eq!(
        journal
            .transition(RunState::Collected, at("2026-08-17T12:00:30Z"), "ran", None)
            .unwrap_err(),
        RunError::EventIdentityMissing { state: "collected" }
    );
    assert_eq!(journal, before, "a missing identity must be atomic");

    let collection = Fingerprint::sha256(b"collection");
    let mut unassigned = unassigned_journal();
    let before = unassigned.clone();
    assert_eq!(
        unassigned
            .transition(
                RunState::Collected,
                at("2026-08-17T12:00:30Z"),
                "ran",
                Some(collection),
            )
            .unwrap_err(),
        RunError::CollectorIdentityMissing { state: "collected" }
    );
    assert_eq!(unassigned, before, "an anonymous collection must be atomic");

    let mut pre_call_failure = unassigned_journal();
    pre_call_failure
        .transition(
            RunState::Exhausted,
            at("2026-08-17T12:00:30Z"),
            "collector could not start",
            None,
        )
        .unwrap();

    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(collection),
        )
        .unwrap();
    let before = journal.clone();
    assert_eq!(
        journal
            .transition(
                RunState::Validated,
                at("2026-08-17T12:00:31Z"),
                "passed",
                Some(Fingerprint::sha256(b"different collection")),
            )
            .unwrap_err(),
        RunError::ContinuedIdentityMismatch { state: "validated" }
    );
    assert_eq!(journal, before, "a switched identity must be atomic");

    journal
        .transition(
            RunState::Validated,
            at("2026-08-17T12:00:31Z"),
            "passed",
            Some(collection),
        )
        .unwrap();
}

#[test]
fn every_route_to_recollection_crosses_the_approval_boundary() {
    // Check the whole lifecycle graph, not just today's obvious direct
    // shortcuts. A future transition added anywhere in the table must not
    // create an indirect route around the operator decision.
    assert!(!path_exists_without(
        RunState::ValidationFailed,
        RunState::Recollected,
        RunState::AwaitingApproval,
    ));
    assert!(path_exists_without(
        RunState::ValidationFailed,
        RunState::Recollected,
        RunState::Exhausted,
    ));
}

fn path_exists_without(start: RunState, target: RunState, blocked: RunState) -> bool {
    let mut frontier = vec![start];
    let mut visited = Vec::new();

    while let Some(state) = frontier.pop() {
        if state == blocked || visited.contains(&state) {
            continue;
        }
        if state == target {
            return true;
        }
        visited.push(state);
        frontier.extend_from_slice(state.allowed_next());
    }
    false
}

#[test]
fn the_happy_path_never_touches_the_repair_states() {
    let mut journal = journal();
    let collection = Fingerprint::sha256(b"collection");
    for (state, moment, identity) in [
        (
            RunState::Collected,
            "2026-08-17T12:00:30Z",
            Some(collection),
        ),
        (
            RunState::Validated,
            "2026-08-17T12:00:31Z",
            Some(collection),
        ),
        (
            RunState::Accepted,
            "2026-08-17T12:00:32Z",
            Some(Fingerprint::sha256(b"document")),
        ),
        (
            RunState::Analyzed,
            "2026-08-17T12:02:00Z",
            Some(Fingerprint::sha256(b"analysis")),
        ),
        (RunState::Produced, "2026-08-17T12:09:00Z", None),
    ] {
        journal
            .transition(state, at(moment), "step", identity)
            .unwrap();
    }
    assert_eq!(journal.state, RunState::Produced);
    assert!(journal.state.is_terminal());
    assert_eq!(journal.heal_rounds, 0);
    assert!(journal.pending_approval.is_none());
}

// Generic transition admission and event safety.

#[test]
fn an_illegal_transition_is_refused_with_both_state_names() {
    let mut journal = journal();
    let error = journal
        .transition(RunState::Produced, at("2026-08-17T12:00:30Z"), "skip", None)
        .unwrap_err();
    assert_eq!(
        error,
        RunError::InvalidTransition {
            from: "prepared",
            to: "produced"
        }
    );
    assert_eq!(journal.state, RunState::Prepared);
}

#[test]
fn a_transition_cannot_move_the_durable_timeline_backward() {
    let mut journal = journal();
    let collection = Fingerprint::sha256(b"collection");
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(collection),
        )
        .unwrap();
    let before = journal.clone();

    let error = journal
        .transition(
            RunState::Validated,
            at("2026-08-17T12:00:29Z"),
            "backdated verdict",
            None,
        )
        .unwrap_err();

    assert_eq!(
        error,
        RunError::NonMonotonicTime {
            previous: at("2026-08-17T12:00:30Z"),
            next: at("2026-08-17T12:00:29Z"),
        }
    );
    assert_eq!(journal, before, "a refused timestamp must be atomic");

    journal
        .transition(
            RunState::Validated,
            at("2026-08-17T12:00:30Z"),
            "same-second verdict",
            Some(collection),
        )
        .unwrap();
}

#[test]
fn event_detail_is_bounded_before_a_transition_mutates_the_journal() {
    let mut journal = journal();
    let before = journal.clone();
    let detail = "x".repeat(MAX_JOURNAL_EVENT_DETAIL_CHARS + 1);

    assert_eq!(
        journal
            .transition(
                RunState::Collected,
                at("2026-08-17T12:00:30Z"),
                &detail,
                None,
            )
            .unwrap_err(),
        RunError::EventDetailTooLong {
            actual: MAX_JOURNAL_EVENT_DETAIL_CHARS + 1,
            max: MAX_JOURNAL_EVENT_DETAIL_CHARS,
        }
    );
    assert_eq!(journal, before, "an oversized explanation must be atomic");
}

#[test]
fn event_detail_is_one_canonical_operator_line() {
    for detail in ["", "two\nlines", "two  spaces", "terminal\u{1b}[2J"] {
        let mut journal = journal();
        let before = journal.clone();

        assert_eq!(
            journal
                .transition(
                    RunState::Collected,
                    at("2026-08-17T12:00:30Z"),
                    detail,
                    None,
                )
                .unwrap_err(),
            RunError::EventDetailNonCanonical
        );
        assert_eq!(journal, before, "a refused explanation must be atomic");
    }
}

#[test]
fn event_detail_cannot_persist_private_paths_or_credentials() {
    for (detail, expected) in [
        (
            "/home/operator/private/collector.json".to_owned(),
            RunError::EventDetailPrivatePath,
        ),
        (
            format!("worker returned {}{}", "sk-live", "A".repeat(16)),
            RunError::EventDetailSecret,
        ),
    ] {
        let mut journal = journal();
        let before = journal.clone();
        assert_eq!(
            journal
                .transition(
                    RunState::Collected,
                    at("2026-08-17T12:00:30Z"),
                    &detail,
                    None,
                )
                .unwrap_err(),
            expected
        );
        assert_eq!(journal, before);
    }

    let public_slug = "source https://example.com/news/sk-group-and-nvidia";
    let mut journal = journal();
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            public_slug,
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
}

// Repair request, proposal, and human-decision binding.

#[test]
fn a_run_stops_at_the_approval_boundary_by_default() {
    let (journal, _) = awaiting_approval();
    assert_eq!(journal.state, RunState::AwaitingApproval);
    assert!(journal.state.is_paused());
    assert!(journal.pending_approval.is_some());
}

#[test]
fn a_repair_request_must_belong_to_the_current_run() {
    let mut prepared = journal();
    prepared.collector_id = Some(collector());
    let collection = Fingerprint::sha256(b"collection");
    prepared
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(collection),
        )
        .unwrap();
    prepared
        .transition(
            RunState::ValidationFailed,
            at("2026-08-17T12:00:31Z"),
            "failed",
            Some(collection),
        )
        .unwrap();

    let mut requests = Vec::new();
    let mut wrong_contract = heal_request();
    wrong_contract.contract_id = "opportunity-baseline".to_owned();
    requests.push(wrong_contract);

    let mut wrong_source = heal_request();
    wrong_source.verify_url = SourceUrl::parse("https://example.com/other").unwrap();
    requests.push(wrong_source);

    let mut wrong_collector = heal_request();
    wrong_collector.collector_id = CollectorId::parse("c_anothercollector01").unwrap();
    requests.push(wrong_collector);

    let mut future = heal_request();
    future.requested_at = at("2026-08-17T12:01:01Z");
    requests.push(future);

    for request in requests {
        let mut journal = prepared.clone();
        assert!(matches!(
            journal
                .request_heal(&request, at("2026-08-17T12:01:00Z"))
                .unwrap_err(),
            RunError::HealRequestMismatch { .. }
        ));
        assert_eq!(journal, prepared, "a refused request must be atomic");
    }
}

#[test]
fn a_proposal_must_answer_the_recorded_request_and_collector() {
    let (mut journal, request) = awaiting_proposal();
    let before = journal.clone();

    let mut wrong_request = proposal(&request, b"response-bytes");
    wrong_request.request_fingerprint = Fingerprint::sha256(b"another request");
    assert!(matches!(
        journal
            .propose_heal(&wrong_request, at("2026-08-17T12:10:00Z"))
            .unwrap_err(),
        RunError::ProposalRequestMismatch { .. }
    ));
    assert_eq!(journal, before, "a refused proposal must be atomic");

    let mut wrong_collector = proposal(&request, b"response-bytes");
    wrong_collector.collector_id = CollectorId::parse("c_anothercollector01").unwrap();
    assert!(matches!(
        journal
            .propose_heal(&wrong_collector, at("2026-08-17T12:10:00Z"))
            .unwrap_err(),
        RunError::ProposalCollectorMismatch { .. }
    ));
    assert_eq!(journal, before, "a refused proposal must be atomic");
}

#[test]
fn a_proposal_must_follow_its_request_and_precede_admission() {
    let (prepared, request) = awaiting_proposal();
    let mut proposals = Vec::new();

    let mut before_request = proposal(&request, b"response-bytes");
    before_request.proposed_at = at("2026-08-17T12:00:59Z");
    proposals.push(before_request);

    let mut after_admission = proposal(&request, b"response-bytes");
    after_admission.proposed_at = at("2026-08-17T12:10:01Z");
    proposals.push(after_admission);

    for proposal in proposals {
        let mut journal = prepared.clone();
        assert!(matches!(
            journal
                .propose_heal(&proposal, at("2026-08-17T12:10:00Z"))
                .unwrap_err(),
            RunError::ProposalTimeMismatch { .. }
        ));
        assert_eq!(journal, prepared, "a refused proposal must be atomic");
    }
}

#[test]
fn a_proposal_with_unsafe_presentation_text_is_refused_atomically() {
    let (mut journal, request) = awaiting_proposal();
    let before = journal.clone();

    let mut unsafe_status = proposal(&request, b"response-bytes");
    unsafe_status.status = "awaiting\napproval".to_owned();
    assert_eq!(
        journal
            .propose_heal(&unsafe_status, at("2026-08-17T12:10:00Z"))
            .unwrap_err(),
        RunError::InvalidProposalText {
            field: "status",
            max: crate::heal::proposal::MAX_PROPOSAL_STATUS_CHARS,
        }
    );
    assert_eq!(journal, before);

    let mut long_hint = proposal(&request, b"response-bytes");
    long_hint.next_step = Some("x".repeat(crate::heal::proposal::MAX_PROPOSAL_NEXT_STEP_CHARS + 1));
    assert!(matches!(
        journal
            .propose_heal(&long_hint, at("2026-08-17T12:10:00Z"))
            .unwrap_err(),
        RunError::InvalidProposalText {
            field: "next_step",
            ..
        }
    ));
    assert_eq!(journal, before);
}

#[test]
fn approval_must_match_the_proposal_that_was_reviewed() {
    let (mut journal, proposal) = awaiting_approval();
    let stale = Fingerprint::sha256(b"a proposal from an earlier run");
    let error = journal
        .approve(stale, at("2026-08-17T12:15:00Z"))
        .unwrap_err();
    assert!(matches!(error, RunError::StaleApproval { .. }));
    // The refusal must not have moved the run.
    assert_eq!(journal.state, RunState::AwaitingApproval);
    assert!(journal.pending_approval.is_some());

    let pending_collector_buffer = journal
        .pending_approval
        .as_ref()
        .unwrap()
        .collector_id
        .as_str()
        .as_ptr();
    let approved = journal
        .approve(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
        .unwrap();
    assert_eq!(journal.state, RunState::HealApproved);
    assert!(journal.pending_approval.is_none());
    let decision = journal.events.last().expect("approval appends one event");
    assert_eq!(decision.state, RunState::HealApproved);
    assert_eq!(decision.detail, "operator approved the proposed repair");
    assert_eq!(
        approved.collector_id.as_str().as_ptr(),
        pending_collector_buffer
    );
}

#[test]
fn a_changed_collector_state_invalidates_a_pending_approval() {
    let (mut journal, _) = awaiting_approval();
    // Bright Data re-proposed against different response bytes.
    let replacement = proposal(&heal_request(), b"different-response-bytes");
    let error = journal
        .approve(replacement.fingerprint(), at("2026-08-17T12:16:00Z"))
        .unwrap_err();
    assert!(matches!(error, RunError::StaleApproval { .. }));
}

#[test]
fn rejecting_a_repair_ends_the_run_without_changing_the_collector() {
    let (mut journal, proposal) = awaiting_approval();
    journal
        .reject(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
        .unwrap();
    assert_eq!(journal.state, RunState::HealRejected);
    assert!(journal.state.is_terminal());
    assert!(journal.pending_approval.is_none());
    let decision = journal.events.last().expect("rejection appends one event");
    assert_eq!(decision.state, RunState::HealRejected);
    assert_eq!(decision.detail, "operator rejected the proposed repair");
}

#[test]
fn approving_when_nothing_is_pending_is_refused() {
    let mut journal = journal();
    let error = journal
        .approve(Fingerprint::sha256(b"x"), at("2026-08-17T12:15:00Z"))
        .unwrap_err();
    assert_eq!(error, RunError::NoPendingApproval);
}

// Repair budgets and atomic accounting.

#[test]
fn the_repair_budget_is_one_round_by_default_and_is_enforced() {
    let (mut journal, proposal) = awaiting_approval();
    assert_eq!(journal.heal_rounds, 1);
    assert!(!journal.can_heal_again());

    journal
        .approve(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
        .unwrap();
    let recollection = Fingerprint::sha256(b"recollection");
    journal
        .transition(
            RunState::Recollected,
            at("2026-08-17T12:16:00Z"),
            "reran",
            Some(recollection),
        )
        .unwrap();
    journal
        .transition(
            RunState::ValidationFailed,
            at("2026-08-17T12:16:01Z"),
            "still missing",
            Some(recollection),
        )
        .unwrap();

    // A second repair must be refused rather than looping.
    let error = journal
        .request_heal(&heal_request(), at("2026-08-17T12:17:00Z"))
        .unwrap_err();
    assert_eq!(error, RunError::HealRoundsExhausted { max: 1 });
    assert_eq!(journal.heal_rounds, 1);
}

#[test]
fn a_refused_repair_request_never_spends_a_round() {
    let request = heal_request();

    let mut wrong_state = journal();
    let before = wrong_state.clone();
    assert!(matches!(
        wrong_state
            .request_heal(&request, at("2026-08-17T12:01:00Z"))
            .unwrap_err(),
        RunError::InvalidTransition { .. }
    ));
    assert_eq!(wrong_state, before);

    let mut full = full_journal();
    full.max_heal_rounds += 1;
    let before = full.clone();
    assert_eq!(
        full.request_heal(&request, at("2026-08-17T12:10:00Z"))
            .unwrap_err(),
        RunError::JournalFull
    );
    assert_eq!(full, before);
}

#[test]
fn a_raised_budget_permits_exactly_that_many_rounds() {
    let (mut journal, proposal) = awaiting_approval();
    journal.max_heal_rounds = 2;
    assert!(journal.can_heal_again());
    journal
        .approve(proposal.fingerprint(), at("2026-08-17T12:15:00Z"))
        .unwrap();
    let recollection = Fingerprint::sha256(b"recollection");
    journal
        .transition(
            RunState::Recollected,
            at("2026-08-17T12:16:00Z"),
            "reran",
            Some(recollection),
        )
        .unwrap();
    journal
        .transition(
            RunState::ValidationFailed,
            at("2026-08-17T12:16:01Z"),
            "still missing",
            Some(recollection),
        )
        .unwrap();
    journal
        .request_heal(&heal_request(), at("2026-08-17T12:17:00Z"))
        .unwrap();
    assert_eq!(journal.heal_rounds, 2);
    assert!(!journal.can_heal_again());
}

// Durable replay and independent-field tamper resistance.

#[test]
fn the_journal_survives_a_round_trip_so_a_run_can_resume() {
    let (journal, proposal) = awaiting_approval();
    let encoded = serde_json::to_vec(&journal).unwrap();
    let mut restored: RunJournal = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(restored, journal);
    assert_eq!(restored.state, RunState::AwaitingApproval);
    // The approval still matches after the interruption.
    restored
        .approve(proposal.fingerprint(), at("2026-08-17T13:00:00Z"))
        .unwrap();
    assert_eq!(restored.state, RunState::HealApproved);
}

#[test]
fn resume_requires_a_collector_identity_after_the_first_collection() {
    let mut journal = journal();
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();

    let mut encoded = serde_json::to_value(&journal).unwrap();
    encoded["collector_id"] = serde_json::Value::Null;
    let error = serde_json::from_value::<RunJournal>(encoded).unwrap_err();

    assert!(error
        .to_string()
        .contains("collector activity has no collector identity"));
}

#[test]
fn resume_requires_the_first_collection_payload_identity() {
    let mut journal = journal();
    journal.collector_id = Some(collector());
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();

    let mut encoded = serde_json::to_value(&journal).unwrap();
    encoded["events"][0]["fingerprint"] = serde_json::Value::Null;
    let error = serde_json::from_value::<RunJournal>(encoded).unwrap_err();

    assert!(error
        .to_string()
        .contains("content-bearing event is missing its content identity"));
}

#[test]
fn resume_rejects_independently_edited_journal_fields() {
    let (journal, proposal) = awaiting_approval();
    let baseline = serde_json::to_value(&journal).unwrap();
    let mut cases = Vec::new();

    let mut schema = baseline.clone();
    schema["schema_version"] = serde_json::json!("sourcemender.research-run.v999");
    cases.push((schema, "schema version"));

    let mut oversized_schema = baseline.clone();
    oversized_schema["schema_version"] = serde_json::json!("x".repeat(129));
    cases.push((oversized_schema, "schema version"));

    let mut unsafe_schema = baseline.clone();
    unsafe_schema["schema_version"] = serde_json::json!("run\u{1b}[2J.v1");
    cases.push((unsafe_schema, "schema version"));

    let mut over_budget = baseline.clone();
    over_budget["max_heal_rounds"] = serde_json::json!(0);
    cases.push((over_budget, "repair rounds exceed"));

    let mut sequence = baseline.clone();
    sequence["events"][0]["sequence"] = serde_json::json!(7);
    cases.push((sequence, "sequence numbers"));

    let mut illegal_transition = baseline.clone();
    illegal_transition["events"][0]["state"] = serde_json::json!("produced");
    cases.push((illegal_transition, "illegal state transition"));

    let mut state = baseline.clone();
    state["state"] = serde_json::json!("produced");
    cases.push((state, "final event"));

    let mut timestamp = baseline.clone();
    timestamp["events"][1]["at"] = serde_json::json!("2026-08-17T11:59:00Z");
    cases.push((timestamp, "timestamps move backward"));

    let mut updated_at = baseline.clone();
    updated_at["updated_at"] = serde_json::json!("2026-08-17T12:09:59Z");
    cases.push((updated_at, "updated_at"));

    let mut rounds = baseline.clone();
    rounds["heal_rounds"] = serde_json::json!(0);
    cases.push((rounds, "round count"));

    let mut missing_collector = baseline.clone();
    missing_collector["collector_id"] = serde_json::Value::Null;
    cases.push((missing_collector, "no collector identity"));

    let mut missing_identity = baseline.clone();
    missing_identity["events"][2]["fingerprint"] = serde_json::Value::Null;
    cases.push((missing_identity, "missing its content identity"));

    let mut changed_verdict_identity = baseline.clone();
    changed_verdict_identity["events"][1]["fingerprint"] =
        serde_json::json!(Fingerprint::sha256(b"another collection"));
    cases.push((changed_verdict_identity, "changes the content identity"));

    let mut pending = baseline.clone();
    pending["pending_approval"] = serde_json::Value::Null;
    cases.push((pending, "no pending proposal"));

    let mut other_collector = baseline.clone();
    other_collector["pending_approval"]["collector_id"] = serde_json::json!("c_sourcemenderdemo01");
    cases.push((other_collector, "different collector"));

    let mut proposal_outside_run = baseline.clone();
    proposal_outside_run["pending_approval"]["proposed_at"] =
        serde_json::json!("2026-08-17T11:59:59Z");
    cases.push((proposal_outside_run, "outside the journal"));

    let mut different_proposal = baseline.clone();
    different_proposal["pending_approval"]["proposal_fingerprint"] =
        serde_json::json!(Fingerprint::sha256(b"other proposal"));
    cases.push((different_proposal, "does not match the final event"));

    let mut different_request = baseline.clone();
    different_request["pending_approval"]["request_fingerprint"] =
        serde_json::json!(Fingerprint::sha256(b"other request"));
    cases.push((different_request, "does not match its repair request"));

    let mut early_proposal = baseline.clone();
    early_proposal["pending_approval"]["proposed_at"] = serde_json::json!("2026-08-17T12:00:59Z");
    cases.push((early_proposal, "predates its repair request"));

    let mut pending_outside_state = journal.clone();
    let pending_approval = pending_outside_state.pending_approval.clone();
    pending_outside_state
        .approve(proposal.fingerprint(), at("2026-08-17T12:10:00Z"))
        .unwrap();
    pending_outside_state.pending_approval = pending_approval;
    cases.push((
        serde_json::to_value(pending_outside_state).unwrap(),
        "pending outside the approval state",
    ));

    let mut private_detail = baseline.clone();
    private_detail["events"][0]["detail"] =
        serde_json::json!("read /home/operator/private/collector.json");
    cases.push((private_detail, "private absolute path"));

    let mut unknown = baseline;
    unknown["operator_note"] = serde_json::json!("not part of v1");
    cases.push((unknown, "unknown field"));

    let mut unknown_event = serde_json::to_value(&journal).unwrap();
    unknown_event["events"][0]["operator_note"] = serde_json::json!("not part of v1");
    cases.push((unknown_event, "unknown field"));

    let mut unknown_approval = serde_json::to_value(&journal).unwrap();
    unknown_approval["pending_approval"]["operator_note"] = serde_json::json!("not part of v1");
    cases.push((unknown_approval, "unknown field"));

    for (encoded, expected) in cases {
        let error = serde_json::from_value::<RunJournal>(encoded).unwrap_err();
        assert!(
            error.to_string().contains(expected),
            "expected {expected:?} in {error}"
        );
    }
}

// Journal bounds, state metadata, and stable run identity.

#[test]
fn the_journal_records_no_private_path_and_no_full_source_url() {
    let (journal, _) = awaiting_approval();
    let encoded = String::from_utf8(serde_json::to_vec(&journal).unwrap()).unwrap();
    assert!(!encoded.contains("/home/"));
    assert!(encoded.contains("wemakedevs.org/hackathons"));
    // The origin is kept for recognisability; the full URL is not.
    assert!(!encoded.contains("https://www.wemakedevs.org/hackathons/scrape-verse"));
}

#[test]
fn the_event_log_is_bounded() {
    let mut journal = journal();
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
    // Fill the log with legal self-referential churn.
    journal.events.resize(
        MAX_JOURNAL_EVENTS,
        RunEvent {
            sequence: 0,
            state: RunState::Collected,
            at: at("2026-08-17T12:00:30Z"),
            detail: "filler".to_owned(),
            fingerprint: None,
        },
    );
    let error = journal
        .transition(RunState::Validated, at("2026-08-17T12:00:31Z"), "ok", None)
        .unwrap_err();
    assert_eq!(error, RunError::JournalFull);
}

#[test]
fn an_oversized_persisted_event_log_is_refused_on_resume() {
    let mut journal = full_journal();
    journal.events.push(RunEvent {
        sequence: u32::try_from(MAX_JOURNAL_EVENTS).unwrap(),
        state: RunState::HealRequested,
        at: at("2026-08-17T12:10:00Z"),
        detail: "one event too many".to_owned(),
        fingerprint: Some(Fingerprint::sha256(b"request")),
    });

    let encoded = serde_json::to_vec(&journal).unwrap();
    let error = serde_json::from_slice::<RunJournal>(&encoded).unwrap_err();
    assert!(error.to_string().contains("512-event limit"));

    journal.events.pop();
    let encoded = serde_json::to_vec(&journal).unwrap();
    assert_eq!(
        serde_json::from_slice::<RunJournal>(&encoded)
            .unwrap()
            .events
            .len(),
        MAX_JOURNAL_EVENTS
    );
}

#[test]
fn an_oversized_persisted_event_detail_is_refused_on_resume() {
    let mut journal = journal();
    journal.collector_id = Some(collector());
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "x".repeat(MAX_JOURNAL_EVENT_DETAIL_CHARS),
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
    journal.events[0].detail.push('x');
    let encoded = serde_json::to_vec(&journal).unwrap();

    let error = serde_json::from_slice::<RunJournal>(&encoded).unwrap_err();
    assert!(error.to_string().contains("event detail"));

    journal.events[0]
        .detail
        .truncate(MAX_JOURNAL_EVENT_DETAIL_CHARS);
    let encoded = serde_json::to_vec(&journal).unwrap();
    assert!(serde_json::from_slice::<RunJournal>(&encoded).is_ok());
}

#[test]
fn a_noncanonical_persisted_event_detail_is_refused_on_resume() {
    let mut journal = journal();
    journal.collector_id = Some(collector());
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "collector returned data",
            Some(Fingerprint::sha256(b"collection")),
        )
        .unwrap();
    journal.events[0].detail = "collector\nforged a second line".to_owned();

    let encoded = serde_json::to_vec(&journal).unwrap();
    let error = serde_json::from_slice::<RunJournal>(&encoded).unwrap_err();

    assert!(error.to_string().contains("one nonempty printable line"));
}

#[test]
fn proposal_recording_is_atomic_at_the_event_limit() {
    let mut journal = journal();
    let collection = Fingerprint::sha256(b"collection");
    journal
        .transition(
            RunState::Collected,
            at("2026-08-17T12:00:30Z"),
            "ran",
            Some(collection),
        )
        .unwrap();
    journal
        .transition(
            RunState::ValidationFailed,
            at("2026-08-17T12:00:31Z"),
            "hardware_prize missing",
            Some(collection),
        )
        .unwrap();
    let request = heal_request();
    journal
        .request_heal(&request, at("2026-08-17T12:01:00Z"))
        .unwrap();
    journal.events.resize(
        MAX_JOURNAL_EVENTS - 1,
        RunEvent {
            sequence: 0,
            state: RunState::HealRequested,
            at: at("2026-08-17T12:01:00Z"),
            detail: "filler".to_owned(),
            fingerprint: None,
        },
    );
    let before = journal.clone();

    let error = journal
        .propose_heal(
            &proposal(&request, b"response-bytes"),
            at("2026-08-17T12:10:00Z"),
        )
        .unwrap_err();

    assert_eq!(error, RunError::JournalFull);
    assert_eq!(journal, before, "a refused proposal must change no state");
}

#[test]
fn terminal_states_have_no_successors() {
    for state in RunState::all() {
        assert_eq!(
            state.is_terminal(),
            state.allowed_next().is_empty(),
            "terminality must be derived from the graph for {state:?}"
        );
    }
}

#[test]
fn every_state_reads_as_plain_language_for_the_demo() {
    let (journal, _) = awaiting_approval();
    let lines = journal.progress_lines();
    assert_eq!(lines.len(), journal.events.len());
    assert!(lines[0].starts_with("[1/"));
    assert!(lines
        .iter()
        .any(|line| line.contains("Waiting for your approval")));
}

#[test]
fn progress_label_capitalization_handles_empty_and_unicode_text() {
    assert_eq!(capitalize(""), "");
    assert_eq!(capitalize("waiting for approval"), "Waiting for approval");
    assert_eq!(capitalize("ßeta"), "SSeta");
}

#[test]
fn every_state_has_stable_wire_text_and_human_text() {
    assert_eq!(RunState::all().len(), 14);
    for state in RunState::all() {
        assert_eq!(
            serde_json::to_string(state).unwrap(),
            format!("\"{}\"", state.as_str())
        );
        assert!(!state.summary().trim().is_empty());
        assert!(state
            .allowed_next()
            .iter()
            .all(|next| RunState::all().contains(next)));
    }
}

#[test]
fn state_rows_own_human_pause_and_content_identity_policy() {
    for state in RunState::all() {
        assert_eq!(state.is_paused(), *state == RunState::AwaitingApproval);
        assert_eq!(
            state.requires_event_identity(),
            matches!(
                state,
                RunState::Collected
                    | RunState::ValidationFailed
                    | RunState::HealRequested
                    | RunState::HealProposed
                    | RunState::AwaitingApproval
                    | RunState::HealApproved
                    | RunState::HealRejected
                    | RunState::Recollected
                    | RunState::Validated
                    | RunState::Accepted
                    | RunState::Analyzed
            )
        );
        assert_eq!(
            state.continues_previous_identity(),
            matches!(
                state,
                RunState::ValidationFailed
                    | RunState::AwaitingApproval
                    | RunState::HealApproved
                    | RunState::HealRejected
                    | RunState::Validated
            )
        );
        assert_eq!(
            state.requires_content_identity(),
            matches!(
                state,
                RunState::HealRequested
                    | RunState::HealProposed
                    | RunState::AwaitingApproval
                    | RunState::HealApproved
                    | RunState::HealRejected
            )
        );
    }
}

#[test]
fn run_ids_reject_path_shaped_text() {
    assert!(RunId::parse("run-20260817-0001").is_ok());
    assert_eq!(
        RunId::parse("  run-20260817-0001  ").unwrap().as_str(),
        "run-20260817-0001"
    );
    assert!(RunId::parse("../escape").is_err());
    assert_eq!(
        RunId::parse("  ../escape  ").unwrap_err(),
        RunError::InvalidRunId {
            value: "../escape".to_owned()
        }
    );
    assert!(RunId::parse("run/nested").is_err());
    assert!(RunId::parse("short").is_err());
    assert!(RunId::parse("-leading-dash-is-flag-shaped").is_err());
}

#[test]
fn run_ids_offer_standard_text_interfaces() {
    let run_id: RunId = "run-20260817-0001".parse().unwrap();
    let encoded = serde_json::to_string(&run_id).unwrap();
    let decoded: RunId = serde_json::from_str(&encoded).unwrap();

    assert_eq!(run_id.to_string(), run_id.as_ref());
    assert_eq!(decoded, run_id);
    assert_eq!(encoded, r#""run-20260817-0001""#);
}
