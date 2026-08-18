//! Executable resolution and environment policy for the Bright Data worker.

use serde::{Deserialize, Serialize};

use super::{ScraperOperation, API_KEY_ENV, CLI_BINARY, CLI_PACKAGE};
use crate::text::strings_equal;

/// Complete ambient environment admitted across the Bright Data boundary.
const WORKER_ENVIRONMENT_ALLOWLIST: [&str; 10] = [
    API_KEY_ENV,
    // Executable and credential-store discovery.
    "PATH",
    "HOME",
    "XDG_CONFIG_HOME",
    // npx needs a writable cache and temp directory.
    "TMPDIR",
    "NPM_CONFIG_CACHE",
    // Deterministic, machine-readable output.
    "NO_COLOR",
    "CI",
    // Text handling.
    "LANG",
    "LC_ALL",
];

// Environment policy is a set even though its stable declaration order is
// useful to reviewers. Refuse an accidental duplicate while compiling.
const _: () = {
    let mut index = 0;
    while index < WORKER_ENVIRONMENT_ALLOWLIST.len() {
        assert!(!WORKER_ENVIRONMENT_ALLOWLIST[index].is_empty());
        let mut prior = 0;
        while prior < index {
            assert!(!strings_equal(
                WORKER_ENVIRONMENT_ALLOWLIST[prior],
                WORKER_ENVIRONMENT_ALLOWLIST[index]
            ));
            prior += 1;
        }
        index += 1;
    }
};

/// How the Bright Data executable was located.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinarySource {
    /// Explicit `SOURCEMENDER_BRIGHTDATA_BIN`.
    Configured,
    /// `brightdata` or `bdata` found on `PATH`.
    OnPath,
    /// `npx -y -p @brightdata/cli brightdata` — no global install required.
    Npx,
}

impl BinarySource {
    /// Concise label used in progress output and human receipt narratives.
    ///
    /// Structured receipts retain this enum's established `snake_case` Serde
    /// identity, so `OnPath` is persisted as `on_path` while humans see `path`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::OnPath => "path",
            Self::Npx => "npx",
        }
    }
}

/// A resolved way to invoke the CLI: a program plus any prefix arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBinary {
    /// Executable path or name passed directly to process spawning.
    pub program: String,
    /// Fixed arguments placed before operation-specific arguments.
    pub prefix_args: Vec<String>,
    /// Resolution path recorded for provenance.
    pub source: BinarySource,
}

impl ResolvedBinary {
    /// Construct an invocation from an explicitly configured executable.
    #[must_use]
    pub fn configured(path: impl Into<String>) -> Self {
        Self {
            program: path.into(),
            prefix_args: Vec::new(),
            source: BinarySource::Configured,
        }
    }

    /// Construct an invocation from an executable found on `PATH`.
    #[must_use]
    pub fn on_path(name: impl Into<String>) -> Self {
        Self {
            program: name.into(),
            prefix_args: Vec::new(),
            source: BinarySource::OnPath,
        }
    }

    /// The zero-install fallback.
    ///
    /// `npx` is a real fallback rather than a convenience: it means a clean
    /// checkout can drive Bright Data without asking the operator to install
    /// anything globally, which matters for reproducibility.
    #[must_use]
    pub fn npx(npx_path: impl Into<String>) -> Self {
        Self {
            program: npx_path.into(),
            prefix_args: vec![
                "-y".to_owned(),
                "-p".to_owned(),
                CLI_PACKAGE.to_owned(),
                CLI_BINARY.to_owned(),
            ],
            source: BinarySource::Npx,
        }
    }

    /// Full argv for an operation, prefix included.
    #[must_use]
    pub fn full_argv(&self, operation: &ScraperOperation) -> Vec<String> {
        let mut argv = Vec::with_capacity(self.prefix_args.len() + operation.argv_len());
        argv.extend(self.prefix_args.iter().cloned());
        operation.append_argv(&mut argv);
        argv
    }
}

/// Environment variables the Bright Data worker is allowed to see.
///
/// The ambient environment is never forwarded wholesale. `BRIGHTDATA_API_KEY`
/// is on the list precisely so the credential can travel by environment instead
/// of argv, where `ps` would expose it to any local user.
#[must_use]
pub const fn environment_allowlist() -> &'static [&'static str] {
    &WORKER_ENVIRONMENT_ALLOWLIST
}
