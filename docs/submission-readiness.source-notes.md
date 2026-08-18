# SourceMender submission-readiness source notes

Audit snapshot: August 18, 2026 at 02:07 UTC.

## Reporting job

- Question: Is SourceMender ready to hand in to Into the Scrape-Verse?
- Audience: project owner preparing the official submission.
- Decision: whether the technical package is complete and which remaining actions
  are still required for formal eligibility.
- Scope: official rules and schedule, current private GitHub repository, checked-in
  live evidence, 4K demo, local build/test results, and repository safety.
- Baseline: the mandatory submission and participation requirements visible on the
  official event pages on August 18, 2026.
- Success criterion: every technical requirement has direct evidence, any external
  or user-controlled gate is explicit, and no unsupported claim is presented as
  submission-ready.

## Official sources reviewed

- Competition overview: <https://www.wemakedevs.org/hackathons/scrape-verse>
- Official rules: <https://www.wemakedevs.org/hackathons/scrape-verse/rules>
- Official schedule: <https://www.wemakedevs.org/hackathons/scrape-verse/schedule>
- Official resources: <https://www.wemakedevs.org/hackathons/scrape-verse/resources>
- Kickoff guide: <https://www.wemakedevs.org/blogs/scrape-verse-kick-off>
- Registration form: <https://forms.gle/sDXYyuaDTPwhWtca7>

The visible official pages say submissions close on August 23, 2026. They do not
state an exact closing time or timezone. The submission form was not yet visible
on the competition page at the audit time.

## Repository and evidence reviewed

- Repository: <https://github.com/michaeljamieson10/sourcemender>
- Audit base commit: `e6b0557cec54a97f62b075a88229366dc2028346`
- Repository created: August 17, 2026 at 15:28 UTC.
- First commit: August 17, 2026 at 15:27 UTC.
- 4K demo: <https://www.youtube.com/watch?v=I7_fNpiN6uQ>
- Custom Scraper Studio collector: `c_msxk8bqf29gzigb16j`.
- Live accepted document:
  `evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/document.json`
- Live verification receipt:
  `evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/verification.json`
- Corrected additive report variant:
  `evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/report.fixed-envelope.v2.html`
- Corrected report provenance:
  `evidence/live-bright-data/2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/report.fixed-envelope.v2.provenance.json`
- Claim boundaries: `evidence/live-bright-data/claims.json`.

## Verified facts

- The live proof went from 5 of 9 required fields to 9 of 9, a recovery of
  4 fields or 44.4 percentage points for one controlled public-page record.
- The repaired result passed all 14 deterministic verification checks.
- Three repeated strict live collections passed; all 27 required field slots
  were filled and the semantic payload was stable after excluding the volatile
  extraction timestamp.
- One independent post-heal collection passed in 1.635 seconds.
- The full Rust workspace passed 238 tests with zero failures.
- Formatting and clippy checks passed with warnings denied.
- Offline fixture reproduction and clean-archive evidence recomputation passed.
- The tracked repository and full Git history passed secret-shape and original-
  vendor trace scans. No GitHub Actions workflow is present.
- The repository is private by explicit owner instruction. It was not made public
  during this audit.
- The unlisted demo is 3840 by 2160, 6 minutes 32 seconds, and YouTube reports a
  processed 2160p rendition.

## Claim boundaries

The evidence supports one controlled live repair on one official public page. It
does not establish universal repair success, production-scale reliability, or an
always-heals claim. The official page was selected by the operator; it was not a
discovery hit. The extracted document contains a normalized exact deadline time,
but the visible official pages support only the August 23 closing date, not an
exact time or timezone.

## Report construction notes

The requirement matrix remains the exact audit lookup. One simple categorical bar
chart answers the aggregate question: how many of the eleven reviewed gates are
ready versus externally pending? It uses the `readiness_counts` dataset, `status`
as the category axis, and `count` as the quantitative axis. The chart uses the
shared artifact reader's restrained single-root palette and axis labels, so color
is not required to understand it. No other chart is warranted because the report
contains neither a time trend nor a distribution.

Two static-HTML verifier failure screenshots produced while selecting the report
surface remain preserved in the local checkout. They are excluded from Git because
they document a shared report-runtime width defect, not SourceMender behavior,
submission evidence, media provenance, or a reproducible project input. The
canonical native report artifact validated and rendered successfully.
