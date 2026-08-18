# SourceMender

SourceMender is a deterministic self-healing evidence layer for public-web
collection. Bright Data discovers and collects records; SourceMender validates
the returned bytes against a versioned contract, derives a bounded repair
request from named failures, and stops at an explicit approval boundary before
any proposed collector repair is applied.

Every payload, validation report, repair request, proposal, approval, and final
document is fingerprinted. `sourcemender signal verify` re-hashes the stored
evidence and replays the validator instead of trusting a receipt.

## Demo video

Watch the 6:32 Bright Data demonstration,
[SourceMender: The Scraper That Heals Itself](https://www.youtube.com/watch?v=I7_fNpiN6uQ).
The 4K presentation master is intentionally kept outside this source repository;
the repository contains the deterministic collection, repair, and verification
code used by the demonstration.

## Verified live evidence

The repository includes a preserved August 17, 2026 Bright Data run against the
official Into the Scrape-Verse page. In one controlled contract-change test,
required-field completeness for one record rose from 5/9 (55.6%) to 9/9 (100%)
after an explicitly approved collector repair. The accepted result contained
six source excerpts, passed all 14 replay checks, and passed a separate
post-repair collection.

See the [live-evidence guide](evidence/live-bright-data/README.md),
[reproducible metrics](evidence/live-bright-data/metrics.json), and
[claim ledger](evidence/live-bright-data/claims.json). The claim ledger marks
the limits of this evidence, including what the project does not claim.

## Quick start

Build the Rust CLI:

```bash
cargo build --release -p sourcemender-cli
```

Run the complete offline fixture flow without network access, credentials, or
Bright Data credits:

```bash
mkdir -p /tmp/sourcemender-demo/fixtures
cp crates/sourcemender-core/fixtures/*.json /tmp/sourcemender-demo/fixtures/

target/release/sourcemender signal init \
  --project-dir /tmp/sourcemender-demo \
  --url https://www.wemakedevs.org/hackathons/scrape-verse \
  --collector c_sourcemenderdemo01 \
  --fixtures fixtures

target/release/sourcemender signal run \
  --project-dir /tmp/sourcemender-demo \
  --auto-approve-heal

target/release/sourcemender signal verify \
  --project-dir /tmp/sourcemender-demo
```

Fixture runs are permanently labelled as fixture evidence. Live runs resolve
the official Bright Data CLI, clear the ambient environment, forward only an
allowlist, bound runtime and output, and redact credentials before persistence.

## Architecture

- `sourcemender-foundation`: hashes, UTC timestamps, and privacy-safe paths.
- `sourcemender-core`: pure contracts, validation, repair state, receipts,
  verification, and HTML evidence reports.
- `sourcemender-cli`: bounded Bright Data execution and the public workflow.

The deterministic core performs no network access, subprocess execution, or
ambient clock reads. See [docs/architecture.md](docs/architecture.md).

## AI assistance

Built with assistance from Claude Code and OpenAI Codex. The deterministic
decision boundary remains reviewable and testable without either assistant.
