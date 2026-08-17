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

Watch the 6:33 Bright Data demonstration,
[The Scraper That Heals Itself](https://www.youtube.com/watch?v=M2B01XJhWZo).
The 4K presentation master is intentionally kept outside this source repository;
the repository contains the deterministic collection, repair, and verification
code used by the demonstration.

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
