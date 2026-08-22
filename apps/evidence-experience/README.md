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

## The functional walkthrough (embedded, local)

The interactive Run → Approve → Verify replay is the primary experience. A
recorded 64-second pass of it — narrated and captioned — is embedded beside
it and served entirely from this repository:

- canonical local media: `public/media/sourcemender-functional-walkthrough-64s.mp4`
  preserves the preferred candidate-04 source cut
- submission-ready local media:
  `public/media/sourcemender-judge-demo-playwright-only-64s.mp4` is the 1080p
  Playwright-only judge cut embedded by the application, with its provenance
  sidecar next to it and the same poster still and WebVTT captions
- authoritative review copy and receipts:
  `review/2026-08-18-react-candidate-04-functional-demo/`

The long-form 4K presentation film is a separate artifact that remains on
YouTube by design and is deliberately not copied into this repository.

## The Fable polish pass (candidate 02)

On top of the preserved Codex baseline (`9981d84`), this branch adds:

- **Measured chronology** — the receipt's five durations drawn to scale under
  the story, with the 180.1 s recovery total *derived* from the receipt
  (validate + heal + approve + re-collect) instead of hardcoded.
- **A real tablist stage machine** — `tab`/`tabpanel` semantics, roving
  tabindex, arrow/Home/End keys, `#stage-…` deep links that restore the stage,
  an auto-play progress fill, pause-when-hidden, and the active tab kept in
  view on the mobile rail.
- **Evidence exploration** — the drawer pages through all six excerpts
  (buttons and arrow keys, “excerpt N of 6”), shows the full source path, and
  becomes a grab-handle bottom sheet on small screens.
- **Verification depth** — expand/collapse-all over the fourteen checks, and
  a “bytes behind this page” trail naming all ten imported run files with the
  SHA-256 recorded in `provenance.json`.
- **Orientation** — header section nav with scroll progress and live
  `aria-current` tracking.
- **Production polish** — bundled Inter variable font, SVG favicon,
  Open Graph metadata, a `noscript` pointer to the static report, and
  reduced-motion-aware scrolling and animation throughout.

## Run locally

```bash
cd apps/evidence-experience
npm install
npm run dev
```

Vite serves the candidate on port `4317` and listens on tailnet-reachable
interfaces. To reach it through a named private host, admit that exact hostname
without checking it into the repository:

```bash
SOURCEMENDER_ALLOWED_HOSTS=your-hostname.example npm run dev
```

Multiple hostnames may be comma-separated. The production build is fully static:

```bash
npm run build
npm run preview
```

## Verify

```bash
npm test
```

The Playwright suite (44 checks across desktop and mobile projects) exercises
the complete five-stage flow, the keyboard tablist, stage deep links, timed
auto-play, the measured chronology, field filtering, excerpt paging in the
source-evidence drawer, verification filtering and expand-all, the proof
trail, the section nav, reduced-motion behavior, and a hard
no-horizontal-overflow gate.

## Provenance and preservation

- Source run: `run-20260817-182340`
- Source evidence: `evidence/live-bright-data/2026-08-17-competition-heal-proof-02/`
- Parent candidate: `report.evidence-story.v3.html` on commit `32dd7b6`
- Baseline React candidate: commit `9981d84` on `agent/sourcemender-react-experience`,
  with its review set preserved unmodified in `review/2026-08-18-react-candidate-01/`
- This polish candidate: `agent/sourcemender-react-fable-polish`, reviewed in
  `review/2026-08-18-react-candidate-02-fable-polish/`
- Existing HTML reports, screenshots, narration, video, and generated assets
  remain untouched and selectable on their original branches and paths.

See `provenance.json` for the source-file hashes used by this candidate.
