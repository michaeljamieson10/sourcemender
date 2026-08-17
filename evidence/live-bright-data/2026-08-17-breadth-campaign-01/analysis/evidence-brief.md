# SourceMender × Bright Data evidence brief

## Answer first

**Bright Data gets live public-web data through the door; SourceMender stops incomplete or unverifiable records from reaching the systems that act on them.**

The concrete use case is an opportunity-monitoring agent. It watches public pages for hackathons, grants, launches, prizes, and deadlines. Bright Data handles discovery, access, structured extraction, and collector repair. SourceMender applies a versioned acceptance contract to the returned bytes, derives a repair request from named failures, binds human approval to the exact proposal, recollects, and preserves a replayable evidence trail.

This addresses a quieter failure than “the scraper crashed”: a collector can still return valid JSON after a site or requirement changes while silently omitting the deadline, prize, or source evidence that a downstream agent needs.

## Live proof from the project

On the official Into the Scrape-Verse page, the live Bright Data collector returned one record that was valid JSON but failed SourceMender's hardware-grade contract. Four required fields were absent:

- `submission_deadline`
- `prize_type`
- `hardware_prize`
- `source_evidence`

SourceMender deterministically named those four failures and produced a bounded repair request. Bright Data Scraper Studio proposed a repair. A human approved that exact fingerprinted proposal. The same collector then returned a record that passed the unchanged contract with all four fields restored and six source excerpts.

The stored replay later passed all 14 verification checks. A subsequent live run passed without another repair, showing that the approved collector change persisted for the observed target.

Observed timings for the repair run were 2.643 seconds to collect, 175.593 seconds for Scraper Studio to produce the repair proposal, 1.862 seconds for approval, and 2.666 seconds to recollect. These are single-run timings, not a service-level claim.

## Breadth campaign

The follow-up campaign exercised Bright Data's AI discovery, SERP, Web Unlocker, Browser API, structured pipelines, and existing Scraper Studio create/run/heal/approve flow.

- 12 discovery runs completed: 60 generated queries, 680 candidates, 240 reranked results, 198 content unlocks, 238 unique result URLs, and 141 domains.
- 23 SERP outputs contained 178 organic results and 155 unique URLs across web, news, image, shopping, country, device, Google, and Bing configurations.
- Web Unlocker returned HTTP 200 for all 14 preserved requests. Ten country/device requests for the official competition page returned one identical body hash in this run.
- Browser API captured the rendered page, 34 interactive references, 34 observed network requests, page text, HTML, and a full-page screenshot.
- Structured pipelines returned 5,786 unique YouTube comments from 56 deliberately selected web-scraping videos, plus YouTube video/profile, Reddit-post, and GitHub-file records.

An English keyword audit found 907 of 5,786 comments (15.68%) carrying an explicit friction marker such as failure, blocking, missing output, or “doesn't work,” across 45 of 56 videos. This is evidence that operational friction is widespread in the selected tutorial audience; it is not a population estimate, sentiment model, or causal measurement.

The recurring topic signals were dynamic/browser-based pages (345 comments across 42 videos), data shape/quality (295 across 35), access/anti-bot handling (119 across 32), maintenance/page change (78 across 22), and speed/scale/limits (59 across 23). Themes overlap.

## Defensible film story

The clearest short sequence is:

1. **Problem:** “The scraper did not crash. It quietly dropped four facts our agent needed.”
2. **Bright Data:** “Scraper Studio repaired the live collector from a bounded description of what was missing.”
3. **SourceMender:** “SourceMender held the record at the gate, bound approval to the exact repair, and tested the recollected bytes against the same contract.”
4. **Proof:** “Four fields restored. Six source excerpts attached. Fourteen of fourteen replay checks passed.”

This sells Bright Data on what it demonstrably did—collect and repair live public-web data—while giving SourceMender a distinct, understandable job: decide when that data is safe for an agent to use.

## Claims not to make

- Do not say the account's 5,000 credits were exhausted. The CLI token receives HTTP 403 from the balance endpoint, so exact consumption and remaining balance are unknown.
- Do not equate requested comment slots or returned records with billed credits.
- Do not claim the 15.68% comment result represents all developers; the videos were purposefully selected and the matcher is English-only.
- Do not claim universal geographic consistency; ten observed country/device configurations returned identical bytes for one public page in one campaign.
- Do not call the repair fully autonomous; a human explicitly approved the fingerprinted proposal.
- Do not claim that SourceMender bypasses sites or replaces Bright Data. Bright Data performs discovery, access, collection, and repair; SourceMender validates and governs admission.

## Evidence map

- Campaign metrics: `analysis/metrics.json`
- Operation and failure ledger: `analysis/operation-ledger.json`
- Live failed validation: `../../2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/validation-1.json`
- Live passing validation: `../../2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/validation-2.json`
- Fingerprinted receipt: `../../2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/receipt.json`
- Fourteen-check replay: `../../2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182340/verification.json`
- Persistence run: `../../2026-08-17-competition-heal-proof-02/sourcemender/signal/runs/run-20260817-182719/receipt.json`

Raw social records and provider responses are deliberately preserved locally
and ignored by Git because they can contain public account identifiers, full
third-party page bodies, transcripts, or signed delivery URLs. The analysis
script is included to disclose the exact aggregation method, but a public clone
does not contain those raw breadth-campaign inputs. Only anonymous aggregate
metrics and the operation ledger belong in the public handoff.
