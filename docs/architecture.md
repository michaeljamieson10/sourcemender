# Architecture

SourceMender has one architectural rule: remote systems may produce evidence,
but only deterministic local code may admit it.

```text
untrusted public page
        |
        v
Bright Data Scraper Studio        remote, useful, nondeterministic
  create -> run -> heal
        |
        v
bounded CLI adapter               typed argv, finite time/output, redaction
        |
        v
versioned contract validator      pure Rust, stable failure codes
   | pass                 | fail
   v                      v
canonical document       bounded repair request
   |                      -> Bright Data proposal
   |                      -> explicit approval boundary
   |                      -> re-collect
   |                              |
   +------------------------------+
                  |
                  v
same validator -> receipt -> independent 14-check replay
```

## Three layers, three jobs

| Layer | Crate | Owns | Must not own |
| --- | --- | --- | --- |
| Foundation | `sourcemender-foundation` | SHA-256 identities, UTC timestamps, privacy-safe paths | Product workflow or network access |
| Deterministic core | `sourcemender-core` | Contracts, validation, repair requests, run states, receipts, replay verification, reports | Subprocess execution, network access, ambient clock reads |
| Effect boundary | `sourcemender-cli` | Files, bounded processes, operator remote-effect policy, Bright Data authentication handoff, orchestration | Deciding whether unvalidated data is acceptable |

This split keeps the decision boundary inexpensive to test. The core receives
bytes, a contract, and an explicit timestamp; it returns typed values. Tests do
not need the network, credentials, Bright Data credits, or a running model.
The [`layering` regression tests](../crates/sourcemender-core/tests/layering.rs)
also pin the exact direct dependencies admitted into the foundation and core,
and reject direct filesystem, network, process, or ambient-clock access from
the core source tree, including qualified `now` constructors reached through a
type alias. Adding an effect-capable dependency or primitive
therefore requires a visible trust-boundary review.

Live response admission and persisted replay are also independent gates. They
share neutral domain rules for canonical order, bounded identity, and other
meaning, but a `persistence.rs` module may not call a live `response` parser.
The layering tests enforce that direction so replay cannot quietly inherit the
assumptions of the remote envelope that first produced an artifact.

One ambient read is deliberately narrower than a product decision:
`Redactor::from_env` may read the single documented Bright Data credential so
it can mask that exact value in output. The value cannot authorize an operation
inside the core, change a validation verdict, move the run state, or make a
verification check pass. Remote-effect authorization and process environment
construction remain CLI responsibilities. The layering regression rejects
environment access from every other core module, including grouped or direct
`std` imports.

## The safety properties are code, not conventions

1. **Bright Data access is an allowlist.** `ScraperOperation` is a closed enum.
   It constructs argv entries directly; no shell command string or arbitrary
   subcommand escape hatch exists. Validated inputs, operation semantics,
   executable resolution, redaction, and process supervision live in separate
   modules, so widening one policy cannot silently widen the others.
   Operation labels, deadline classes, and the closed `ReadOnly` / `Mutating`
   effect policy live in one compile-time-checked registry; each deadline class likewise keeps its
   CLI polling limit beside its larger process-group deadline.
2. **Validation fails by name.** The validator owns 26 stable failure codes and
   bounds payload size, record count, field size, URLs, evidence count, and the
   number of issues it will retain. Versioned documents, journals, repair
   artifacts, receipts, analyses, and verification reports use closed
   envelopes and closed nested rows, so edited metadata cannot be silently
   discarded during replay. Every persisted schema label crosses one shared
   128-character printable-line gate before its format owner decides whether
   that version is current, so another envelope cannot quietly invent a looser
   identity rule. Reading an accepted document also reapplies its
   record, field, citation, numeric-domain, cross-field, and duplicate-identity
   rules before downstream analysis can consume it.
   Requiredness is enforced uniformly at the typed field boundary: optional-in-
   schema prose and normalized vocabularies cannot satisfy a stricter custom
   contract with a blank or unrecognized value.
   The field and diagnosis registries are indexed for constant-time lookup,
   with compile-time proofs that each metadata row still matches its enum
   declaration, has a unique canonical ASCII identity, and still has machine-
   and human-readable meaning. Human-facing labels and explanations are also
   pairwise unique across the contract, field, diagnosis, run-state, execution-
   mode, and verification registries, so two concepts cannot become
   presentation aliases. Shipped contract profiles likewise cannot compile
   with duplicate ids, empty fields, duplicate requirements, inverted record
   bounds, or a zero freshness window. Replayed custom contracts also reject
   invalid record ranges and zero freshness windows before validation can use
   them. The 14-check verification registry
   carries the same identity, row, and explanation proofs, so an omitted,
   duplicated, or unnamed proof obligation cannot silently shrink a report.
3. **The workflow derives repair scope from the rejection.**
   `HealRequest::from_report` returns a request only for a failed, current,
   contract-matching `ValidationReport`. The CLI uses that constructor; its
   prompt names the rejected fields and explicitly preserves fields that
   already work. Journal admission then binds the request to the active run,
   and independent verification binds its diagnosis back to the stored
   rejection and re-derives the exact prompt from that diagnosis. Rewriting
   both a prompt and its receipt fingerprint therefore still fails closed.
4. **Approval is a state transition.** The run journal has no legal path from
   validation failure to re-collection that bypasses `AwaitingApproval` and
   `HealApproved`. Accepted transition times never move backward, while
   same-second events remain legal for atomic multi-event boundaries. Resume
   re-checks the closed journal envelope, event order, lifecycle edges, times,
   repair count, final state, and pending proposal lineage—including proposal
   time after request time—before accepting it.
   The generic transition API also refuses every content-bound repair state;
   only the typed request, proposal, approval, and rejection operations may
   enter those states after checking their lineage.
   Event explanations are length-bounded and privacy-admitted on both append
   and resume. The same state registry declares the human-decision pause, which
   phases require request/proposal identity, and when a receipt may or must
   retain event, accepted-document, and model-analysis identities, so lifecycle
   growth cannot drift away from journal or receipt admission. Event identity
   is a closed policy type: content-bound or predecessor-continuing evidence
   cannot be declared without the underlying event-fingerprint requirement.
   Append and
   resume therefore refuse a collection, verdict, repair, decision, accepted
   document, or model result whose event lost its content fingerprint. Both
   paths also require a verdict to continue its collection fingerprint and
   review/decision states to continue one proposal fingerprint. Collector-backed
   transitions also fail before mutation when the run has no custom Collector
   ID. The registry's compile-time graph checks reject self-transitions,
   duplicate successor edges, unreachable phases, and subgraphs with no path
   to a terminal outcome.
5. **Approval is content-bound.** Before review, the journal refuses a proposal
   whose request fingerprint or collector differs from the repair it recorded.
   It also requires request, proposal, admission, and decision times to remain
   causally ordered inside the run.
   The decision then names that proposal fingerprint; the proposal names both
   the request and Bright Data response fingerprints. Independent replay also
   re-derives the displayed proposal status and next-step hint from that exact
   hashed response, covering presentation text outside the v1
   fingerprint protocol.
6. **Verification distrusts the receipt.** It re-hashes stored artifacts and
   replays both validator verdicts. Missing or unreadable evidence fails when
   the receipt claimed that evidence existed. Before replay, receipt seeding
   already refuses to promote a fixture journal into a live-mode claim. The
   receipt's final lifecycle state must also match the validation and repair
   frontier it retains. Every
   retained verdict summary must name the receipt's one contract, and every
   completed collector phase must retain its custom Collector ID. An accepted
   document identity must retain a passing validation frontier, and an analysis
   identity must retain the document it consumed, including when a later
   failure leaves the run `exhausted`. A forged late or anonymous state
   therefore cannot turn missing earlier evidence into skipped checks, orphan
   a downstream result, relabel a verdict, or hide which `c_*` collector ran.

Model output may rank each already validated record once or draft a briefing.
It cannot approve a repair, manufacture or duplicate a collected record, or
turn a failed contract into a passing one.

The two deterministic crates enforce this reviewability at compile time: every
public item must be documented, every public `Result` must state its error
contract, unreachable exports are rejected, unsafe code is forbidden across
the workspace, and debug or placeholder macros are rejected in every target.
Non-test deterministic code may not use panic-style escape hatches. Oversized
stack arrays and value-like APIs whose results are safe to discard accidentally
are also rejected, and a caller cannot ignore an admitted must-use result.
These are build failures, not reviewer conventions.

## Designed extension points

The boundaries are deliberately narrow so growth does not require rewriting
the trust model:

- A new extraction profile adds one `ContractSpec` registry row; lookup,
  catalog order, owned wire materialization, and collector-brief generation
  then share that row, while every payload still enters the same validator.
- A new Bright Data action adds a `ScraperOperation` variant and one policy
  registry row, forcing an explicit timeout class, mutation policy, argv shape,
  and security tests.
- A new persisted proof adds a stable `CheckId` and one focused verifier; the
  report order is registered in `CheckId::all()`.
- A new presentation can consume receipts and verification reports without
  gaining authority to change either.

For a guided reading path through the implementation, see
[Code tour](code-tour.md). For the proven capacity bounds and the safe path from
the current single-controller demo to multi-worker orchestration, see
[Scalability model](scalability.md).
