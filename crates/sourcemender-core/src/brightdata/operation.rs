//! The complete set of Bright Data operations `SourceMender` may execute.
//!
//! Each variant owns its mutation policy, deadline class, and exact argv. There
//! is intentionally no raw-command variant: adding a capability means extending
//! this enum and its security tests.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{BoundedPrompt, CollectorId, ScraperName};
use crate::discover::MAX_DISCOVERED_SOURCES;
use crate::opportunity::SourceUrl;
use crate::text::{is_lowercase_registry_key, strings_equal};

/// Operator decision for a pending Scraper Studio repair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// Commit the reviewed repair.
    Approve,
    /// Discard the reviewed repair.
    Reject,
}

impl ApprovalDecision {
    /// Canonical lowercase label used in persisted and operator-facing proof.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
        }
    }
}

/// How long an operation may run before the process group is terminated.
///
/// These come from the CLI's documented behaviour: `create` and `heal` are
/// multi-minute AI jobs, `run --sync` is capped server-side at 25-50s, and
/// `--version` is immediate. The Rust deadline sits above the CLI's own polling
/// timeout so the CLI gets the chance to exit cleanly first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeoutClass {
    /// Local metadata operation expected to return promptly.
    Immediate,
    /// Collector run or discovery operation that may poll a remote job.
    Collection,
    /// AI-assisted create, heal, or approval operation.
    AiJob,
}

/// One authoritative row for each worker deadline class.
struct TimeoutSpec {
    class: TimeoutClass,
    outer_seconds: u64,
    cli_seconds: Option<u64>,
}

macro_rules! timeout_spec {
    ($class:ident, $outer:expr, $cli:expr) => {
        TimeoutSpec {
            class: TimeoutClass::$class,
            outer_seconds: $outer,
            cli_seconds: $cli,
        }
    };
}

pub(super) const TIMEOUT_CLASS_COUNT: usize = TimeoutClass::AiJob as usize + 1;
const TIMEOUT_SPECS: [TimeoutSpec; TIMEOUT_CLASS_COUNT] = [
    timeout_spec!(Immediate, 60, None),
    timeout_spec!(Collection, 15 * 60, Some(10 * 60)),
    timeout_spec!(AiJob, 30 * 60, Some(20 * 60)),
];

// Direct indexing is safe only while each row follows its enum declaration.
// The CLI must also get a chance to report its own timeout before Rust ends the
// process group, so prove both deadline rules here rather than only in tests.
const _: () = {
    let mut index = 0;
    while index < TIMEOUT_SPECS.len() {
        assert!(TIMEOUT_SPECS[index].class as usize == index);
        assert!(TIMEOUT_SPECS[index].outer_seconds > 0);
        if let Some(cli_seconds) = TIMEOUT_SPECS[index].cli_seconds {
            assert!(cli_seconds < TIMEOUT_SPECS[index].outer_seconds);
        }
        index += 1;
    }
};

impl TimeoutClass {
    const fn spec(self) -> &'static TimeoutSpec {
        let spec = &TIMEOUT_SPECS[self as usize];
        debug_assert!(spec.class as usize == self as usize);
        spec
    }

    /// Outer Rust deadline after which the whole worker process group stops.
    #[must_use]
    pub const fn duration(self) -> Duration {
        Duration::from_secs(self.spec().outer_seconds)
    }

    /// The `--timeout` value handed to the Bright Data CLI itself, in seconds.
    ///
    /// Deliberately shorter than [`Self::duration`] so the CLI reports a clean
    /// polling timeout before Rust reaches for SIGTERM.
    #[must_use]
    pub const fn cli_seconds(self) -> Option<u64> {
        self.spec().cli_seconds
    }
}

/// Every Bright Data operation `SourceMender` is allowed to perform.
///
/// This enum *is* the allowlist. There is deliberately no variant carrying
/// arbitrary arguments, and no public constructor that takes a raw subcommand,
/// so there is no generic "run any Bright Data command" escape hatch to audit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScraperOperation {
    /// Report the CLI version. Used by `signal doctor`; touches no account data.
    Version,
    /// Build a new collector from a natural-language description.
    Create {
        /// Public page the collector should target.
        url: SourceUrl,
        /// Bounded field and output-shape instruction.
        description: BoundedPrompt,
        /// Validated display name for the new collector.
        name: ScraperName,
    },
    /// Run an existing collector against a URL.
    Run {
        /// Custom collector to execute.
        collector_id: CollectorId,
        /// Public page supplied as collector input.
        url: SourceUrl,
        /// Use the synchronous endpoint (server-capped at 25-50s).
        sync: bool,
    },
    /// Ask Scraper Studio's AI to repair the collector in place.
    Heal {
        /// Custom collector whose extraction logic failed validation.
        collector_id: CollectorId,
        /// Bounded instruction derived from deterministic failures.
        prompt: BoundedPrompt,
        /// Passed separately as `--url` for the CLI's verification/next-step
        /// context; it is not part of the AI repair prompt.
        verify_url: SourceUrl,
    },
    /// Commit or discard a heal that is awaiting approval.
    Approve {
        /// Custom collector with a pending repair.
        collector_id: CollectorId,
        /// Explicit operator decision.
        decision: ApprovalDecision,
        /// Public page Bright Data should use for its next-step hint.
        verify_url: SourceUrl,
    },
    /// Rank public pages by AI-evaluated intent, to find sources worth
    /// building a collector against. It creates or edits no collector, so the
    /// local remote-effects policy classifies it as a read.
    Discover {
        /// Bounded public-page search query.
        query: BoundedPrompt,
        /// Bounded semantic ranking instruction.
        intent: BoundedPrompt,
        /// Maximum candidates requested from Bright Data.
        ///
        /// Values outside the public 1–25 review window are clamped when argv
        /// is built, so constructing the enum directly cannot widen remote
        /// work beyond the same boundary enforced by the application CLI.
        limit: u32,
    },
}

/// Data-free identity used to index the operation policy registry.
#[derive(Clone, Copy)]
enum OperationKind {
    Version,
    Create,
    Run,
    Heal,
    Approve,
    Discover,
}

/// One authoritative policy row for each allowlisted remote operation.
struct OperationSpec {
    kind: OperationKind,
    label: &'static str,
    timeout_class: TimeoutClass,
    remote_effect: RemoteEffectPolicy,
}

/// Whether an allowlisted operation can change durable Scraper Studio state.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RemoteEffectPolicy {
    ReadOnly,
    Mutating,
}

macro_rules! operation_spec {
    ($kind:ident, $label:literal, $timeout:ident, $effect:ident) => {
        OperationSpec {
            kind: OperationKind::$kind,
            label: $label,
            timeout_class: TimeoutClass::$timeout,
            remote_effect: RemoteEffectPolicy::$effect,
        }
    };
}

pub(super) const OPERATION_KIND_COUNT: usize = OperationKind::Discover as usize + 1;
const OPERATION_SPECS: [OperationSpec; OPERATION_KIND_COUNT] = [
    operation_spec!(Version, "version", Immediate, ReadOnly),
    operation_spec!(Create, "scraper.create", AiJob, Mutating),
    operation_spec!(Run, "scraper.run", Collection, ReadOnly),
    operation_spec!(Heal, "scraper.heal", AiJob, Mutating),
    operation_spec!(Approve, "scraper.approve", AiJob, Mutating),
    operation_spec!(Discover, "discover", Collection, ReadOnly),
];

// As above, an out-of-order policy row must fail while compiling the crate.
const _: () = {
    let mut index = 0;
    while index < OPERATION_SPECS.len() {
        assert!(OPERATION_SPECS[index].kind as usize == index);
        assert!(is_lowercase_registry_key(OPERATION_SPECS[index].label));
        let mut prior = 0;
        while prior < index {
            assert!(!strings_equal(
                OPERATION_SPECS[prior].label,
                OPERATION_SPECS[index].label
            ));
            prior += 1;
        }
        index += 1;
    }
};

impl OperationKind {
    const fn spec(self) -> &'static OperationSpec {
        let spec = &OPERATION_SPECS[self as usize];
        debug_assert!(spec.kind as usize == self as usize);
        spec
    }
}

impl ScraperOperation {
    const fn kind(&self) -> OperationKind {
        match self {
            Self::Version => OperationKind::Version,
            Self::Create { .. } => OperationKind::Create,
            Self::Run { .. } => OperationKind::Run,
            Self::Heal { .. } => OperationKind::Heal,
            Self::Approve { .. } => OperationKind::Approve,
            Self::Discover { .. } => OperationKind::Discover,
        }
    }

    /// A stable label for receipts and progress output.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        self.kind().spec().label
    }

    /// Deadline policy appropriate for this operation class.
    #[must_use]
    pub const fn timeout_class(&self) -> TimeoutClass {
        self.kind().spec().timeout_class
    }

    /// Whether this operation changes durable Scraper Studio configuration.
    ///
    /// `Run` and `Discover` may still consume remote service usage; `false`
    /// means only that they do not create, repair, approve, or reject a stored
    /// collector configuration.
    #[must_use]
    pub const fn mutates_remote_state(&self) -> bool {
        matches!(
            self.kind().spec().remote_effect,
            RemoteEffectPolicy::Mutating
        )
    }

    /// The exact arguments to hand the Bright Data executable.
    ///
    /// Every element is a separate argv entry. Nothing is ever concatenated
    /// into a command string, so quoting and shell metacharacters are not part
    /// of the threat model.
    #[must_use]
    pub fn argv(&self) -> Vec<String> {
        let mut args = Vec::with_capacity(self.argv_len());
        self.append_argv(&mut args);
        args
    }

    /// Append the exact operation shape into an already reserved invocation.
    pub(super) fn append_argv(&self, args: &mut Vec<String>) {
        let initial_len = args.len();
        match self {
            Self::Version => {
                args.push("--version".to_owned());
                debug_assert_eq!(args.len() - initial_len, self.argv_len());
                return;
            }
            Self::Create {
                url,
                description,
                name,
            } => {
                args.extend(["scraper".to_owned(), "create".to_owned()]);
                args.push(url.as_str().to_owned());
                args.push(description.as_str().to_owned());
                args.extend(["--name".to_owned(), name.as_str().to_owned()]);
            }
            Self::Run {
                collector_id,
                url,
                sync,
            } => {
                args.extend(["scraper".to_owned(), "run".to_owned()]);
                args.push(collector_id.as_str().to_owned());
                args.push(url.as_str().to_owned());
                if *sync {
                    args.push("--sync".to_owned());
                }
            }
            Self::Heal {
                collector_id,
                prompt,
                verify_url,
            } => {
                args.extend(["scraper".to_owned(), "heal".to_owned()]);
                args.push(collector_id.as_str().to_owned());
                args.push(prompt.as_str().to_owned());
                args.extend(["--url".to_owned(), verify_url.as_str().to_owned()]);
                // `--auto-approve` is deliberately never emitted here. The
                // approval boundary is SourceMender's, and bypassing Bright Data's
                // own `awaiting_approval` state would erase the reviewable step
                // that makes the repair trustworthy.
            }
            Self::Approve {
                collector_id,
                decision,
                verify_url,
            } => {
                args.extend(["scraper".to_owned(), "approve".to_owned()]);
                args.push(collector_id.as_str().to_owned());
                if matches!(decision, ApprovalDecision::Reject) {
                    args.push("--reject".to_owned());
                } else {
                    // Approval alone completes Bright Data's heal *job*; it does
                    // not write the repaired template back to the collector, so
                    // without this every later `scraper run` — published or
                    // `dev` — returns the pre-heal extraction. Observed live on
                    // v0.3.4: `status: "done"`, `completed_steps` ending in
                    // `user_approval`, and a byte-identical re-collection.
                    //
                    // This does not weaken the approval boundary. It saves only
                    // what an explicit `signal approve` already authorized;
                    // `--auto-approve`, which would skip the review, is still
                    // never emitted anywhere in this module.
                    args.push("--auto-save".to_owned());
                }
                args.extend(["--url".to_owned(), verify_url.as_str().to_owned()]);
            }
            Self::Discover {
                query,
                intent,
                limit,
            } => {
                let maximum = u32::try_from(MAX_DISCOVERED_SOURCES).unwrap_or(u32::MAX);
                let limit = (*limit).clamp(1, maximum);
                args.push("discover".to_owned());
                args.push(query.as_str().to_owned());
                args.extend(["--intent".to_owned(), intent.as_str().to_owned()]);
                args.extend(["--num-results".to_owned(), limit.to_string()]);
            }
        }
        if let Some(seconds) = self.timeout_class().cli_seconds() {
            args.extend(["--timeout".to_owned(), seconds.to_string()]);
        }
        // Machine-readable output is mandatory: Rust parses this, a human does
        // not read it.
        args.push("--json".to_owned());
        debug_assert_eq!(args.len() - initial_len, self.argv_len());
    }

    /// Exact number of entries in this operation's closed argv shape.
    pub(super) const fn argv_len(&self) -> usize {
        match self {
            Self::Version => 1,
            Self::Run { sync: false, .. } => 7,
            Self::Run { sync: true, .. } => 8,
            Self::Create { .. }
            | Self::Heal { .. }
            | Self::Approve { .. }
            | Self::Discover { .. } => 9,
        }
    }
}
