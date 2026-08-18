//! Protocol checks over the immutable evidence shipped for review.

use std::fs;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use sourcemender_core::{
    ApprovalRecord, DiscoveryReport, HealProposal, HealRequest, ResearchDocument, RunJournal,
    RunReceipt, ValidationReport, VerificationReport,
};

#[test]
fn every_checked_in_run_journal_still_resumes() {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let evidence = repository.join("evidence/live-bright-data");
    let mut journals = Vec::new();
    collect_named_files(&evidence, "journal.json", &mut journals);
    journals.sort();
    assert!(
        !journals.is_empty(),
        "the submission contains no run journals"
    );

    for path in journals {
        let bytes = fs::read(&path).unwrap_or_else(|error| {
            panic!("could not read {}: {error}", path.display());
        });
        serde_json::from_slice::<RunJournal>(&bytes).unwrap_or_else(|error| {
            panic!("could not resume {}: {error}", path.display());
        });
    }
}

#[test]
fn checked_in_evidence_retains_one_complete_live_self_heal_claim() {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let evidence = repository.join("evidence/live-bright-data");
    let mut receipts = Vec::new();
    collect_named_files(&evidence, "receipt.json", &mut receipts);
    receipts.sort();

    let complete_claims = receipts
        .iter()
        .map(|path| {
            let bytes = fs::read(path).unwrap_or_else(|error| {
                panic!("could not read {}: {error}", path.display());
            });
            serde_json::from_slice::<RunReceipt>(&bytes).unwrap_or_else(|error| {
                panic!("could not parse {}: {error}", path.display());
            })
        })
        .filter(RunReceipt::proves_live_self_heal)
        .collect::<Vec<_>>();

    assert_eq!(
        complete_claims.len(),
        1,
        "the immutable evidence should contain one complete live recovery"
    );
    assert!(
        complete_claims.iter().all(|receipt| {
            receipt
                .approval
                .as_ref()
                .is_some_and(|approval| !approval.auto_approved)
        }),
        "the submitted live recovery must retain its reviewed decision"
    );
}

#[test]
fn checked_in_versioned_evidence_uses_closed_json_envelopes() {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let evidence = repository.join("evidence/live-bright-data");

    assert_closed_files::<ApprovalRecord>(&evidence, "approval.json");
    assert_closed_files::<DiscoveryReport>(&evidence, "discovery.json");
    assert_closed_files::<HealProposal>(&evidence, "heal-proposal.json");
    assert_closed_files::<HealRequest>(&evidence, "heal-request.json");
    assert_closed_files::<ResearchDocument>(&evidence, "document.json");
    assert_closed_files::<RunReceipt>(&evidence, "receipt.json");
    assert_closed_files::<ValidationReport>(&evidence, "validation-1.json");
    assert_closed_files::<ValidationReport>(&evidence, "validation-2.json");
    assert_closed_files::<VerificationReport>(&evidence, "verification.json");
}

fn assert_closed_files<T: DeserializeOwned>(evidence: &Path, name: &str) {
    let mut paths = Vec::new();
    collect_named_files(evidence, name, &mut paths);
    paths.sort();
    assert!(!paths.is_empty(), "the submission contains no {name} files");

    for path in paths {
        let bytes = fs::read(&path).unwrap_or_else(|error| {
            panic!("could not read {}: {error}", path.display());
        });
        serde_json::from_slice::<T>(&bytes).unwrap_or_else(|error| {
            panic!("could not parse {}: {error}", path.display());
        });

        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        value
            .as_object_mut()
            .expect("versioned evidence envelopes are JSON objects")
            .insert("unverified_extra".to_owned(), serde_json::Value::Bool(true));
        assert!(
            serde_json::from_value::<T>(value).is_err(),
            "{} silently accepted an unknown member",
            path.display()
        );
    }
}

fn collect_named_files(directory: &Path, name: &str, output: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(directory).unwrap_or_else(|error| {
        panic!("could not inspect {}: {error}", directory.display());
    });
    for entry in entries {
        let path = entry.expect("directory entry must remain readable").path();
        if path.is_dir() {
            collect_named_files(&path, name, output);
        } else if path.file_name().is_some_and(|file| file == name) {
            output.push(path);
        }
    }
}
