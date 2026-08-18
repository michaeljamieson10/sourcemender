//! Compatibility checks over the immutable evidence shipped for review.

use std::fs;
use std::path::{Path, PathBuf};

use sourcemender_core::{RunJournal, RunReceipt};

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
        .count();

    assert_eq!(
        complete_claims, 1,
        "the immutable evidence should contain one complete live recovery"
    );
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
