# Live Bright Data competition evidence

This directory contains new, live evidence collected on August 17, 2026. No
fixture run is included in the metrics, and no pre-existing media or generated
asset was changed.

## What was tested

1. Bright Data discovery for the Scrape-Verse sponsor-track intent.
2. A new hardware-grade collector across three independent live runs.
3. An approval-safety run whose proposal was explicitly rejected.
4. A controlled contract change from five to nine required fields.
5. One approved Bright Data heal, its post-approval re-collection, all 14
   integrity checks, and a separate persistence collection.

## Reproduce the metrics

From the repository root:

```bash
python3 evidence/live-bright-data/analyze_evidence.py
```

The script reads only the preserved JSON evidence and never rewrites the
authoritative `evidence/live-bright-data/metrics.json`. Each run creates a new
timestamped `metrics.recomputed-*.candidate.json` sibling plus a provenance
record binding it to the authoritative metrics, generator, source directories,
and settings. It also re-runs the privacy-safe `sourcemender signal doctor
--json` check to record Bright Data CLI readiness and version without reading
or printing the credential.

Both metrics analyzers delegate candidate creation to the shared
`evidence/preservation.py` boundary. `make evidence-test` exercises that policy
only in temporary directories. Before writing a byte, the boundary requires
every lineage input to exist inside this repository and hashes every file named
in the provenance record. Exclusive creation then proves existing authoritative,
candidate, and provenance bytes cannot be replaced.

## Primary evidence

- `2026-08-17-competition-run-01`: discovery, collector creation, and three
  successful strict live collections.
- `2026-08-17-competition-heal-proof-01`: an explicit proposal rejection and
  its verified audit trail.
- `2026-08-17-competition-heal-proof-02`: wrapper-adapter finding, baseline
  acceptance, contract-tightening rejection, successful heal, explicit
  approval, accepted re-collection, and independent persistence run.
- `metrics.json`: preserved authoritative aggregate metrics; recomputation
  creates a separately named candidate.
- `claims.json`: competition-safe claim wording and prohibited overclaims.

Each run directory preserves the raw Bright Data response, deterministic
validation result, receipt, verification result, and a self-contained
SourceMender HTML report where generated. Collector ids are provenance, not
credentials.
