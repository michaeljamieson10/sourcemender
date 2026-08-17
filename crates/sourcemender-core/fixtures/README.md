# SourceMender fixtures

Deterministic, offline stand-ins for Bright Data responses.

**These are for tests and rehearsal only.** A fixture run is always labelled
`FIXTURE — replayed offline, no Bright Data call` in output and in its receipt,
and `RunReceipt::proves_live_self_heal()` returns `false` for it by
construction. Fixtures never stand in as evidence of live sponsor
functionality; they exist so the failure → repair → success path can be
exercised in CI without a network, an account, or a credit.

| File | Stands in for | Verdict |
| --- | --- | --- |
| `create.json` | `scraper create` returning its v0.3+ envelope | `status: "done"`, carries the `collector_id` |
| `collect-1.json` | The first `scraper run`, from a collector built for the baseline contract | Fails `opportunity-hardware-grade`: `hardware_prize`, `prize_type`, `submission_deadline`, and `source_evidence` are absent |
| `discover.json` | `discover` ranking public sources by AI-evaluated intent | three candidates, one dropped as unusable or duplicate |
| `heal-response.json` | `scraper heal` reaching its approval gate | `status: "awaiting_approval"` |
| `approve.json` | `scraper approve` polling through to completion | `status: "done"` |
| `collect-2.json` | The repaired `scraper run` | Passes `opportunity-hardware-grade` |
| `blocked-page.html` | A bot-check page served instead of data | Fails with `RESEARCH_BLOCKED_PAGE` |

`heal-response.json` is named for the artifact it stands in for — Bright Data's
raw envelope. The `heal-proposal.json` a run writes is SourceMender's own summary of
it, and the two are different files.

The two `collect-*.json` files are the same three opportunities. The only
difference is that the repaired one carries the fields the tightened contract
requires — which is exactly what a real Scraper Studio heal produces.
