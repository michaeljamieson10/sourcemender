# SourceMender code tour

This is the shortest path from “what does it do?” to “where is that proven?”
It follows the product workflow instead of listing files alphabetically.
For concise interview answers before opening the implementation, start with the
[judge guide](judge-guide.md).

## The product in one minute

A scraper can stay online while quietly dropping fields. SourceMender places a
versioned contract after a Bright Data Scraper Studio collector. If the returned
bytes fail, SourceMender converts the named failures into a bounded repair
request, pauses for an explicit decision, runs the repaired collector again,
and preserves enough evidence for an independent deterministic replay.

Bright Data is central: it creates, runs, and heals the custom collector.
SourceMender makes that adaptive workflow safe to consume downstream.

## Follow the workflow

| Step | Question answered | Primary code | Durable evidence |
| --- | --- | --- | --- |
| 0. Discover (optional) | Which public pages are candidates for human selection? | [`discover.rs`](../crates/sourcemender-core/src/discover.rs), [`response.rs`](../crates/sourcemender-core/src/discover/response.rs), [`persistence.rs`](../crates/sourcemender-core/src/discover/persistence.rs) | `discovery-response.json`, `discovery.json` |
| 1. Contract | What must the collector return? | [`field.rs`](../crates/sourcemender-core/src/contract/field.rs), [`contract.rs`](../crates/sourcemender-core/src/contract.rs), [`contract/persistence.rs`](../crates/sourcemender-core/src/contract/persistence.rs) | `config.json` |
| 2. Create/run | How is Scraper Studio invoked safely? | [`input.rs`](../crates/sourcemender-core/src/brightdata/input.rs), [`operation.rs`](../crates/sourcemender-core/src/brightdata/operation.rs), [`binary.rs`](../crates/sourcemender-core/src/brightdata/binary.rs), [`policy.rs`](../crates/sourcemender-cli/src/policy.rs), [`process.rs`](../crates/sourcemender-cli/src/process.rs) | `source-create*.json`, `collect-1.json` |
| 3. Validate | Which exact fields or structures failed? | [`validate.rs`](../crates/sourcemender-core/src/validate.rs), [`document.rs`](../crates/sourcemender-core/src/validate/document.rs), [`report.rs`](../crates/sourcemender-core/src/validate/report.rs), [`payload.rs`](../crates/sourcemender-core/src/validate/payload.rs), [`record.rs`](../crates/sourcemender-core/src/validate/record.rs), [`field.rs`](../crates/sourcemender-core/src/validate/record/field.rs), [`issue.rs`](../crates/sourcemender-core/src/issue.rs), [`code.rs`](../crates/sourcemender-core/src/issue/code.rs) | `validation-1.json` |
| 4. Request repair | How is the heal kept inside the failed scope? | [`heal.rs`](../crates/sourcemender-core/src/heal.rs), [`heal/persistence.rs`](../crates/sourcemender-core/src/heal/persistence.rs) | `heal-request.json` |
| 5. Review | What did Bright Data propose, and where does execution stop? | [`proposal.rs`](../crates/sourcemender-core/src/heal/proposal.rs), [`state.rs`](../crates/sourcemender-core/src/run/state.rs), [`run.rs`](../crates/sourcemender-core/src/run.rs), [`repair.rs`](../crates/sourcemender-core/src/run/repair.rs), [`persistence.rs`](../crates/sourcemender-core/src/run/persistence.rs) | `heal-response.json`, `heal-proposal.json` |
| 6. Approve | Was this exact proposal reviewed, or explicitly labeled unattended? | [`state.rs`](../crates/sourcemender-core/src/run/state.rs), [`repair.rs`](../crates/sourcemender-core/src/run/repair.rs) | `approval.json` |
| 7. Re-run | Did the repaired collector satisfy the same contract? | [`validate.rs`](../crates/sourcemender-core/src/validate.rs), [`opportunity/persistence.rs`](../crates/sourcemender-core/src/opportunity/persistence.rs) | `collect-2.json`, `validation-2.json`, `document.json` |
| 8. Prove | Can someone detect changed, missing, inconsistent, or unsafe evidence? | [`receipt.rs`](../crates/sourcemender-core/src/receipt.rs), [`receipt/summary.rs`](../crates/sourcemender-core/src/receipt/summary.rs), [`receipt/duration.rs`](../crates/sourcemender-core/src/receipt/duration.rs), [`receipt/error.rs`](../crates/sourcemender-core/src/receipt/error.rs), [`receipt/persistence.rs`](../crates/sourcemender-core/src/receipt/persistence.rs), [`shape.rs`](../crates/sourcemender-core/src/receipt/shape.rs), [`privacy.rs`](../crates/sourcemender-core/src/receipt/privacy.rs), [`verify.rs`](../crates/sourcemender-core/src/verify.rs), [`verify/report.rs`](../crates/sourcemender-core/src/verify/report.rs), [`check.rs`](../crates/sourcemender-core/src/verify/check.rs), [`collection.rs`](../crates/sourcemender-core/src/verify/collection.rs), [`repair.rs`](../crates/sourcemender-core/src/verify/repair.rs), [`document.rs`](../crates/sourcemender-core/src/verify/document.rs) | `receipt.json`, `verification.json` |
| 9. Analyze | Can a local model rank only records the validator admitted? | [`request.rs`](../crates/sourcemender-core/src/analysis/request.rs), [`response.rs`](../crates/sourcemender-core/src/analysis/response.rs), [`persistence.rs`](../crates/sourcemender-core/src/analysis/persistence.rs), [`analysis.rs`](../crates/sourcemender-core/src/analysis.rs), [`error.rs`](../crates/sourcemender-core/src/analysis/error.rs) | `analysis-response.json`, `analysis.json`, `narration.txt` |
| 10. Explain | Can a person understand the before/after result? | [`narrative.rs`](../crates/sourcemender-core/src/receipt/narrative.rs), [`report/`](../crates/sourcemender-core/src/report) | `report.html` |

The CLI orchestration lives in
[`signal_cli.rs`](../crates/sourcemender-cli/src/signal_cli.rs). It performs
effects, but all admission, state-transition, and verification decisions are
delegated to the deterministic core.

Contract-to-collector prose also scales through that core boundary. Shipped
profiles retain their stable full brief; a widest-case custom profile falls
back to a compact form that keeps every required key and the format hints that
cannot safely be inferred, while remaining inside Scraper Studio's 500-character
description limit.

### Where the proofs live

Runtime modules stay focused on the invariant they implement. Their exhaustive
unit proofs live beside them in an adjacent `tests.rs`, for example
[`verify/tests.rs`](../crates/sourcemender-core/src/verify/tests.rs),
[`run/tests.rs`](../crates/sourcemender-core/src/run/tests.rs), and
[`brightdata/tests.rs`](../crates/sourcemender-core/src/brightdata/tests.rs).
The effect boundary follows the same convention: Unix process-tree, deadline,
pipe-failure, and shared-output-budget proofs live in
[`process/tests.rs`](../crates/sourcemender-cli/src/process/tests.rs).
[`process.rs`](../crates/sourcemender-cli/src/process.rs) owns the small spawn
orchestrator, [`process/supervision.rs`](../crates/sourcemender-cli/src/process/supervision.rs)
owns deadlines, signals, and whole-tree termination, while
[`process/capture.rs`](../crates/sourcemender-cli/src/process/capture.rs) owns
the two pipe readers and their one atomic combined-byte budget.
Cross-feature behavior is separated by question:
[`validation.rs`](../crates/sourcemender-core/tests/validation.rs) exercises the
domain gate, [`evidence.rs`](../crates/sourcemender-core/tests/evidence.rs)
replays the checked-in proof set, and
[`layering.rs`](../crates/sourcemender-core/tests/layering.rs) compile-audits
dependency direction, effect isolation, reviewer links, numeric claims, and a
proof-backed row for every equally weighted judging criterion.
`make docs` renders public and private Rust items with warnings denied, so the
module-level design notes and internal policy registries are browsable as one
linked reference without making them part of the supported public API.
Those registries prove both stable machine spellings and distinct human
explanations at compile time; adding a concept with an ambiguous demo label is
a build failure rather than a presentation surprise.

The validation boundary has the same staged shape as the data: `payload.rs`
admits bounded structured bytes, `record.rs` checks cross-field domain rules,
`record/field.rs` parses each typed value, while `issue/code.rs` registers every
stable machine-readable rejection identity and `issue.rs` attaches record and
field context. Every rule receives one copied `RecordView` that binds the JSON
object, its payload index, and its contract; the mutable issue list stays a
separate argument, so expanding the schema cannot silently mix same-shaped
record context while each rule's observable effect remains explicit. Its typed
issue constructor also owns the record index plus registered field identity;
only an actually unknown JSON key uses the lower-level dynamic-field path.
Payload privacy scans cover both the raw envelope and decoded
JSON keys and strings, so Unicode escapes cannot hide credential or private-path
shapes. Contract requiredness applies at those typed readers too: a required
key must contain meaningful text or a recognized vocabulary value, not merely
exist as a blank or unknown JSON string. Normalized record prose strips terminal
controls as it collapses whitespace; persisted replay rejects a forged form
that still contains one. The issue boundary also bounds operator text and
redacts recognized credential or private-path shapes before a diagnostic can
be persisted; deserialization applies the same rule during replay. Source
citations retain useful verbatim layout whitespace, but both live admission and
replay reject non-whitespace terminal controls before an excerpt can enter a
canonical document. Their nested `field`, `source_url`, and `source_excerpt`
members form one closed, compile-time-checked vocabulary reused by the raw
validator; a serialization test binds that vocabulary to the persisted type,
and a collector-brief test binds it to the instructions sent upstream.
`validate.rs` orchestrates that live-payload path and
decides whether a canonical document may exist; `validate/document.rs`
separately admits and re-validates a persisted document envelope. That envelope
has one closed four-field vocabulary—schema version, contract id, collection
time, and records—and every lookup reuses that registry, so widening the durable
format is an explicit reviewable policy change.

Durable JSON follows the same ownership rule. A feature's `persistence.rs`
contains its hostile-input admission, while the parent module owns domain
behavior; receipt `shape.rs` checks relationships between already typed claims.
Shared identities—contract ids, public source origins, and model
provenance—are admitted by one domain rule and reused by journals, repair
requests, analyses, and receipts instead of being reinterpreted at each file.
Required and optional one-line strings likewise use the same persisted-text
reader while each field keeps its own ceiling and refusal wording; a new
envelope cannot accidentally copy a weaker shape check. Run IDs and Bright
Data Collector IDs share one trim-and-admit ownership primitive but retain
their separate path-safe and `c_*` grammars.
All seven core envelope version labels first cross the shared bounded admission
in [`text.rs`](../crates/sourcemender-core/src/text.rs); each format then keeps
authority over whether that bounded version is supported. Versioned domain
artifacts reject unsupported schemas at admission. Proof
carriers that must diagnose a schema mismatch can remain parseable, but their
current-schema check cannot pass; even those future schema labels remain one
bounded printable line.
Receipt encoding performs read-back admission before writing, so a value
constructed through the public API cannot create an artifact that replay would
later refuse.

The Bright Data boundary is intentionally readable as small, focused policies:
`input.rs` admits values that are safe to place in argv and names the exact
field when refusing blank, oversized, control-bearing, or option-shaped input;
`operation.rs` enumerates the only remote calls SourceMender may make,
classifies each one with a named read-only or mutating policy,
`binary.rs` resolves the worker and exposes one compile-time duplicate-checked
environment registry, and `process.rs`
supervises that worker under finite time and output budgets. At the effect layer,
`policy.rs` reads the
operator's process-wide allow/deny setting at each live-effect boundary and
delegates to a pure closed decision that is tested without changing ambient
process state. Process supervision likewise makes concurrent stop priority
explicit: capture integrity, output size, deadline, then operator cancellation;
every reason terminates the complete worker tree before control returns.
`redaction.rs` is the shared final guard before worker text can be shown or
persisted.

Discovery follows the same layout: `discover.rs` defines the public report and
versioned default intent, `discover/response.rs` admits untrusted Bright Data
responses, `discover/persistence.rs` owns replay shape, and `discover/error.rs`
names every refusal. Supported envelope and candidate-field spellings live in
named, compile-time duplicate-checked vocabularies; the focused tests iterate
those same rows, so adding an alias automatically adds it to the compatibility
proof instead of creating a second list to remember. Categories selected by
first match—such as URL versus title keys or completed versus failed
statuses—are also proven pairwise disjoint, so a new spelling cannot be
silently captured by an earlier branch.

Analysis keeps its shared meaning at the same neutral layer: `analysis.rs`
defines the admitted artifact plus canonical title, rank, and provenance rules;
`analysis/request.rs` constructs the model prompt, `analysis/response.rs`
distinguishes missing fields from wrong JSON types and prevents invented
titles. The request module names its fixed analyst role and closed JSON response
protocol separately from the one-pass record transcript assembly; a pinned
request fingerprint makes any byte-level prompt change explicit. The response
envelope and nested ranking row each have one compile-time-checked key
vocabulary reused by live admission; a focused test binds those keys to both
the prompt and the closed persisted row. Cosmetic title
spacing is collapsed once after title-inventory matching. That inventory is a
counted multiset: the model cannot rank an uncollected title, and it cannot
repeat a real title more times than the deterministic document contains it. A
live accepted ranking is therefore already terminal-safe and replayable;
`analysis/persistence.rs` independently requires that canonical form.

## Read these four invariants in code

### 1. The remote command surface is closed

`ScraperOperation` enumerates the Bright Data calls SourceMender can make:
version, create, run, heal, approve/reject, and discover. Each variant maps to
one `OperationSpec` row containing its label, deadline class, and mutation
policy; `TimeoutSpec` keeps the outer process deadline beside the shorter CLI
poll deadline. The variant itself owns exact argv construction. No API accepts
a shell string. Even the generic prompt constructor can tighten a role-specific
limit but cannot expand the adapter beyond Bright Data's largest documented
free-text field. A directly constructed discovery operation likewise clamps its
remote request to the same 1–25 review window as the application CLI. Tests
assert that data-producing operations request JSON and that heal never emits
`--auto-approve`.

### 2. A failed record cannot skip approval

The run feature is split by question: [`state.rs`](../crates/sourcemender-core/src/run/state.rs)
owns the transition graph, [`id.rs`](../crates/sourcemender-core/src/run/id.rs)
owns path-safe run identity, [`error.rs`](../crates/sourcemender-core/src/run/error.rs)
owns refusal vocabulary, [`persistence.rs`](../crates/sourcemender-core/src/run/persistence.rs)
owns resume admission, and [`run.rs`](../crates/sourcemender-core/src/run.rs)
owns generic journal transitions. [`repair.rs`](../crates/sourcemender-core/src/run/repair.rs)
owns the content-bound request, proposal, and decision transitions. The
`RUN_STATE_SPECS` registry keeps each state's wire name, plain-language
explanation, `allowed_next` transition row, human-decision pause, repair-content
identity requirement, durable event-fingerprint requirement, and
same-as-previous identity binding, plus document/analysis identity obligations
together. Those related fingerprint obligations are represented by one closed
`EventIdentityPolicy`, so a content-bound or predecessor-continuing event cannot
be configured without an event identity. A verdict therefore cannot silently
switch away from its collection, and proposal review and decision cannot
silently switch proposals. The registry cannot compile with a self-transition
or duplicate edge. The repair graph must
also keep every phase reachable from `Prepared` and give every phase a path to
a terminal outcome. The repair path is:

```text
validation_failed
  -> heal_requested
  -> heal_proposed
  -> awaiting_approval
  -> heal_approved
  -> recollected
```

There is no edge from failure, request, or proposal directly to re-collection.
`RunJournal::approve()` also rejects a decision whose proposal fingerprint no
longer matches the pending proposal. Approval and rejection enter the shared
recording path as one closed `RepairDecisionTransition`, which owns both the
target state and durable explanation; those two meanings cannot drift apart.

The same event-identity policy runs before a live transition mutates the
journal and again when persisted events resume. A missing collection/product
fingerprint or a verdict that switches away from the immediately preceding
payload is therefore refused at creation time, not merely discovered after a
restart. The first collector event also requires its custom Collector ID at
that same boundary, so an anonymous in-memory run cannot later become an
unresumable journal. Every event explanation must also be nonempty, bounded,
canonically spaced, terminal-safe, and free of private paths or credential
shapes before either live mutation or resume succeeds.

Before a repair round is spent, `RunJournal::request_heal()` binds the request
to the journal's contract, public-source fingerprint, collector, and run-time
window. A request assembled from another run is therefore refused before it can
mutate the journal or reach Bright Data.

Persisted journals do not bypass those rules on resume. The focused
[`persistence.rs`](../crates/sourcemender-core/src/run/persistence.rs) boundary
replays the event sequence through the same transition graph and checks the
schema, timestamps, repair count, final state, custom Collector ID after the
first collection, fingerprints for every content-bearing event, and pending
proposal bindings before returning mutable state to the CLI. Its private
`ReplayCursor` keeps the preceding state, time, and content identity in one
frontier while each event is admitted. Adding a lifecycle rule therefore has
one review point for adjacency, rather than a set of parallel loop variables
that can drift apart.

### 3. The repair is narrower than the system

`HealRequest::from_report()` returns no request for a passing validation. For a
failure it derives the field list and issue codes from the report, bounds the
prompt, and tells Scraper Studio to preserve the working schema. The model is
allowed to repair extraction logic; it is not allowed to redefine acceptance.
The fixed structural-repair clauses and field-scoped prefix/suffix are named
separately from diagnosis assembly, and protocol tests pin the resulting
request fingerprint so a wording change cannot be mistaken for a refactor.
Replay also rebuilds the canonical prompt from the persisted issue-code and
field diagnosis; changing both the instruction and its receipt hash therefore
still fails the request proof.
The proposal's `status` and `next_step` members are one two-key vocabulary
shared by persisted admission and independent response replay. A protocol test
binds those constants to the actual serialized fields, so renaming either side
cannot quietly stop the verifier from checking what the receipt presents.
The report must use the current validation schema, match the selected contract,
carry a named diagnosis, and predate the request before any Bright Data repair
request is built.

### 4. A receipt is a claim until replay succeeds

[`receipt/claim.rs`](../crates/sourcemender-core/src/receipt/claim.rs) owns the
conservative pre-replay predicate: it may describe a coherent live recovery,
but it cannot make that recovery verified. `RunModeSpec` in
[`receipt.rs`](../crates/sourcemender-core/src/receipt.rs) keeps each mode's
persisted identity beside its unmistakable live, fixture, or unknown banner.
Receipt seeding also treats the journal's fixture flag as a one-way downgrade:
a caller cannot accidentally promote fixture history into a live receipt.
`verify_run()` is the authority and
is intentionally readable in evidence order:

```text
receipt
-> initial payload and deterministic verdict
-> request / Bright Data response / proposal / approval bindings
-> repair-round budget
-> repaired payload and deterministic verdict
-> contract stability
-> accepted document
```

`CheckId::all()` in [`verify/check.rs`](../crates/sourcemender-core/src/verify/check.rs)
is projected from the stable 14-row `CheckSpec` registry. Each row keeps the
check identity, dotted diagnostic label, and plain-language title together;
the persisted verification-v1 identity retains its existing `snake_case`
spelling. The readable-receipt path returns a fixed-size array tied to that
registry count, so a partial normal verifier cannot compile. The adjacent
[`verify/check/persistence.rs`](../crates/sourcemender-core/src/verify/check/persistence.rs)
owns bounded hostile-input admission for the rows stored under those identities.
Its declaration-order alignment is checked at compile time, as are the field,
diagnosis, lifecycle, execution-mode, operation, and contract-profile
registries. Those proofs also reject blank machine labels or human
explanations, noncanonical ASCII keys, and duplicate stable identities, while contract profiles reject
duplicate ids, duplicate fields, and impossible bounds; direct lookup cannot
silently attach one row's explanation or policy to another identity.
The first check admits the receipt only when its execution mode, run clock,
document identity, analysis identity, and lifecycle state tell one coherent
top-level story. Receipt schema and privacy results leave that boundary as
named `ReceiptChecks` fields, so they cannot trade places during report
assembly. Its compact validation summaries must also agree on status,
record count, named contract, and whether a named diagnosis exists. A verdict
therefore cannot be relabeled under another contract in the receipt that cites
it. Receipt privacy scans both the raw evidence bytes and every decoded JSON
string and key, so Unicode escapes cannot conceal credentials or private paths;
the complete tree means fields added later inherit the same gate. The staged
repair claim is checked in request → proposal → decision → result order,
including its budget, proposal identity, decision time, and approval outcome.
Receipt-shape and lifecycle-frontier checks derive those stages from one
`RepairClaims` projection; the independent repair-budget proof consumes that
same projection. Expanding the receipt therefore cannot make admission and
replay disagree about which repair evidence exists. Initial and repaired
verdicts likewise enter product and lifecycle admission through one
`ValidationClaims` projection, including an explicit rule that the repaired
verdict supersedes the initial one when deciding the latest frontier.
Independent replay returns those
five repair obligations as named `RepairChecks` fields before the top-level
14-row report is assembled; response, proposal, lineage, and approval checks
cannot be interchanged merely because they share one result type.
Product identities retain their dependency chain even after a later failure:
an `exhausted` receipt may preserve work completed before that failure, but an
accepted document cannot survive without its passing validation frontier, and
an analysis cannot survive without the document it consumed.
`verify/collection.rs` replays both before and after verdicts through one shared
protocol at each verdict's recorded validation instant. That preserves the
original freshness decision even when evidence is reviewed years later, while
still requiring the complete deterministic report—schema, contract, counts,
payload identity, and ordered diagnostics—to match. Each receipt-sized verdict
summary must also re-derive exactly from that full report. Each round enters
that protocol as a named `CollectionEvidence` view, preventing the optional
payload and validation byte slices from being swapped positionally, and exits
as named `CollectionChecks` fingerprint/determinism rows for the same reason. A
persisted report cannot claim `passed` while retaining issues or claim `failed`
without any diagnosis. The document check in
[`verify/document.rs`](../crates/sourcemender-core/src/verify/document.rs)
then reconstructs the canonical document from the admitted payload; matching a
receipt hash alone is not enough.
[`verify/repair/request.rs`](../crates/sourcemender-core/src/verify/repair/request.rs)
binds the repair request to the original rejection's contract, collector,
source URL, failed fields, issue codes, and run-time window—including the
privacy-safe displayed origin and descriptive fields deliberately omitted from
the v1 request fingerprint. `verify/repair.rs` then proves the response →
proposal → approval bindings. The proposal must name that same collector and
follow the request in time, and approval must follow that proposal inside the
same recorded run. The approval check refuses a repaired collection following
a rejection, and the round-budget check requires the count to agree with the
artifacts as well as stay under its ceiling.
[`verify/repair/evidence.rs`](../crates/sourcemender-core/src/verify/repair/evidence.rs)
keeps artifact presence policy separate from those lineage rules. If the
receipt claims an artifact but that artifact is missing or unreadable,
verification fails rather than quietly skipping it.
The report's own pass predicate also requires a known execution mode, an
admissible run identity, the current schema, and the full 14-check registry in
canonical order, so an empty, anonymous, truncated, or reordered persisted
report cannot become a vacuous success.

## How to extend it without weakening it

| Change | Start here | Add before considering it complete |
| --- | --- | --- |
| New required field | `FieldName`, `ExtractionContract`, `validate/record.rs`, `validate/record/field.rs` | Missing, wrong-type, bounds, and round-trip tests |
| New contract profile | One `ContractSpec` row behind `ExtractionContract::catalog()` | Catalog identity, uniqueness, replay admission, superset/compatibility, and bounded collector-brief tests |
| New Bright Data operation | `ScraperOperation` plus one `OperationSpec` policy row | Mutation classification, timeout, exact argv, JSON-output, and injection tests |
| New run phase | One `RUN_STATE_SPECS` row in `run/state.rs` | Happy path, forbidden bypass, product-identity, resume, and terminal-state tests |
| New persisted artifact | `RunReceipt`, `RunEvidence`, `CheckId::all()` | Fingerprint, missing, unreadable, tamper, and privacy tests |
| New report surface | `ReportInputs` | Escaping, private-path, failed-verification, and fixture-label tests |

That checklist is the scalability strategy: new capabilities plug into explicit
typed seams, and every seam states the proof obligations that come with it.
The [scalability model](scalability.md) records the current numeric bounds,
runtime cost, concurrency boundary, and a safe path to multi-worker execution.

## Where the competition criteria show up

The [official judging criteria](https://www.wemakedevs.org/hackathons/scrape-verse)
ask whether the problem is useful, the idea is creative, the implementation is
complete and well structured, Scraper Studio is central, failures are handled,
and the result is clearly presented.

- **Potential impact:** incomplete scraper output is stopped before it becomes
  trusted downstream data.
- **Creativity and innovation:** adaptive scraper repair is combined with a
  deterministic contract, a proposal-fingerprint approval boundary, and an
  independently replayable proof trail. The novel part is making a changing
  scraper safe to trust, not merely asking a model to rewrite it.
- **Technical implementation:** the remote effect boundary, deterministic core,
  durable state machine, and replay verifier have separate responsibilities.
- **Use of Scraper Studio:** the product depends on a real custom collector and
  its create, run, heal, and approve flow—not a decorative API call.
- **Reliability and self-healing:** schema drift becomes named validation
  failures, a bounded repair, same-contract re-collection, and tamper-evident
  proof.
- **Presentation:** the live evidence directory contains the structured output,
  exact before/after artifacts, verification receipt, and self-contained report.

The checked-in evidence supports one controlled live repair on one public page.
It does not claim universal repair success or production-scale reliability.
