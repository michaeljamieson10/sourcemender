# Report source notes

- Audience specification: product stakeholders / executive report.
- Delivery mode: portable self-contained HTML.
- Required structure mapping: title; visible Executive Summary; evidence-led
  findings; recommended next steps; further questions; caveats.
- Controlling source: preserved live Bright Data responses and SourceMender
  receipts under `evidence/live-bright-data/`.
- Metric computation: `analyze_evidence.py`, independently spot-checked with
  `jq` against discovery, validation, receipt, and verification JSON files.
- Chart map: `The controlled repair recovered exactly the missing product
  fields` asks how required-field completeness changed. It uses a native
  two-category bar chart with `stage` on the ordinal axis and
  `completeness_rate` on the quantitative axis. The supported takeaway is
  55.6% before versus 100% after for one record with nine required fields.
  Palette policy is single-root preferred with no redundant color grouping;
  axis labels and tooltips carry the non-color distinction. The exact audit
  table remains adjacent because the sample is too small for a trend or
  population-level visual.
- The official target page was supplied from the project configuration; it was
  not returned in the live discovery candidate list.
- `extracted_at` is intentionally excluded only from semantic-stability
  comparisons because it must change on every fresh collection. Raw payload
  fingerprints remain distinct and are preserved.
- The report does not claim an always-heals rate, general 100% reliability,
  production scale, or a universal 44.4-point data-quality improvement.
