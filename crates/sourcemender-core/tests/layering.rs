//! Architectural dependency checks for the deterministic crates.
//!
//! Cargo makes crate direction visible, but visibility is not enforcement. These
//! tests pin the small direct-dependency surfaces that keep the foundation and
//! core free of process, network, runtime, and service-client dependencies.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use sourcemender_core::{
    CheckId, FieldName, IssueCode, TimeoutClass, DEFAULT_ANALYSIS_TIMEOUT_SECONDS,
    DEFAULT_MAX_HEAL_ROUNDS, MAX_ANALYSIS_RESPONSE_BYTES, MAX_CAPTURED_OUTPUT_BYTES,
    MAX_DESCRIPTION_CHARS, MAX_DISCOVERED_SOURCES, MAX_DISCOVERY_RESPONSE_BYTES,
    MAX_JOURNAL_EVENTS, MAX_JOURNAL_EVENT_DETAIL_CHARS, MAX_PAYLOAD_BYTES, MAX_RANKED_ENTRIES,
    MAX_RECEIPT_BYTES, MAX_RECEIPT_HEAL_ROUNDS, MAX_VALIDATION_ISSUES,
    MAX_VERIFICATION_METADATA_BYTES,
};

fn manifest(relative: &str) -> String {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(core_dir.join(relative)).expect("workspace manifest must be readable")
}

/// Read dependency keys that can enter a compiled runtime artifact.
///
/// Ordinary and target-specific runtime tables count. Dev and build tools do
/// not enter the deterministic crates themselves, so their tables are ignored.
fn runtime_dependencies(manifest: &str) -> BTreeSet<String> {
    let mut in_dependencies = false;
    let mut names = BTreeSet::new();

    for line in manifest.lines().map(str::trim) {
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            in_dependencies = section == "dependencies" || section.ends_with(".dependencies");

            let single_dependency = section
                .strip_prefix("dependencies.")
                .or_else(|| section.rsplit_once(".dependencies.").map(|(_, name)| name));
            if let Some(name) = single_dependency {
                names.insert(name.trim_matches('"').to_owned());
            }
            continue;
        }
        if !in_dependencies || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((name, _)) = line.split_once('=') {
            let name = name.trim().trim_matches('"');
            names.insert(name.strip_suffix(".workspace").unwrap_or(name).to_owned());
        }
    }

    names
}

fn local_markdown_links(document: &str) -> Vec<&str> {
    let mut links = Vec::new();
    let mut rest = document;
    while let Some(start) = rest.find("](") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find(')') else {
            break;
        };
        let target = &rest[..end];
        rest = &rest[end + 1..];
        if target.starts_with('#') || target.contains("://") || target.starts_with("mailto:") {
            continue;
        }
        let path = target.split_once('#').map_or(target, |(path, _)| path);
        if !path.is_empty() {
            links.push(path);
        }
    }
    links
}

fn assert_local_links_exist(workspace: &Path, document_path: &str) {
    let source = workspace.join(document_path);
    let document = fs::read_to_string(&source).expect("reviewer document must be readable");
    let parent = source.parent().expect("reviewer document has a parent");
    for target in local_markdown_links(&document) {
        assert!(
            parent.join(target).exists(),
            "{document_path} links to missing local target {target}"
        );
    }
}

fn rust_sources_under(root: &Path) -> Vec<PathBuf> {
    let mut pending = vec![root.to_owned()];
    let mut sources = Vec::new();
    while let Some(path) = pending.pop() {
        for entry in fs::read_dir(path).expect("source directory must be readable") {
            let path = entry.expect("source entry must be readable").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                sources.push(path);
            }
        }
    }
    sources.sort();
    sources
}

fn belongs_to_module(path: &Path, module: &str) -> bool {
    path.file_stem().and_then(|stem| stem.to_str()) == Some(module)
        || path
            .ancestors()
            .skip(1)
            .any(|ancestor| ancestor.file_name().and_then(|name| name.to_str()) == Some(module))
}

fn compact_rust_source(source: &str) -> String {
    source
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

fn assert_grouped_std_imports_are_effect_free(path: &Path, compact_source: &str) {
    let mut remaining = compact_source;
    while let Some(group_start) = remaining.find("std::{") {
        let after_start = &remaining[group_start + "std::{".len()..];
        let group_end = after_start
            .find('}')
            .expect("a grouped std import must close");
        let group = &after_start[..group_end];
        for member in group.split(',') {
            let namespace = member
                .split("::")
                .next()
                .unwrap_or_default()
                .split("as")
                .next()
                .unwrap_or_default();
            let is_forbidden = matches!(namespace, "env" | "fs" | "net" | "process");
            assert!(
                !is_forbidden,
                "{} reaches an effect through grouped std import {member:?}",
                path.display()
            );
        }
        remaining = &after_start[group_end + 1..];
    }
}

#[test]
fn foundation_dependency_surface_stays_primitive_only() {
    let actual = runtime_dependencies(&manifest("../sourcemender-foundation/Cargo.toml"));
    let expected = BTreeSet::from([
        "serde".to_owned(),
        "sha2".to_owned(),
        "thiserror".to_owned(),
        "time".to_owned(),
    ]);

    assert_eq!(
        actual, expected,
        "foundation dependencies changed; review the lowest-layer trust boundary"
    );
}

#[test]
fn dependency_audit_includes_every_runtime_table_but_not_test_or_build_tools() {
    let actual = runtime_dependencies(
        r#"
[dependencies]
serde.workspace = true

[dependencies.sha2]
version = "0.10"

[target.'cfg(unix)'.dependencies]
nix = "0.31"

[target.'cfg(windows)'.dependencies.windows-sys]
version = "0.61"

[dev-dependencies]
tempfile = "3"

[target.'cfg(unix)'.dev-dependencies]
proptest = "1"

[build-dependencies]
cc = "1"
"#,
    );

    assert_eq!(
        actual,
        BTreeSet::from([
            "nix".to_owned(),
            "serde".to_owned(),
            "sha2".to_owned(),
            "windows-sys".to_owned(),
        ])
    );
}

#[test]
fn core_dependency_surface_stays_deterministic_only() {
    let actual = runtime_dependencies(&manifest("Cargo.toml"));
    let expected = BTreeSet::from([
        "serde".to_owned(),
        "serde_json".to_owned(),
        "sourcemender-foundation".to_owned(),
        "thiserror".to_owned(),
        "time".to_owned(),
    ]);

    assert_eq!(
        actual, expected,
        "core dependencies changed; effects belong in sourcemender-cli"
    );
}

#[test]
fn core_source_cannot_reach_ambient_effect_primitives() {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let forbidden = [
        ("std::fs", "filesystem access"),
        ("std::net", "network access"),
        ("std::process", "process execution"),
        ("std::env", "ambient environment access"),
        // Match the constructor spelling rather than a particular type name:
        // aliasing `SystemTime`, `Instant`, or `UtcTimestamp` must not create a
        // path around the deterministic clock boundary.
        ("::now(", "ambient clock access"),
        ("::now_utc(", "ambient clock access"),
    ];

    for path in rust_sources_under(&core_dir.join("src")) {
        let source = fs::read_to_string(&path).expect("core source must be readable");
        let compact_source = compact_rust_source(&source);
        let is_redaction_boundary = path.ends_with("src/brightdata/redaction.rs");
        for (token, effect) in forbidden {
            if token == "std::env" && is_redaction_boundary {
                continue;
            }
            assert!(
                !compact_source.contains(token),
                "{} reaches {effect} through forbidden token {token:?}",
                path.display()
            );
        }
        if is_redaction_boundary {
            assert_eq!(
                compact_source.matches("std::env::").count(),
                1,
                "redaction may perform exactly one direct environment operation"
            );
            assert!(
                compact_source.contains("std::env::var(API_KEY_ENV)"),
                "redaction may read only the documented Bright Data credential"
            );
        }
        assert_grouped_std_imports_are_effect_free(&path, &compact_source);
    }
}

#[test]
fn live_and_persisted_admission_gates_remain_independent() {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    for path in rust_sources_under(&core_dir.join("src")) {
        let is_persistence = belongs_to_module(&path, "persistence");
        let is_response = belongs_to_module(&path, "response");
        if !is_persistence && !is_response {
            continue;
        }
        let source = fs::read_to_string(&path).expect("admission source must be readable");
        let compact_source = compact_rust_source(&source);
        if is_persistence {
            assert!(
                !compact_source.contains("::response"),
                "{} makes persisted replay depend on a live response parser; move shared rules to the neutral domain module",
                path.display()
            );
        }
        if is_response {
            assert!(
                !compact_source.contains("::persistence"),
                "{} makes live response admission depend on persisted replay; move shared rules to the neutral domain module",
                path.display()
            );
        }
    }
}

#[test]
fn reviewer_documentation_links_resolve_inside_the_checkout() {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace = core_dir.join("../..");
    for document in [
        "README.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "docs/architecture.md",
        "docs/code-tour.md",
        "docs/judge-guide.md",
        "docs/scalability.md",
    ] {
        assert_local_links_exist(&workspace, document);
    }
}

#[test]
fn judge_guide_maps_every_competition_criterion_to_evidence() {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let judge_guide = fs::read_to_string(core_dir.join("../../docs/judge-guide.md"))
        .expect("judge guide must be readable");
    let criteria = [
        "Potential impact",
        "Creativity / innovation",
        "Technical implementation",
        "Use of Scraper Studio",
        "Reliability / self-healing",
        "Presentation",
    ];

    assert!(
        judge_guide.contains("The six equally weighted"),
        "judge guide must preserve the competition's equal weighting"
    );
    for criterion in criteria {
        let row_prefix = format!("| {criterion} |");
        let matching_rows = judge_guide
            .lines()
            .filter(|line| line.starts_with(&row_prefix))
            .collect::<Vec<_>>();
        assert_eq!(
            matching_rows.len(),
            1,
            "judge guide must map {criterion:?} exactly once"
        );

        let columns = matching_rows[0]
            .split('|')
            .map(str::trim)
            .collect::<Vec<_>>();
        assert_eq!(
            columns.len(),
            5,
            "the {criterion:?} row must retain criterion, answer, and proof columns"
        );
        assert!(
            !columns[2].is_empty(),
            "the {criterion:?} row must give a judge-visible answer"
        );
        assert!(
            columns[3].contains("]("),
            "the {criterion:?} row must link to concrete proof"
        );
    }
}

#[test]
fn reviewer_claim_counts_track_the_typed_registries() {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let docs = core_dir.join("../../docs");
    let architecture =
        fs::read_to_string(docs.join("architecture.md")).expect("architecture must be readable");
    let code_tour =
        fs::read_to_string(docs.join("code-tour.md")).expect("code tour must be readable");
    let judge_guide =
        fs::read_to_string(docs.join("judge-guide.md")).expect("judge guide must be readable");
    let scalability =
        fs::read_to_string(docs.join("scalability.md")).expect("scalability must be readable");

    let issue_count = IssueCode::all().len();
    assert!(
        architecture.contains(&format!("owns {issue_count} stable failure codes")),
        "architecture issue-code count drifted from IssueCode::all()"
    );
    let field_count = FieldName::all().len();
    assert!(scalability.contains(&format!(
        "| Receipt diagnosis | {issue_count} codes / {field_count} fields |"
    )));
    assert!(scalability.contains(&format!(
        "| Contract profile and generated collector brief | {field_count} unique fields / 200-character label / {MAX_DESCRIPTION_CHARS}-character brief |"
    )));

    let check_count = CheckId::all().len();
    assert!(
        judge_guide.contains(&format!("replays {check_count} registered")),
        "judge-guide replay count drifted from CheckId::all()"
    );
    for (name, document) in [("architecture", &architecture), ("code tour", &code_tour)] {
        assert!(
            document.contains(&format!("{check_count}-check")),
            "{name} verification count drifted from CheckId::all()"
        );
    }
    assert!(scalability.contains(&format!(
        "| Verification rows | {check_count} registered checks |"
    )));
    assert!(
        scalability.contains(&format!("schema currently defines {field_count} fields")),
        "scalability field count drifted from FieldName::all()"
    );

    let mebibytes = |bytes: usize| bytes / (1024 * 1024);
    assert!(
        scalability.contains(&format!(
            "| Raw collector payload or persisted document | {} MiB |",
            mebibytes(MAX_PAYLOAD_BYTES)
        )),
        "scalability payload ceiling drifted from MAX_PAYLOAD_BYTES"
    );
    assert!(
        scalability.contains(&format!(
            "| Combined worker stdout and stderr | {} MiB |",
            mebibytes(MAX_CAPTURED_OUTPUT_BYTES)
        )),
        "scalability worker ceiling drifted from MAX_CAPTURED_OUTPUT_BYTES"
    );
    assert!(
        scalability.contains(&format!(
            "| Raw discovery response | {} MiB |",
            mebibytes(MAX_DISCOVERY_RESPONSE_BYTES)
        )),
        "scalability discovery ceiling drifted from MAX_DISCOVERY_RESPONSE_BYTES"
    );
    assert!(scalability.contains(&format!(
        "| Admitted discovery sources | {MAX_DISCOVERED_SOURCES} |"
    )));
    assert!(
        scalability.contains(&format!(
            "| Structured verification metadata, including the heal response envelope | {} MiB per artifact |",
            mebibytes(MAX_VERIFICATION_METADATA_BYTES)
        )),
        "scalability proof-metadata ceiling drifted from MAX_VERIFICATION_METADATA_BYTES"
    );
    assert!(
        scalability.contains(&format!(
            "| Complete encoded receipt | {} MiB |",
            mebibytes(MAX_RECEIPT_BYTES)
        )),
        "scalability receipt ceiling drifted from MAX_RECEIPT_BYTES"
    );
    assert!(
        scalability.contains(&format!(
            "| Model response | {} MiB |",
            mebibytes(MAX_ANALYSIS_RESPONSE_BYTES)
        )),
        "scalability model-response ceiling drifted from MAX_ANALYSIS_RESPONSE_BYTES"
    );
    assert!(scalability.contains(&format!(
        "| Ranked analysis entries | {MAX_RANKED_ENTRIES} |"
    )));
    assert_eq!(
        DEFAULT_ANALYSIS_TIMEOUT_SECONDS % 60,
        0,
        "document the model timeout in whole minutes"
    );
    assert!(scalability.contains(&format!(
        "| Local model response time | {} min |",
        DEFAULT_ANALYSIS_TIMEOUT_SECONDS / 60
    )));
    assert_eq!(
        MAX_VALIDATION_ISSUES, 1_024,
        "update the grouped diagnostic count in scalability.md"
    );
    assert!(scalability.contains("| Validation diagnostics | 1,024 |"));
    assert!(scalability.contains(&format!(
        "| Journal events per run | {MAX_JOURNAL_EVENTS} |"
    )));
    assert_eq!(
        MAX_JOURNAL_EVENT_DETAIL_CHARS, 4_096,
        "update the formatted journal-detail bound in scalability.md"
    );
    assert!(scalability.contains("| Journal event detail | 4,096 characters |"));
    assert!(scalability.contains(&format!(
        "| Automatic repair rounds | {DEFAULT_MAX_HEAL_ROUNDS} by default |"
    )));
    assert!(scalability.contains(&format!(
        "| Repair chains represented per v1 receipt | {MAX_RECEIPT_HEAL_ROUNDS} |"
    )));

    let immediate_seconds = TimeoutClass::Immediate.duration().as_secs();
    let collection_seconds = TimeoutClass::Collection.duration().as_secs();
    let ai_job_seconds = TimeoutClass::AiJob.duration().as_secs();
    assert_eq!(
        (
            immediate_seconds % 60,
            collection_seconds % 60,
            ai_job_seconds % 60
        ),
        (0, 0, 0),
        "document Bright Data deadlines in whole minutes"
    );
    assert!(scalability.contains(&format!(
        "| Bright Data operation time | {} s / {} min / {} min |",
        immediate_seconds,
        collection_seconds / 60,
        ai_job_seconds / 60
    )));
}
