//! Architectural dependency checks for the deterministic crates.
//!
//! Cargo makes crate direction visible, but visibility is not enforcement. These
//! tests pin the small direct-dependency surfaces that keep the foundation and
//! core free of process, network, runtime, and service-client dependencies.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn manifest(relative: &str) -> String {
    let core_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(core_dir.join(relative)).expect("workspace manifest must be readable")
}

fn dependencies(manifest: &str) -> BTreeSet<String> {
    let mut in_dependencies = false;
    manifest
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line == "[dependencies]" {
                in_dependencies = true;
                return None;
            }
            if line.starts_with('[') {
                in_dependencies = false;
                return None;
            }
            if !in_dependencies || line.is_empty() || line.starts_with('#') {
                return None;
            }
            line.split_once('=').map(|(name, _)| {
                let name = name.trim();
                name.strip_suffix(".workspace").unwrap_or(name).to_owned()
            })
        })
        .collect()
}

#[test]
fn foundation_dependency_surface_stays_primitive_only() {
    let actual = dependencies(&manifest("../sourcemender-foundation/Cargo.toml"));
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
fn core_dependency_surface_stays_deterministic_only() {
    let actual = dependencies(&manifest("Cargo.toml"));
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
