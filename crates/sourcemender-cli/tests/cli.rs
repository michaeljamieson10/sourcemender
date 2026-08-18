//! End-to-end `sourcemender signal` behaviour, offline.
//!
//! These drive the real binary through the whole failure → repair → success
//! sequence using checked-in fixtures, so the flow the demo depends on is
//! covered without a network, a Bright Data account, or a credit.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn sourcemender() -> Command {
    Command::new(env!("CARGO_BIN_EXE_sourcemender"))
}

fn fixtures_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../sourcemender-core/fixtures")
        .canonicalize()
        .expect("the research fixtures ship with the repository")
}

/// A project wired for fixture mode with a collector already configured.
fn project() -> tempfile::TempDir {
    let temporary = tempfile::tempdir().unwrap();
    let fixtures = temporary.path().join("fixtures");
    fs::create_dir_all(&fixtures).unwrap();
    for entry in fs::read_dir(fixtures_source()).unwrap() {
        let entry = entry.unwrap();
        if entry.path().extension().is_some_and(|ext| ext == "json") {
            fs::copy(entry.path(), fixtures.join(entry.file_name())).unwrap();
        }
    }
    let output = signal(
        temporary.path(),
        &[
            "init",
            "--url",
            "https://www.wemakedevs.org/hackathons/scrape-verse",
            "--contract",
            "opportunity-hardware-grade",
            "--collector",
            "c_sourcemenderdemo01",
            "--fixtures",
            "fixtures",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    temporary
}

fn signal(project: &Path, args: &[&str]) -> Output {
    let mut command = sourcemender();
    command.arg("signal");
    command.args(args);
    command.args(["--project-dir", &project.display().to_string()]);
    command.output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn receipt(project: &Path) -> Value {
    let runs = project.join("sourcemender/signal/runs");
    let mut directories: Vec<PathBuf> = fs::read_dir(runs)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    directories.sort();
    let path = directories.last().unwrap().join("receipt.json");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

// --- the demo sequence ----------------------------------------------------

#[test]
fn a_rejected_collection_names_the_missing_fields_and_refuses_to_continue() {
    let project = project();
    let output = signal(project.path(), &["collect"]);

    // Exit 4 is the dedicated "validation rejected" code, distinct from a crash.
    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("REJECTED"));
    assert!(text.contains("hardware_prize"));
    assert!(text.contains("RESEARCH_FIELD_MISSING"));
    assert!(text.contains("Nothing downstream will see this data"));
}

#[test]
fn healing_stops_at_the_approval_boundary_and_applies_nothing() {
    let project = project();
    signal(project.path(), &["collect"]);
    let output = signal(project.path(), &["heal", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(report["state"], "awaiting_approval");
    assert_eq!(report["requires_approval"], Value::Bool(true));
    assert_eq!(report["brightdata_status"], "awaiting_approval");
    assert!(report["proposal_fingerprint"].as_str().unwrap().len() == 64);
}

#[test]
fn the_repaired_collection_passes_the_same_contract() {
    let project = project();
    signal(project.path(), &["collect"]);
    signal(project.path(), &["heal"]);
    let output = signal(project.path(), &["approve"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("PASSED"));

    let receipt = receipt(project.path());
    assert_eq!(receipt["initial_validation"]["status"], "failed");
    assert_eq!(receipt["final_validation"]["status"], "passed");
    // Schema stability is the promise downstream stages rely on.
    assert_eq!(
        receipt["initial_validation"]["contract_id"],
        receipt["final_validation"]["contract_id"]
    );
    assert_eq!(receipt["heal_rounds"], 1);
    assert_eq!(receipt["approval"]["decision"], "approve");
    assert_eq!(receipt["approval"]["auto_approved"], Value::Bool(false));
    // The approval is bound to the proposal that was reviewed.
    assert_eq!(
        receipt["approval"]["proposal_fingerprint"],
        receipt["heal_proposal_fingerprint"]
    );
}

#[test]
fn the_whole_evidence_trail_is_persisted() {
    let project = project();
    signal(project.path(), &["collect"]);
    signal(project.path(), &["heal"]);
    signal(project.path(), &["approve"]);

    let runs = project.path().join("sourcemender/signal/runs");
    let run = fs::read_dir(&runs).unwrap().next().unwrap().unwrap().path();
    for name in [
        "journal.json",
        "collect-1.json",
        "validation-1.json",
        "heal-request.json",
        "heal-response.json",
        "heal-proposal.json",
        "approval.json",
        "collect-2.json",
        "validation-2.json",
        "document.json",
        "receipt.json",
    ] {
        assert!(run.join(name).is_file(), "{name} was not persisted");
    }
}

// --- honesty --------------------------------------------------------------

#[test]
fn a_fixture_run_never_claims_to_be_a_live_bright_data_call() {
    let project = project();
    signal(project.path(), &["collect"]);
    signal(project.path(), &["heal"]);
    signal(project.path(), &["approve"]);

    assert_eq!(receipt(project.path())["mode"], "fixture");
    let status = signal(project.path(), &["status"]);
    assert!(stdout(&status).contains("FIXTURE"));
    assert!(stdout(&status).contains("no Bright Data call"));
}

#[test]
fn no_receipt_leaks_a_private_path_or_the_full_source_url() {
    let project = project();
    signal(project.path(), &["collect"]);
    signal(project.path(), &["heal"]);
    signal(project.path(), &["approve"]);

    let text = serde_json::to_string(&receipt(project.path())).unwrap();
    assert!(!text.contains("/home/"));
    assert!(!text.contains("/tmp/"));
    // The recognisable origin is kept; the exact URL is not.
    assert!(text.contains("wemakedevs.org/hackathons"));
    assert!(!text.contains("https://www.wemakedevs.org/hackathons/scrape-verse"));
}

// --- refusals -------------------------------------------------------------

#[test]
fn approval_accepts_the_sync_flag_its_recollection_reads() {
    let project = project();
    signal(project.path(), &["collect"]);
    signal(project.path(), &["heal"]);
    let output = signal(project.path(), &["approve", "--sync", "--json"]);
    assert!(
        output.status.success(),
        "approve rejected a flag its own re-collection consults: {}",
        stderr(&output)
    );
}

#[test]
fn a_proposal_edited_after_review_is_refused_at_approval_time() {
    let project = project();
    signal(project.path(), &["collect"]);
    signal(project.path(), &["heal"]);

    // Stand in for Bright Data having re-proposed while the run was paused.
    let runs = project.path().join("sourcemender/signal/runs");
    let run = fs::read_dir(&runs).unwrap().next().unwrap().unwrap().path();
    let path = run.join("heal-proposal.json");
    let mut proposal: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    proposal["status"] = Value::String("done".to_owned());
    fs::write(&path, serde_json::to_vec_pretty(&proposal).unwrap()).unwrap();

    let output = signal(project.path(), &["approve"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("no longer matches"),
        "{}",
        stderr(&output)
    );
    assert!(
        !run.join("approval.json").exists(),
        "nothing may be approved after a refusal"
    );
}

#[test]
fn approving_without_a_pending_repair_is_refused() {
    let project = project();
    signal(project.path(), &["collect"]);
    let output = signal(project.path(), &["approve"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("no repair awaiting approval"));
}

#[test]
fn healing_a_run_that_was_never_rejected_is_refused() {
    let project = project();
    // The baseline contract accepts the first fixture, so nothing is broken.
    let output = signal(
        project.path(),
        &[
            "init",
            "--url",
            "https://example.com/events",
            "--contract",
            "opportunity-baseline",
            "--collector",
            "c_sourcemenderdemo01",
            "--fixtures",
            "fixtures",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let collected = signal(project.path(), &["collect"]);
    assert!(collected.status.success(), "{}", stdout(&collected));

    let output = signal(project.path(), &["heal"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("nothing to repair"));
}

#[test]
fn a_repair_can_be_rejected_and_leaves_the_collector_alone() {
    let project = project();
    signal(project.path(), &["collect"]);
    signal(project.path(), &["heal"]);
    let output = signal(project.path(), &["approve", "--reject"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("collector is unchanged"));

    let status: Value =
        serde_json::from_str(&stdout(&signal(project.path(), &["status", "--json"]))).unwrap();
    assert_eq!(status["state"], "heal_rejected");
    assert_eq!(status["terminal"], Value::Bool(true));

    // Saying no is a decision, and the evidence has to show it was taken.
    let receipt = receipt(project.path());
    assert_eq!(receipt["approval"]["decision"], "reject");
    assert_eq!(
        receipt["approval"]["proposal_fingerprint"],
        receipt["heal_proposal_fingerprint"]
    );
    let runs = project.path().join("sourcemender/signal/runs");
    let run = fs::read_dir(&runs).unwrap().next().unwrap().unwrap().path();
    let approval: Value =
        serde_json::from_slice(&fs::read(run.join("approval.json")).unwrap()).unwrap();
    assert_eq!(approval["decision"], "reject");
}

#[test]
fn an_unknown_contract_is_refused_at_configuration_time() {
    let temporary = tempfile::tempdir().unwrap();
    let output = signal(
        temporary.path(),
        &[
            "init",
            "--url",
            "https://example.com/x",
            "--contract",
            "made-up",
        ],
    );
    assert!(!output.status.success());
    assert!(stderr(&output).contains("unknown contract"));
}

#[test]
fn a_disallowed_url_scheme_is_refused_at_configuration_time() {
    let temporary = tempfile::tempdir().unwrap();
    let output = signal(temporary.path(), &["init", "--url", "file:///etc/passwd"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("not a usable public URL"));
}

#[test]
fn an_unknown_option_is_refused_rather_than_ignored() {
    let temporary = tempfile::tempdir().unwrap();
    let output = signal(temporary.path(), &["collect", "--yolo"]);
    assert!(!output.status.success());
    let error: Value = serde_json::from_str(&stderr(&output)).unwrap();
    assert_eq!(error["code"], "SIGNAL_USAGE");
}

#[test]
fn commands_refuse_to_run_against_an_unconfigured_project() {
    let temporary = tempfile::tempdir().unwrap();
    let output = signal(temporary.path(), &["collect"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("signal init"));
}

// --- orchestration --------------------------------------------------------

#[test]
fn run_stops_for_approval_by_default_with_a_dedicated_exit_code() {
    let project = project();
    let output = signal(project.path(), &["run"]);
    // Exit 3 means "paused for a decision", not "failed".
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(stdout(&output).contains("Stopped at the approval boundary"));
}

#[test]
fn run_json_emits_exactly_one_json_document() {
    for extra in [
        vec!["run", "--json"],
        vec!["run", "--auto-approve-heal", "--json"],
    ] {
        let project = project();
        let output = signal(project.path(), &extra);
        // The stages print narrative in human mode; none of it may reach a
        // caller that asked for JSON, or the document cannot be parsed at all.
        serde_json::from_str::<Value>(&stdout(&output)).unwrap_or_else(|error| {
            panic!(
                "{extra:?} stdout is not one JSON document: {error}\n{}",
                stdout(&output)
            )
        });
    }
}

#[test]
fn run_narrates_the_stages_for_a_human() {
    let project = project();
    let output = signal(project.path(), &["run"]);
    let text = stdout(&output);
    assert!(text.contains("The data was rejected"), "{text}");
    assert!(text.contains("Bright Data reported"), "{text}");
    assert!(text.contains("Stopped at the approval boundary"), "{text}");
}

#[test]
fn auto_approval_is_opt_in_and_is_recorded_as_unattended() {
    let project = project();
    let output = signal(project.path(), &["run", "--auto-approve-heal"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("approving without human review"));

    let receipt = receipt(project.path());
    assert_eq!(receipt["final_validation"]["status"], "passed");
    // An unattended rehearsal must never read as a reviewed repair — in the
    // receipt *or* in the approval record beside it.
    assert_eq!(receipt["approval"]["auto_approved"], Value::Bool(true));
    let runs = project.path().join("sourcemender/signal/runs");
    let mut directories: Vec<PathBuf> = fs::read_dir(runs)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    directories.sort();
    let approval: Value = serde_json::from_slice(
        &fs::read(directories.last().unwrap().join("approval.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(approval["auto_approved"], Value::Bool(true));
}

// --- verification -----------------------------------------------------------

#[test]
fn a_healed_run_verifies_from_its_own_bytes() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["verify", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let checks = report["checks"].as_array().unwrap();
    assert!(checks.len() >= 12);
    assert!(
        checks.iter().all(|check| check["status"] != "failed"),
        "unexpected failures: {checks:?}"
    );
    // The determinism replay must actually have run, not been skipped.
    let determinism = checks
        .iter()
        .find(|check| check["id"] == "validation1_determinism")
        .expect("the determinism check must be present");
    assert_eq!(determinism["status"], "passed");
}

#[test]
fn editing_a_stored_payload_after_the_fact_is_caught() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);

    // Quietly replace the rejected payload with the repaired one.
    let runs = project.path().join("sourcemender/signal/runs");
    let run = fs::read_dir(&runs).unwrap().next().unwrap().unwrap().path();
    let repaired = fs::read(run.join("collect-2.json")).unwrap();
    fs::write(run.join("collect-1.json"), repaired).unwrap();

    let output = signal(project.path(), &["verify"]);
    // Exit 6 is the dedicated "evidence does not verify" code.
    assert_eq!(output.status.code(), Some(6), "{}", stdout(&output));
    let text = stdout(&output);
    assert!(text.contains("FAIL"));
    assert!(text.contains("does not verify"));
}

#[test]
fn moving_an_approval_onto_another_proposal_is_caught() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);

    let runs = project.path().join("sourcemender/signal/runs");
    let run = fs::read_dir(&runs).unwrap().next().unwrap().unwrap().path();
    let mut approval: Value =
        serde_json::from_slice(&fs::read(run.join("approval.json")).unwrap()).unwrap();
    approval["proposal_fingerprint"] = Value::String("0".repeat(64));
    fs::write(
        run.join("approval.json"),
        serde_json::to_vec(&approval).unwrap(),
    )
    .unwrap();

    let output = signal(project.path(), &["verify"]);
    assert_eq!(output.status.code(), Some(6));
    assert!(stdout(&output).contains("approval.binding"));
}

// --- the evidence report ----------------------------------------------------

#[test]
fn the_report_is_one_self_contained_page() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["report", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let path = PathBuf::from(report["path"].as_str().unwrap());
    let html = fs::read_to_string(&path).unwrap();

    // Self-contained: nothing to fetch, nothing to execute.
    assert!(!html.contains("<script"));
    assert!(!html.contains("http://"));
    assert!(!html.contains("https://"));
    assert!(!html.contains("src="));
    // And it carries the story a reviewer needs.
    assert!(html.contains("hardware_prize"));
    assert!(html.contains("bound to the step above"));
    assert!(html.contains("FIXTURE"));
}

#[test]
fn the_report_never_leaks_a_private_path() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["report", "--json"]);
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let html = fs::read_to_string(report["path"].as_str().unwrap()).unwrap();
    assert!(!html.contains("/home/"));
    assert!(!html.contains("/tmp/"));
}

/// The claim a judge is actually being asked to believe is "the repair
/// recovered the missing data without disturbing anything else". That is a
/// statement about records, so the page has to show records.
#[test]
fn the_report_shows_the_field_level_repair() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["report", "--json"]);
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let html = fs::read_to_string(report["path"].as_str().unwrap()).unwrap();

    // The before/after table, with at least one row marked as repaired and
    // the explicit promise that the repair took nothing away.
    assert!(html.contains("The repair itself"), "no diff section");
    assert!(html.contains("d-repaired"), "no repaired row");
    assert!(html.contains("Nothing that already worked was lost."));
    assert!(!html.contains("the repair regressed"));

    // The contract the gate held the payload to, so the failure is legible
    // as a rule that existed beforehand rather than a verdict after the fact.
    assert!(html.contains("What the contract demanded"));
    assert!(html.contains("opportunity-hardware-grade"));
    // The fields the gate actually rejected are marked, not just listed.
    assert!(html.contains("c-chip-fail"));
}

/// The four numbers a reviewer reads before deciding whether to read anything
/// else. If the run produced no repair the page must not claim one.
#[test]
fn the_report_leads_with_the_numbers_that_matter() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["report", "--json"]);
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let html = fs::read_to_string(report["path"].as_str().unwrap()).unwrap();

    assert!(html.contains("records accepted"));
    assert!(html.contains("fields repaired"));
    assert!(html.contains("checks verified"));
    // The fixture run repairs real fields; a zero here would mean the diff
    // silently degraded to "nothing changed".
    assert!(!html.contains(r#"<span class="g-v g-gold">0</span>"#));
}

/// The page must be a complete standards-mode document, or phones lay it out
/// at desktop width and the browser tab is nameless.
#[test]
fn the_report_is_a_standards_mode_document_with_a_title() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["report", "--json"]);
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let html = fs::read_to_string(report["path"].as_str().unwrap()).unwrap();

    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains(r#"<html lang="en">"#));
    assert!(html.contains(r#"<meta name="viewport""#));
    assert!(html.contains("<title>SourceMender evidence — run-"));
}

/// The two artifacts that make the repair checkable rather than asserted:
/// the exact bounded request that was sent, and the page excerpts behind
/// each accepted claim — both without a single fetchable URL.
#[test]
fn the_report_carries_the_bounded_prompt_and_the_source_excerpts() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["report", "--json"]);
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let html = fs::read_to_string(report["path"].as_str().unwrap()).unwrap();

    // The exact request from heal-request.json, verbatim.
    assert!(html.contains("the exact request, as sent to Scraper Studio"));
    assert!(html.contains("The scraper output is incomplete."));
    assert!(html.contains("do not remove fields from the schema"));

    // The accepted record's per-field excerpts from document.json.
    assert!(html.contains("Where each claim was stated"));
    assert!(html.contains("Web-Slinger Track"));

    // Rendering them must not break the page's inertness.
    assert!(!html.contains("https://"));
    assert!(!html.contains("http://"));
}

/// An evidence page without limits is an advertisement. The page must say
/// what this one run cannot prove, and a fixture run must say no live call
/// was made.
#[test]
fn the_report_draws_its_own_claim_limits() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["report", "--json"]);
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let html = fs::read_to_string(report["path"].as_str().unwrap()).unwrap();

    assert!(html.contains("Claim limits"));
    assert!(html.contains("It does not prove"));
    assert!(html.contains("That every repair will succeed."));
    assert!(html.contains("Production-scale reliability."));
    // This fixture flow is auto-approved and offline; the page must say both.
    assert!(html.contains("made no Scraper Studio call"));
    assert!(html.contains("auto-approval"));
}

// --- building the collector -------------------------------------------------

/// A fixture-mode project that has *not* been given a collector yet.
fn project_without_a_collector() -> tempfile::TempDir {
    let temporary = tempfile::tempdir().unwrap();
    let fixtures = temporary.path().join("fixtures");
    fs::create_dir_all(&fixtures).unwrap();
    for entry in fs::read_dir(fixtures_source()).unwrap() {
        let entry = entry.unwrap();
        if entry.path().extension().is_some_and(|ext| ext == "json") {
            fs::copy(entry.path(), fixtures.join(entry.file_name())).unwrap();
        }
    }
    let output = signal(
        temporary.path(),
        &[
            "init",
            "--url",
            "https://www.wemakedevs.org/hackathons/scrape-verse",
            "--contract",
            "opportunity-hardware-grade",
            "--fixtures",
            "fixtures",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    temporary
}

#[test]
fn creating_a_collector_keeps_the_brief_it_was_built_from() {
    let project = project_without_a_collector();
    let output = signal(project.path(), &["source", "create", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let record: Value = serde_json::from_slice(
        &fs::read(
            project
                .path()
                .join("sourcemender/signal/source-create.json"),
        )
        .expect("the brief a collector was built from is kept as evidence"),
    )
    .unwrap();

    // The description is the entire input to "a custom collector from a plain
    // description", so it is the one thing that must survive the call.
    let description = record["description"].as_str().unwrap();
    for field in ["hardware_prize", "submission_deadline", "source_evidence"] {
        assert!(
            description.contains(field),
            "the brief did not ask for {field}"
        );
    }
    assert!(description.chars().count() <= 500, "{description}");
    assert_eq!(record["collector_id"], "c_sourcemenderdemo01");
    assert_eq!(record["contract_id"], "opportunity-hardware-grade");
    assert_eq!(record["mode"], "fixture");

    let stored = fs::read(
        project
            .path()
            .join("sourcemender/signal/source-create-response.json"),
    )
    .expect("what Bright Data answered with is kept too");
    assert_eq!(
        sourcemender_foundation::Fingerprint::sha256(&stored).to_hex(),
        record["response_fingerprint"].as_str().unwrap(),
        "the persisted response must hash to the fingerprint the record names"
    );
}

#[test]
fn the_create_record_keeps_the_origin_rather_than_the_full_url() {
    let project = project_without_a_collector();
    assert!(signal(project.path(), &["source", "create", "--json"])
        .status
        .success());
    let text = fs::read_to_string(
        project
            .path()
            .join("sourcemender/signal/source-create.json"),
    )
    .unwrap();
    assert!(text.contains("www.wemakedevs.org/hackathons"));
    // Same privacy rule the receipt follows: an origin, never the whole URL.
    assert!(!text.contains("https://www.wemakedevs.org"));
    assert!(!text.contains(&project.path().display().to_string()));
}

// --- discovery --------------------------------------------------------------

#[test]
fn discovery_ranks_candidates_and_refuses_unusable_urls() {
    let project = project();
    let output = signal(
        project.path(),
        &["discover", "--query", "ai hardware hackathons", "--json"],
    );
    assert!(output.status.success(), "{}", stderr(&output));

    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let sources = report["sources"].as_array().unwrap();
    // Highest relevance first.
    assert_eq!(sources[0]["relevance"], 96);
    // The broken URL and the duplicate origin were both dropped.
    assert_eq!(report["rejected"], 2);
    assert!(sources
        .iter()
        .all(|source| source["url"].as_str().unwrap().starts_with("https://")));
}

#[test]
fn discovery_persists_the_exact_bytes_its_fingerprint_names() {
    let project = project();
    let output = signal(
        project.path(),
        &["discover", "--query", "ai hardware hackathons", "--json"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let recorded = report["response_fingerprint"].as_str().unwrap();

    let stored = fs::read(
        project
            .path()
            .join("sourcemender/signal/discovery-response.json"),
    )
    .expect("the raw discovery response is kept alongside the parsed report");
    // Re-derive the identity from the stored bytes, exactly as `verify` does
    // for a collector payload. A fingerprint over bytes nobody kept is a claim,
    // not evidence.
    assert_eq!(
        sourcemender_foundation::Fingerprint::sha256(&stored).to_hex(),
        recorded,
        "the persisted response must hash to the fingerprint the report records"
    );
}

#[test]
fn discovery_changes_no_configuration_on_its_own() {
    let project = project();
    let before =
        fs::read_to_string(project.path().join("sourcemender/signal/config.json")).unwrap();
    signal(
        project.path(),
        &["discover", "--query", "ai hardware hackathons"],
    );
    let after = fs::read_to_string(project.path().join("sourcemender/signal/config.json")).unwrap();
    assert_eq!(
        before, after,
        "discovery must not reconfigure the collector"
    );
}

#[test]
fn an_out_of_range_discovery_limit_is_refused() {
    let project = project();
    let output = signal(
        project.path(),
        &["discover", "--query", "x", "--limit", "500"],
    );
    assert!(!output.status.success());
    assert!(stderr(&output).contains("--limit must be 1..=25"));
}

// --- surface --------------------------------------------------------------

#[test]
fn the_bare_signal_command_prints_usable_help() {
    let output = sourcemender().arg("signal").output().unwrap();
    assert!(output.status.success());
    let text = stdout(&output);
    for verb in [
        "signal doctor",
        "signal collect",
        "signal heal",
        "signal approve",
        "signal run",
    ] {
        assert!(text.contains(verb), "help does not mention {verb}");
    }
    assert!(
        text.contains("never applied without an explicit approval")
            || text.contains("explicit approval")
    );
}

// --- DGX analysis ---------------------------------------------------------

#[test]
fn briefing_refuses_to_run_before_a_document_is_accepted() {
    let project = project();
    // Collection was rejected, so there is nothing validated to analyze.
    signal(project.path(), &["collect"]);
    let output = signal(project.path(), &["brief"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("needs an accepted document"));
}

#[test]
fn briefing_requires_a_profile_qualified_chat_service() {
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["brief"]);
    assert!(!output.status.success());
    let error: Value = serde_json::from_str(&stderr(&output)).unwrap();
    assert_eq!(error["code"], "SIGNAL_MODEL_PROFILE_ADMISSION_REQUIRED");
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("typed chat service"));
}

/// Opt-in only: needs the DGX Spark model service reachable.
#[test]
fn briefing_ranks_on_the_dgx_when_hardware_tests_are_enabled() {
    if std::env::var("SOURCEMENDER_SIGNAL_DGX_TESTS").as_deref() != Ok("1") {
        eprintln!("skipping: set SOURCEMENDER_SIGNAL_DGX_TESTS=1 to run against the DGX");
        return;
    }
    let project = project();
    signal(project.path(), &["run", "--auto-approve-heal"]);
    let output = signal(project.path(), &["brief", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let ranked = report["ranked"].as_array().unwrap();
    assert_eq!(ranked.len(), 3);
    assert!(!report["narration"].as_str().unwrap().is_empty());
    // The model identity is bound into the receipt.
    let receipt = receipt(project.path());
    assert!(receipt["analysis"]["response_fingerprint"].is_string());
    assert_eq!(receipt["final_state"], "analyzed");
}

#[test]
fn doctor_reports_readiness_without_reading_any_credential() {
    let output = sourcemender()
        .args(["signal", "doctor", "--json"])
        .env_remove("BRIGHTDATA_API_KEY")
        .output()
        .unwrap();
    let report: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(
        report["credentials"]["environment_variable_set"],
        Value::Bool(false)
    );
    // Presence is reported; the value is never surfaced.
    let text = stdout(&output);
    assert!(!text.contains("api_key"));
    assert!(report["contracts"].as_array().unwrap().len() >= 2);
}
