# SourceMender submission form draft

Official form: <https://forms.gle/iQf2SjHQViSJaRAv7>

Deadline shown by the form: **8 p.m. BST on Sunday, August 23, 2026**
(19:00 UTC). This file prepares the factual project fields without inventing
owner identity, registration, or first-person product feedback.

## Page 1 — project

| Form field | Prepared answer |
| --- | --- |
| Email | `[OWNER: enter the email that should receive the response copy]` |
| Team name | `SOLO` |
| Person submitting | `Michael Jamieson` |
| Tracks | Best Use of Bright Data; Best UI; Best Clean Code |
| GitHub link | `https://github.com/michaeljamieson10/sourcemender` |
| Deployed link | Optional; leave blank unless a public deployment is deliberately created and verified |
| YouTube demo | `https://www.youtube.com/watch?v=Ia-rhxeVdFU` |
| LinkedIn post | Optional; add only a public qualifying post that tags WeMakeDevs and Bright Data |

### What does your project do?

```text
SourceMender stops silent scraper drift before incomplete public-web data reaches
downstream systems. It is for teams and coding agents that cannot treat an HTTP
success or parseable JSON as proof that the fields they depend on are still
present. SourceMender validates exact Bright Data Scraper Studio output against
a versioned deterministic Rust contract, turns named failures into one bounded
repair request, stops for approval bound to the exact proposal, re-runs the same
collector under the same contract, and preserves evidence an independent verifier
can replay from stored bytes. In one controlled live proof on an official public
page, completeness moved from 5/9 to 9/9 fields after one approved repair and the
chain passed all 14 deterministic verification checks.
```

### How did you use Scraper Studio?

```text
Scraper Studio is SourceMender's adaptive collection and repair engine, not a
decorative integration. SourceMender creates a real custom c_* collector from a
versioned field brief, runs it against a public page through the Bright Data CLI,
and validates the exact returned JSON locally. When the controlled run was missing
four contracted fields, SourceMender derived a bounded heal request from those
named failures and sent it to Scraper Studio. The returned proposal was fingerprinted
and held for explicit human approval. After approval, Scraper Studio repaired and
re-ran the same Collector ID; SourceMender then applied the unchanged contract and
independently replayed the complete before-and-after evidence chain.
```

## Page 2 — required owner feedback

These are subjective questions to answer in the owner's own words:

- CLI rating from 1 to 5.
- Ease-of-first-scrape rating from 1 to 5.
- Most frustrating Scraper Studio or CLI issue.
- Where the owner was stuck longest and what resolved it.
- Overall developer experience and what should change.

## Final preflight

1. Registration is confirmed as an individual/Solo entry by the August 4 receipt.
2. The 2:41.917 demo is uploaded unlisted, processed at 1080p, and verified in a
   signed-out browser. Automatic English captions are available; the reviewed SRT
   remains in the local delivery package if a manual caption track is desired.
3. Explicitly authorize making the repository public, then verify it signed out.
4. `make submission-check`, the clean React build/browser suite, repository
   integrity, full-history secret scan, and dependency audits passed on August 22.
5. Answer the five required Bright Data feedback questions in the owner's own
   words.
6. Submit before 19:00 UTC on August 23 and retain the emailed response copy.
