//! The bounded Bright Data boundary.
//!
//! Bright Data is treated as an external worker, not a library. This module
//! owns everything about that boundary *except* the act of spawning: the
//! operation allowlist, the exact argv for each operation, credential handling,
//! the environment allowlist, timeout classes, and output redaction.
//!
//! Keeping argv construction here — as a pure function returning `Vec<String>`
//! — is deliberate. It means the security properties that matter can be
//! asserted in an ordinary unit test: that only six operations exist, that no
//! shell is ever involved, that a credential never reaches argv, and that a
//! hostile collector id cannot smuggle in extra arguments.
//!
//! Spawning lives in `sourcemender-cli`; its bounded worker transport owns the
//! process group, finite deadline, output ceiling, and closed stdin.

use serde::{Deserialize, Serialize};

use crate::text::{equals_any_ascii_case, string_sets_are_pairwise_disjoint, strings_are_unique};

mod binary;
mod input;
mod operation;
mod redaction;

pub use binary::{environment_allowlist, BinarySource, ResolvedBinary};
pub use input::{AdapterError, BoundedPrompt, CollectorId, ScraperName};
pub use operation::{ApprovalDecision, ScraperOperation, TimeoutClass};
#[cfg(test)]
pub(crate) use redaction::SECRET_TOKEN_PREFIXES;
pub(crate) use redaction::{secret_prefix_outside_url, LeakScan};
pub use redaction::{Redactor, REDACTION_PLACEHOLDER};

/// The npm package that provides the official CLI.
pub const CLI_PACKAGE: &str = "@brightdata/cli";
/// The executable name the package installs.
pub const CLI_BINARY: &str = "brightdata";
/// The documented short alias, tried after the primary name.
pub const CLI_ALIAS: &str = "bdata";
/// Override for the resolved executable.
pub const BINARY_ENV: &str = "SOURCEMENDER_BRIGHTDATA_BIN";
/// The documented credential variable. Passed by environment, never by argv.
pub const API_KEY_ENV: &str = "BRIGHTDATA_API_KEY";

/// Per the CLI's own `scraper create --help`.
pub const MAX_DESCRIPTION_CHARS: usize = 500;
/// Per the CLI's own `scraper heal --help`.
pub const MAX_HEAL_PROMPT_CHARS: usize = 1_000;

/// Bright Data may return a large result set; beyond this we fail loudly rather
/// than let a remote worker dictate controller memory.
pub const MAX_CAPTURED_OUTPUT_BYTES: usize = 32 * 1024 * 1024;

/// The lifecycle state Bright Data reports for a heal job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealStatus {
    /// The proposal is ready and Bright Data is waiting for a decision.
    AwaitingApproval,
    /// The heal completed.
    Done,
    /// The heal failed.
    Failed,
    /// Anything else the CLI reports; retained in trimmed ASCII-lowercase form
    /// rather than guessed into a known lifecycle state.
    Other(String),
}

const AWAITING_APPROVAL_STATUS_ALIASES: [&str; 2] = ["awaiting_approval", "awaiting-approval"];
const DONE_STATUS_ALIASES: [&str; 4] = ["done", "completed", "succeeded", "success"];
const FAILED_STATUS_ALIASES: [&str; 2] = ["failed", "error"];
const HEAL_STATUS_ALIAS_GROUPS: [&[&str]; 3] = [
    &AWAITING_APPROVAL_STATUS_ALIASES,
    &DONE_STATUS_ALIASES,
    &FAILED_STATUS_ALIASES,
];

const _: () = {
    assert!(strings_are_unique(&AWAITING_APPROVAL_STATUS_ALIASES));
    assert!(strings_are_unique(&DONE_STATUS_ALIASES));
    assert!(strings_are_unique(&FAILED_STATUS_ALIASES));
    assert!(string_sets_are_pairwise_disjoint(&HEAL_STATUS_ALIAS_GROUPS));
};

impl HealStatus {
    /// Normalize documented and observed CLI status spellings.
    #[must_use]
    pub fn from_wire(value: &str) -> Self {
        let trimmed = value.trim();
        if equals_any_ascii_case(trimmed, &AWAITING_APPROVAL_STATUS_ALIASES) {
            Self::AwaitingApproval
        } else if equals_any_ascii_case(trimmed, &DONE_STATUS_ALIASES) {
            Self::Done
        } else if equals_any_ascii_case(trimmed, &FAILED_STATUS_ALIASES) {
            Self::Failed
        } else {
            Self::Other(trimmed.to_ascii_lowercase())
        }
    }

    /// Borrow the canonical status spelling or normalized unknown text.
    #[must_use]
    pub const fn as_str(&self) -> &str {
        match self {
            Self::AwaitingApproval => "awaiting_approval",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Other(value) => value.as_str(),
        }
    }
}

#[cfg(test)]
mod tests;
