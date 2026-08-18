# SourceMender interactive evidence experience

An additive React/TypeScript candidate that turns the verified August 17 live
run into an explorable product story. It does not replace the Rust-generated
HTML report or any existing media.

The interface is deliberately organized around a judge's first questions:

1. What failed?
2. What did SourceMender ask Bright Data to do?
3. Was the change automatic?
4. What fields were actually recovered?
5. Can the result be independently checked?

The application imports the checked-in run JSON directly. No demo values are
fetched from a separate service, and no live credentials are needed.

## Run locally

```bash
cd apps/evidence-experience
npm install
npm run dev
```

Vite serves the candidate on port `4317` and listens on tailnet-reachable
interfaces. The production build is fully static:

```bash
npm run build
npm run preview
```

## Verify

```bash
npm test
```

The Playwright suite exercises the complete five-stage flow, field filtering,
source-evidence drawer, verification filtering, desktop/mobile layouts, and a
hard no-horizontal-overflow gate.

## Provenance and preservation

- Source run: `run-20260817-182340`
- Source evidence: `evidence/live-bright-data/2026-08-17-competition-heal-proof-02/`
- Parent candidate: `report.evidence-story.v3.html` on commit `32dd7b6`
- Candidate branch: `agent/sourcemender-react-experience`
- Existing HTML reports, screenshots, narration, video, and generated assets
  remain untouched and selectable on their original branches and paths.

See `provenance.json` for the source-file hashes used by this candidate.
