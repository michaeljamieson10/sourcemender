# SourceMender judge guide

Use this as the shortest technical interview path. For file-by-file evidence,
continue into the [code tour](code-tour.md).

For spoken practice, use the [five-minute judge rehearsal](rehearsal/judge-rehearsal.md)
and its accompanying MP3.

## The 15-second answer

SourceMender catches a scraper that is still online but has quietly stopped
returning trustworthy fields. It validates Bright Data Scraper Studio output
against a versioned contract, turns named failures into one bounded repair,
stops for approval, re-runs the collector, and produces a receipt that an
independent verifier can replay.

## The 90-second code path

If you open only five implementation stops, follow the decision boundary in
this order:

| Question | Open here | What to look for |
| --- | --- | --- |
| What counts as usable data? | [`contract.rs`](../crates/sourcemender-core/src/contract.rs) | The baseline and hardware-grade `ContractSpec` rows |
| What may call Bright Data? | [`operation.rs`](../crates/sourcemender-core/src/brightdata/operation.rs) | The closed `ScraperOperation` enum, policy registry, and exact argv builder |
| Who decides pass or fail? | [`validate.rs`](../crates/sourcemender-core/src/validate.rs) | Pure validation over explicit bytes, contract, and time |
| Where is approval unavoidable? | [`run/state.rs`](../crates/sourcemender-core/src/run/state.rs) | The `RUN_STATE_SPECS` transition graph |
| Who checks the claim afterward? | [`verify.rs`](../crates/sourcemender-core/src/verify.rs) and [`verify/check.rs`](../crates/sourcemender-core/src/verify/check.rs) | Evidence-order replay and the complete 14-check registry |

Then open the live run's
[receipt](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/receipt.json)
beside its independently produced
[verification report](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/verification.json).

## What problem does it solve?

HTTP success is not data success. A page redesign can leave a collector
returning valid JSON with missing prizes, dates, source evidence, or other
semantically important fields. Downstream code may accept that silent damage
because the process exited successfully and the payload still parses.

SourceMender makes acceptance explicit. A payload is useful only when the same
deterministic validator can prove that its structure, field types, domain
relationships, source attribution, freshness, privacy, and record bounds match
the selected contract.

## Why is Bright Data central?

Bright Data is the adaptive effect layer, not a decorative API call:

1. Bright Data discovery ranks official public-page candidates against the
   versioned research intent.
2. Scraper Studio creates the custom `c_*` collector for the selected source.
3. Bright Data runs it against that public source.
4. When the deterministic contract rejects the result, SourceMender derives a
   bounded repair prompt from the failed field names and stable issue diagnosis
   and sends that prompt to Scraper Studio's heal flow.
5. Bright Data returns a repair proposal.
6. After explicit approval, Bright Data applies the repair and runs the same
   `c_*` Collector ID again; the downstream contract does not change.

Discovery is an optional human-selection aid and never reconfigures a collector
on its own. Its [checked-in report](../evidence/live-bright-data/2026-08-17-competition-run-01/sourcemender/signal/discovery.json)
is separate from the controlled repair proof, which begins from an
operator-selected official page and therefore does not claim discovery chose
that proof source.

SourceMender supplies the trust boundary Bright Data deliberately cannot
supply for itself: the remote system proposes and executes extraction changes;
local deterministic Rust decides whether the resulting evidence is acceptable.

## What does “self-healing” mean here?

It does not mean “let a model declare victory.” It means a bounded control loop:

```text
collect -> validate -> name failures -> request repair -> review proposal
        -> approve exact fingerprint -> re-collect -> validate same contract
```

The contract never moves to make a repair pass. The collector implementation
may adapt, but acceptance criteria remain stable. One repair round is allowed
by default, so failure stops instead of becoming an unbounded credit-burning
loop. A repair cannot even be requested unless the persisted verdict uses the
current schema, names at least one issue, and matches the selected contract.
The run journal then rechecks that request's contract, source, collector, and
timestamp before spending the round or making a remote repair call.

## Where does human control live?

The run-state graph has no route from validation failure to re-collection that
bypasses `awaiting_approval` and `heal_approved`. Approval is bound to the exact
proposal fingerprint; if the proposal changes after review, the decision is
stale and refused. The proposal itself must first match the exact request
fingerprint and collector already recorded by the journal, so a response from
another run cannot become reviewable by accident. The full transition registry
is in
[`run/state.rs`](../crates/sourcemender-core/src/run/state.rs).

The normal command stops there for review; the checked-in live repair evidence
records `auto_approved: false`. An explicitly named
`--auto-approve-heal` rehearsal mode can exercise the same state transitions
unattended, but it is labeled in `approval.json`, the receipt, and the human
narrative. It cannot masquerade as a reviewed decision.

## How is the success claim proven?

The receipt is only a claim. `verify_run` independently replays 14 registered
checks over the stored artifacts:

- raw payload fingerprints still match;
- receipt mode, custom Collector ID, lifecycle, document, analysis, and run
  times are coherent;
- both complete validation reports reproduce deterministically at their
  original recorded instants;
- request, response, proposal, and approval fingerprints form one chain;
- the repair prompt re-derives exactly from the recorded rejection diagnosis;
- request, proposal, and approval times form one causal run timeline;
- proposal status and next-step text match that exact hashed Bright Data response;
- the repair stayed within its configured round budget;
- the final document came from the admitted repaired payload;
- the contract stayed stable; and
- persisted evidence passes privacy checks.

For the concrete live run, start with its
[verification report](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/verification.json)
and compare it with the adjacent
[receipt claim](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/receipt.json).

Even that pre-verification claim is fail-closed: it requires a changed payload,
a nonempty named diagnosis, an approval made during the run, a nonempty clean
result, and an accepted-or-later lifecycle state under the current receipt
schema.

Missing, unreadable, changed, or inconsistent claimed evidence fails the
verification. A report itself only passes when it names a known live or
fixture mode, retains the current schema and all 14 registered checks in
canonical order, and uses canonical titles and status-appropriate comparison
fields. Truncating or internally contradicting the summary therefore does not
erase an obligation. Start at
[`verify/check.rs`](../crates/sourcemender-core/src/verify/check.rs) for the
complete check registry.

## What did the controlled live proof establish?

For one newly created collector on one official public page, tightening the
contract exposed four missing fields. One Bright Data heal, explicit approval,
and re-collection moved required-field completeness from 5/9 (55.6%) to 9/9
(100%), a 44.4 percentage-point recovery for that controlled record. The
resulting evidence chain passed all 14 registered checks. A separate post-heal
run passed in 1.635 seconds and matched the approved result semantically after
excluding the expected per-run extraction timestamp.

Those are controlled measurements, not a general repair-success rate. The
[claim ledger](../evidence/live-bright-data/claims.json) records the evidence,
required wording, and caveat for each submission claim.

## What role does AI play?

AI has two bounded roles:

- Bright Data may propose extraction repairs.
- A local model may rank and explain records that already passed validation.

AI cannot change the contract, approve a repair, admit a failed record, invent
an opportunity outside the validated title allowlist, duplicate an admitted
opportunity, or make verification pass. Those decisions remain deterministic
Rust.

## What scales today?

The current proof is one controller supervising one bounded worker at a time.
The durable unit is an isolated run directory with its own state journal,
custom Collector ID, fingerprints, approval binding, receipt, and verification
report. Resume replays the journal and refuses collected history that has lost
that identity. Separate processes can own separate run directories; a future
queue should preserve one writer per run and the same deterministic acceptance
boundary.

Payloads, process output, records, evidence, journal events, prompts, model
responses, timeouts, and repair attempts all have explicit ceilings. Exact
bounds and the safe multi-worker path are in the
[scalability model](scalability.md).

## What should we not claim?

The repository demonstrates one controlled live repair and a replayable proof
trail. It does not prove universal repair success, distributed production
throughput, or that every website can be normalized into this domain contract.
Those are future measurements, not submission claims.

## How can a reviewer verify the engineering locally?

No credential, model endpoint, Bright Data credit, or GitHub Actions run is
needed for the deterministic review gate:

```text
make submission-check
```

For a faster offline edit loop, `make check` runs formatting, Clippy, all debug
tests, and warning-free public plus internal Rust documentation. The generated
private-item pages make the invariant registries and hostile-input gates
browsable without widening the crate's supported API. `submission-check` adds release-mode,
warning-free Rust 1.88 tests and doctests, dependency-policy, and
current-advisory verification.

The codebase rejects unsafe Rust, undocumented public APIs, undocumented public
failure contracts, unreachable exports, panic-style escape hatches in the
deterministic runtime, and unreviewed dependency-layer expansion.

## How does this map to the judging criteria?

The six equally weighted
[official criteria](https://www.wemakedevs.org/hackathons/scrape-verse)
cover impact, innovation, technical implementation, Scraper Studio usage,
reliability/self-healing, and presentation. Presentation is therefore treated
as a proof surface, not an afterthought. Each row below gives a concise answer
and the strongest implementation or live artifact to open while giving it:

| Criterion | Judge-visible answer | Open this proof |
| --- | --- | --- |
| Potential impact | Stops syntactically successful but incomplete scraper output before downstream use; the controlled run recovered four required fields, from 5/9 to 9/9. | [Before verdict](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/validation-1.json), [after verdict](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/validation-2.json), and [claim ledger](../evidence/live-bright-data/claims.json) |
| Creativity / innovation | Lets an adaptive remote repair engine propose change while deterministic local code retains authority over acceptance, approval, and the final claim. | [Lifecycle registry](../crates/sourcemender-core/src/run/state.rs) and [independent verifier](../crates/sourcemender-core/src/verify.rs) |
| Technical implementation | Uses typed argv, finite process budgets, versioned contracts, durable content-bound state, closed replay envelopes, and compile-checked proof registries. | [Architecture](architecture.md), [Bright Data operation boundary](../crates/sourcemender-core/src/brightdata/operation.rs), and [local submission gate](../Makefile) |
| Use of Scraper Studio | Creates a real custom `c_*` collector, runs it, sends a failure-derived heal, records the proposal, approves it explicitly, and runs the same Collector ID again. | [Create record](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/source-create.json), [heal response](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/heal-response.json), and [run receipt](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/receipt.json) |
| Reliability / self-healing | Names exact failures, permits one repair by default, prevents approval bypass, reuses the same contract, and detects missing, changed, or contradictory evidence. | [Repair request](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/heal-request.json), [explicit decision](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/approval.json), and [14-check replay](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/verification.json) |
| Presentation | Tells the before → diagnosis → repair → verified-result story in a self-contained report and a processed 4K walkthrough while retaining the structured evidence underneath. | [Live report](../evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/report.fixed-envelope.v2.html) and [4K demo](https://www.youtube.com/watch?v=I7_fNpiN6uQ) |
