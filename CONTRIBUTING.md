# Contributing to SourceMender

Start with the [code tour](docs/code-tour.md), then use
`make check` before handing a change to someone else. The command runs formatting,
strict linting, all Rust tests, the evidence-preservation regression tests, and
warning-free API documentation. It is deliberately
local: reviewing the repository does not require GitHub Actions, credentials,
Bright Data credits, or a model endpoint. Once Cargo has fetched the declared
Rust dependencies, the gate makes no project-service or model calls.

## Change protocol

1. Put deterministic decisions in `sourcemender-core`; put files, subprocesses,
   and network effects in `sourcemender-cli`.
2. Extend a typed registry or state machine instead of adding a parallel string
   convention. The primary registries are `FieldName`, `IssueCode`,
   `ScraperOperation`, `RunState`, and `CheckId`. Their compile-time checks make
   row order, canonical ASCII identity syntax, stable-identity uniqueness, and
   nonempty reviewer text part of the build; contract profiles also prove
   their basic bounds and field uniqueness there.
3. Add a regression test at the boundary the change affects. Failure tests
   should assert the stable issue or verification code, not incidental prose.
   Keep substantial unit suites in the feature's adjacent `tests.rs` so the
   runtime module remains a direct reading path through the invariant.
4. Run `make check`. Before a release or submission, run
   `make submission-check`; it adds release-mode tests, the exact minimum Rust
   version, dependency policy, and advisory checks. The MSRV gate uses the
   declared Rust 1.88 toolchain; install it once with
   `rustup toolchain install 1.88.0 --profile minimal`.
   `deny.toml` documents the two unavoidable transitive major-version splits;
   any new duplicate dependency is a gate failure rather than an ignored warning.
5. Keep each commit narrow enough that its invariant is clear from the diff.

## Invariants that changes must preserve

- Only the closed `ScraperOperation` enum may construct Bright Data arguments.
- Credentials travel by an allowlisted environment and are redacted before
  output or persistence.
- A model may explain validated records; it may not decide whether they pass.
- Persisted replay may share neutral domain rules with live admission, but it
  must not delegate to the live response parser.
- No repair can reach re-collection without an approval bound to the exact
  proposal fingerprint.
- Missing, unreadable, or changed claimed evidence must fail verification.
- Payload, worker output, record count, journal growth, prompts, and repair
  attempts remain explicitly bounded.
- Evidence recomputation must create an exclusive candidate plus provenance;
  it must never replace the authoritative artifact or an earlier candidate.

The [architecture](docs/architecture.md) explains why those boundaries exist.
The [scalability model](docs/scalability.md) records current capacity limits and
the safe path to multi-worker execution.

## Generated evidence and media

Treat checked-in evidence, renders, recordings, and generated assets as
preserved source material. Do not overwrite or delete them as part of a code
change. If an experiment needs a modified asset, create a separately named
candidate with its source relationship and generation details recorded so both
versions remain recoverable.
