# SourceMender judge rehearsal

Listen to the [five-minute Fish S2 rehearsal MP3](source-mender-judge-rehearsal.mp3)
or follow the script below. The preserved synthesis original, ASR word review,
and generation receipt are retained in this directory.

Use the spoken script once without stopping, then answer the questions below
without reading. Keep the controlled measurements attached to their scope: one
new collector, one official public page, one approved repair, and one separate
post-repair collection.

## Spoken rehearsal

Hi, I built SourceMender because a scraper can return HTTP 200 and valid JSON
while quietly returning unusable data. A page changes, important fields go
missing, and downstream systems may never notice.

SourceMender puts a deterministic trust boundary around Bright Data Scraper
Studio. Bright Data does the adaptive work: it creates and runs the collector
and can propose a repair. SourceMender decides whether the resulting data is
acceptable. It validates every result against a versioned contract, names the
exact failures, derives one bounded repair request, stops for approval, then
runs the same collector again and independently verifies the evidence chain.

The controlled live proof makes that concrete. I created a new custom Bright
Data collector for one official public page. Under the tighter nine-field
contract, the first result filled only five required fields. SourceMender
rejected it and named the four missing fields: submission deadline, prize type,
hardware prize, and source evidence. It did not loosen the contract or ask a
model whether the data looked good.

SourceMender converted those named failures into a bounded heal request.
Bright Data returned a repair proposal. The workflow then entered an explicit
approval state. Approval is bound to the exact proposal fingerprint, so a
changed or unrelated proposal cannot reuse the decision. After approval,
Bright Data repaired and reran the same custom collector ID. The second result
filled all nine required fields. For this controlled record, required-field
completeness moved from five of nine, or 55.6 percent, to nine of nine, or 100
percent: a 44.4 percentage-point recovery.

That successful result was not accepted merely because the remote call
succeeded. SourceMender replayed fourteen deterministic checks across the raw
payloads, validation reports, repair request, Bright Data response, proposal,
approval, journal, accepted document, and receipt. All fourteen passed. A
separate live collection after the repair also passed in 1.635 seconds and
matched the approved result semantically after excluding the expected
per-run extraction timestamp.

The architecture has three layers. The foundation crate owns hashes,
timestamps, and privacy-safe paths. The deterministic Rust core owns contracts,
validation, repair scope, run states, receipts, and replay verification. It has
no network, filesystem, subprocess, or ambient-clock authority. The CLI is the
effect boundary: it owns files, bounded processes, authentication handoff, and
the allowlisted Bright Data operations. The React experience only presents
checked-in evidence; it cannot change a verdict.

Bright Data is central, not decorative. Scraper Studio creates the real custom
collector, runs it, receives the failure-derived heal request, proposes the
adaptive change, applies the approved repair, and reruns the collector. What
SourceMender adds is the independent acceptance boundary around that adaptive
system. Bright Data proposes and executes; deterministic local code validates;
the human approves the exact change.

The innovation is that the system can adapt without surrendering authority to
the adaptive component. The contract stays fixed. One repair round is allowed
by default. Missing, changed, stale, or contradictory evidence fails closed.
Every meaningful transition is content-bound and replayable.

I am careful about the claim. This repository proves one controlled repair on
one page, plus repeated collections and an independent verification trail. It
does not prove that every scraper can always heal or that this is already a
distributed production service. The durable unit is an isolated run directory,
so the next scaling step is multiple single-writer workers behind a queue while
preserving the same contract, approval, and verification boundaries.

That is SourceMender: Bright Data makes the collector adaptive, and
SourceMender makes the adaptation safe to trust.

## Questions to answer aloud

### What does the project do in one sentence?

It catches scraper output that is syntactically successful but semantically
incomplete, gives Bright Data one bounded opportunity to repair the collector,
requires approval, and verifies the repaired evidence independently.

### Why do you need Bright Data?

Bright Data supplies the real adaptive extraction layer: custom collector
creation, live collection, the repair proposal, the approved repair, and the
re-collection. SourceMender deliberately does not reimplement that remote
capability; it supplies the local trust and control boundary around it.

### What prevents the system from marking its own homework?

The contract validator is deterministic and unchanged across the repair. The
receipt is only a claim; a separate verifier re-hashes and replays fourteen
registered checks over the persisted artifacts.

### Where is the human in the loop?

The run-state graph has no legal transition from a failed validation to
re-collection without a reviewable proposal and an approval bound to that
proposal's fingerprint.

### What exactly did the live test prove?

For one new collector on one official page, one approved Bright Data repair
recovered four named required fields, moving required-field completeness from
5/9 to 9/9. All fourteen verification checks passed, and a separate later
collection matched semantically except for its extraction timestamp.

### What did it not prove?

It did not establish a universal repair-success rate, support an “always
heals” claim, or demonstrate distributed production throughput.

### How would you scale it?

Keep one writer per isolated run directory, dispatch those runs through a
queue, and preserve the same bounded effect policy, stable contract, explicit
approval, content fingerprints, and independent replay for every worker.

### Where should a judge look first?

Open `contract.rs`, `brightdata/operation.rs`, `validate.rs`, `run/state.rs`,
and `verify/check.rs`, then compare the live run's receipt with its independent
verification report.
