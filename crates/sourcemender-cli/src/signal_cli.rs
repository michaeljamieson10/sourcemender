//! `sourcemender signal` — SourceMender's Rust-owned public commands.
//!
//! This module is the only place Bright Data is actually spawned. Everything
//! it decides — which operations exist, what argv they produce, what counts as
//! a valid result, whether a repair may be applied — comes from
//! `sourcemender-core`, which is pure and exhaustively tested. What lives here
//! is the part that genuinely needs a process and a filesystem: resolving the
//! executable, running it through the bounded process transport, and
//! persisting the evidence trail.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sourcemender_core::{
    environment_allowlist, validate_payload, AdapterError, AnalysisRequest, ApprovalDecision,
    ApprovalRecord, BinarySource, BoundedPrompt, CollectorId, ExtractionContract, HealProposal,
    HealRequest, Redactor, ResolvedBinary, RunDurations, RunId, RunJournal, RunMode, RunReceipt,
    RunState, ScraperName, ScraperOperation, SourceUrl, ValidationReport, ValidationSummary,
    API_KEY_ENV, BINARY_ENV, CLI_ALIAS, CLI_BINARY, CLI_PACKAGE, DEFAULT_MAX_HEAL_ROUNDS,
    MAX_CAPTURED_OUTPUT_BYTES,
};
use sourcemender_foundation::{Fingerprint, UtcTimestamp};

use crate::policy::{enforce_remote_policy, ExternalCliError, RemoteEffect};
use crate::process::{self, WorkerProcessError};

const PATH: &[&str] = &["signal"];
const CONFIG_SCHEMA_VERSION: &str = "sourcemender.signal-config.v1";

/// Where SourceMender keeps its configuration and evidence inside a project.
///
/// A new subtree owned entirely by this feature — it does not re-derive or
/// duplicate any existing project-layout knowledge.
const SIGNAL_DIR: &str = "sourcemender/signal";

pub fn public_paths() -> Vec<Vec<String>> {
    [
        vec!["signal"],
        vec!["signal", "doctor"],
        vec!["signal", "init"],
        vec!["signal", "source", "create"],
        vec!["signal", "collect"],
        vec!["signal", "heal"],
        vec!["signal", "approve"],
        vec!["signal", "status"],
        vec!["signal", "brief"],
        vec!["signal", "discover"],
        vec!["signal", "verify"],
        vec!["signal", "report"],
        vec!["signal", "run"],
    ]
    .into_iter()
    .map(|path| path.into_iter().map(str::to_owned).collect())
    .collect()
}

pub fn try_run(
    args: &[String],
    repo: &Path,
    caller_cwd: &Path,
) -> Option<Result<ExitCode, ExternalCliError>> {
    if !starts_with(args, PATH) {
        return None;
    }
    Some(dispatch(&args[PATH.len()..], repo, caller_cwd))
}

fn dispatch(args: &[String], repo: &Path, caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    if args.is_empty() || contains_help(args) && args.len() == 1 {
        print_help();
        return Ok(ExitCode::SUCCESS);
    }
    let (verb, rest) = match args[0].as_str() {
        "source" => {
            if args.get(1).map(String::as_str) != Some("create") {
                return Err(usage("the only source verb is `signal source create`"));
            }
            ("source create", &args[2..])
        }
        other => (other, &args[1..]),
    };
    if contains_help(rest) {
        print_verb_help(verb);
        return Ok(ExitCode::SUCCESS);
    }
    match verb {
        "doctor" => doctor(rest),
        "init" => init(rest, caller_cwd),
        "source create" => source_create(rest, repo, caller_cwd),
        "collect" => collect(rest, caller_cwd),
        "heal" => heal(rest, repo, caller_cwd),
        "approve" => approve(rest, caller_cwd),
        "status" => status(rest, caller_cwd),
        "brief" => brief(rest, caller_cwd),
        "discover" => discover(rest, caller_cwd),
        "verify" => verify(rest, caller_cwd),
        "report" => report(rest, caller_cwd),
        "run" => run_until_valid(rest, repo, caller_cwd),
        other => Err(usage(format!(
            "unknown signal command {other:?}; available: {}",
            public_paths()
                .iter()
                .filter_map(|path| path.get(1..).map(|rest| rest.join(" ")))
                .filter(|verb| !verb.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

// ---------------------------------------------------------------------------
// configuration
// ---------------------------------------------------------------------------

/// Per-project SourceMender configuration.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SignalConfig {
    schema_version: String,
    /// The public page the collector reads.
    source_url: SourceUrl,
    /// Which extraction contract the run must satisfy.
    contract_id: String,
    /// The Bright Data collector, once one exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    collector_id: Option<CollectorId>,
    max_heal_rounds: u32,
    /// When set, replay fixtures from this project-relative directory instead
    /// of calling Bright Data. Always surfaced as FIXTURE mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    fixtures: Option<String>,
}

impl SignalConfig {
    fn contract(&self) -> Result<ExtractionContract, ExternalCliError> {
        ExtractionContract::by_id(&self.contract_id).ok_or_else(|| {
            usage(format!(
                "unknown contract {:?}; available: {}",
                self.contract_id,
                ExtractionContract::catalog()
                    .iter()
                    .map(|contract| contract.contract_id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
    }

    fn mode(&self) -> RunMode {
        if self.fixtures.is_some() {
            RunMode::Fixture
        } else {
            RunMode::Live
        }
    }
}

/// `--fixtures` names a directory *inside* the project, and only inside it.
///
/// Rejected at configuration time so an escaping value is never persisted, and
/// checked again where it is joined — the same belt-and-braces the rest of this
/// feature uses for anything that becomes a path.
fn project_relative_fixtures(value: &str) -> Result<String, ExternalCliError> {
    let path = Path::new(value);
    let escapes = path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir));
    if escapes || value.trim().is_empty() {
        return Err(usage(format!(
            "--fixtures must name a directory inside the project, not {value:?}"
        )));
    }
    Ok(value.to_owned())
}

fn signal_dir(project: &Path) -> PathBuf {
    project.join(SIGNAL_DIR)
}

fn config_path(project: &Path) -> PathBuf {
    signal_dir(project).join("config.json")
}

fn load_config(project: &Path) -> Result<SignalConfig, ExternalCliError> {
    let path = config_path(project);
    let bytes = fs::read(&path).map_err(|_| {
        runtime(
            "this project has no SourceMender configuration yet; run `sourcemender signal init` first",
        )
    })?;
    let config: SignalConfig = serde_json::from_slice(&bytes)
        .map_err(|error| runtime(format!("signal config is unreadable: {error}")))?;
    if config.schema_version != CONFIG_SCHEMA_VERSION {
        return Err(runtime(format!(
            "signal config declares schema {} but this build reads {CONFIG_SCHEMA_VERSION}",
            config.schema_version
        )));
    }
    Ok(config)
}

fn save_config(project: &Path, config: &SignalConfig) -> Result<(), ExternalCliError> {
    let directory = signal_dir(project);
    fs::create_dir_all(&directory).map_err(|error| runtime(error.to_string()))?;
    let bytes = serde_json::to_vec_pretty(config).map_err(|error| runtime(error.to_string()))?;
    fs::write(config_path(project), bytes).map_err(|error| runtime(error.to_string()))
}

// ---------------------------------------------------------------------------
// run journal persistence
// ---------------------------------------------------------------------------

fn runs_dir(project: &Path) -> PathBuf {
    signal_dir(project).join("runs")
}

fn run_dir(project: &Path, run_id: &RunId) -> PathBuf {
    runs_dir(project).join(run_id.as_str())
}

/// The run the resumable verbs act on: the most recent one on disk.
fn latest_run(project: &Path) -> Result<RunJournal, ExternalCliError> {
    let mut candidates: Vec<PathBuf> = fs::read_dir(runs_dir(project))
        .map_err(|_| runtime("no SourceMender runs exist yet; run `sourcemender signal collect`"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("journal.json").is_file())
        .collect();
    // Run ids are timestamp-ordered, so lexicographic order is chronological.
    candidates.sort();
    let newest = candidates.last().ok_or_else(|| {
        runtime("no SourceMender runs exist yet; run `sourcemender signal collect`")
    })?;
    let bytes =
        fs::read(newest.join("journal.json")).map_err(|error| runtime(error.to_string()))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| runtime(format!("run journal is unreadable: {error}")))
}

fn save_journal(project: &Path, journal: &RunJournal) -> Result<(), ExternalCliError> {
    let directory = run_dir(project, &journal.run_id);
    fs::create_dir_all(&directory).map_err(|error| runtime(error.to_string()))?;
    let bytes = serde_json::to_vec_pretty(journal).map_err(|error| runtime(error.to_string()))?;
    fs::write(directory.join("journal.json"), bytes).map_err(|error| runtime(error.to_string()))
}

/// Write one piece of evidence, verbatim.
///
/// Redaction happens once, where a worker's bytes enter the process
/// ([`redacted`]), and never again. Redacting on the way to disk instead would
/// mean fingerprints were taken over different bytes than the ones stored, so
/// the first response that ever tripped the redactor would make `signal verify`
/// report tampering on evidence nobody touched.
fn write_evidence(
    project: &Path,
    journal: &RunJournal,
    name: &str,
    bytes: &[u8],
) -> Result<(), ExternalCliError> {
    let directory = run_dir(project, &journal.run_id);
    fs::create_dir_all(&directory).map_err(|error| runtime(error.to_string()))?;
    fs::write(directory.join(name), bytes).map_err(|error| runtime(error.to_string()))
}

/// The bytes a worker returned, with anything credential-shaped removed.
///
/// Every later step — hashing, validating, persisting — uses only these, so the
/// artifact on disk is byte-for-byte the artifact that was fingerprinted.
fn redacted(redactor: &Redactor, stdout: &[u8]) -> Vec<u8> {
    redactor.redact_bytes(stdout).into_bytes()
}

/// A run id no existing run is already using.
///
/// Run ids are second-granular, so two collections inside the same clock second
/// would otherwise share a directory — and the second run would inherit the
/// first one's heal, approval and document files and verify green over another
/// run's bytes. The suffix is fixed-width so the lexicographic ordering
/// [`latest_run`] depends on stays chronological.
fn unique_run_id(project: &Path, now: UtcTimestamp) -> Result<RunId, ExternalCliError> {
    let base = new_run_id(now)?;
    if !run_dir(project, &base).exists() {
        return Ok(base);
    }
    for attempt in 2..=99_u32 {
        let candidate = RunId::parse(&format!("{}-{attempt:02}", base.as_str()))
            .map_err(|error| runtime(error.to_string()))?;
        if !run_dir(project, &candidate).exists() {
            return Ok(candidate);
        }
    }
    Err(runtime(
        "99 runs already exist for this second; wait a moment and try again",
    ))
}

fn new_run_id(now: UtcTimestamp) -> Result<RunId, ExternalCliError> {
    // `2026-08-17T12:00:00Z` -> `run-20260817-120000`
    let raw = now.to_rfc3339();
    let compact: String = raw
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(14)
        .collect();
    let (date, time) = compact.split_at(8.min(compact.len()));
    RunId::parse(&format!("run-{date}-{time}")).map_err(|error| runtime(error.to_string()))
}

// ---------------------------------------------------------------------------
// executing Bright Data
// ---------------------------------------------------------------------------

/// How a Bright Data operation is carried out for this run.
enum Executor {
    /// Real calls through the official CLI.
    Live {
        binary: ResolvedBinary,
        redactor: Redactor,
    },
    /// Checked-in JSON replayed offline. Never claimed as live.
    Fixture { directory: PathBuf },
}

struct ExecOutput {
    stdout: Vec<u8>,
    elapsed_ms: u64,
}

impl Executor {
    fn build(config: &SignalConfig, project: &Path) -> Result<Self, ExternalCliError> {
        if let Some(fixtures) = &config.fixtures {
            // Re-checked here, not only at `init`: a hand-edited config.json
            // must not be able to point the replay at an arbitrary directory.
            project_relative_fixtures(fixtures)?;
            let directory = project.join(fixtures);
            if !directory.is_dir() {
                return Err(runtime(format!(
                    "fixture directory {fixtures} does not exist in this project"
                )));
            }
            return Ok(Self::Fixture { directory });
        }
        Ok(Self::Live {
            binary: resolve_binary()?,
            redactor: Redactor::from_env(),
        })
    }

    fn mode(&self) -> RunMode {
        match self {
            Self::Live { .. } => RunMode::Live,
            Self::Fixture { .. } => RunMode::Fixture,
        }
    }

    fn binary_source(&self) -> BinarySource {
        match self {
            Self::Live { binary, .. } => binary.source,
            // A fixture run resolved nothing; recording the npx default here
            // would imply a call that never happened, so the receipt's
            // `mode: fixture` is what carries the meaning.
            Self::Fixture { .. } => BinarySource::Configured,
        }
    }

    fn redactor(&self) -> Redactor {
        match self {
            Self::Live { redactor, .. } => redactor.clone(),
            Self::Fixture { .. } => Redactor::default(),
        }
    }

    /// Run `operation`, or replay `fixture` when offline.
    fn execute(
        &self,
        operation: &ScraperOperation,
        fixture: &str,
    ) -> Result<ExecOutput, ExternalCliError> {
        let started = Instant::now();
        match self {
            Self::Fixture { directory } => {
                let path = directory.join(fixture);
                let stdout = fs::read(&path).map_err(|_| {
                    runtime(format!(
                        "fixture {fixture} is missing from the fixture directory"
                    ))
                })?;
                Ok(ExecOutput {
                    stdout,
                    elapsed_ms: elapsed_ms(started),
                })
            }
            Self::Live { binary, redactor } => {
                // Every live Bright Data call reaches a third party.
                enforce_remote_policy(if operation.mutates_remote_state() {
                    RemoteEffect::ExplicitRemoteMutation
                } else {
                    RemoteEffect::ExplicitRemoteRead
                })?;
                let mut command = Command::new(&binary.program);
                command.args(binary.full_argv(operation));
                // The ambient environment is never forwarded wholesale.
                command.env_clear();
                for name in environment_allowlist() {
                    if let Some(value) = env::var_os(name) {
                        command.env(name, value);
                    }
                }
                // Machine-facing and must never prompt: EOF on stdin keeps
                // Ctrl-C ownership in the Rust front door.
                command.stdin(Stdio::null());
                let captured = process::run_bounded_capture(
                    &mut command,
                    operation.timeout_class().duration(),
                    MAX_CAPTURED_OUTPUT_BYTES,
                )
                .map_err(process_error)?;
                if !captured.status.success() {
                    let detail = redactor.redact_bytes(&captured.stderr);
                    let detail = detail.trim();
                    return Err(ExternalCliError {
                        code: "SIGNAL_BRIGHTDATA_FAILED",
                        message: format!(
                            "bright data {} failed{}",
                            operation.label(),
                            if detail.is_empty() {
                                String::new()
                            } else {
                                format!(": {}", first_lines(detail, 5))
                            }
                        ),
                        exit_code: 1,
                    });
                }
                Ok(ExecOutput {
                    stdout: captured.stdout,
                    elapsed_ms: elapsed_ms(started),
                })
            }
        }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Locate the Bright Data CLI: explicit override, then PATH, then npx.
///
/// The npx fallback means a clean checkout can drive Bright Data without
/// installing anything globally.
fn resolve_binary() -> Result<ResolvedBinary, ExternalCliError> {
    if let Some(configured) = env::var_os(BINARY_ENV) {
        let path = PathBuf::from(&configured);
        if !path.is_file() {
            return Err(runtime(format!(
                "{BINARY_ENV} points at {} which is not a file",
                path.display()
            )));
        }
        return Ok(ResolvedBinary::configured(
            path.to_string_lossy().into_owned(),
        ));
    }
    for name in [CLI_BINARY, CLI_ALIAS] {
        if let Some(found) = which(name) {
            return Ok(ResolvedBinary::on_path(
                found.to_string_lossy().into_owned(),
            ));
        }
    }
    if let Some(npx) = which("npx") {
        return Ok(ResolvedBinary::npx(npx.to_string_lossy().into_owned()));
    }
    Err(ExternalCliError {
        code: "SIGNAL_BRIGHTDATA_UNAVAILABLE",
        message: format!(
            "could not find the Bright Data CLI. Install it with `npm install -g {CLI_PACKAGE}`, \
             or point {BINARY_ENV} at the executable, or install Node so the `npx` fallback works."
        ),
        exit_code: 1,
    })
}

fn which(name: &str) -> Option<PathBuf> {
    env::var_os("PATH").and_then(|paths| {
        env::split_paths(&paths)
            .map(|directory| directory.join(name))
            .find(|candidate| is_executable(candidate))
    })
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

// ---------------------------------------------------------------------------
// verbs
// ---------------------------------------------------------------------------

fn doctor(args: &[String]) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(args, &[], &["--json"])?;
    let json_output = options.flag("--json");

    let binary = resolve_binary();
    let mut report = json!({
        "schema_version": "sourcemender.signal-doctor.v1",
        "cli_package": CLI_PACKAGE,
    });

    match &binary {
        Ok(resolved) => {
            report["binary_source"] = json!(resolved.source.as_str());
            report["binary_available"] = json!(true);
            let redactor = Redactor::from_env();
            let executor = Executor::Live {
                binary: resolved.clone(),
                redactor,
            };
            match executor.execute(&ScraperOperation::Version, "version.txt") {
                Ok(output) => {
                    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                    report["cli_version"] = json!(version);
                    report["cli_reachable"] = json!(true);
                }
                Err(error) => {
                    report["cli_reachable"] = json!(false);
                    report["cli_error"] = json!(error.message);
                }
            }
        }
        Err(error) => {
            report["binary_available"] = json!(false);
            report["binary_error"] = json!(error.message);
        }
    }

    // Credential *presence* only. The value is never read into the report.
    let has_env_key = env::var_os(API_KEY_ENV).is_some_and(|value| !value.is_empty());
    let credential_store = credential_store_path();
    let has_stored_credentials = credential_store
        .as_ref()
        .is_some_and(|path| path.join("credentials.json").is_file());
    report["credentials"] = json!({
        "environment_variable_set": has_env_key,
        "credential_store_present": has_stored_credentials,
        "ready": has_env_key || has_stored_credentials,
    });
    report["contracts"] = json!(ExtractionContract::catalog()
        .iter()
        .map(|contract| json!({"id": contract.contract_id, "label": contract.label}))
        .collect::<Vec<_>>());

    // Reachability is part of readiness: a resolved binary that cannot execute
    // is not "ready for live Scraper Studio calls".
    let ready = report["binary_available"] == json!(true)
        && report["cli_reachable"] == json!(true)
        && report["credentials"]["ready"] == json!(true);
    report["ready"] = json!(ready);
    let code = if ready {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    };

    if json_output {
        // The same exit code in both modes, so an agent branching on it sees
        // what a human sees.
        return write_json(&report).map(|()| code);
    }

    println!("SourceMender — Bright Data readiness");
    println!(
        "  CLI:          {}",
        report["cli_version"].as_str().map_or_else(
            || "not reachable".to_owned(),
            |version| format!(
                "v{version} ({})",
                report["binary_source"].as_str().unwrap_or("unknown")
            )
        )
    );
    for key in ["binary_error", "cli_error"] {
        if let Some(error) = report[key].as_str() {
            println!("                {error}");
        }
    }
    println!(
        "  Credentials:  {}",
        if ready {
            "present"
        } else {
            "MISSING — run `brightdata login`, or export BRIGHTDATA_API_KEY"
        }
    );
    println!("  Contracts:");
    for contract in ExtractionContract::catalog() {
        println!("    {:<32} {}", contract.contract_id, contract.label);
    }
    println!(
        "\n  {}",
        if ready {
            "Ready for live Scraper Studio calls."
        } else {
            "Not ready for live calls. Fixture mode still works offline."
        }
    );
    Ok(code)
}

fn credential_store_path() -> Option<PathBuf> {
    if let Some(base) = env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(base).join("brightdata-cli"));
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/brightdata-cli"))
}

fn init(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(
        args,
        &[
            "--project-dir",
            "--url",
            "--contract",
            "--collector",
            "--fixtures",
            "--max-heal-rounds",
        ],
        &["--json", "--reset"],
    )?;
    let project = options.project_dir(caller_cwd)?;
    let url = options
        .value("--url")
        .ok_or_else(|| usage("--url is required"))?;
    let source_url = SourceUrl::parse(url)
        .map_err(|problem| usage(format!("--url is not a usable public URL: {problem:?}")))?;
    let contract_id = options
        .value("--contract")
        .unwrap_or("opportunity-hardware-grade")
        .to_owned();
    if ExtractionContract::by_id(&contract_id).is_none() {
        return Err(usage(format!("unknown contract {contract_id:?}")));
    }
    let collector_id = options
        .value("--collector")
        .map(CollectorId::parse)
        .transpose()
        .map_err(adapter_error)?;
    // Pinned to one. A second round would repair the *first* round's rejection
    // and overwrite its evidence in place — collect-1.json, validation-1.json and
    // the proposal all share one name per run — so advertising a range would
    // advertise a destructive path.
    let max_heal_rounds = options
        .value("--max-heal-rounds")
        .map(|raw| {
            raw.parse::<u32>()
                .ok()
                .filter(|rounds| *rounds == DEFAULT_MAX_HEAL_ROUNDS)
                .ok_or_else(|| {
                    usage(
                        "--max-heal-rounds must be 1: a second round would overwrite the first \
                         round's evidence. Start a new run instead.",
                    )
                })
        })
        .transpose()?
        .unwrap_or(DEFAULT_MAX_HEAL_ROUNDS);

    // Tightening the contract is a documented mid-run step, and it goes through
    // `init`. Rebuilding the config from scratch would silently drop the
    // collector, the fixture directory and the heal budget — so anything not
    // named on this invocation is carried forward. `--reset` is the deliberate
    // wipe.
    let previous = if options.flag("--reset") {
        None
    } else {
        load_config(&project).ok()
    };
    let config = SignalConfig {
        schema_version: CONFIG_SCHEMA_VERSION.to_owned(),
        source_url,
        contract_id,
        collector_id: collector_id
            .or_else(|| previous.as_ref().and_then(|c| c.collector_id.clone())),
        max_heal_rounds,
        fixtures: options
            .value("--fixtures")
            .map(project_relative_fixtures)
            .transpose()?
            .or_else(|| previous.as_ref().and_then(|c| c.fixtures.clone())),
    };
    save_config(&project, &config)?;

    if options.flag("--json") {
        return write_json(&json!({
            "schema_version": "sourcemender.signal-init.v1",
            "config_path": format!("{SIGNAL_DIR}/config.json"),
            "contract_id": config.contract_id,
            "mode": config.mode().as_str(),
        }))
        .map(|()| ExitCode::SUCCESS);
    }
    println!("SourceMender configured ({})", config.mode().banner());
    println!("  contract:  {}", config.contract_id);
    println!("  source:    {}", config.source_url.display_origin());
    match &config.collector_id {
        Some(collector) => println!("  collector: {}", collector.as_str()),
        None => println!("  collector: none yet — run `sourcemender signal source create`"),
    }
    Ok(ExitCode::SUCCESS)
}

fn source_create(
    args: &[String],
    _repo: &Path,
    caller_cwd: &Path,
) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(
        args,
        &["--project-dir", "--name", "--describe"],
        &["--json"],
    )?;
    let project = options.project_dir(caller_cwd)?;
    let mut config = load_config(&project)?;
    let contract = config.contract()?;

    let description = options
        .value("--describe")
        .map_or_else(|| contract.collector_brief(), str::to_owned);
    let description = BoundedPrompt::description(&description).map_err(adapter_error)?;
    let name = ScraperName::parse(
        options
            .value("--name")
            .unwrap_or("sourcemender-opportunities"),
    )
    .map_err(adapter_error)?;

    let executor = Executor::build(&config, &project)?;
    let operation = ScraperOperation::Create {
        url: config.source_url.clone(),
        description: description.clone(),
        name: name.clone(),
    };
    let json_output = options.flag("--json");
    progress(
        json_output,
        &format!(
            "Creating a Bright Data collector ({}). Scraper Studio's AI takes 5-15 minutes.",
            executor.mode().banner()
        ),
    );
    let output = executor.execute(&operation, "create.json")?;
    let envelope: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| runtime(format!("scraper create returned unreadable JSON: {error}")))?;
    let collector_id = envelope
        .get("collector_id")
        .and_then(Value::as_str)
        .ok_or_else(|| runtime("scraper create did not return a collector_id"))?;
    let collector_id = CollectorId::parse(collector_id).map_err(adapter_error)?;

    config.collector_id = Some(collector_id.clone());
    save_config(&project, &config)?;

    // The plain-English brief is the whole input to "a custom collector built
    // from a description", and until now it existed only inside this process.
    // Keep it, with the bytes Bright Data answered with, so the claim can be
    // checked later instead of remembered.
    let redactor = executor.redactor();
    let directory = signal_dir(&project);
    fs::create_dir_all(&directory).map_err(|error| runtime(error.to_string()))?;
    fs::write(
        directory.join("source-create-response.json"),
        redactor.redact_bytes(&output.stdout).as_bytes(),
    )
    .map_err(|error| runtime(error.to_string()))?;
    let record = json!({
        "schema_version": "sourcemender.signal-source-create.v1",
        "collector_id": collector_id.as_str(),
        "scraper_name": name.as_str(),
        "description": description.as_str(),
        "contract_id": config.contract_id,
        // The origin, never the full URL — the same rule the receipt follows.
        "source_origin": config.source_url.display_origin(),
        "mode": executor.mode().as_str(),
        "brightdata_binary_source": executor.binary_source().as_str(),
        "elapsed_ms": output.elapsed_ms,
        "response_fingerprint": Fingerprint::sha256(&output.stdout).to_hex(),
        "created_at": UtcTimestamp::now(),
    });
    let record_bytes =
        serde_json::to_vec_pretty(&record).map_err(|error| runtime(error.to_string()))?;
    fs::write(
        directory.join("source-create.json"),
        redactor.redact_bytes(&record_bytes).as_bytes(),
    )
    .map_err(|error| runtime(error.to_string()))?;

    if json_output {
        return write_json(&json!({
            "schema_version": "sourcemender.signal-source.v1",
            "collector_id": collector_id.as_str(),
            "elapsed_ms": output.elapsed_ms,
            "mode": executor.mode().as_str(),
        }))
        .map(|()| ExitCode::SUCCESS);
    }
    println!("Collector {} created and saved.", collector_id.as_str());
    Ok(ExitCode::SUCCESS)
}

fn collect(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    collect_reporting(args, caller_cwd, None)
}

/// `override_reporting` is `Some(Reporting::Silent)` when `signal run` drives
/// this as a stage rather than as the command the user typed.
fn collect_reporting(
    args: &[String],
    caller_cwd: &Path,
    override_reporting: Option<Reporting>,
) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(args, &["--project-dir"], &["--json", "--sync"])?;
    let project = options.project_dir(caller_cwd)?;
    let config = load_config(&project)?;
    let contract = config.contract()?;
    let collector_id = config.collector_id.clone().ok_or_else(|| {
        runtime("this project has no collector yet; run `sourcemender signal source create`")
    })?;

    let now = UtcTimestamp::now();
    let mut journal = RunJournal::new(
        unique_run_id(&project, now)?,
        &contract.contract_id,
        &config.source_url,
        matches!(config.mode(), RunMode::Fixture),
        now,
    );
    journal.max_heal_rounds = config.max_heal_rounds;
    journal.collector_id = Some(collector_id.clone());

    let executor = Executor::build(&config, &project)?;
    let mut durations = RunDurations::default();
    let report = collect_once(
        &project,
        &mut journal,
        &executor,
        &contract,
        &collector_id,
        &config,
        "collect-1.json",
        "collect-1.json",
        RunState::Collected,
        options.flag("--sync"),
        &mut durations,
    )?;

    write_receipt(&project, &journal, &executor, &config, |receipt| {
        receipt.initial_validation = Some(ValidationSummary::from_report(&report));
        receipt.durations.merge_from(&durations);
    })?;

    emit_collection_result(
        &journal,
        &report,
        override_reporting.unwrap_or_else(|| Reporting::for_verb(options.flag("--json"))),
        &requested_project_dir(&options, &project),
    )
}

/// Run the collector once, validate, and record the evidence.
#[allow(clippy::too_many_arguments)]
fn collect_once(
    project: &Path,
    journal: &mut RunJournal,
    executor: &Executor,
    contract: &ExtractionContract,
    collector_id: &CollectorId,
    config: &SignalConfig,
    fixture: &str,
    evidence_name: &str,
    collected_state: RunState,
    sync: bool,
    durations: &mut RunDurations,
) -> Result<ValidationReport, ExternalCliError> {
    let operation = ScraperOperation::Run {
        collector_id: collector_id.clone(),
        url: config.source_url.clone(),
        sync,
    };
    let output = executor.execute(&operation, fixture)?;
    let payload = redacted(&executor.redactor(), &output.stdout);
    let payload_fingerprint = Fingerprint::sha256(&payload);
    journal
        .transition(
            collected_state,
            UtcTimestamp::now(),
            format!("{} bytes returned", payload.len()),
            Some(payload_fingerprint),
        )
        .map_err(run_error)?;
    write_evidence(project, journal, evidence_name, &payload)?;
    if matches!(collected_state, RunState::Collected) {
        durations.collect_ms = Some(output.elapsed_ms);
    } else {
        durations.recollect_ms = Some(output.elapsed_ms);
    }

    let validation_started = Instant::now();
    let outcome = validate_payload(&payload, contract, UtcTimestamp::now());
    durations.validate_ms = Some(elapsed_ms(validation_started));

    let validation_name = evidence_name.replace("collect", "validation");
    let bytes =
        serde_json::to_vec_pretty(&outcome.report).map_err(|error| runtime(error.to_string()))?;
    write_evidence(project, journal, &validation_name, &bytes)?;

    let next = if outcome.report.status.passed() {
        RunState::Validated
    } else {
        RunState::ValidationFailed
    };
    journal
        .transition(
            next,
            UtcTimestamp::now(),
            outcome.report.headline(),
            Some(outcome.report.payload_fingerprint),
        )
        .map_err(run_error)?;

    if let Some(document) = &outcome.document {
        let bytes = document
            .to_canonical_json()
            .map_err(|error| runtime(error.to_string()))?;
        write_evidence(project, journal, "document.json", &bytes)?;
        journal
            .transition(
                RunState::Accepted,
                UtcTimestamp::now(),
                "document accepted as canonical",
                document.fingerprint().ok(),
            )
            .map_err(run_error)?;
    }
    save_journal(project, journal)?;
    Ok(outcome.report)
}

fn heal(args: &[String], repo: &Path, caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    heal_reporting(args, repo, caller_cwd, None)
}

fn heal_reporting(
    args: &[String],
    repo: &Path,
    caller_cwd: &Path,
    override_reporting: Option<Reporting>,
) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(args, &["--project-dir"], &["--json"])?;
    let project = options.project_dir(caller_cwd)?;
    let config = load_config(&project)?;
    let contract = config.contract()?;
    let mut journal = latest_run(&project)?;

    if journal.state != RunState::ValidationFailed {
        return Err(runtime(format!(
            "the latest run is `{}`, not a rejected collection; there is nothing to repair",
            journal.state.as_str()
        )));
    }
    let collector_id = journal
        .collector_id
        .clone()
        .ok_or_else(|| runtime("the run has no collector to repair"))?;

    let report = read_report(&project, &journal, "validation-1.json")?;
    let request = HealRequest::from_report(
        &report,
        &contract,
        collector_id,
        config.source_url.clone(),
        UtcTimestamp::now(),
    )
    .map_err(adapter_error)?
    .ok_or_else(|| runtime("the recorded validation passed; there is nothing to repair"))?;

    let executor = Executor::build(&config, &project)?;
    let redactor = executor.redactor();
    let reporting =
        override_reporting.unwrap_or_else(|| Reporting::for_verb(options.flag("--json")));
    // Narrative belongs to the human mode only: a JSON caller must receive one
    // document, and a `run` stage must stay out of `run`'s own output.
    let json_output = !matches!(reporting, Reporting::Human);

    journal
        .request_heal(&request, UtcTimestamp::now())
        .map_err(run_error)?;
    let request_bytes =
        serde_json::to_vec_pretty(&request).map_err(|error| runtime(error.to_string()))?;
    write_evidence(&project, &journal, "heal-request.json", &request_bytes)?;
    save_journal(&project, &journal)?;

    progress(
        json_output,
        &format!(
            "Asking Bright Data Scraper Studio to repair the collector ({}).\n  {}\n  This is an AI job and can take several minutes.",
            executor.mode().banner(),
            request.prompt.as_str()
        ),
    );

    let started = Instant::now();
    let output = executor.execute(
        &ScraperOperation::Heal {
            collector_id: request.collector_id.clone(),
            prompt: request.prompt.clone(),
            verify_url: request.verify_url.clone(),
        },
        "heal-response.json",
    )?;
    let heal_ms = elapsed_ms(started);
    let response = redacted(&redactor, &output.stdout);
    write_evidence(&project, &journal, "heal-response.json", &response)?;

    let envelope: Value = serde_json::from_slice(&response)
        .map_err(|error| runtime(format!("scraper heal returned unreadable JSON: {error}")))?;
    let status = envelope
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let proposal = HealProposal {
        collector_id: request.collector_id.clone(),
        status,
        next_step: envelope
            .get("next_step")
            .and_then(Value::as_str)
            .map(str::to_owned),
        response_fingerprint: Fingerprint::sha256(&response),
        request_fingerprint: request.fingerprint(),
        proposed_at: UtcTimestamp::now(),
    };
    journal
        .propose_heal(&proposal, UtcTimestamp::now())
        .map_err(run_error)?;
    let proposal_bytes =
        serde_json::to_vec_pretty(&proposal).map_err(|error| runtime(error.to_string()))?;
    write_evidence(&project, &journal, "heal-proposal.json", &proposal_bytes)?;
    save_journal(&project, &journal)?;

    write_receipt(&project, &journal, &executor, &config, |receipt| {
        receipt.initial_validation = Some(ValidationSummary::from_report(&report));
        receipt.heal_request_fingerprint = Some(request.fingerprint());
        receipt.heal_proposal_fingerprint = Some(proposal.fingerprint());
        receipt.durations.heal_ms = Some(heal_ms);
    })?;

    if reporting.is_json() {
        return write_json(&json!({
            "schema_version": "sourcemender.signal-heal.v1",
            "run_id": journal.run_id.as_str(),
            "state": journal.state.as_str(),
            "brightdata_status": proposal.status,
            "proposal_fingerprint": proposal.fingerprint().to_hex(),
            "requires_approval": true,
            "elapsed_ms": heal_ms,
            "mode": executor.mode().as_str(),
        }))
        .map(|()| ExitCode::SUCCESS);
    }

    if !reporting.prints() {
        return Ok(ExitCode::SUCCESS);
    }
    println!("\nBright Data reported: {}", proposal.status);
    if let Some(next) = &proposal.next_step {
        println!("  {next}");
    }
    println!("\n  Proposal {}", proposal.fingerprint().short(16));
    println!("  This repair is NOT applied. Review it, then run:");
    println!(
        "    sourcemender signal approve --project-dir {}",
        display_relative(&project, repo)
    );
    println!("    (add --reject to discard it instead)");
    Ok(ExitCode::SUCCESS)
}

fn approve(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    approve_with(args, caller_cwd, false)
}

/// `unattended` is true only for `signal run --auto-approve-heal`.
///
/// It is threaded in rather than patched on afterwards so `approval.json` and
/// the receipt cannot disagree about whether a human reviewed the repair.
fn approve_with(
    args: &[String],
    caller_cwd: &Path,
    unattended: bool,
) -> Result<ExitCode, ExternalCliError> {
    // `--sync` reaches the re-collection this verb performs after approving, so
    // it has to be accepted here too; without it the flag the re-collection
    // reads could never be set and `signal run --sync` would silently drop it
    // on the second half of the sequence.
    let options = Options::parse(args, &["--project-dir"], &["--json", "--reject", "--sync"])?;
    let project = options.project_dir(caller_cwd)?;
    let config = load_config(&project)?;
    let contract = config.contract()?;
    let mut journal = latest_run(&project)?;

    let pending = journal.pending_approval.clone().ok_or_else(|| {
        runtime(format!(
            "the latest run is `{}` and has no repair awaiting approval",
            journal.state.as_str()
        ))
    })?;
    // The journal's own copy of the fingerprint cannot detect that the proposal
    // changed — it is the same number on both sides of the comparison. Re-derive
    // it from the artifact a reviewer would actually have opened.
    let stored_proposal: Option<HealProposal> =
        fs::read(run_dir(&project, &journal.run_id).join("heal-proposal.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(proposal) = &stored_proposal {
        if proposal.fingerprint() != pending.proposal_fingerprint {
            return Err(runtime(format!(
                "the stored proposal no longer matches the one this run paused on \
                 (expected {}, found {}); nothing was approved",
                pending.proposal_fingerprint.short(16),
                proposal.fingerprint().short(16)
            )));
        }
    }
    let decision = if options.flag("--reject") {
        ApprovalDecision::Reject
    } else {
        ApprovalDecision::Approve
    };
    let decided_at = UtcTimestamp::now();
    let executor = Executor::build(&config, &project)?;
    let redactor = executor.redactor();
    let json_output = options.flag("--json");

    if matches!(decision, ApprovalDecision::Reject) {
        journal
            .reject(pending.proposal_fingerprint, decided_at)
            .map_err(run_error)?;
        // Tell Bright Data too, so its own pending heal does not linger.
        let output = executor.execute(
            &ScraperOperation::Approve {
                collector_id: pending.collector_id.clone(),
                decision,
                verify_url: config.source_url.clone(),
            },
            "approve.json",
        )?;
        write_evidence(
            &project,
            &journal,
            "approval-response.json",
            &redacted(&redactor, &output.stdout),
        )?;
        // A rejection is as much a decision as an approval, and the evidence
        // trail has to show that someone looked and said no — otherwise a
        // rejected run is indistinguishable from one that was abandoned.
        let approval = ApprovalRecord {
            decision,
            proposal_fingerprint: pending.proposal_fingerprint,
            decided_at,
            auto_approved: unattended,
        };
        let approval_bytes =
            serde_json::to_vec_pretty(&approval).map_err(|error| runtime(error.to_string()))?;
        write_evidence(&project, &journal, "approval.json", &approval_bytes)?;
        save_journal(&project, &journal)?;
        write_receipt(&project, &journal, &executor, &config, |receipt| {
            receipt.heal_request_fingerprint = Some(pending.request_fingerprint);
            receipt.heal_proposal_fingerprint = Some(pending.proposal_fingerprint);
            receipt.approval = Some(approval.clone());
        })?;
        if json_output {
            return write_json(&json!({
                "schema_version": "sourcemender.signal-approve.v1",
                "run_id": journal.run_id.as_str(),
                "state": journal.state.as_str(),
                "decision": "reject",
                "mode": executor.mode().as_str(),
            }))
            .map(|()| ExitCode::SUCCESS);
        }
        println!("Repair rejected. The collector is unchanged.");
        return Ok(ExitCode::SUCCESS);
    }

    let approve_started = Instant::now();
    journal
        .approve(pending.proposal_fingerprint, decided_at)
        .map_err(run_error)?;
    save_journal(&project, &journal)?;

    let output = executor.execute(
        &ScraperOperation::Approve {
            collector_id: pending.collector_id.clone(),
            decision,
            verify_url: config.source_url.clone(),
        },
        "approve.json",
    )?;
    let approve_ms = elapsed_ms(approve_started);
    write_evidence(
        &project,
        &journal,
        "approval-response.json",
        &redacted(&redactor, &output.stdout),
    )?;

    let approval = ApprovalRecord {
        decision,
        proposal_fingerprint: pending.proposal_fingerprint,
        decided_at,
        auto_approved: unattended,
    };
    let approval_bytes =
        serde_json::to_vec_pretty(&approval).map_err(|error| runtime(error.to_string()))?;
    write_evidence(&project, &journal, "approval.json", &approval_bytes)?;
    save_journal(&project, &journal)?;

    progress(
        json_output,
        "Repair approved. Re-running the collector to prove the schema is stable.",
    );

    let initial = read_report(&project, &journal, "validation-1.json").ok();
    let collector_id = pending.collector_id.clone();
    let mut durations = RunDurations {
        approve_ms: Some(approve_ms),
        ..RunDurations::default()
    };
    let report = collect_once(
        &project,
        &mut journal,
        &executor,
        &contract,
        &collector_id,
        &config,
        "collect-2.json",
        "collect-2.json",
        RunState::Recollected,
        options.flag("--sync"),
        &mut durations,
    )?;

    write_receipt(&project, &journal, &executor, &config, |receipt| {
        receipt.initial_validation = initial.as_ref().map(ValidationSummary::from_report);
        receipt.heal_request_fingerprint = Some(pending.request_fingerprint);
        receipt.heal_proposal_fingerprint = Some(pending.proposal_fingerprint);
        receipt.approval = Some(approval.clone());
        receipt.final_validation = Some(ValidationSummary::from_report(&report));
        receipt.durations.merge_from(&durations);
    })?;

    emit_collection_result(
        &journal,
        &report,
        Reporting::for_verb(options.flag("--json")),
        &requested_project_dir(&options, &project),
    )
}

fn status(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(args, &["--project-dir"], &["--json"])?;
    let project = options.project_dir(caller_cwd)?;
    let journal = latest_run(&project)?;
    let receipt_path = run_dir(&project, &journal.run_id).join("receipt.json");
    let receipt: Option<RunReceipt> = fs::read(&receipt_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());

    if options.flag("--json") {
        return write_json(&json!({
            "schema_version": "sourcemender.signal-status.v1",
            "run_id": journal.run_id.as_str(),
            "state": journal.state.as_str(),
            "heal_rounds": journal.heal_rounds,
            "max_heal_rounds": journal.max_heal_rounds,
            "awaiting_approval": journal.state.is_paused(),
            "terminal": journal.state.is_terminal(),
            "mode": if journal.fixture_mode { "fixture" } else { "live" },
            "receipt": receipt,
        }))
        .map(|()| ExitCode::SUCCESS);
    }

    println!("SourceMender run {}", journal.run_id.as_str());
    for line in journal.progress_lines() {
        println!("  {line}");
    }
    println!(
        "\n  State: {} — {}",
        journal.state.as_str(),
        journal.state.summary()
    );
    if let Some(receipt) = &receipt {
        println!();
        for line in receipt.narrative() {
            println!("  {line}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

const MAX_MODEL_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

struct SignalModelService {
    base_url: String,
    model: String,
    immutable_revision: String,
    bearer_token: String,
    timeout_seconds: u64,
}

fn signal_model_service(_project: &Path) -> Result<SignalModelService, ExternalCliError> {
    let required = |name: &'static str| {
        env::var(name).map_err(|_| ExternalCliError {
            code: "SIGNAL_MODEL_PROFILE_ADMISSION_REQUIRED",
            message: format!(
                "SourceMender briefing requires an explicit typed chat service; set {name}"
            ),
            exit_code: 1,
        })
    };
    let base_url = required("SOURCEMENDER_MODEL_BASE_URL")?;
    let model = required("SOURCEMENDER_MODEL_ID")?;
    let immutable_revision = required("SOURCEMENDER_MODEL_REVISION")?;
    let bearer_token = required("SOURCEMENDER_MODEL_TOKEN")?;
    let timeout_seconds = env::var("SOURCEMENDER_MODEL_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=600).contains(value))
        .unwrap_or(120);
    if model.ends_with(":latest")
        || !matches!(immutable_revision.len(), 40 | 64)
        || !immutable_revision
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(ExternalCliError {
            code: "SIGNAL_MODEL_PROFILE_ADMISSION_REQUIRED",
            message: "SourceMender chat service must bind a non-latest model to a 40- or 64-character lowercase immutable revision".to_owned(),
            exit_code: 1,
        });
    }
    Ok(SignalModelService {
        base_url,
        model,
        immutable_revision,
        bearer_token,
        timeout_seconds,
    })
}

/// Find candidate sources with Bright Data before committing to a collector.
fn discover(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(
        args,
        &["--project-dir", "--query", "--intent", "--limit"],
        &["--json"],
    )?;
    let project = options.project_dir(caller_cwd)?;
    let json_output = options.flag("--json");
    // Discovery is what you run *before* choosing a source, and its own epilogue
    // tells you to `init` afterwards — so requiring a configured project first
    // would invert the documented order. It reads nothing from the config but
    // the fixture directory.
    let config = load_config(&project).unwrap_or_else(|_| SignalConfig {
        schema_version: CONFIG_SCHEMA_VERSION.to_owned(),
        source_url: SourceUrl::parse("https://example.invalid/unconfigured")
            .expect("a constant placeholder URL parses"),
        contract_id: ExtractionContract::baseline().contract_id,
        collector_id: None,
        max_heal_rounds: DEFAULT_MAX_HEAL_ROUNDS,
        fixtures: None,
    });
    let query = options
        .value("--query")
        .ok_or_else(|| usage("--query is required"))?;
    let query = BoundedPrompt::description(query).map_err(adapter_error)?;
    let intent_text = options.value("--intent").map_or_else(
        || sourcemender_core::default_intent().to_owned(),
        str::to_owned,
    );
    let intent = BoundedPrompt::description(&intent_text).map_err(adapter_error)?;
    let limit = options
        .value("--limit")
        .map(|raw| {
            raw.parse::<u32>()
                .ok()
                .filter(|value| {
                    (1..=u32::try_from(sourcemender_core::MAX_DISCOVERED_SOURCES).unwrap_or(25))
                        .contains(value)
                })
                .ok_or_else(|| usage("--limit must be 1..=25"))
        })
        .transpose()?
        .unwrap_or(10);

    let executor = Executor::build(&config, &project)?;
    progress(
        json_output,
        &format!(
            "Ranking public sources with Bright Data ({}).",
            executor.mode().banner()
        ),
    );
    let started = Instant::now();
    let output = executor.execute(
        &ScraperOperation::Discover {
            query: query.clone(),
            intent: intent.clone(),
            limit,
        },
        "discover.json",
    )?;
    let elapsed = elapsed_ms(started);

    let report = sourcemender_core::parse_discovery(
        &output.stdout,
        query.as_str(),
        intent.as_str(),
        UtcTimestamp::now(),
    )
    .map_err(|error| ExternalCliError {
        code: "SIGNAL_DISCOVERY_REJECTED",
        message: error.to_string(),
        exit_code: 5,
    })?;

    let redactor = executor.redactor();
    let bytes = serde_json::to_vec_pretty(&report).map_err(|error| runtime(error.to_string()))?;
    let directory = signal_dir(&project);
    fs::create_dir_all(&directory).map_err(|error| runtime(error.to_string()))?;
    // Keep the bytes the report fingerprints. A collector payload is persisted
    // so `signal verify` can re-derive its identity; a discovery response was
    // not, which left `response_fingerprint` naming something no one could ever
    // check. Same treatment, same reason.
    fs::write(
        directory.join("discovery-response.json"),
        redactor.redact_bytes(&output.stdout).as_bytes(),
    )
    .map_err(|error| runtime(error.to_string()))?;
    fs::write(
        directory.join("discovery.json"),
        redactor.redact_bytes(&bytes).as_bytes(),
    )
    .map_err(|error| runtime(error.to_string()))?;

    if json_output {
        return write_json(
            &serde_json::to_value(&report).map_err(|error| runtime(error.to_string()))?,
        )
        .map(|()| ExitCode::SUCCESS);
    }
    println!(
        "\n{} candidate source(s), {} rejected as unusable or duplicate ({}):\n",
        report.sources.len(),
        report.rejected,
        seconds_label(elapsed)
    );
    for (index, source) in report.sources.iter().enumerate() {
        println!(
            "  {}. [{:>3}] {}",
            index + 1,
            source
                .relevance
                .map_or_else(|| "  -".to_owned(), |value| value.to_string()),
            source.title
        );
        println!("        {}", source.url.as_str());
    }
    println!(
        "\nNothing was reconfigured. To collect from one of these, re-run\n  sourcemender signal init --project-dir <project> --url <chosen url> ..."
    );
    Ok(ExitCode::SUCCESS)
}

fn seconds_label(milliseconds: u64) -> String {
    if milliseconds < 1000 {
        format!("{milliseconds} ms")
    } else {
        format!("{:.1} s", milliseconds as f64 / 1000.0)
    }
}

/// Read every evidence file a run left behind.
///
/// Missing files are `None` rather than an error: a run that never healed has
/// no proposal, and the verifier reports those checks as not-applicable.
fn read_evidence(project: &Path, journal: &RunJournal) -> BTreeMap<&'static str, Vec<u8>> {
    let directory = run_dir(project, &journal.run_id);
    let mut files = BTreeMap::new();
    for name in [
        "receipt.json",
        "collect-1.json",
        "validation-1.json",
        "heal-request.json",
        "heal-response.json",
        "heal-proposal.json",
        "approval.json",
        "collect-2.json",
        "validation-2.json",
        "document.json",
        "analysis.json",
    ] {
        if let Ok(bytes) = fs::read(directory.join(name)) {
            files.insert(name, bytes);
        }
    }
    files
}

/// Re-derive every identity in the latest run from its own bytes.
fn verify(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(args, &["--project-dir"], &["--json"])?;
    let project = options.project_dir(caller_cwd)?;
    let json_output = options.flag("--json");
    let journal = latest_run(&project)?;
    let files = read_evidence(&project, &journal);
    let receipt_bytes = files
        .get("receipt.json")
        .ok_or_else(|| runtime("this run has no receipt to verify"))?;

    // Resolve the contract the run declared, so a mismatched contract cannot
    // silently "verify" a run it never judged.
    let receipt: RunReceipt = serde_json::from_slice(receipt_bytes)
        .map_err(|error| runtime(format!("receipt is unreadable: {error}")))?;
    let contract = ExtractionContract::by_id(&receipt.contract_id).ok_or_else(|| {
        runtime(format!(
            "the receipt names contract {:?}, which this build does not know",
            receipt.contract_id
        ))
    })?;

    let evidence = sourcemender_core::RunEvidence {
        receipt_bytes,
        collect_1: files.get("collect-1.json").map(Vec::as_slice),
        validation_1: files.get("validation-1.json").map(Vec::as_slice),
        heal_request: files.get("heal-request.json").map(Vec::as_slice),
        heal_response: files.get("heal-response.json").map(Vec::as_slice),
        heal_proposal: files.get("heal-proposal.json").map(Vec::as_slice),
        approval: files.get("approval.json").map(Vec::as_slice),
        collect_2: files.get("collect-2.json").map(Vec::as_slice),
        validation_2: files.get("validation-2.json").map(Vec::as_slice),
        document: files.get("document.json").map(Vec::as_slice),
    };
    let report = sourcemender_core::verify_run(&evidence, &contract, UtcTimestamp::now());

    let bytes = serde_json::to_vec_pretty(&report).map_err(|error| runtime(error.to_string()))?;
    write_evidence(&project, &journal, "verification.json", &bytes)?;

    if json_output {
        return write_json(
            &serde_json::to_value(&report).map_err(|error| runtime(error.to_string()))?,
        )
        .map(|()| exit_for(report.passed()));
    }

    println!("Verifying run {} from its own bytes\n", report.run_id);
    for check in &report.checks {
        let mark = match check.status {
            sourcemender_core::CheckStatus::Passed => "  ok  ",
            sourcemender_core::CheckStatus::Failed => " FAIL ",
            sourcemender_core::CheckStatus::Skipped => "  --  ",
        };
        println!("[{mark}] {}", check.title);
        println!("         {} — {}", check.id.as_str(), check.detail);
        if let (Some(expected), Some(actual)) = (&check.expected, &check.actual) {
            println!("         expected {expected}, got {actual}");
        }
    }
    println!("\n{}", report.headline());
    if !report.passed() {
        println!("\nThis evidence does not verify. Do not present it.");
    }
    Ok(exit_for(report.passed()))
}

/// Render the latest run's evidence as one self-contained HTML page.
fn report(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(args, &["--project-dir", "--out"], &["--json"])?;
    let project = options.project_dir(caller_cwd)?;
    let journal = latest_run(&project)?;
    let files = read_evidence(&project, &journal);
    let receipt_bytes = files
        .get("receipt.json")
        .ok_or_else(|| runtime("this run has no receipt to report on"))?;
    let receipt: RunReceipt = serde_json::from_slice(receipt_bytes)
        .map_err(|error| runtime(format!("receipt is unreadable: {error}")))?;

    // Verify inline so the page always carries a current result rather than a
    // stale one, when the contract is still resolvable.
    let verification = ExtractionContract::by_id(&receipt.contract_id).map(|contract| {
        let evidence = sourcemender_core::RunEvidence {
            receipt_bytes,
            collect_1: files.get("collect-1.json").map(Vec::as_slice),
            validation_1: files.get("validation-1.json").map(Vec::as_slice),
            heal_request: files.get("heal-request.json").map(Vec::as_slice),
            heal_response: files.get("heal-response.json").map(Vec::as_slice),
            heal_proposal: files.get("heal-proposal.json").map(Vec::as_slice),
            approval: files.get("approval.json").map(Vec::as_slice),
            collect_2: files.get("collect-2.json").map(Vec::as_slice),
            validation_2: files.get("validation-2.json").map(Vec::as_slice),
            document: files.get("document.json").map(Vec::as_slice),
        };
        sourcemender_core::verify_run(&evidence, &contract, UtcTimestamp::now())
    });
    let analysis: Option<sourcemender_core::ResearchAnalysis> = files
        .get("analysis.json")
        .and_then(|bytes| serde_json::from_slice(bytes).ok());

    // The diff is the page's centrepiece, so build it from the two payloads
    // the run actually stored rather than from anything summarised.
    let contract = ExtractionContract::by_id(&receipt.contract_id);
    let diff = match (
        files.get("collect-1.json"),
        files.get("collect-2.json"),
        contract.as_ref(),
    ) {
        (Some(before), Some(after), Some(contract)) => {
            sourcemender_core::build_record_diff(before, after, contract)
        }
        _ => None,
    };
    let discovery: Option<sourcemender_core::DiscoveryReport> =
        fs::read(signal_dir(&project).join("discovery.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    // The exact bounded repair request and the accepted document (whose
    // records carry per-field source excerpts), when the run stored them.
    let heal_request: Option<sourcemender_core::HealRequest> = files
        .get("heal-request.json")
        .and_then(|bytes| serde_json::from_slice(bytes).ok());
    let document: Option<sourcemender_core::ResearchDocument> = files
        .get("document.json")
        .and_then(|bytes| serde_json::from_slice(bytes).ok());

    let mut inputs = sourcemender_core::ReportInputs::new(&receipt);
    inputs.verification = verification.as_ref();
    inputs.analysis = analysis.as_ref();
    inputs.diff = diff.as_ref();
    inputs.discovery = discovery.as_ref();
    inputs.contract = contract.as_ref();
    inputs.heal_request = heal_request.as_ref();
    inputs.document = document.as_ref();
    let html = sourcemender_core::render_html(&inputs);
    let destination = match options.value("--out") {
        Some(raw) => {
            let path = PathBuf::from(raw);
            if path.is_absolute() {
                path
            } else {
                caller_cwd.join(path)
            }
        }
        None => run_dir(&project, &journal.run_id).join("report.html"),
    };
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| runtime(error.to_string()))?;
    }
    fs::write(&destination, html.as_bytes()).map_err(|error| runtime(error.to_string()))?;

    let verified = verification
        .as_ref()
        .is_some_and(sourcemender_core::VerificationReport::passed);
    if options.flag("--json") {
        return write_json(&json!({
            "schema_version": "sourcemender.signal-report.v1",
            "run_id": journal.run_id.as_str(),
            "path": destination.to_string_lossy(),
            "bytes": html.len(),
            "verified": verified,
            "mode": if journal.fixture_mode { "fixture" } else { "live" },
        }))
        .map(|()| ExitCode::SUCCESS);
    }
    println!("Evidence report written: {}", destination.display());
    println!(
        "  {} bytes, self-contained, {}",
        html.len(),
        if verified {
            "verification passed"
        } else {
            "verification did not pass — see the page"
        }
    );
    Ok(ExitCode::SUCCESS)
}

/// Exit 6 marks "the evidence does not verify" distinctly from a crash.
fn exit_for(passed: bool) -> ExitCode {
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(6)
    }
}

/// Rank and summarize the validated document on the DGX Spark.
fn brief(args: &[String], caller_cwd: &Path) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(args, &["--project-dir"], &["--json"])?;
    let project = options.project_dir(caller_cwd)?;
    let json_output = options.flag("--json");
    let mut journal = latest_run(&project)?;

    if journal.state != RunState::Accepted {
        return Err(runtime(format!(
            "the latest run is `{}`; a briefing needs an accepted document",
            journal.state.as_str()
        )));
    }

    let document_path = run_dir(&project, &journal.run_id).join("document.json");
    let document_bytes = fs::read(&document_path)
        .map_err(|_| runtime("this run has no accepted document to analyze"))?;
    let document: sourcemender_core::ResearchDocument = serde_json::from_slice(&document_bytes)
        .map_err(|error| runtime(format!("accepted document is unreadable: {error}")))?;

    let request = AnalysisRequest::from_document(&document)
        .map_err(|error| runtime(format!("could not build the analysis request: {error}")))?;
    let service = signal_model_service(&project)?;
    let model = service.model.clone();

    progress(
        json_output,
        &format!(
            "Ranking {} verified opportunity(ies) on the DGX Spark with {model}.",
            document.records.len()
        ),
    );

    let started = Instant::now();
    let raw = call_model_service(&service, &request)?;
    let analysis_ms = elapsed_ms(started);
    // Same rule as Bright Data's output: redact once, here, then hash, parse and
    // persist only these bytes.
    let reply = redacted(&Redactor::from_env(), raw.as_bytes());

    let analysis = sourcemender_core::parse_analysis(
        &reply,
        &request,
        &model,
        Some(service.immutable_revision.clone()),
        UtcTimestamp::now(),
    )
    .map_err(|error| ExternalCliError {
        code: "SIGNAL_ANALYSIS_REJECTED",
        message: error.to_string(),
        exit_code: 5,
    })?;

    let analysis_bytes =
        serde_json::to_vec_pretty(&analysis).map_err(|error| runtime(error.to_string()))?;
    write_evidence(&project, &journal, "analysis.json", &analysis_bytes)?;
    // The reply the identity is taken over, kept so `response_fingerprint` names
    // something a reader can re-hash instead of bytes only this process saw.
    write_evidence(&project, &journal, "analysis-response.json", &reply)?;
    // Keep narration prose in a separate plain file so a downstream speech or
    // rendering stage never has to parse the analysis JSON.
    write_evidence(
        &project,
        &journal,
        "narration.txt",
        analysis.narration.as_bytes(),
    )?;

    journal
        .transition(
            RunState::Analyzed,
            UtcTimestamp::now(),
            format!("{model} ranked {} opportunity(ies)", analysis.ranked.len()),
            Some(analysis.response_fingerprint),
        )
        .map_err(run_error)?;
    save_journal(&project, &journal)?;

    update_receipt(&project, &journal, |receipt| {
        receipt.analysis = Some(sourcemender_core::AnalysisIdentity {
            model: analysis.model.clone(),
            model_revision: analysis.model_revision.clone(),
            request_fingerprint: analysis.request_fingerprint,
            response_fingerprint: analysis.response_fingerprint,
            queue_ms: None,
            execute_ms: Some(analysis_ms),
        });
        receipt.durations.analysis_ms = Some(analysis_ms);
        receipt.final_state = RunState::Analyzed;
    })?;

    if json_output {
        return write_json(&json!({
            "schema_version": "sourcemender.signal-brief.v1",
            "run_id": journal.run_id.as_str(),
            "state": journal.state.as_str(),
            "model": analysis.model,
            "ranked": analysis.ranked,
            "briefing": analysis.briefing,
            "narration": analysis.narration,
            "elapsed_ms": analysis_ms,
        }))
        .map(|()| ExitCode::SUCCESS);
    }

    println!("\nRanked by the DGX Spark ({model}):");
    for (index, entry) in analysis.ranked.iter().enumerate() {
        println!("  {}. [{:>3}] {}", index + 1, entry.score, entry.title);
        if !entry.why.is_empty() {
            println!("        {}", entry.why);
        }
    }
    println!("\nBriefing:\n  {}", analysis.briefing);
    println!(
        "\nNarration ({} chars) written to narration.txt",
        analysis.narration.chars().count()
    );
    Ok(ExitCode::SUCCESS)
}

/// POST the bounded analysis request to the local model service.
///
/// Only the validated document's contents travel; the DGX never receives a path
/// on this host, a rejected payload, or a credential.
fn call_model_service(
    service: &SignalModelService,
    request: &AnalysisRequest,
) -> Result<String, ExternalCliError> {
    let endpoint = format!("{}/api/chat", service.base_url.trim_end_matches('/'));
    let body = json!({
        "model": service.model,
        "stream": false,
        "format": "json",
        "options": {"temperature": 0},
        "messages": [
            {"role": "system", "content": request.system_prompt},
            {"role": "user", "content": request.user_prompt},
        ],
    });
    // The workspace builds ureq without its `json` feature, so the body is
    // serialized here rather than pulling in a wider dependency surface.
    let payload = serde_json::to_string(&body).map_err(|error| runtime(error.to_string()))?;
    let response = ureq::post(&endpoint)
        .set("content-type", "application/json")
        .set("Authorization", &format!("Bearer {}", service.bearer_token))
        .timeout(std::time::Duration::from_secs(
            service
                .timeout_seconds
                .min(sourcemender_core::DEFAULT_ANALYSIS_TIMEOUT_SECONDS),
        ))
        .send_string(&payload)
        .map_err(|error| ExternalCliError {
            code: "SIGNAL_DGX_UNAVAILABLE",
            message: format!(
                "the typed chat service did not answer ({error}). SourceMender has no raw \
                 Ollama or cloud fallback."
            ),
            exit_code: 1,
        })?;
    let declared = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_default();
    if declared > MAX_MODEL_RESPONSE_BYTES {
        return Err(runtime("the model service response exceeded two MiB"));
    }
    let mut bounded = response.into_reader().take(MAX_MODEL_RESPONSE_BYTES + 1);
    let mut bytes = Vec::new();
    bounded.read_to_end(&mut bytes).map_err(|error| {
        runtime(format!(
            "the model service response was unreadable: {error}"
        ))
    })?;
    if bytes.len() as u64 > MAX_MODEL_RESPONSE_BYTES {
        return Err(runtime("the model service response exceeded two MiB"));
    }
    let envelope: Value = serde_json::from_slice(&bytes).map_err(|error| {
        runtime(format!(
            "the model service returned unreadable JSON: {error}"
        ))
    })?;
    envelope
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| runtime("the model service response had no message content"))
}

/// Merge new identities into an existing receipt without losing what is there.
fn update_receipt(
    project: &Path,
    journal: &RunJournal,
    fill: impl FnOnce(&mut RunReceipt),
) -> Result<(), ExternalCliError> {
    let path = run_dir(project, &journal.run_id).join("receipt.json");
    let bytes = fs::read(&path).map_err(|_| runtime("this run has no receipt to update"))?;
    let mut receipt: RunReceipt = serde_json::from_slice(&bytes)
        .map_err(|error| runtime(format!("receipt is unreadable: {error}")))?;
    fill(&mut receipt);
    receipt.completed_at = journal.updated_at;
    let bytes = receipt
        .to_canonical_json()
        .map_err(|error| runtime(format!("refusing to write an unsafe receipt: {error}")))?;
    fs::write(path, bytes).map_err(|error| runtime(error.to_string()))
}

fn run_until_valid(
    args: &[String],
    repo: &Path,
    caller_cwd: &Path,
) -> Result<ExitCode, ExternalCliError> {
    let options = Options::parse(
        args,
        &["--project-dir"],
        &["--json", "--sync", "--auto-approve-heal"],
    )?;
    let project = options.project_dir(caller_cwd)?;
    let auto_approve = options.flag("--auto-approve-heal");
    let json_output = options.flag("--json");

    // Stage 1: collect and validate.
    let mut forwarded = vec![
        "--project-dir".to_owned(),
        project.to_string_lossy().into_owned(),
    ];
    if options.flag("--sync") {
        forwarded.push("--sync".to_owned());
    }
    // Intermediate stages run in human mode; only the final step emits JSON, so
    // a machine reader sees exactly one document rather than a concatenation of
    // per-stage envelopes.
    // A human running `signal run` still wants to watch the stages; only a JSON
    // caller needs them quiet, so its one document is the only thing on stdout.
    let stage_reporting = json_output.then_some(Reporting::Silent);
    let code = collect_reporting(&forwarded, caller_cwd, stage_reporting)?;
    let journal = latest_run(&project)?;
    if matches!(journal.state, RunState::Accepted | RunState::Validated) {
        // Nothing was broken. Re-emit the passing result in the requested form.
        if json_output {
            let report = read_report(&project, &journal, "validation-1.json")?;
            return emit_collection_result(
                &journal,
                &report,
                Reporting::Json,
                &requested_project_dir(&options, &project),
            );
        }
        return Ok(code);
    }

    // Stage 2: request a repair.
    heal_reporting(&forwarded, repo, caller_cwd, stage_reporting)?;

    if !auto_approve {
        progress(
            json_output,
            "\nStopped at the approval boundary. Review the proposal, then run \
             `sourcemender signal approve`.\n(Unattended rehearsal only: re-run with \
             --auto-approve-heal.)",
        );
        if json_output {
            let journal = latest_run(&project)?;
            write_json(&json!({
                "schema_version": "sourcemender.signal-run.v1",
                "run_id": journal.run_id.as_str(),
                "state": journal.state.as_str(),
                "awaiting_approval": true,
                "next_command": format!(
                    "sourcemender signal approve --project-dir {}",
                    requested_project_dir(&options, &project)
                ),
            }))?;
        }
        return Ok(ExitCode::from(3));
    }

    // Stage 3: approve, but say so out loud.
    progress(
        json_output,
        "\n--auto-approve-heal was set: approving without human review.",
    );
    let mut approval_args = forwarded.clone();
    if json_output {
        approval_args.push("--json".to_owned());
    }
    approve_with(&approval_args, caller_cwd, true)
}

/// Human-facing progress, suppressed when the caller asked for JSON.
///
/// A machine reader must receive exactly one JSON document on stdout, so
/// narrative output is never interleaved with it.
fn progress(json_output: bool, message: &str) {
    if !json_output {
        println!("{message}");
    }
}

// ---------------------------------------------------------------------------
// shared output
// ---------------------------------------------------------------------------

fn write_receipt(
    project: &Path,
    journal: &RunJournal,
    executor: &Executor,
    config: &SignalConfig,
    fill: impl FnOnce(&mut RunReceipt),
) -> Result<(), ExternalCliError> {
    // Each verb measures only its own stage, so the receipt has to accumulate.
    // Rebuilding it from the journal every time is what silently dropped
    // `heal_ms` — and with it the headline recovery time.
    let existing: Option<RunReceipt> =
        fs::read(run_dir(project, &journal.run_id).join("receipt.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let mut receipt = existing.map_or_else(
        || RunReceipt::from_journal(journal, executor.mode(), executor.binary_source()),
        |mut carried| {
            // Only the journal-derived facts are refreshed; everything a
            // previous verb recorded survives.
            carried.final_state = journal.state;
            carried.heal_rounds = journal.heal_rounds;
            carried.max_heal_rounds = journal.max_heal_rounds;
            carried.completed_at = journal.updated_at;
            carried.mode = executor.mode();
            carried
        },
    );
    receipt.contract_id = config.contract_id.clone();
    receipt.source_commit = source_commit();
    // Hash the document exactly as it sits on disk, so `signal verify` checks
    // the bytes a reader can actually open rather than an in-memory value.
    receipt.document_fingerprint =
        fs::read(run_dir(project, &journal.run_id).join("document.json"))
            .ok()
            .map(|bytes| Fingerprint::sha256(&bytes));
    if let Executor::Live { binary, .. } = executor {
        receipt.brightdata_binary_source = binary.source;
    }
    fill(&mut receipt);
    let bytes = receipt
        .to_canonical_json()
        .map_err(|error| runtime(format!("refusing to write an unsafe receipt: {error}")))?;
    let directory = run_dir(project, &journal.run_id);
    fs::create_dir_all(&directory).map_err(|error| runtime(error.to_string()))?;
    fs::write(directory.join("receipt.json"), bytes).map_err(|error| runtime(error.to_string()))
}

fn source_commit() -> Option<String> {
    accepted_commit(&env::var("SOURCEMENDER_SOURCE_COMMIT").ok()?)
}

/// Only a commit-shaped value may reach a receipt.
///
/// Split out from the environment read so the rule is testable without mutating
/// process state — and so the test can fail if the rule ever stops applying.
fn accepted_commit(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| trimmed.to_owned())
}

fn read_report(
    project: &Path,
    journal: &RunJournal,
    name: &str,
) -> Result<ValidationReport, ExternalCliError> {
    let path = run_dir(project, &journal.run_id).join(name);
    let bytes = fs::read(&path).map_err(|_| {
        runtime(format!(
            "this run has no {name}; re-run `sourcemender signal collect`"
        ))
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|error| runtime(format!("{name} is unreadable: {error}")))
}

/// How a verb reports its result.
///
/// `Silent` exists for `signal run`, which drives `collect` and `heal` as
/// stages: their narrative must not land in front of the single JSON document
/// `run --json` promises, and their per-stage JSON must not be concatenated
/// with it either.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reporting {
    Human,
    Json,
    Silent,
}

impl Reporting {
    fn for_verb(json_output: bool) -> Self {
        if json_output {
            Self::Json
        } else {
            Self::Human
        }
    }

    const fn is_json(self) -> bool {
        matches!(self, Self::Json)
    }

    const fn prints(self) -> bool {
        !matches!(self, Self::Silent)
    }
}

fn emit_collection_result(
    journal: &RunJournal,
    report: &ValidationReport,
    reporting: Reporting,
    project_dir: &str,
) -> Result<ExitCode, ExternalCliError> {
    let failed_code = || {
        if report.status.passed() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(4)
        }
    };
    if matches!(reporting, Reporting::Silent) {
        return Ok(failed_code());
    }
    if reporting.is_json() {
        return write_json(&json!({
            "schema_version": "sourcemender.signal-collect.v1",
            "run_id": journal.run_id.as_str(),
            "state": journal.state.as_str(),
            "status": if report.status.passed() { "passed" } else { "failed" },
            "record_count": report.record_count,
            "contract_id": report.contract_id,
            "issues": report.issues,
            "failing_fields": report.failing_fields().iter().map(|f| f.as_str()).collect::<Vec<_>>(),
            "payload_fingerprint": report.payload_fingerprint.to_hex(),
            "mode": if journal.fixture_mode { "fixture" } else { "live" },
        }))
        .map(|()| {
            if report.status.passed() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(4)
            }
        });
    }

    for line in journal.progress_lines() {
        println!("{line}");
    }
    println!();
    if report.status.passed() {
        println!("PASSED — {}", report.headline());
        return Ok(ExitCode::SUCCESS);
    }
    println!("REJECTED — {}", report.headline());
    let mut by_code: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for issue in &report.issues {
        by_code
            .entry(issue.code.as_str())
            .or_default()
            .push(issue.describe());
    }
    for (code, described) in &by_code {
        println!("  {code}: {}", described.len());
        for line in described.iter().take(3) {
            println!("    {line}");
        }
        if described.len() > 3 {
            println!("    ... and {} more", described.len() - 3);
        }
    }
    println!(
        "\nNothing downstream will see this data. To ask Bright Data to repair the collector:"
    );
    println!("  sourcemender signal heal --project-dir {project_dir}");
    Ok(ExitCode::from(4))
}

/// The project directory exactly as the caller wrote it.
///
/// Printed next steps are meant to be pasted, so they must echo the caller's own
/// spelling rather than a placeholder or an absolute path they never typed.
fn requested_project_dir(options: &Options, project: &Path) -> String {
    options
        .value("--project-dir")
        .map_or_else(|| project.display().to_string(), str::to_owned)
}

fn display_relative(project: &Path, repo: &Path) -> String {
    project.strip_prefix(repo).map_or_else(
        |_| "<project>".to_owned(),
        |path| path.display().to_string(),
    )
}

fn first_lines(text: &str, count: usize) -> String {
    text.lines().take(count).collect::<Vec<_>>().join(" / ")
}

fn write_json(value: &Value) -> Result<(), ExternalCliError> {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    serde_json::to_writer_pretty(&mut lock, value).map_err(|error| runtime(error.to_string()))?;
    writeln!(lock).map_err(|error| runtime(error.to_string()))
}

// ---------------------------------------------------------------------------
// argument parsing
// ---------------------------------------------------------------------------

/// A tiny hand-rolled parser matching the style of the other sub-CLIs.
#[derive(Debug)]
struct Options {
    values: BTreeMap<String, String>,
    flags: Vec<String>,
}

impl Options {
    fn parse(
        args: &[String],
        value_flags: &[&str],
        bool_flags: &[&str],
    ) -> Result<Self, ExternalCliError> {
        let mut values = BTreeMap::new();
        let mut flags = Vec::new();
        let mut index = 0;
        while index < args.len() {
            let argument = &args[index];
            let (name, inline) = argument
                .split_once('=')
                .map_or((argument.as_str(), None), |(name, value)| {
                    (name, Some(value.to_owned()))
                });
            if bool_flags.contains(&name) {
                if inline.is_some() {
                    return Err(usage(format!("{name} is a switch and takes no value")));
                }
                flags.push(name.to_owned());
            } else if value_flags.contains(&name) {
                let value = match inline {
                    Some(value) => value,
                    None => {
                        index += 1;
                        args.get(index)
                            .cloned()
                            .ok_or_else(|| usage(format!("{name} requires a value")))?
                    }
                };
                values.insert(name.to_owned(), value);
            } else {
                return Err(usage(format!("unknown option {argument:?}")));
            }
            index += 1;
        }
        Ok(Self { values, flags })
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|flag| flag == name)
    }

    fn project_dir(&self, caller_cwd: &Path) -> Result<PathBuf, ExternalCliError> {
        let raw = self
            .value("--project-dir")
            .ok_or_else(|| usage("--project-dir is required"))?;
        if raw.trim().is_empty() {
            return Err(usage("--project-dir cannot be empty"));
        }
        let path = PathBuf::from(raw);
        let path = if path.is_absolute() {
            path
        } else {
            caller_cwd.join(path)
        };
        if !path.is_dir() {
            return Err(usage(format!(
                "--project-dir {} is not an existing directory",
                path.display()
            )));
        }
        Ok(path)
    }
}

// ---------------------------------------------------------------------------
// help
// ---------------------------------------------------------------------------

fn print_help() {
    println!(
        "SourceMender — self-healing public-web collection

Usage:
  sourcemender signal doctor [--json]
  sourcemender signal init --project-dir <path> --url <url> [--contract <id>]
                        [--collector <c_...>] [--fixtures <dir>] [--max-heal-rounds N]
  sourcemender signal source create --project-dir <path> [--name <name>] [--describe <text>]
  sourcemender signal collect --project-dir <path> [--sync] [--json]
  sourcemender signal heal --project-dir <path> [--json]
  sourcemender signal approve --project-dir <path> [--reject] [--sync] [--json]
  sourcemender signal status --project-dir <path> [--json]
  sourcemender signal brief --project-dir <path> [--json]
  sourcemender signal discover --project-dir <path> --query <text> [--intent <text>] [--limit N] [--json]
  sourcemender signal verify --project-dir <path> [--json]
  sourcemender signal report --project-dir <path> [--out <file.html>] [--json]
  sourcemender signal run --project-dir <path> [--auto-approve-heal] [--sync] [--json]

Bright Data Scraper Studio collects the data and repairs the collector when a
page or contract changes. Rust decides -- deterministically -- whether a result
is acceptable, and a repair is never applied without an explicit approval.

Exit codes: 0 success, 2 usage, 3 stopped for approval, 4 validation rejected,\n            5 a discovery or analysis response was rejected,\n            6 the stored evidence does not verify."
    );
}

fn print_verb_help(verb: &str) {
    match verb {
        "doctor" => println!(
            "Report Bright Data readiness: CLI version, how it was resolved, and whether\n\
             credentials are present. The credential value is never read or printed."
        ),
        "init" => println!(
            "Write this project's SourceMender configuration.\n\n\
             --url             the public page to collect from (https or http)\n\
             --contract        extraction contract id (default opportunity-hardware-grade)\n\
             --collector       an existing Bright Data collector id\n\
             --fixtures        replay this project-relative directory instead of calling\n\
             \x20                 Bright Data; always labelled FIXTURE\n\
             --max-heal-rounds repairs permitted per run (1..=5, default 1)"
        ),
        "source create" => println!(
            "Build a new Bright Data collector from the contract's required fields.\n\
             Scraper Studio's AI takes 5-15 minutes. The collector id is saved to the config."
        ),
        "collect" => println!(
            "Run the collector and validate the result against the configured contract.\n\
             --sync uses Bright Data's synchronous endpoint (25-50s server cap)."
        ),
        "heal" => println!(
            "Ask Scraper Studio to repair the collector, using a prompt derived from the\n\
             recorded rejection. Stops at Bright Data's approval gate; applies nothing."
        ),
        "approve" => println!(
            "Approve the pending repair (or --reject it), then re-run the collector to prove\n\
             the schema is stable. The approval is bound to the exact proposal fingerprint."
        ),
        "status" => println!("Show the latest run's progress, state, and evidence summary."),
        "discover" => println!(
            "Rank candidate public pages with Bright Data's AI-intent discovery.\n\n\
             This is the layer above Scraper Studio: it finds the pages worth building a\n\
             collector against. Every returned URL is validated against the scheme\n\
             allowlist and deduplicated by origin; unusable candidates are counted, not\n\
             passed through. Discovery informs a human choice and never reconfigures the\n\
             collector on its own.\n\n\
             --query   what to search for\n\
             --intent  how to judge relevance (defaults to the hardware-prize intent)\n\
             --limit   candidates to request (1..=25, default 10)"
        ),
        "verify" => println!(
            "Re-derive every identity in the latest run from the bytes it left on disk.\n\n\
             Each payload is re-hashed, each heal fingerprint is recomputed from its own\n\
             contents, and the approval is re-checked against the proposal it names. The\n\
             determinism checks re-run the validator on the stored bytes and require the\n\
             identical verdict -- editing any evidence file makes a named check fail.\n\n\
             Exits 6 when a check fails."
        ),
        "report" => println!(
            "Render the latest run's evidence as one self-contained HTML page.\n\n\
             No script, no external stylesheet, no network reference. Includes the\n\
             independent verification result when it can be produced.\n\n\
             --out  where to write (default: the run directory's report.html)"
        ),
        "brief" => println!(
            "Rank the accepted opportunities and draft a briefing on the DGX Spark.\n\n\
             The model comes only from the project's authenticated, identity-attested chat\n\
             service route. Raw Ollama forwarding, mutable model overrides, and cloud fallback\n\
             are disabled. Its output is validated too: a ranked opportunity that was never\n\
             collected is rejected as a hallucination."
        ),
        "run" => println!(
            "collect, and if the result is rejected, heal -- then stop for approval.\n\
             --auto-approve-heal continues without review; for unattended rehearsal only,\n\
             and it is recorded on the receipt as auto-approved."
        ),
        other => println!("No help for {other}"),
    }
}

// ---------------------------------------------------------------------------
// error plumbing
// ---------------------------------------------------------------------------

/// Translate a generic process-transport failure into one that names Bright Data.
fn process_error(error: WorkerProcessError) -> ExternalCliError {
    let (code, message) = match &error {
        WorkerProcessError::TimedOut(deadline) => (
            "SIGNAL_BRIGHTDATA_TIMEOUT",
            format!(
                "the Bright Data CLI exceeded its {} second deadline; the process group was terminated",
                deadline.as_secs()
            ),
        ),
        WorkerProcessError::OutputTooLarge(limit) => (
            "SIGNAL_BRIGHTDATA_OUTPUT_TOO_LARGE",
            format!("the Bright Data CLI produced more than {limit} bytes of output"),
        ),
        other => (
            "SIGNAL_BRIGHTDATA_RUNTIME",
            format!("the Bright Data CLI could not be run: {other}"),
        ),
    };
    ExternalCliError {
        code,
        message,
        exit_code: 1,
    }
}

fn adapter_error(error: AdapterError) -> ExternalCliError {
    ExternalCliError {
        code: "SIGNAL_ADAPTER_USAGE",
        message: error.to_string(),
        exit_code: 2,
    }
}

fn run_error(error: sourcemender_core::RunError) -> ExternalCliError {
    ExternalCliError {
        code: "SIGNAL_RUN_STATE",
        message: error.to_string(),
        exit_code: 2,
    }
}

fn starts_with(args: &[String], prefix: &[&str]) -> bool {
    args.len() >= prefix.len()
        && args
            .iter()
            .zip(prefix)
            .all(|(argument, expected)| argument == expected)
}

fn contains_help(args: &[String]) -> bool {
    args.iter()
        .any(|argument| matches!(argument.as_str(), "-h" | "--help"))
}

fn usage(message: impl Into<String>) -> ExternalCliError {
    ExternalCliError {
        code: "SIGNAL_USAGE",
        message: message.into(),
        exit_code: 2,
    }
}

fn runtime(message: impl Into<String>) -> ExternalCliError {
    ExternalCliError {
        code: "SIGNAL_RUNTIME",
        message: message.into(),
        exit_code: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signal_namespace_is_registered_with_every_verb() {
        let paths = public_paths();
        for expected in [
            vec!["signal", "doctor"],
            vec!["signal", "collect"],
            vec!["signal", "heal"],
            vec!["signal", "approve"],
            vec!["signal", "run"],
            vec!["signal", "source", "create"],
        ] {
            let expected: Vec<String> = expected.into_iter().map(str::to_owned).collect();
            assert!(paths.contains(&expected), "{expected:?} is not registered");
        }
    }

    #[test]
    fn unknown_options_are_refused_rather_than_ignored() {
        let error =
            Options::parse(&["--nope".to_owned()], &["--project-dir"], &["--json"]).unwrap_err();
        assert_eq!(error.code, "SIGNAL_USAGE");
    }

    #[test]
    fn value_options_accept_both_spellings() {
        let options = Options::parse(
            &[
                "--project-dir=/tmp/a".to_owned(),
                "--contract".to_owned(),
                "opportunity-baseline".to_owned(),
                "--json".to_owned(),
            ],
            &["--project-dir", "--contract"],
            &["--json"],
        )
        .unwrap();
        assert_eq!(options.value("--project-dir"), Some("/tmp/a"));
        assert_eq!(options.value("--contract"), Some("opportunity-baseline"));
        assert!(options.flag("--json"));
    }

    #[test]
    fn a_switch_given_a_value_is_a_usage_error() {
        assert!(Options::parse(&["--json=1".to_owned()], &[], &["--json"]).is_err());
    }

    #[test]
    fn run_ids_are_derived_from_the_timestamp_and_sort_chronologically() {
        let early = new_run_id(UtcTimestamp::parse("2026-08-17T09:00:00Z").unwrap()).unwrap();
        let late = new_run_id(UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()).unwrap();
        assert_eq!(early.as_str(), "run-20260817-090000");
        assert!(early.as_str() < late.as_str());
    }

    #[test]
    fn the_default_description_asks_for_exactly_the_contract_fields() {
        let contract = ExtractionContract::hardware_grade();
        let description = contract.collector_brief();
        assert!(description.contains("hardware_prize"));
        assert!(description.contains("source_evidence"));
        // And the looser contract produces a visibly different brief.
        let baseline = ExtractionContract::baseline().collector_brief();
        assert!(!baseline.contains("hardware_prize"));
        assert_ne!(description, baseline);
        // Both must survive the adapter that guards Bright Data's own limit.
        assert!(BoundedPrompt::description(&description).is_ok());
        assert!(BoundedPrompt::description(&baseline).is_ok());
    }

    #[test]
    fn a_source_commit_is_only_recorded_when_it_looks_like_a_commit() {
        // Guard against an arbitrary env value landing in a receipt.
        assert!(
            source_commit().is_none()
                || source_commit()
                    .is_some_and(|value| value.chars().all(|c| c.is_ascii_hexdigit()))
        );
    }

    #[test]
    fn signal_paths_live_under_the_feature_owned_subtree() {
        let project = Path::new("/projects/demo");
        assert!(config_path(project).ends_with("sourcemender/signal/config.json"));
        let run_id = RunId::parse("run-20260817-120000").unwrap();
        assert!(run_dir(project, &run_id).ends_with("sourcemender/signal/runs/run-20260817-120000"));
    }
}
