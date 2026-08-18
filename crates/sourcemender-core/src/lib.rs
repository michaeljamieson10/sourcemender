//! `SourceMender` — deterministic extraction contracts for Bright Data research
//! collection.
#![cfg_attr(
    not(test),
    deny(
        clippy::expect_used,
        clippy::needless_pass_by_value,
        clippy::panic,
        clippy::redundant_closure_for_method_calls,
        clippy::todo,
        clippy::unimplemented,
        clippy::unwrap_used
    )
)]
#![deny(missing_docs)]
#![deny(clippy::doc_markdown)]
#![deny(clippy::missing_errors_doc)]
#![deny(unreachable_pub)]
//!
//! This crate keeps every decision-bearing path deterministic: no subprocess,
//! network, filesystem, or ambient clock. It owns the versioned record schema,
//! extraction contract, and validator that decides whether a collector run is
//! acceptable. One narrow redactor constructor may read the documented Bright
//! Data credential solely to mask its exact value; that read cannot authorize
//! an operation or change a verdict, state transition, or verification result.
//!
//! Execution lives in `sourcemender-cli`, whose bounded worker transport owns
//! the process group, deadline, and output ceiling. Keeping decision logic here
//! means the whole gate — including
//! the exact arguments that would be handed to Bright Data — is testable
//! without spawning a process or spending a credit.
//!
//! # Minimal deterministic validation
//!
//! The core accepts explicit bytes, a versioned contract, and an explicit UTC
//! instant. It performs no network, model, filesystem, or ambient-clock work:
//!
//! ```
//! use sourcemender_core::{
//!     validate_payload, ExtractionContract, UtcTimestamp, ValidationStatus,
//! };
//!
//! let payload = br#"[{
//!   "title": "Example Hackathon",
//!   "organizer": "Example Org",
//!   "event_url": "https://example.com/event",
//!   "source_url": "https://example.com/rules",
//!   "extracted_at": "2026-08-17T11:59:00Z"
//! }]"#;
//! let now = UtcTimestamp::parse("2026-08-17T12:00:00Z")?;
//! let outcome = validate_payload(payload, &ExtractionContract::baseline(), now);
//!
//! assert_eq!(outcome.report.status, ValidationStatus::Passed);
//! assert_eq!(outcome.document.expect("passing validation admits a document").records.len(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

//! # Typed Bright Data boundary
//!
//! Remote capabilities are closed enum variants rather than shell strings.
//! Each operation produces the exact independently testable argv passed to the
//! Bright Data executable:
//!
//! ```
//! use sourcemender_core::{CollectorId, ScraperOperation, SourceUrl};
//!
//! let operation = ScraperOperation::Run {
//!     collector_id: CollectorId::parse("c_example1234")?,
//!     url: SourceUrl::parse("https://example.com/rules")?,
//!     sync: true,
//! };
//!
//! assert_eq!(
//!     operation.argv(),
//!     [
//!         "scraper", "run", "c_example1234", "https://example.com/rules",
//!         "--sync", "--timeout", "600", "--json",
//!     ]
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

//! # From rejection to a bounded repair
//!
//! A repair request is derived from the validator's named diagnosis. Callers do
//! not write a free-form heal prompt or decide which failed fields to include:
//!
//! ```
//! use sourcemender_core::{
//!     validate_payload, CollectorId, ExtractionContract, FieldName, HealRequest,
//!     RunError, RunId, RunJournal, RunState, SourceUrl, UtcTimestamp,
//! };
//!
//! let payload = br#"[{
//!   "title": "Example Hackathon",
//!   "event_url": "https://example.com/event",
//!   "source_url": "https://example.com/rules",
//!   "extracted_at": "2026-08-17T11:59:00Z"
//! }]"#;
//! let contract = ExtractionContract::baseline();
//! let source_url = SourceUrl::parse("https://example.com/rules")?;
//! let verdict_at = UtcTimestamp::parse("2026-08-17T12:00:00Z")?;
//! let outcome = validate_payload(payload, &contract, verdict_at);
//! let request = HealRequest::from_report(
//!     &outcome.report,
//!     &contract,
//!     CollectorId::parse("c_example1234")?,
//!     source_url.clone(),
//!     UtcTimestamp::parse("2026-08-17T12:01:00Z")?,
//! )?
//! .expect("the missing organizer produces a repair request");
//!
//! assert_eq!(request.failing_fields, [FieldName::Organizer]);
//! assert!(request.prompt.as_str().contains("organizer"));
//!
//! let mut journal = RunJournal::new(
//!     RunId::parse("run-20260817-example")?,
//!     contract.contract_id,
//!     &source_url,
//!     false,
//!     verdict_at,
//! );
//! journal.collector_id = Some(request.collector_id.clone());
//! let payload_identity = outcome.report.payload_fingerprint;
//! journal.transition(
//!     RunState::Collected,
//!     verdict_at,
//!     "collector returned",
//!     Some(payload_identity),
//! )?;
//! journal.transition(
//!     RunState::ValidationFailed,
//!     verdict_at,
//!     "contract failed",
//!     Some(payload_identity),
//! )?;
//!
//! // A raw state transition cannot impersonate the content-bound operation.
//! assert_eq!(
//!     journal.transition(
//!         RunState::HealRequested,
//!         request.requested_at,
//!         "pretend repair",
//!         Some(request.fingerprint()),
//!     ),
//!     Err(RunError::ContentBoundTransition { state: "heal_requested" }),
//! );
//! journal.request_heal(&request, request.requested_at)?;
//! assert_eq!(journal.state, RunState::HealRequested);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

//! The modules follow the shape of one run, in order: describe what is
//! acceptable (`contract`), find sources (`discover`), talk to Bright Data
//! (`brightdata`), judge what came back (`opportunity`, `issue`, `validate`),
//! ask for a repair (`heal`), track where the run stands (`run`), reason about
//! what survived (`analysis`), and prove afterwards that the persisted workflow
//! chain is internally consistent and replayable (`receipt`, `verify`, `report`).

// Decide what evidence is required and where to collect it.
mod contract;
mod discover;

// Cross the remote boundary, then admit its domain result.
mod brightdata;
mod issue;
mod opportunity;
mod validate;

// Repair a rejected collection without moving the contract.
mod heal;
mod run;

// Interpret admitted records, then prove the complete run.
mod analysis;
mod receipt;
mod verify;

// The presentation-only surface has one focused documentation exemption. Keep
// it narrow so every decision-bearing public API remains enforced at the crate
// boundary.
#[allow(missing_docs)]
mod report;

// Shared deterministic text policy, intentionally not part of the public API.
mod text;

pub use sourcemender_foundation::{
    contains_private_path, secret_prefix_is_inside_url, Fingerprint, ProjectRelativePath,
    UtcTimestamp,
};

// Decide what evidence is required and where to collect it.
pub use contract::{ExtractionContract, FieldName};
pub use discover::{
    default_intent, parse_discovery, DiscoveredSource, DiscoveryError, DiscoveryReport,
    DISCOVERY_SCHEMA_VERSION, MAX_DISCOVERED_SOURCES, MAX_DISCOVERY_RESPONSE_BYTES,
};

// Cross the remote boundary, then admit its domain result.
pub use brightdata::{
    environment_allowlist, AdapterError, ApprovalDecision, BinarySource, BoundedPrompt,
    CollectorId, HealStatus, Redactor, ResolvedBinary, ScraperName, ScraperOperation, TimeoutClass,
    API_KEY_ENV, BINARY_ENV, CLI_ALIAS, CLI_BINARY, CLI_PACKAGE, MAX_CAPTURED_OUTPUT_BYTES,
    MAX_DESCRIPTION_CHARS, MAX_HEAL_PROMPT_CHARS, REDACTION_PLACEHOLDER,
};
pub use issue::{IssueCode, ValidationIssue};
pub use opportunity::{
    CalendarDate, DateParseError, LocationType, PrizeType, ResearchDocument, ResearchOpportunity,
    SourceEvidence, SourceUrl, UrlProblem, ALLOWED_URL_SCHEMES, SCHEMA_VERSION,
};
pub use validate::{
    validate_document_bytes, validate_payload, ValidationOutcome, ValidationReport,
    ValidationStatus, MAX_PAYLOAD_BYTES, MAX_VALIDATION_ISSUES, REPORT_SCHEMA_VERSION,
};

// Repair a rejected collection without moving the contract.
pub use heal::{HealProposal, HealRequest};
pub use run::{
    PendingApproval, RunError, RunEvent, RunId, RunJournal, RunState, DEFAULT_MAX_HEAL_ROUNDS,
    JOURNAL_SCHEMA_VERSION, MAX_JOURNAL_EVENTS, MAX_JOURNAL_EVENT_DETAIL_CHARS,
};

// Interpret admitted records, then prove the complete run.
pub use analysis::{
    parse_analysis, AnalysisError, AnalysisRequest, RankedOpportunity, ResearchAnalysis,
    ANALYSIS_SCHEMA_VERSION, DEFAULT_ANALYSIS_TIMEOUT_SECONDS, MAX_ANALYSIS_RESPONSE_BYTES,
    MAX_RANKED_ENTRIES,
};
pub use receipt::{
    AnalysisIdentity, ApprovalRecord, ArtifactRef, ReceiptError, RunDurations, RunMode, RunReceipt,
    ValidationSummary, MAX_RECEIPT_BYTES, MAX_RECEIPT_HEAL_ROUNDS, RECEIPT_SCHEMA_VERSION,
};
pub use verify::{
    verify_run, CheckId, CheckStatus, RunEvidence, VerificationCheck, VerificationReport,
    MAX_VERIFICATION_METADATA_BYTES, VERIFICATION_SCHEMA_VERSION,
};

// Build a human-facing view from already admitted evidence.
pub use report::{build_record_diff, render_html, DiffRow, DiffState, RecordDiff, ReportInputs};
