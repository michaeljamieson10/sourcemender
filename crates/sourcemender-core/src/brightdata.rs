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
//! Spawning lives in `sourcemender-cli`, which reuses the existing bounded worker
//! transport (process group, finite deadline, output ceiling, no inherited
//! stdin).

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::opportunity::SourceUrl;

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

/// Why an operation could not be constructed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AdapterError {
    #[error("collector id {value:?} is not a Bright Data collector id (expected `c_` followed by 4-64 alphanumeric characters)")]
    InvalidCollectorId { value: String },
    #[error("{field} must not be blank")]
    Blank { field: &'static str },
    #[error("{field} is {actual} characters; the Bright Data limit is {max}")]
    TooLong {
        field: &'static str,
        max: usize,
        actual: usize,
    },
    #[error("{field} must not contain control characters or newlines")]
    ControlCharacters { field: &'static str },
    #[error("scraper name {value:?} must be 1-64 characters of letters, digits, dot, dash, or underscore")]
    InvalidScraperName { value: String },
}

/// A validated Bright Data collector id.
///
/// Validation is a boundary control, not politeness: the id lands in argv, so
/// anything that is not `c_`+alphanumeric is refused before it can become an
/// extra flag.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CollectorId(String);

impl CollectorId {
    pub fn parse(value: &str) -> Result<Self, AdapterError> {
        let trimmed = value.trim();
        let invalid = || AdapterError::InvalidCollectorId {
            value: trimmed.to_owned(),
        };
        let rest = trimmed.strip_prefix("c_").ok_or_else(invalid)?;
        if !(4..=64).contains(&rest.chars().count())
            || !rest.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return Err(invalid());
        }
        Ok(Self(trimmed.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for CollectorId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(D::Error::custom)
    }
}

/// Bounded free text handed to Bright Data's AI (a description or heal prompt).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct BoundedPrompt(String);

impl BoundedPrompt {
    pub fn new(value: &str, field: &'static str, max: usize) -> Result<Self, AdapterError> {
        let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized.is_empty() {
            return Err(AdapterError::Blank { field });
        }
        // Whitespace normalization already removed newlines and tabs; anything
        // still in the control range is hostile.
        if normalized.chars().any(char::is_control) {
            return Err(AdapterError::ControlCharacters { field });
        }
        // Same rule as `ScraperName`: a leading dash makes the value
        // indistinguishable from an option once it reaches argv. Bright Data
        // takes these as bare positionals, so the guard belongs here rather than
        // relying on the remote parser.
        if normalized.starts_with('-') {
            return Err(AdapterError::InvalidScraperName { value: normalized });
        }
        let actual = normalized.chars().count();
        if actual > max {
            return Err(AdapterError::TooLong { field, max, actual });
        }
        Ok(Self(normalized))
    }

    pub fn description(value: &str) -> Result<Self, AdapterError> {
        Self::new(value, "scraper description", MAX_DESCRIPTION_CHARS)
    }

    pub fn heal_prompt(value: &str) -> Result<Self, AdapterError> {
        Self::new(value, "heal prompt", MAX_HEAL_PROMPT_CHARS)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for BoundedPrompt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        // Read back at the heal-prompt bound: persisted evidence is re-parsed
        // by `signal verify`, and a prompt longer than Bright Data accepts
        // could never have produced the receipt being checked.
        let value = String::deserialize(deserializer)?;
        Self::new(&value, "heal prompt", MAX_HEAL_PROMPT_CHARS).map_err(D::Error::custom)
    }
}

/// A validated `--name` for a created scraper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ScraperName(String);

impl ScraperName {
    pub fn parse(value: &str) -> Result<Self, AdapterError> {
        let trimmed = value.trim();
        // A leading dash would make the name indistinguishable from a flag once
        // it reaches argv, so names must start with an alphanumeric character.
        let starts_safely = trimmed
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        if !starts_safely
            || trimmed.chars().count() > 64
            || !trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(AdapterError::InvalidScraperName {
                value: trimmed.to_owned(),
            });
        }
        Ok(Self(trimmed.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approve,
    Reject,
}

/// How long an operation may run before the process group is terminated.
///
/// These come from the CLI's documented behaviour: `create` and `heal` are
/// multi-minute AI jobs, `run --sync` is capped server-side at 25-50s, and
/// `--version` is immediate. The Rust deadline sits above the CLI's own polling
/// timeout so the CLI gets the chance to exit cleanly first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeoutClass {
    Immediate,
    Collection,
    AiJob,
}

impl TimeoutClass {
    #[must_use]
    pub const fn duration(self) -> Duration {
        match self {
            Self::Immediate => Duration::from_secs(60),
            Self::Collection => Duration::from_secs(15 * 60),
            Self::AiJob => Duration::from_secs(30 * 60),
        }
    }

    /// The `--timeout` value handed to the Bright Data CLI itself, in seconds.
    ///
    /// Deliberately shorter than [`Self::duration`] so the CLI reports a clean
    /// polling timeout before Rust reaches for SIGTERM.
    #[must_use]
    pub const fn cli_seconds(self) -> Option<u64> {
        match self {
            Self::Immediate => None,
            Self::Collection => Some(10 * 60),
            Self::AiJob => Some(20 * 60),
        }
    }
}

/// Every Bright Data operation SourceMender is allowed to perform.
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
        url: SourceUrl,
        description: BoundedPrompt,
        name: ScraperName,
    },
    /// Run an existing collector against a URL.
    Run {
        collector_id: CollectorId,
        url: SourceUrl,
        /// Use the synchronous endpoint (server-capped at 25-50s).
        sync: bool,
    },
    /// Ask Scraper Studio's AI to repair the collector in place.
    Heal {
        collector_id: CollectorId,
        prompt: BoundedPrompt,
        /// Woven into the CLI's next-step hint. Not sent to the heal call.
        verify_url: SourceUrl,
    },
    /// Commit or discard a heal that is awaiting approval.
    Approve {
        collector_id: CollectorId,
        decision: ApprovalDecision,
        verify_url: SourceUrl,
    },
    /// Rank public pages by AI-evaluated intent, to find sources worth
    /// building a collector against. A read: it creates nothing and bills no
    /// collector run.
    Discover {
        query: BoundedPrompt,
        intent: BoundedPrompt,
        limit: u32,
    },
}

impl ScraperOperation {
    /// A stable label for receipts and progress output.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Version => "version",
            Self::Create { .. } => "scraper.create",
            Self::Run { .. } => "scraper.run",
            Self::Heal { .. } => "scraper.heal",
            Self::Approve { .. } => "scraper.approve",
            Self::Discover { .. } => "discover",
        }
    }

    #[must_use]
    pub const fn timeout_class(&self) -> TimeoutClass {
        match self {
            Self::Version => TimeoutClass::Immediate,
            Self::Run { .. } | Self::Discover { .. } => TimeoutClass::Collection,
            Self::Create { .. } | Self::Heal { .. } | Self::Approve { .. } => TimeoutClass::AiJob,
        }
    }

    /// Whether this operation changes state Bright Data will bill or keep.
    #[must_use]
    pub const fn mutates_remote_state(&self) -> bool {
        matches!(
            self,
            Self::Create { .. } | Self::Heal { .. } | Self::Approve { .. }
        )
    }

    /// The exact arguments to hand the Bright Data executable.
    ///
    /// Every element is a separate argv entry. Nothing is ever concatenated
    /// into a command string, so quoting and shell metacharacters are not part
    /// of the threat model.
    #[must_use]
    pub fn argv(&self) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        match self {
            Self::Version => {
                args.push("--version".to_owned());
                return args;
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
            Self::Discover {
                query,
                intent,
                limit,
            } => {
                args.push("discover".to_owned());
                args.push(query.as_str().to_owned());
                args.extend(["--intent".to_owned(), intent.as_str().to_owned()]);
                args.extend(["--num-results".to_owned(), limit.to_string()]);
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
        }
        if let Some(seconds) = self.timeout_class().cli_seconds() {
            args.extend(["--timeout".to_owned(), seconds.to_string()]);
        }
        // Machine-readable output is mandatory: Rust parses this, a human does
        // not read it.
        args.push("--json".to_owned());
        args
    }
}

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
    pub program: String,
    pub prefix_args: Vec<String>,
    pub source: BinarySource,
}

impl ResolvedBinary {
    #[must_use]
    pub fn configured(path: impl Into<String>) -> Self {
        Self {
            program: path.into(),
            prefix_args: Vec::new(),
            source: BinarySource::Configured,
        }
    }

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
        let mut argv = self.prefix_args.clone();
        argv.extend(operation.argv());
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
    &[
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
    ]
}

/// Removes credential-shaped text from anything that will be persisted or shown.
///
/// Two layers: exact known secret values (the API key, if we were given one),
/// and generic prefixed-token shapes for anything we were not told about.
#[derive(Clone, Debug, Default)]
pub struct Redactor {
    secrets: Vec<String>,
}

/// The replacement written in place of any redacted value.
pub const REDACTION_PLACEHOLDER: &str = "[redacted]";

impl Redactor {
    /// Build a redactor from the process environment.
    #[must_use]
    pub fn from_env() -> Self {
        let mut redactor = Self::default();
        if let Ok(key) = std::env::var(API_KEY_ENV) {
            redactor.add_secret(&key);
        }
        redactor
    }

    /// Register an exact value that must never appear in output.
    ///
    /// Very short values are ignored: redacting a two-character "secret" would
    /// shred unrelated text without protecting anything.
    pub fn add_secret(&mut self, value: &str) {
        let trimmed = value.trim();
        if trimmed.chars().count() >= 8 {
            self.secrets.push(trimmed.to_owned());
        }
    }

    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        let mut output = text.to_owned();
        for secret in &self.secrets {
            if output.contains(secret.as_str()) {
                output = output.replace(secret.as_str(), REDACTION_PLACEHOLDER);
            }
        }
        redact_generic_secrets(&output)
    }

    #[must_use]
    pub fn redact_bytes(&self, bytes: &[u8]) -> String {
        self.redact(&String::from_utf8_lossy(bytes))
    }
}

/// Credential shapes recognised without being told the value.
///
/// One list, three consumers: the redactor below, the payload leak scan in
/// `validate`, and the receipt privacy gate in `receipt`. They used to keep
/// three divergent copies, and the gate that refuses to emit a leaking receipt
/// had the shortest one — so the last line of defence recognised the fewest
/// shapes.
pub const SECRET_TOKEN_PREFIXES: [&str; 8] = [
    "sk-",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "-----BEGIN",
];

/// Mask prefixed tokens and `Bearer` headers wherever they appear.
fn redact_generic_secrets(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while !rest.is_empty() {
        for prefix in SECRET_TOKEN_PREFIXES {
            if rest.starts_with(prefix) {
                let token_len = prefix.len()
                    + rest[prefix.len()..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                        .map(char::len_utf8)
                        .sum::<usize>();
                // A bare prefix with nothing after it is not a token.
                if token_len > prefix.len() + 8 {
                    output.push_str(REDACTION_PLACEHOLDER);
                    rest = &rest[token_len..];
                    continue 'outer;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("Bearer ") {
            // Bounded by the token's own alphabet rather than by whitespace: a
            // header quoted inside JSON is followed by `"` and `}`, and eating
            // those would leave unparseable evidence behind. The dot is here
            // because a JWT carries two.
            let token_len = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .map(char::len_utf8)
                .sum::<usize>();
            if token_len >= 8 {
                output.push_str("Bearer ");
                output.push_str(REDACTION_PLACEHOLDER);
                rest = &after[token_len..];
                continue;
            }
        }
        let step = rest.chars().next().map_or(1, char::len_utf8);
        output.push_str(&rest[..step]);
        rest = &rest[step..];
    }
    output
}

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
    /// Anything else the CLI reports; kept verbatim rather than guessed at.
    Other(String),
}

impl HealStatus {
    #[must_use]
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "awaiting_approval" | "awaiting-approval" => Self::AwaitingApproval,
            "done" | "completed" | "succeeded" | "success" => Self::Done,
            "failed" | "error" => Self::Failed,
            other => Self::Other(other.to_owned()),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::AwaitingApproval => "awaiting_approval",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Other(value) => value.as_str(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url() -> SourceUrl {
        SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap()
    }

    fn collector() -> CollectorId {
        CollectorId::parse("c_mpohus372o5tmid1jk").unwrap()
    }

    #[test]
    fn collector_ids_match_the_documented_shape() {
        assert!(CollectorId::parse("c_mp3tuab31lswoxvpws").is_ok());
        assert!(CollectorId::parse("  c_mp3tuab31lswoxvpws  ").is_ok());
        // Anything that could become another argument is refused.
        assert!(CollectorId::parse("c_abc; rm -rf /").is_err());
        assert!(CollectorId::parse("--reject").is_err());
        assert!(CollectorId::parse("c_ab").is_err());
        assert!(CollectorId::parse("mp3tuab31lswoxvpws").is_err());
        assert!(CollectorId::parse("c_$(whoami)").is_err());
    }

    #[test]
    fn option_shaped_text_never_becomes_a_bare_positional() {
        assert!(BoundedPrompt::description("--name evil").is_err());
        assert!(BoundedPrompt::heal_prompt("-o /etc/passwd").is_err());
        // Ordinary prose that merely contains a dash is fine.
        assert!(BoundedPrompt::description("recover the prize-type field").is_ok());
    }

    #[test]
    fn every_allowlisted_operation_is_covered_by_the_security_invariants() {
        // The sample list is what the shell/credential/smuggling tests iterate,
        // so an operation missing from it is an operation nobody checked.
        assert_eq!(
            sample_operations().len(),
            6,
            "an operation was added without extending the security sample"
        );
    }

    #[test]
    fn prompts_are_bounded_to_the_limits_the_cli_documents() {
        assert!(BoundedPrompt::description(&"x".repeat(MAX_DESCRIPTION_CHARS)).is_ok());
        assert!(BoundedPrompt::description(&"x".repeat(MAX_DESCRIPTION_CHARS + 1)).is_err());
        assert!(BoundedPrompt::heal_prompt(&"x".repeat(MAX_HEAL_PROMPT_CHARS)).is_ok());
        assert!(BoundedPrompt::heal_prompt(&"x".repeat(MAX_HEAL_PROMPT_CHARS + 1)).is_err());
        assert!(BoundedPrompt::heal_prompt("   ").is_err());
    }

    #[test]
    fn prompts_normalize_newlines_away() {
        let prompt = BoundedPrompt::heal_prompt("recover\nthe   prize\tfield").unwrap();
        assert_eq!(prompt.as_str(), "recover the prize field");
    }

    #[test]
    fn scraper_names_reject_argument_shaped_text() {
        assert!(ScraperName::parse("sourcemender-opportunities").is_ok());
        assert!(ScraperName::parse("--name").is_err());
        assert!(ScraperName::parse("has space").is_err());
        assert!(ScraperName::parse("").is_err());
    }

    #[test]
    fn run_argv_matches_the_documented_command() {
        let operation = ScraperOperation::Run {
            collector_id: collector(),
            url: url(),
            sync: true,
        };
        assert_eq!(
            operation.argv(),
            vec![
                "scraper",
                "run",
                "c_mpohus372o5tmid1jk",
                "https://www.wemakedevs.org/hackathons/scrape-verse",
                "--sync",
                "--timeout",
                "600",
                "--json",
            ]
        );
    }

    #[test]
    fn heal_argv_never_requests_auto_approval() {
        let operation = ScraperOperation::Heal {
            collector_id: collector(),
            prompt: BoundedPrompt::heal_prompt("hardware_prize returns null").unwrap(),
            verify_url: url(),
        };
        let argv = operation.argv();
        assert_eq!(argv[0], "scraper");
        assert_eq!(argv[1], "heal");
        assert_eq!(argv[2], "c_mpohus372o5tmid1jk");
        assert_eq!(argv[3], "hardware_prize returns null");
        assert!(
            !argv.iter().any(|arg| arg == "--auto-approve"),
            "the approval boundary must never be bypassed at the adapter"
        );
        assert!(!argv.iter().any(|arg| arg == "--auto-save"));
    }

    #[test]
    fn approve_and_reject_differ_only_by_the_documented_flag() {
        let approve = ScraperOperation::Approve {
            collector_id: collector(),
            decision: ApprovalDecision::Approve,
            verify_url: url(),
        };
        let reject = ScraperOperation::Approve {
            collector_id: collector(),
            decision: ApprovalDecision::Reject,
            verify_url: url(),
        };
        assert!(!approve.argv().contains(&"--reject".to_owned()));
        assert!(reject.argv().contains(&"--reject".to_owned()));
    }

    #[test]
    fn an_approval_saves_the_template_it_just_authorized() {
        let approve = ScraperOperation::Approve {
            collector_id: collector(),
            decision: ApprovalDecision::Approve,
            verify_url: url(),
        };
        // Without this the heal job completes but the collector keeps its old
        // template, so the "repaired collector runs again" step silently
        // re-collects the broken data.
        assert!(
            approve.argv().contains(&"--auto-save".to_owned()),
            "an approved repair must be written back to the collector"
        );
        // A rejection must leave the collector untouched.
        let reject = ScraperOperation::Approve {
            collector_id: collector(),
            decision: ApprovalDecision::Reject,
            verify_url: url(),
        };
        assert!(!reject.argv().contains(&"--auto-save".to_owned()));
    }

    #[test]
    fn saving_a_repair_never_becomes_approving_one_unseen() {
        for operation in sample_operations() {
            assert!(
                !operation.argv().iter().any(|arg| arg == "--auto-approve"),
                "{} would skip the review step",
                operation.label()
            );
        }
    }

    #[test]
    fn every_data_operation_requests_machine_readable_output() {
        for operation in sample_operations() {
            // `--version` prints a bare version string and is the one operation
            // Rust reads as text rather than parsing as a result envelope.
            if matches!(operation, ScraperOperation::Version) {
                continue;
            }
            assert!(
                operation.argv().contains(&"--json".to_owned()),
                "{} did not request --json",
                operation.label()
            );
        }
    }

    #[test]
    fn no_operation_can_reach_a_shell_or_smuggle_a_credential() {
        for operation in sample_operations() {
            for argument in operation.argv() {
                assert!(
                    !matches!(argument.as_str(), "-c" | "sh" | "bash" | "eval"),
                    "{} emitted a shell-shaped argument",
                    operation.label()
                );
                assert!(
                    !argument.contains("--api-key") && !argument.starts_with("-k"),
                    "{} put a credential flag in argv",
                    operation.label()
                );
            }
        }
        // The credential travels by environment, and only by environment.
        assert!(environment_allowlist().contains(&API_KEY_ENV));
    }

    #[test]
    fn the_npx_fallback_prefixes_the_package_without_a_global_install() {
        let binary = ResolvedBinary::npx("npx");
        let argv = binary.full_argv(&ScraperOperation::Version);
        assert_eq!(binary.program, "npx");
        assert_eq!(argv, vec!["-y", "-p", CLI_PACKAGE, CLI_BINARY, "--version"]);
        assert_eq!(binary.source, BinarySource::Npx);
    }

    #[test]
    fn a_configured_binary_needs_no_prefix() {
        let binary = ResolvedBinary::configured("/opt/brightdata/bin/brightdata");
        assert!(binary.prefix_args.is_empty());
        assert_eq!(
            binary.full_argv(&ScraperOperation::Version),
            vec!["--version"]
        );
    }

    #[test]
    fn timeout_classes_are_finite_and_outlive_the_cli_poll() {
        for class in [
            TimeoutClass::Immediate,
            TimeoutClass::Collection,
            TimeoutClass::AiJob,
        ] {
            assert!(class.duration() > Duration::ZERO);
            assert!(class.duration() <= Duration::from_secs(24 * 60 * 60));
            if let Some(seconds) = class.cli_seconds() {
                assert!(
                    Duration::from_secs(seconds) < class.duration(),
                    "the CLI must time out before Rust kills the process group"
                );
            }
        }
    }

    #[test]
    fn mutating_operations_are_labelled_as_such() {
        assert!(!ScraperOperation::Version.mutates_remote_state());
        assert!(!ScraperOperation::Run {
            collector_id: collector(),
            url: url(),
            sync: false
        }
        .mutates_remote_state());
        assert!(ScraperOperation::Heal {
            collector_id: collector(),
            prompt: BoundedPrompt::heal_prompt("fix it").unwrap(),
            verify_url: url(),
        }
        .mutates_remote_state());
    }

    #[test]
    fn known_secret_values_are_redacted_exactly() {
        let mut redactor = Redactor::default();
        redactor.add_secret("super-secret-api-key-value");
        let text = "auth failed for super-secret-api-key-value on zone cli_unlocker";
        let redacted = redactor.redact(text);
        assert!(!redacted.contains("super-secret-api-key-value"));
        assert!(redacted.contains(REDACTION_PLACEHOLDER));
        assert!(redacted.contains("cli_unlocker"));
    }

    #[test]
    fn short_values_are_never_registered_as_secrets() {
        let mut redactor = Redactor::default();
        redactor.add_secret("ok");
        assert_eq!(redactor.redact("ok then"), "ok then");
    }

    #[test]
    fn unknown_credential_shapes_are_redacted_too() {
        let redactor = Redactor::default();
        let credential_shape = format!("{}{}", "sk-live", "A".repeat(20));
        let input = format!("token {credential_shape} and Bearer abcdef1234567890");
        let redacted = redactor.redact(&input);
        assert!(!redacted.contains(&credential_shape));
        assert!(!redacted.contains("abcdef1234567890"));
        assert!(redacted.contains("Bearer [redacted]"));
    }

    #[test]
    fn redaction_leaves_ordinary_text_intact() {
        let redactor = Redactor::default();
        let text = "collector c_mpohus372o5tmid1jk returned 3 records";
        assert_eq!(redactor.redact(text), text);
    }

    #[test]
    fn heal_status_recognises_the_documented_approval_gate() {
        assert_eq!(
            HealStatus::from_wire("awaiting_approval"),
            HealStatus::AwaitingApproval
        );
        assert_eq!(HealStatus::from_wire("DONE"), HealStatus::Done);
        assert_eq!(HealStatus::from_wire("failed"), HealStatus::Failed);
        assert_eq!(
            HealStatus::from_wire("queued"),
            HealStatus::Other("queued".to_owned())
        );
    }

    fn sample_operations() -> Vec<ScraperOperation> {
        vec![
            ScraperOperation::Discover {
                query: BoundedPrompt::description("ai hardware hackathons").unwrap(),
                intent: BoundedPrompt::description(crate::default_intent()).unwrap(),
                limit: 10,
            },
            ScraperOperation::Version,
            ScraperOperation::Create {
                url: url(),
                description: BoundedPrompt::description("extract hackathons").unwrap(),
                name: ScraperName::parse("sourcemender").unwrap(),
            },
            ScraperOperation::Run {
                collector_id: collector(),
                url: url(),
                sync: true,
            },
            ScraperOperation::Heal {
                collector_id: collector(),
                prompt: BoundedPrompt::heal_prompt("recover hardware_prize").unwrap(),
                verify_url: url(),
            },
            ScraperOperation::Approve {
                collector_id: collector(),
                decision: ApprovalDecision::Approve,
                verify_url: url(),
            },
        ]
    }
}
