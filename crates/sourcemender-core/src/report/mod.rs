//! The human-facing evidence report.
//!
//! A receipt is JSON: complete, but nobody reads it. This renders the same
//! facts as one self-contained page a reviewer can actually skim — the run's
//! story in order (collected, rejected, repaired within bounds, explicitly
//! approved, re-run, verified), the exact fields the repair recovered, the
//! excerpt of the public page behind each accepted claim, the fingerprint
//! chain that binds each step to the next, and the limits of what this one
//! run can honestly claim.
//!
//! Everything here is a pure function of the stored evidence, and every value
//! that came from a remote worker is HTML-escaped on the way in. There is no
//! script, no external stylesheet, and no network reference: the page is one
//! file that renders the same offline in five years as it does today.

mod diff;

pub use diff::{build_record_diff, DiffRow, DiffState, RecordDiff};

use crate::analysis::ResearchAnalysis;
use crate::contract::ExtractionContract;
use crate::discover::DiscoveryReport;
use crate::heal::HealRequest;
use crate::opportunity::ResearchDocument;
use crate::receipt::{RunMode, RunReceipt};
use crate::verify::{CheckStatus, VerificationReport};

/// Escape text for HTML text nodes and quoted attributes.
fn escape(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(character),
        }
    }
    output
}

/// Give an already-escaped path-shaped value a break opportunity after each
/// slash, so a narrow screen wraps `host/section` between segments instead of
/// mid-word.
fn break_after_slashes(escaped: &str) -> String {
    escaped.replace('/', "/<wbr>")
}

fn seconds(milliseconds: Option<u64>) -> String {
    milliseconds.map_or_else(
        || "—".to_owned(),
        |value| {
            if value < 1000 {
                format!("{value} ms")
            } else {
                format!("{:.1} s", value as f64 / 1000.0)
            }
        },
    )
}

/// `1 record`, `2 records` — a page this careful about numbers should not
/// write `record(s)`.
fn count_noun(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// `55.6`, `100` — one decimal only when the value needs it.
fn percent(part: usize, total: usize) -> String {
    if total == 0 {
        return "0".to_owned();
    }
    let value = (part as f64 / total as f64) * 100.0;
    let rounded = format!("{value:.1}");
    rounded
        .strip_suffix(".0")
        .map_or(rounded.clone(), str::to_owned)
}

/// One link in the visible fingerprint chain.
struct ChainLink {
    label: &'static str,
    /// Static by type, not by convention: this is the one field the renderer
    /// interpolates unescaped, because the hints carry HTML entities.
    hint: &'static str,
    fingerprint: Option<String>,
    /// True when this link's identity is asserted to equal the previous one.
    bound_to_previous: bool,
}

/// Everything the evidence page can show. Each part is optional so a run that
/// never healed, never ranked, or never discovered still renders honestly.
#[derive(Clone, Copy)]
pub struct ReportInputs<'a> {
    pub receipt: &'a RunReceipt,
    pub verification: Option<&'a VerificationReport>,
    pub analysis: Option<&'a ResearchAnalysis>,
    pub diff: Option<&'a RecordDiff>,
    pub discovery: Option<&'a DiscoveryReport>,
    pub contract: Option<&'a ExtractionContract>,
    /// The exact bounded repair request the run sent to Scraper Studio.
    pub heal_request: Option<&'a HealRequest>,
    /// The accepted document, whose records carry per-field source excerpts.
    pub document: Option<&'a ResearchDocument>,
}

impl<'a> ReportInputs<'a> {
    #[must_use]
    pub const fn new(receipt: &'a RunReceipt) -> Self {
        Self {
            receipt,
            verification: None,
            analysis: None,
            diff: None,
            discovery: None,
            contract: None,
            heal_request: None,
            document: None,
        }
    }
}

/// Render the complete evidence page.
///
/// The output is a whole HTML document — doctype, `<head>`, viewport — so the
/// file renders in standards mode with a legible browser tab everywhere it is
/// opened, including phones.
#[must_use]
pub fn render_html(inputs: &ReportInputs<'_>) -> String {
    let receipt = inputs.receipt;
    let live = matches!(receipt.mode, RunMode::Live);
    let healed = receipt.heal_rounds > 0;
    let final_passed = receipt
        .final_validation
        .as_ref()
        .is_some_and(|validation| validation.status.passed());

    let mut html = String::with_capacity(56 * 1024);
    html.push_str(&document_head(receipt));
    html.push_str(&header(receipt, inputs.verification, live));
    html.push_str(&glance_section(inputs));
    html.push_str(&verdict_banner(
        receipt,
        inputs.verification,
        live,
        healed,
        final_passed,
    ));
    html.push_str(&journey_section(inputs));
    html.push_str(&acts_section(receipt, inputs.heal_request));
    if let Some(diff) = inputs.diff {
        html.push_str(&diff_section(diff));
    }
    if let Some(contract) = inputs.contract {
        html.push_str(&contract_section(contract, receipt));
    }
    if let Some(document) = inputs.document {
        html.push_str(&evidence_section(document, inputs.diff));
    }
    html.push_str(&chain_section(receipt));
    if let Some(verification) = inputs.verification {
        html.push_str(&verification_section(verification));
    }
    html.push_str(&timings_section(receipt));
    if let Some(analysis) = inputs.analysis {
        html.push_str(&analysis_section(analysis));
    }
    if let Some(discovery) = inputs.discovery {
        html.push_str(&discovery_section(discovery));
    }
    html.push_str(&limits_section(inputs, live, healed, final_passed));
    html.push_str(&footer(receipt));
    html.push_str("</main>\n</body>\n</html>\n");
    html
}

/// The document shell: standards mode, UTF-8, a real title, and a phone
/// viewport. Without these the page renders in quirks mode and mobile
/// browsers lay it out at desktop width.
fn document_head(receipt: &RunReceipt) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<title>SourceMender evidence — {run_id}</title>
{STYLE}</head>
<body>
"#,
        run_id = escape(receipt.run_id.as_str()),
    )
}

/// Whether any payload in this run was actually accepted by the gate.
/// The final verdict decides when it exists; otherwise the initial one does.
fn run_accepted(receipt: &RunReceipt) -> bool {
    receipt
        .final_validation
        .as_ref()
        .or(receipt.initial_validation.as_ref())
        .is_some_and(|validation| validation.status.passed())
}

/// Four numbers a reviewer can read in two seconds.
fn glance_section(inputs: &ReportInputs<'_>) -> String {
    let receipt = inputs.receipt;
    let accepted = run_accepted(receipt);
    // "Records accepted" means exactly that: a rejected run accepted nothing,
    // whatever the collector returned.
    let records = if accepted {
        receipt
            .final_validation
            .as_ref()
            .or(receipt.initial_validation.as_ref())
            .map_or(0, |validation| validation.record_count)
    } else {
        0
    };
    // The gold tile claims a repair, so it only renders when a repaired
    // payload actually passed. A rejected run shows what is still missing.
    let repair_tile = if accepted {
        let repaired = inputs.diff.map_or_else(
            || {
                receipt
                    .initial_validation
                    .as_ref()
                    .map_or(0, |validation| validation.failing_fields.len())
            },
            |diff| diff.repaired_count,
        );
        format!(
            r#"<div class="g-tile"><span class="g-v g-gold">{repaired}</span><span class="g-k">fields repaired</span></div>"#
        )
    } else {
        let missing = receipt
            .initial_validation
            .as_ref()
            .map_or(0, |validation| validation.failing_fields.len());
        format!(
            r#"<div class="g-tile"><span class="g-v g-fail">{missing}</span><span class="g-k">required fields missing</span></div>"#
        )
    };
    let recovery = receipt
        .durations
        .total_recovery_ms()
        .map_or_else(|| "—".to_owned(), |value| seconds(Some(value)));
    let checks = inputs.verification.map_or_else(
        || "—".to_owned(),
        |report| {
            let (passed, failed, _) = report.counts();
            if failed == 0 {
                format!("{passed}/{passed}")
            } else {
                format!("{failed} failed")
            }
        },
    );
    let checks_ok = inputs
        .verification
        .is_none_or(super::verify::VerificationReport::passed);
    format!(
        r#"  <section class="glance" aria-label="At a glance">
    <div class="g-tile"><span class="g-v">{records}</span><span class="g-k">records accepted</span></div>
    {repair_tile}
    <div class="g-tile"><span class="g-v">{recovery}</span><span class="g-k">recovery time</span></div>
    <div class="g-tile"><span class="g-v {checks_class}">{checks}</span><span class="g-k">checks verified</span></div>
  </section>
"#,
        checks_class = if checks_ok { "g-ok" } else { "g-fail" },
        checks = escape(&checks),
        recovery = escape(&recovery),
    )
}

/// The whole run as one row of stages, so the shape of what happened lands
/// before any of the detail does. Derived from the same receipt facts as the
/// acts below it — never a summary someone wrote.
fn journey_section(inputs: &ReportInputs<'_>) -> String {
    struct Stage {
        label: &'static str,
        note: String,
        class: &'static str,
    }
    let receipt = inputs.receipt;
    let mut stages: Vec<Stage> = Vec::new();

    if let Some(initial) = &receipt.initial_validation {
        stages.push(Stage {
            label: "collect",
            note: count_noun(initial.record_count, "record"),
            class: "j-ok",
        });
        if initial.status.passed() {
            stages.push(Stage {
                label: "gate",
                note: "passed".to_owned(),
                class: "j-ok",
            });
        } else {
            stages.push(Stage {
                label: "gate",
                note: format!(
                    "rejected — {} named",
                    count_noun(initial.failing_fields.len(), "field")
                ),
                class: "j-fail",
            });
        }
    }
    if receipt.heal_rounds > 0 {
        stages.push(Stage {
            label: "repair",
            note: "bounded request".to_owned(),
            class: "j-heal",
        });
    }
    if let Some(approval) = &receipt.approval {
        let (note, class) = match (&approval.decision, approval.auto_approved) {
            (crate::ApprovalDecision::Approve, false) => ("human approved", "j-ok"),
            (crate::ApprovalDecision::Approve, true) => ("auto-approved", "j-warn"),
            (_, _) => ("rejected", "j-fail"),
        };
        stages.push(Stage {
            label: "approval",
            note: note.to_owned(),
            class,
        });
    }
    if receipt.heal_rounds > 0 {
        if let Some(final_validation) = &receipt.final_validation {
            let passed = final_validation.status.passed();
            stages.push(Stage {
                label: "re-run",
                note: if passed {
                    "same contract passed".to_owned()
                } else {
                    "still failed".to_owned()
                },
                class: if passed { "j-ok" } else { "j-fail" },
            });
        }
    }
    if let Some(verification) = inputs.verification {
        let (passed, failed, _) = verification.counts();
        stages.push(Stage {
            label: "verify",
            note: if failed == 0 {
                format!("{passed} of {passed} checks")
            } else {
                format!("{} FAILED", count_noun(failed, "check"))
            },
            class: if failed == 0 { "j-ok" } else { "j-fail" },
        });
    }
    if stages.len() < 2 {
        return String::new();
    }
    let items = stages
        .iter()
        .map(|stage| {
            format!(
                r#"    <li class="j-stage {class}"><span class="j-label">{label}</span><span class="j-note">{note}</span></li>
"#,
                class = stage.class,
                label = escape(stage.label),
                note = escape(&stage.note),
            )
        })
        .collect::<String>();
    format!(
        r#"  <ol class="journey" aria-label="The run, stage by stage">
{items}  </ol>
"#
    )
}

/// The repair itself, field by field.
/// How an empty cell reads. Blank is ambiguous; "absent" is the gate's word.
const ABSENT: &str = r#"<span class="d-null">absent</span>"#;

fn diff_section(diff: &RecordDiff) -> String {
    let rows = diff
        .rows
        .iter()
        .map(|row| {
            let (class, mark) = match row.state {
                DiffState::Repaired => ("d-repaired", "repaired"),
                DiffState::Unchanged => ("d-same", "unchanged"),
                DiffState::Changed => ("d-changed", "changed"),
                DiffState::StillMissing => ("d-missing", "still missing"),
                DiffState::Lost => ("d-lost", "LOST"),
            };
            format!(
                r#"        <tr class="{class}">
          <th scope="row"><code>{field}</code>{required}</th>
          <td class="d-before">{before}</td>
          <td class="d-after">{after}</td>
          <td class="d-state">{mark}</td>
        </tr>
"#,
                field = escape(&row.field),
                required = if row.required {
                    r#" <span class="d-req">required</span>"#
                } else {
                    ""
                },
                before = row
                    .before
                    .as_deref()
                    .map_or_else(|| ABSENT.to_owned(), escape),
                after = row
                    .after
                    .as_deref()
                    .map_or_else(|| ABSENT.to_owned(), escape),
            )
        })
        .collect::<String>();
    let promise = if diff.nothing_lost() {
        r#"<span class="d-ok">Nothing that already worked was lost.</span>"#
    } else {
        r#"<span class="d-bad">A field that previously worked is gone — the repair regressed.</span>"#
    };
    // Required-field completeness, before and after — the one fraction that
    // says what the repair was worth. Stated for this record only, because
    // that is all one diff can prove.
    let total = diff.required_total();
    let completeness = if total == 0 {
        String::new()
    } else {
        let before = diff.required_present_before();
        let after = diff.required_present_after();
        format!(
            r#"    <div class="d-comp">
      <span class="d-comp-k">required-field completeness, this record</span>
      <span class="d-comp-v"><span class="d-comp-before mono">{before} of {total}</span><span class="d-comp-arrow" aria-hidden="true">→</span><span class="d-comp-after mono">{after} of {total}</span></span>
      <div class="d-meter" role="img" aria-label="Required-field completeness rose from {before_pct} percent to {after_pct} percent">
        <span class="d-meter-after" style="width:{after_pct}%"></span>
        <span class="d-meter-before" style="width:{before_pct}%"></span>
      </div>
      <span class="d-comp-pct mono">{before_pct}% → {after_pct}%</span>
    </div>
"#,
            before_pct = percent(before, total),
            after_pct = percent(after, total),
        )
    };
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">The repair itself</h2>
    <p class="panel-lede">The same record, as the collector returned it before and after. Matched by title, not position, because a repaired collector may reorder its results. {promise}</p>
{completeness}    <div class="d-wrap">
      <table class="d-table">
        <thead>
          <tr><th scope="col">field</th><th scope="col">before the repair</th><th scope="col">after</th><th scope="col"><span class="sr-only">outcome</span></th></tr>
        </thead>
        <tbody>
{rows}        </tbody>
      </table>
    </div>
    <p class="d-caption">{title} &mdash; {count} in the repaired result.</p>
  </section>
"#,
        title = escape(&diff.title),
        count = count_noun(diff.after_record_count, "record"),
    )
}

/// What the contract actually demanded.
fn contract_section(contract: &ExtractionContract, receipt: &RunReceipt) -> String {
    let failing: Vec<&str> = receipt
        .initial_validation
        .as_ref()
        .map(|validation| {
            validation
                .failing_fields
                .iter()
                .map(String::as_str)
                .collect()
        })
        .unwrap_or_default();
    let chips = contract
        .required_fields
        .iter()
        .map(|field| {
            let failed = failing.iter().any(|name| *name == field.as_str());
            format!(
                r#"      <li class="c-chip{}"><code>{}</code><span>{}</span></li>
"#,
                if failed { " c-chip-fail" } else { "" },
                escape(field.as_str()),
                escape(field.description())
            )
        })
        .collect::<String>();
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">What the contract demanded</h2>
    <p class="panel-lede"><code>{id}</code> &mdash; {label}. This bar existed before the run: the fields marked in red are the ones the collector could not satisfy, and they are exactly what the heal request asked for.</p>
    <ul class="contract">
{chips}    </ul>
  </section>
"#,
        id = escape(&contract.contract_id),
        label = escape(&contract.label),
    )
}

/// Where each accepted claim was stated, in the page's own words.
///
/// The accepted record does not merely assert values — it carries, for each
/// extracted field, the exact excerpt of the public page that stated it.
/// Those excerpts were collected with the record and hashed into the
/// document fingerprint, so showing them here adds no new trust surface.
fn evidence_section(document: &ResearchDocument, diff: Option<&RecordDiff>) -> String {
    // Prefer the record the diff singled out, so the two sections agree on
    // which record they are talking about.
    let record = diff
        .and_then(|diff| {
            document
                .records
                .iter()
                .find(|record| record.title.eq_ignore_ascii_case(&diff.title))
        })
        .or_else(|| document.records.first());
    let Some(record) = record else {
        return String::new();
    };
    if record.source_evidence.is_empty() {
        return String::new();
    }

    /// Excerpt cards stay bounded however large a future document gets.
    const MAX_EXCERPTS: usize = 12;
    let shown = record.source_evidence.iter().take(MAX_EXCERPTS);
    let hidden = record.source_evidence.len().saturating_sub(MAX_EXCERPTS);

    // When every excerpt cites the same origin, say it once instead of
    // stamping every card with the same string.
    let uniform_source = {
        let mut origins = record
            .source_evidence
            .iter()
            .map(|evidence| diff::inert_url(evidence.source_url.as_str()));
        let first = origins.next().flatten();
        first.filter(|first| {
            record.source_evidence.iter().all(|evidence| {
                diff::inert_url(evidence.source_url.as_str()).as_ref() == Some(first)
            })
        })
    };

    let cards = shown
        .map(|evidence| {
            let source = if uniform_source.is_some() {
                String::new()
            } else {
                diff::inert_url(evidence.source_url.as_str()).map_or_else(String::new, |origin| {
                    format!(r#"<span class="ex-src mono">{}</span>"#, escape(&origin))
                })
            };
            format!(
                r#"      <li class="ex">
        <div class="ex-head"><code>{field}</code>{source}</div>
        <blockquote class="ex-quote">{excerpt}</blockquote>
      </li>
"#,
                field = escape(&evidence.field),
                excerpt = escape(&diff::sanitize_excerpt(&evidence.source_excerpt)),
            )
        })
        .collect::<String>();
    let more = if hidden > 0 {
        format!(
            r#"    <p class="ex-more">{} not shown &mdash; the accepted document carries all of them.</p>
"#,
            count_noun(hidden, "further excerpt")
        )
    } else {
        String::new()
    };
    let source_line = uniform_source.map_or_else(String::new, |origin| {
        format!(
            r#" Every excerpt below was read at <span class="mono">{}</span>."#,
            escape(&origin)
        )
    });
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">Where each claim was stated</h2>
    <p class="panel-lede">The accepted record carries one excerpt per extracted field &mdash; the exact words on the public page that state each value, stored with the run and hashed into the document identity.{source_line}</p>
    <ul class="excerpts">
{cards}    </ul>
{more}  </section>
"#
    )
}

/// Where the source came from in the first place.
fn discovery_section(discovery: &DiscoveryReport) -> String {
    let rows = discovery
        .sources
        .iter()
        .map(|source| {
            format!(
                r#"      <li class="disc">
        <span class="disc-score mono">{score}</span>
        <div class="disc-body">
          <span class="disc-title">{title}</span>
          <span class="disc-origin mono">{origin}</span>
        </div>
      </li>
"#,
                score = source
                    .relevance
                    .map_or_else(|| "—".to_owned(), |value| value.to_string()),
                title = escape(&source.title),
                origin = escape(&source.origin()),
            )
        })
        .collect::<String>();
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">How the source was found</h2>
    <p class="panel-lede">Bright Data ranked these by AI-evaluated intent before any collector existed. {rejected} rejected as unusable or duplicate rather than passed through.</p>
    <ol class="discovery">
{rows}    </ol>
  </section>
"#,
        rejected = count_noun(discovery.rejected, "candidate"),
    )
}

fn header(receipt: &RunReceipt, verification: Option<&VerificationReport>, live: bool) -> String {
    let mode_class = if live { "mode-live" } else { "mode-fixture" };
    let mode_text = if live {
        "LIVE · real Bright Data Scraper Studio"
    } else {
        "FIXTURE · replayed offline, no Bright Data call"
    };
    let verify_chip = verification.map_or_else(String::new, |report| {
        let (passed, failed, skipped) = report.counts();
        let class = if failed == 0 { "chip-ok" } else { "chip-fail" };
        let label = if failed == 0 {
            format!("{} verified", count_noun(passed, "check"))
        } else {
            format!("{} FAILED", count_noun(failed, "check"))
        };
        format!(
            r#"<span class="chip {class}" title="{skipped} not applicable">{}</span>"#,
            escape(&label)
        )
    });
    format!(
        r#"<main class="page">
  <header class="masthead">
    <div class="brand">
      <span class="brand-mark">SourceMender</span>
      <span class="brand-sub">self-healing public-web evidence</span>
    </div>
    <div class="chips">
      <span class="chip {mode_class}">{mode}</span>
      {verify_chip}
    </div>
  </header>
  <h1 class="title">Run evidence</h1>
  <p class="lede">
    Every identity below was re-derived from the bytes this run left on disk.
    Nothing here is asserted &mdash; it is recomputed, and it is checkable.
  </p>
  <div class="facts">
    <div class="fact"><span class="fact-k">run</span><span class="fact-v mono">{run_id}</span></div>
    <div class="fact"><span class="fact-k">collector</span><span class="fact-v mono">{collector}</span></div>
    <div class="fact"><span class="fact-k">source</span><span class="fact-v">{source}</span></div>
    <div class="fact"><span class="fact-k">contract</span><span class="fact-v mono">{contract}</span></div>
  </div>
"#,
        mode = escape(mode_text),
        run_id = escape(receipt.run_id.as_str()),
        collector = escape(
            receipt
                .collector_id
                .as_ref()
                .map_or("—", |collector| collector.as_str())
        ),
        source = break_after_slashes(&escape(&receipt.source_origin)),
        contract = escape(&receipt.contract_id),
    )
}

fn verdict_banner(
    receipt: &RunReceipt,
    verification: Option<&VerificationReport>,
    live: bool,
    healed: bool,
    final_passed: bool,
) -> String {
    let proves = receipt.proves_live_self_heal();
    let (class, headline, sub) = if proves {
        (
            "verdict-ok",
            "A real Bright Data self-heal, verified end to end",
            "Live Scraper Studio call, a repair that was explicitly approved, and a repaired result that satisfies the same contract."
                .to_owned(),
        )
    } else if healed && final_passed {
        (
            "verdict-warn",
            "Self-heal completed &mdash; not a live sponsor call",
            format!(
                "The failure, repair, approval, and recovery all happened, but this run was {}. Fixture runs are for tests and rehearsal; they are never presented as live evidence.",
                if live { "incomplete" } else { "replayed from fixtures" }
            ),
        )
    } else if final_passed {
        (
            "verdict-ok",
            "Collection accepted with no repair needed",
            "The collector satisfied its contract on the first attempt.".to_owned(),
        )
    } else {
        (
            "verdict-fail",
            "Collection rejected &mdash; nothing shipped downstream",
            "The deterministic gate refused this result. No downstream stage received it."
                .to_owned(),
        )
    };
    let verify_line = verification.map_or_else(String::new, |report| {
        let (passed, failed, skipped) = report.counts();
        let text = if failed == 0 {
            format!(
                "{} of {} verified{}",
                passed,
                count_noun(passed, "check"),
                if skipped > 0 {
                    format!(", {skipped} not applicable")
                } else {
                    String::new()
                }
            )
        } else {
            format!(
                "{} of {} FAILED",
                failed,
                count_noun(passed + failed, "check")
            )
        };
        format!(r#"<p class="verdict-verify">{}</p>"#, escape(&text))
    });
    format!(
        r#"  <section class="verdict {class}">
    <h2>{headline}</h2>
    <p>{sub}</p>
    {verify_line}
  </section>
"#,
        sub = escape(&sub),
    )
}

fn acts_section(receipt: &RunReceipt, heal_request: Option<&HealRequest>) -> String {
    let mut acts = String::new();

    // Act I — what came back first.
    if let Some(initial) = &receipt.initial_validation {
        let failed = !initial.status.passed();
        let codes = initial
            .issue_codes
            .iter()
            .map(|code| format!(r#"<span class="code">{}</span>"#, escape(code.as_str())))
            .collect::<Vec<_>>()
            .join("");
        let fields = if initial.failing_fields.is_empty() {
            String::new()
        } else {
            format!(
                r#"<p class="act-fields">missing: {}</p>"#,
                initial
                    .failing_fields
                    .iter()
                    .map(|field| format!(r#"<code>{}</code>"#, escape(field)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        acts.push_str(&format!(
            r#"    <li class="act {state}">
      <div class="act-rail"><span class="act-dot"></span></div>
      <div class="act-body">
        <h3>Collected{suffix}</h3>
        <p>{count} returned. {verdict}</p>
        {fields}
        <div class="codes">{codes}</div>
      </div>
    </li>
"#,
            state = if failed { "act-fail" } else { "act-ok" },
            suffix = if failed { " &mdash; and rejected" } else { "" },
            count = count_noun(initial.record_count, "record"),
            verdict = if failed {
                "The deterministic gate named the exact fields that were missing."
            } else {
                "The result satisfied its contract."
            },
        ));
    }

    // Act II — the repair, and the boundary it stopped at.
    if receipt.heal_rounds > 0 {
        // The exact request, when the run kept it. Showing the words is the
        // point: the ask is bounded to the fields the validator named.
        let prompt = heal_request.map_or_else(String::new, |request| {
            format!(
                r#"
        <figure class="heal">
          <figcaption class="heal-cap">the exact request, as sent to Scraper Studio</figcaption>
          <blockquote class="heal-prompt">{}</blockquote>
        </figure>"#,
                escape(request.prompt.as_str()),
            )
        });
        acts.push_str(&format!(
            r#"    <li class="act act-heal">
      <div class="act-rail"><span class="act-dot"></span></div>
      <div class="act-body">
        <h3>Repair requested from Bright Data</h3>
        <p>A bounded heal prompt was derived from the rejection &mdash; it can only ask for fields the validator actually named. {rounds} used of a {budget}-round budget.</p>{prompt}
      </div>
    </li>
"#,
            rounds = count_noun(receipt.heal_rounds as usize, "round"),
            budget = receipt.max_heal_rounds,
        ));
    }
    if let Some(approval) = &receipt.approval {
        let approved = matches!(approval.decision, crate::ApprovalDecision::Approve);
        acts.push_str(&format!(
            r#"    <li class="act {state} act-gate">
      <div class="act-rail"><span class="act-dot"></span></div>
      <div class="act-body">
        <h3>{title} <span class="gate-badge">explicit approval boundary</span></h3>
        <p>Nothing is applied past this line without a decision. Bound to proposal <code>{fingerprint}</code> at {when}.{unattended}</p>
      </div>
    </li>
"#,
            state = if approved { "act-ok" } else { "act-fail" },
            title = if approved {
                "Repair approved"
            } else {
                "Repair rejected &mdash; collector left unchanged"
            },
            fingerprint = escape(&approval.proposal_fingerprint.short(16)),
            when = escape(&approval.decided_at.to_string()),
            unattended = if approval.auto_approved {
                " <strong>Auto-approved without human review</strong> (unattended rehearsal)."
            } else {
                " <strong>A human reviewed this.</strong>"
            },
        ));
    }

    // Act III — what came back after.
    if let Some(final_validation) = &receipt.final_validation {
        let passed = final_validation.status.passed();
        acts.push_str(&format!(
            r#"    <li class="act {state}">
      <div class="act-rail"><span class="act-dot"></span></div>
      <div class="act-body">
        <h3>Repaired collector re-run</h3>
        <p>{count} {verdict} contract <code>{contract}</code> &mdash; the same contract the failure was judged against.</p>
      </div>
    </li>
"#,
            state = if passed { "act-ok" } else { "act-fail" },
            count = count_noun(final_validation.record_count, "record"),
            verdict = if passed { "satisfied" } else { "still failed" },
            contract = escape(&final_validation.contract_id),
        ));
    }

    if let Some(analysis) = &receipt.analysis {
        acts.push_str(&format!(
            r#"    <li class="act act-ok">
      <div class="act-rail"><span class="act-dot"></span></div>
      <div class="act-body">
        <h3>Analyzed locally on the DGX Spark</h3>
        <p>Model <code>{model}</code>. No cloud service was called.</p>
      </div>
    </li>
"#,
            model = escape(&analysis.model),
        ));
    }

    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">What happened</h2>
    <ol class="acts">
{acts}    </ol>
  </section>
"#
    )
}

fn chain_section(receipt: &RunReceipt) -> String {
    let mut links: Vec<ChainLink> = Vec::new();
    if let Some(initial) = &receipt.initial_validation {
        links.push(ChainLink {
            label: "collected payload",
            hint: "sha-256 of exactly the bytes the collector returned",
            fingerprint: Some(initial.payload_fingerprint.short(24)),
            bound_to_previous: false,
        });
    }
    if let Some(request) = receipt.heal_request_fingerprint {
        links.push(ChainLink {
            label: "heal request",
            hint: "derived from the rejection, so the same failure always yields the same request",
            fingerprint: Some(request.short(24)),
            bound_to_previous: false,
        });
    }
    if let Some(proposal) = receipt.heal_proposal_fingerprint {
        links.push(ChainLink {
            label: "heal proposal",
            hint: "binds the request and Bright Data's response together",
            fingerprint: Some(proposal.short(24)),
            bound_to_previous: true,
        });
    }
    if let Some(approval) = &receipt.approval {
        links.push(ChainLink {
            label: "approval",
            hint: "names the exact proposal that was reviewed &mdash; a stale decision is refused",
            fingerprint: Some(approval.proposal_fingerprint.short(24)),
            bound_to_previous: true,
        });
    }
    if let Some(final_validation) = &receipt.final_validation {
        links.push(ChainLink {
            label: "repaired payload",
            hint: "sha-256 of the bytes the repaired collector returned",
            fingerprint: Some(final_validation.payload_fingerprint.short(24)),
            bound_to_previous: false,
        });
    }
    if links.is_empty() {
        return String::new();
    }
    let rows = links
        .iter()
        .map(|link| {
            format!(
                r#"      <li class="link{bound}">
        <div class="link-head">
          <span class="link-label">{label}</span>
          {badge}
        </div>
        <code class="link-fp">{fp}</code>
        <p class="link-hint">{hint}</p>
      </li>
"#,
                bound = if link.bound_to_previous {
                    " link-bound"
                } else {
                    ""
                },
                label = escape(link.label),
                badge = if link.bound_to_previous {
                    r#"<span class="link-badge">bound to the step above</span>"#
                } else {
                    ""
                },
                fp = escape(link.fingerprint.as_deref().unwrap_or("—")),
                hint = link.hint,
            )
        })
        .collect::<String>();
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">The chain</h2>
    <p class="panel-lede">Each identity is recomputed from its own contents. Change any byte and the link that depends on it stops matching.</p>
    <ol class="chain">
{rows}    </ol>
  </section>
"#
    )
}

fn verification_section(report: &VerificationReport) -> String {
    let rows = report
        .checks
        .iter()
        .map(|check| {
            let (class, mark) = match check.status {
                CheckStatus::Passed => ("v-ok", "✓"),
                CheckStatus::Failed => ("v-fail", "✗"),
                CheckStatus::Skipped => ("v-skip", "–"),
            };
            let mismatch = match (&check.expected, &check.actual) {
                (Some(expected), Some(actual)) => format!(
                    r#"<div class="v-diff"><span>expected <code>{}</code></span><span>got <code>{}</code></span></div>"#,
                    escape(expected),
                    escape(actual)
                ),
                _ => String::new(),
            };
            format!(
                r#"      <li class="v-row {class}">
        <span class="v-mark" aria-hidden="true">{mark}</span>
        <div class="v-body">
          <span class="v-title">{title}</span>
          <span class="v-id mono">{id}</span>
          <p class="v-detail">{detail}</p>
          {mismatch}
        </div>
      </li>
"#,
                title = escape(&check.title),
                id = escape(check.id.as_str()),
                detail = escape(&check.detail),
            )
        })
        .collect::<String>();
    let (passed, failed, skipped) = report.counts();
    let tally = format!(
        "{} passed · {} failed · {} not applicable",
        passed, failed, skipped
    );
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">Independent verification</h2>
    <p class="panel-lede">Produced by <code>sourcemender signal verify</code>, which re-reads the stored evidence and re-derives every identity. The determinism checks re-run the validator on the stored bytes and require the identical verdict. <span class="v-tally mono">{tally}</span></p>
    <ul class="verify">
{rows}    </ul>
  </section>
"#,
        tally = escape(&tally),
    )
}

fn timings_section(receipt: &RunReceipt) -> String {
    let durations = &receipt.durations;
    let recovery = durations.total_recovery_ms();
    let rows = [
        ("collect", durations.collect_ms),
        ("validate", durations.validate_ms),
        ("heal", durations.heal_ms),
        ("approve", durations.approve_ms),
        ("re-collect", durations.recollect_ms),
        ("DGX analysis", durations.analysis_ms),
        ("narration", durations.narration_ms),
        ("render", durations.render_ms),
    ]
    .iter()
    .filter(|(_, value)| value.is_some())
    .map(|(label, value)| {
        format!(
            r#"      <div class="t-row"><span>{label}</span><span class="mono">{}</span></div>
"#,
            seconds(*value)
        )
    })
    .collect::<String>();
    if rows.is_empty() {
        return String::new();
    }
    let recovery_row = recovery.map_or_else(String::new, |value| {
        format!(
            r#"    <div class="t-hero"><span class="t-hero-k">total recovery</span><span class="t-hero-v mono">{}</span><span class="t-hero-hint">from the first rejection to a passing re-validation</span></div>
"#,
            seconds(Some(value))
        )
    });
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">Measured</h2>
{recovery_row}    <div class="timings">
{rows}    </div>
  </section>
"#
    )
}

fn analysis_section(analysis: &ResearchAnalysis) -> String {
    let ranked = analysis
        .ranked
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            format!(
                r#"      <li class="rank{top}">
        <span class="rank-n">{n}</span>
        <div class="rank-body">
          <div class="rank-head"><span class="rank-title">{title}</span><span class="rank-score mono">{score}</span></div>
          <p class="rank-why">{why}</p>
        </div>
        <div class="rank-bar"><span style="width:{score}%"></span></div>
      </li>
"#,
                top = if index == 0 { " rank-top" } else { "" },
                n = index + 1,
                title = escape(&entry.title),
                score = entry.score,
                why = escape(&entry.why),
            )
        })
        .collect::<String>();
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">Ranked on the DGX Spark</h2>
    <p class="panel-lede">Scored locally by <code>{model}</code>. The model may rank; it may not invent &mdash; every title here matched a record that survived validation, or it would have been rejected as a hallucination.</p>
    <ol class="ranks">
{ranked}    </ol>
    <blockquote class="briefing">{briefing}</blockquote>
  </section>
"#,
        model = escape(&analysis.model),
        briefing = escape(&analysis.briefing),
    )
}

/// What this one run can honestly claim — and what it cannot.
///
/// Every line is derived from the receipt in front of it, never from
/// enthusiasm. The section renders on every page because an evidence page
/// without limits is an advertisement.
fn limits_section(
    inputs: &ReportInputs<'_>,
    live: bool,
    healed: bool,
    final_passed: bool,
) -> String {
    let receipt = inputs.receipt;
    let mut proves: Vec<String> = Vec::new();
    let mut does_not: Vec<String> = Vec::new();

    if receipt.proves_live_self_heal() {
        proves.push(format!(
            "One real Scraper Studio repair: collector <code>{}</code> failed contract <code>{}</code>, was repaired by Bright Data, and passed the same contract on re-run.",
            escape(
                receipt
                    .collector_id
                    .as_ref()
                    .map_or("—", |collector| collector.as_str())
            ),
            escape(&receipt.contract_id),
        ));
    } else if healed && final_passed {
        proves.push(if live {
            "A completed repair sequence, though not one this page can call a live self-heal."
                .to_owned()
        } else {
            "The complete failure &rarr; repair &rarr; approval &rarr; re-run sequence, replayed offline from fixtures.".to_owned()
        });
    } else if final_passed {
        proves.push(format!(
            "A {} collection that satisfied contract <code>{}</code> on the first attempt.",
            if live { "live" } else { "fixture" },
            escape(&receipt.contract_id),
        ));
    } else {
        proves.push(
            "The gate refused an incomplete result and shipped nothing downstream.".to_owned(),
        );
    }

    if let Some(approval) = &receipt.approval {
        if matches!(approval.decision, crate::ApprovalDecision::Approve) {
            proves.push(if approval.auto_approved {
                "The repair passed the approval boundary by <strong>auto-approval</strong> &mdash; an unattended rehearsal, recorded as such, not a human review.".to_owned()
            } else {
                "A person reviewed the proposed repair and approved it before anything was applied.".to_owned()
            });
        } else {
            proves.push(
                "The approval boundary held: the proposed repair was rejected and the collector was left unchanged.".to_owned(),
            );
        }
    }

    if let Some(verification) = inputs.verification {
        let (passed, failed, _) = verification.counts();
        if failed == 0 && passed > 0 {
            proves.push(format!(
                "Every identity above re-derives from the stored bytes: {} of {}.",
                passed,
                count_noun(passed, "verification check"),
            ));
        }
    }
    if let Some(diff) = inputs.diff {
        if diff.nothing_lost() {
            proves.push("No field that already worked was lost in the repair.".to_owned());
        }
    }

    if !live {
        does_not.push(
            "Any live Bright Data behaviour &mdash; this run replayed fixtures and made no Scraper Studio call.".to_owned(),
        );
    }
    if healed {
        does_not.push(
            "That every repair will succeed. This page is one controlled repair of one collector against one page.".to_owned(),
        );
    } else {
        does_not
            .push("Anything about the repair path &mdash; this run never needed it.".to_owned());
    }
    does_not.push(
        "Production-scale reliability. The evidence covers a single run, not a fleet or a time span.".to_owned(),
    );
    // When a discovery report is present but does not contain this run's
    // source, say so: the target was chosen by the operator, not found.
    if let Some(discovery) = inputs.discovery {
        let origin = receipt.source_origin.trim_end_matches('/');
        let discovered = discovery.sources.iter().any(|source| {
            source
                .origin()
                .trim_end_matches('/')
                .eq_ignore_ascii_case(origin)
        });
        if !discovered {
            does_not.push(
                "That discovery found this source. It is not among the discovery results, so the target was chosen by the operator.".to_owned(),
            );
        }
    }
    does_not
        .push("Anything about pages, contracts, or collectors this run never touched.".to_owned());

    let render = |items: &[String], class: &str, mark: &str| {
        items
            .iter()
            .map(|item| {
                format!(
                    r#"        <li class="{class}"><span class="lim-mark" aria-hidden="true">{mark}</span><span>{item}</span></li>
"#
                )
            })
            .collect::<String>()
    };
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">Claim limits</h2>
    <p class="panel-lede">An evidence page is only as strong as the boundary it draws around itself. This one is drawn from the run&#39;s own facts.</p>
    <div class="lim-grid">
      <div class="lim-col">
        <h3 class="lim-h lim-h-yes">This page proves</h3>
        <ul class="lim-list">
{yes}        </ul>
      </div>
      <div class="lim-col">
        <h3 class="lim-h lim-h-no">It does not prove</h3>
        <ul class="lim-list">
{no}        </ul>
      </div>
    </div>
  </section>
"#,
        yes = render(&proves, "lim-yes", "✓"),
        no = render(&does_not, "lim-no", "–"),
    )
}

fn footer(receipt: &RunReceipt) -> String {
    format!(
        r#"  <footer class="foot">
    <div class="foot-row"><span>Bright Data CLI</span><span class="mono">{cli}</span></div>
    <div class="foot-row"><span>resolved via</span><span class="mono">{source}</span></div>
    <div class="foot-row"><span>source URL</span><span class="mono">{url_fp}</span></div>
    <div class="foot-row"><span>started</span><span class="mono">{started}</span></div>
    <div class="foot-row"><span>completed</span><span class="mono">{completed}</span></div>
    <p class="foot-note">
      This page contains identities only &mdash; no credentials, no private paths, and no full source URL with its
      query string. Encoding refuses to emit a receipt that would leak any of them.
    </p>
  </footer>
"#,
        cli = escape(receipt.brightdata_cli_version.as_deref().unwrap_or("—")),
        source = escape(receipt.brightdata_binary_source.as_str()),
        url_fp = escape(&receipt.source_url_fingerprint.short(24)),
        started = escape(&receipt.started_at.to_string()),
        completed = escape(&receipt.completed_at.to_string()),
    )
}

const STYLE: &str = r#"<style>
:root{
  --bg:#080d14; --panel:#0d1520; --panel-2:#111c2a; --line:#1e2e42;
  --ink:#e8eef6; --muted:#8fa4bd; --dim:#5f7d9c;
  --ok:#6fd394; --fail:#e66767; --warn:#e6b85c; --info:#7cc4f5; --gold:#f0cc7a;
  --mono:ui-monospace,SFMono-Regular,"JetBrains Mono",Menlo,Consolas,monospace;
  --sans:-apple-system,BlinkMacSystemFont,"Inter","Segoe UI",Roboto,sans-serif;
  color-scheme:dark;
}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--ink);font-family:var(--sans);
  -webkit-font-smoothing:antialiased;line-height:1.55}
.page{max-width:1100px;margin:0 auto;padding:56px 28px 96px;counter-reset:panel}
.mono,code{font-family:var(--mono);font-size:.92em;font-variant-numeric:tabular-nums}
code{background:rgba(124,196,245,.09);border:1px solid rgba(124,196,245,.18);
  border-radius:5px;padding:1px 6px;color:#cfe6fa}
.sr-only{position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;
  clip:rect(0,0,0,0);white-space:nowrap;border:0}

.masthead{display:flex;justify-content:space-between;align-items:flex-start;
  gap:20px;flex-wrap:wrap;padding-bottom:22px;border-bottom:1px solid var(--line)}
.brand-mark{font-weight:760;font-size:19px;letter-spacing:-.2px}
.brand-sub{display:block;color:var(--muted);font-size:13px;letter-spacing:.3px}
.chips{display:flex;gap:8px;flex-wrap:wrap}
.chip{font-family:var(--mono);font-size:11.5px;letter-spacing:.6px;
  padding:5px 11px;border-radius:999px;border:1px solid;white-space:nowrap}
.mode-live{color:var(--ok);border-color:rgba(111,211,148,.45);background:rgba(111,211,148,.09)}
.mode-fixture{color:var(--warn);border-color:rgba(230,184,92,.45);background:rgba(230,184,92,.09)}
.chip-ok{color:var(--info);border-color:rgba(124,196,245,.4);background:rgba(124,196,245,.08)}
.chip-fail{color:var(--fail);border-color:rgba(230,103,103,.5);background:rgba(230,103,103,.1)}

.title{font-size:44px;line-height:1.1;letter-spacing:-1.1px;margin:38px 0 12px;font-weight:780}
.lede{color:var(--muted);font-size:17px;max-width:62ch;margin:0 0 30px}
.facts{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));
  gap:1px;background:var(--line);border:1px solid var(--line);border-radius:12px;overflow:hidden}
.fact{background:var(--panel);padding:14px 16px;display:flex;flex-direction:column;gap:3px}
.fact-k{color:var(--muted);font-size:11px;letter-spacing:1.1px;text-transform:uppercase}
.fact-v{font-size:14px;overflow-wrap:anywhere}

.verdict{margin:30px 0 0;padding:24px 26px;border-radius:14px;border:1px solid}
.verdict h2{margin:0 0 8px;font-size:24px;letter-spacing:-.4px}
.verdict p{margin:0;color:var(--muted);max-width:70ch}
.verdict-verify{margin-top:12px !important;font-family:var(--mono);font-size:13px}
.verdict-ok{border-color:rgba(111,211,148,.36);background:linear-gradient(180deg,rgba(111,211,148,.11),rgba(111,211,148,.03))}
.verdict-ok h2{color:var(--ok)}
.verdict-warn{border-color:rgba(230,184,92,.36);background:linear-gradient(180deg,rgba(230,184,92,.1),rgba(230,184,92,.03))}
.verdict-warn h2{color:var(--warn)}
.verdict-fail{border-color:rgba(230,103,103,.4);background:linear-gradient(180deg,rgba(230,103,103,.1),rgba(230,103,103,.03))}
.verdict-fail h2{color:var(--fail)}

/* the run, stage by stage */
.journey{list-style:none;margin:14px 0 30px;padding:12px 14px;display:flex;flex-wrap:wrap;
  gap:10px 26px;border:1px solid var(--line);border-radius:12px;background:var(--panel);
  counter-reset:stage}
.j-stage{display:flex;flex-direction:column;gap:2px;position:relative;min-width:96px;
  counter-increment:stage}
.j-stage:not(:last-child)::after{content:"→";position:absolute;right:-20px;top:50%;
  transform:translateY(-50%);color:var(--dim);font-size:14px}
.j-label{font-size:10.5px;letter-spacing:1.4px;text-transform:uppercase;color:var(--muted);
  font-weight:700}
.j-label::before{content:counter(stage) " · ";color:var(--dim);font-family:var(--mono);
  letter-spacing:0}
.j-note{font-size:13px;font-weight:600}
.j-ok .j-note{color:var(--ok)} .j-fail .j-note{color:var(--fail)}
.j-heal .j-note{color:var(--gold)} .j-warn .j-note{color:var(--warn)}

.panel{margin:34px 0;padding:26px;background:var(--panel);
  border:1px solid var(--line);border-radius:14px}
.panel-title{margin:0 0 6px;font-size:13px;letter-spacing:1.6px;
  text-transform:uppercase;color:var(--muted);font-weight:700}
.panel-title::before{counter-increment:panel;content:counter(panel,decimal-leading-zero);
  color:var(--dim);font-family:var(--mono);margin-right:10px;letter-spacing:0}
.panel-lede{margin:0 0 22px;color:var(--muted);font-size:14.5px;max-width:74ch}

.acts{list-style:none;margin:0;padding:0}
.act{display:grid;grid-template-columns:32px 1fr;gap:14px;padding-bottom:26px}
.act:last-child{padding-bottom:0}
.act-rail{position:relative;display:flex;justify-content:center}
.act-rail::before{content:"";position:absolute;top:18px;bottom:-26px;width:2px;background:var(--line)}
.act:last-child .act-rail::before{display:none}
.act-dot{width:13px;height:13px;border-radius:50%;margin-top:6px;z-index:1;
  border:2px solid var(--bg);box-shadow:0 0 0 2px currentColor}
.act-ok{color:var(--ok)} .act-fail{color:var(--fail)} .act-heal{color:var(--gold)}
.act-dot{background:currentColor}
.act-body h3{margin:0 0 5px;font-size:17.5px;color:var(--ink);letter-spacing:-.2px}
.act-body p{margin:0;color:var(--muted);font-size:14.5px;max-width:72ch}
.act-body strong{color:var(--ink)}
.act-fields{margin-top:8px !important}
.codes{display:flex;gap:7px;flex-wrap:wrap;margin-top:11px}
.code{font-family:var(--mono);font-size:11.5px;padding:4px 9px;border-radius:6px;
  color:var(--fail);border:1px solid rgba(230,103,103,.35);background:rgba(230,103,103,.08)}
.act-gate .act-dot{border-radius:3px;transform:rotate(45deg)}
.gate-badge{display:inline-block;font-family:var(--mono);font-size:10px;letter-spacing:.8px;
  text-transform:uppercase;color:var(--info);border:1px solid rgba(124,196,245,.35);
  border-radius:999px;padding:2px 9px;vertical-align:2px;margin-left:6px;font-weight:500}
.heal{margin:14px 0 0}
.heal-cap{font-size:10.5px;letter-spacing:1.2px;text-transform:uppercase;color:var(--muted);
  font-weight:700;margin-bottom:6px}
.heal-prompt{margin:0;padding:13px 16px;border-left:3px solid var(--gold);
  background:rgba(240,204,122,.05);border-radius:0 9px 9px 0;color:var(--ink);
  font-size:13.5px;line-height:1.6;max-width:72ch}

.chain{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:12px}
.link{padding:15px 17px;border:1px solid var(--line);border-radius:11px;background:var(--panel-2)}
.link-bound{border-color:rgba(124,196,245,.34);position:relative}
.link-bound::before{content:"";position:absolute;left:26px;top:-13px;height:12px;width:2px;
  background:linear-gradient(180deg,transparent,var(--info))}
.link-head{display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap}
.link-label{font-size:12px;letter-spacing:1.2px;text-transform:uppercase;color:var(--muted);font-weight:700}
.link-badge{font-family:var(--mono);font-size:10.5px;color:var(--info);
  border:1px solid rgba(124,196,245,.3);border-radius:999px;padding:3px 9px}
.link-fp{display:block;margin:9px 0 7px;font-size:14px;color:#cfe6fa;overflow-wrap:anywhere;
  background:none;border:none;padding:0}
.link-hint{margin:0;color:var(--muted);font-size:13.5px}

.verify{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:2px}
.v-tally{display:block;margin-top:8px;font-size:12px;color:var(--dim)}
.v-row{display:grid;grid-template-columns:26px 1fr;gap:11px;padding:11px 12px;border-radius:9px}
.v-row:nth-child(odd){background:rgba(255,255,255,.016)}
.v-mark{font-size:15px;font-weight:700;line-height:1.4}
.v-ok .v-mark{color:var(--ok)} .v-fail .v-mark{color:var(--fail)} .v-skip .v-mark{color:var(--muted)}
.v-fail{background:rgba(230,103,103,.08) !important;border:1px solid rgba(230,103,103,.3)}
.v-title{font-size:14.5px}
.v-id{display:block;font-size:11px;color:var(--muted);margin-top:1px}
.v-detail{margin:5px 0 0;color:var(--muted);font-size:13px;overflow-wrap:anywhere}
.v-skip .v-title,.v-skip .v-detail{color:var(--muted);opacity:.72}
.v-diff{display:flex;gap:16px;flex-wrap:wrap;margin-top:7px;font-size:12.5px;color:var(--muted)}

.t-hero{display:flex;align-items:baseline;gap:14px;flex-wrap:wrap;padding:18px 20px;margin-bottom:16px;
  border:1px solid rgba(124,196,245,.28);border-radius:11px;background:rgba(124,196,245,.06)}
.t-hero-k{font-size:11.5px;letter-spacing:1.3px;text-transform:uppercase;color:var(--muted)}
.t-hero-v{font-size:30px;font-weight:720;color:var(--info);letter-spacing:-.8px}
.t-hero-hint{color:var(--muted);font-size:13px}
.timings{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:1px;
  background:var(--line);border:1px solid var(--line);border-radius:10px;overflow:hidden}
.t-row{background:var(--panel-2);padding:12px 15px;display:flex;justify-content:space-between;
  gap:10px;font-size:13.5px}
.t-row span:first-child{color:var(--muted)}

.ranks{list-style:none;margin:0 0 20px;padding:0;display:flex;flex-direction:column;gap:14px}
.rank{display:grid;grid-template-columns:34px 1fr;gap:12px;padding:14px 16px;
  border:1px solid var(--line);border-radius:11px;background:var(--panel-2);position:relative}
.rank-top{border-color:rgba(240,204,122,.4);background:rgba(240,204,122,.06)}
.rank-n{font-family:var(--mono);font-size:17px;color:var(--muted);font-weight:700}
.rank-top .rank-n{color:var(--gold)}
.rank-head{display:flex;justify-content:space-between;gap:12px;align-items:baseline;flex-wrap:wrap}
.rank-title{font-size:16px;font-weight:650}
.rank-score{font-size:19px;color:var(--info);font-weight:720}
.rank-top .rank-score{color:var(--gold)}
.rank-why{margin:5px 0 0;color:var(--muted);font-size:13.5px;max-width:74ch}
.rank-bar{grid-column:1/-1;height:3px;border-radius:2px;background:var(--line);overflow:hidden;margin-top:10px}
.rank-bar span{display:block;height:100%;background:var(--info);border-radius:2px}
.rank-top .rank-bar span{background:var(--gold)}
.briefing{margin:0;padding:16px 20px;border-left:3px solid var(--info);
  background:rgba(124,196,245,.05);color:var(--ink);font-size:15px;border-radius:0 9px 9px 0}

/* at a glance */
.glance{display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:1px;
  background:var(--line);border:1px solid var(--line);border-radius:14px;overflow:hidden;margin:30px 0}
.g-tile{background:var(--panel);padding:20px 18px;display:flex;flex-direction:column;gap:5px}
.g-v{font-size:34px;font-weight:760;letter-spacing:-1px;line-height:1;
  font-variant-numeric:tabular-nums}
.g-gold{color:var(--gold)} .g-ok{color:var(--ok)} .g-fail{color:var(--fail)}
.g-k{font-size:11.5px;letter-spacing:1.2px;text-transform:uppercase;color:var(--muted)}

/* the repair itself */
.d-comp{display:flex;align-items:center;gap:14px;flex-wrap:wrap;margin:0 0 16px;
  padding:13px 16px;border:1px solid rgba(240,204,122,.3);border-radius:11px;
  background:rgba(240,204,122,.05)}
.d-comp-k{font-size:11px;letter-spacing:1.2px;text-transform:uppercase;color:var(--muted);
  font-weight:700}
.d-comp-v{display:flex;align-items:baseline;gap:9px;font-size:15px;font-weight:650}
.d-comp-before{color:var(--fail)}
.d-comp-after{color:var(--ok)}
.d-comp-arrow{color:var(--dim)}
.d-meter{position:relative;flex:1 1 140px;min-width:120px;height:6px;border-radius:3px;
  background:var(--line);overflow:hidden}
.d-meter-after{position:absolute;inset:0 auto 0 0;background:var(--ok);border-radius:3px}
.d-meter-before{position:absolute;inset:0 auto 0 0;background:var(--fail);border-radius:3px 0 0 3px}
.d-comp-pct{font-size:12px;color:var(--muted)}
.d-wrap{overflow-x:auto;border:1px solid var(--line);border-radius:11px}
.d-table{width:100%;border-collapse:collapse;font-size:13.5px;min-width:640px}
.d-table thead th{text-align:left;padding:11px 14px;font-size:10.5px;letter-spacing:1.3px;
  text-transform:uppercase;color:var(--muted);background:var(--panel-2);
  border-bottom:1px solid var(--line);font-weight:700}
.d-table th[scope=row]{text-align:left;padding:10px 14px;font-weight:500;white-space:nowrap;
  border-bottom:1px solid rgba(30,46,66,.55)}
.d-table td{padding:10px 14px;border-bottom:1px solid rgba(30,46,66,.55);
  vertical-align:top;word-break:break-word}
.d-req{font-family:var(--mono);font-size:9.5px;letter-spacing:.8px;text-transform:uppercase;
  color:var(--info);border:1px solid rgba(124,196,245,.3);border-radius:999px;padding:1px 6px;margin-left:7px}
.d-null{color:var(--muted);opacity:.75;font-style:italic}
.d-state{font-family:var(--mono);font-size:11px;letter-spacing:.6px;text-transform:uppercase;
  color:var(--muted);white-space:nowrap}
.d-repaired{background:rgba(111,211,148,.07)}
.d-repaired .d-after{color:var(--ok);font-weight:600}
.d-repaired .d-before{color:var(--fail)}
.d-repaired .d-state{color:var(--ok)}
.d-changed{background:rgba(124,196,245,.05)}
.d-changed .d-state{color:var(--info)}
.d-missing .d-state{color:var(--fail)}
.d-lost{background:rgba(230,103,103,.1)}
.d-lost .d-state{color:var(--fail);font-weight:700}
.d-same{opacity:.78}
.d-caption{margin:12px 0 0;color:var(--muted);font-size:13px}
.d-ok{color:var(--ok)} .d-bad{color:var(--fail);font-weight:600}

/* the contract */
.contract{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:7px}
.c-chip{display:flex;gap:12px;align-items:baseline;padding:9px 13px;border-radius:9px;
  background:var(--panel-2);border:1px solid var(--line);flex-wrap:wrap}
.c-chip span{color:var(--muted);font-size:13.5px}
.c-chip-fail{border-color:rgba(230,103,103,.4);background:rgba(230,103,103,.07)}
.c-chip-fail code{color:var(--fail);background:rgba(230,103,103,.1);border-color:rgba(230,103,103,.3)}

/* where each claim was stated */
.excerpts{list-style:none;margin:0;padding:0;display:grid;
  grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:12px}
.ex{padding:13px 15px;border:1px solid var(--line);border-radius:11px;background:var(--panel-2);
  display:flex;flex-direction:column;gap:9px}
.ex-head{display:flex;justify-content:space-between;align-items:baseline;gap:10px;flex-wrap:wrap}
.ex-src{font-size:11px;color:var(--dim);overflow-wrap:anywhere}
.ex-quote{margin:0;color:var(--ink);font-size:14px;line-height:1.5;overflow-wrap:anywhere}
.ex-quote::before{content:"\201C";color:var(--dim)}
.ex-quote::after{content:"\201D";color:var(--dim)}
.ex-more{margin:12px 0 0;color:var(--muted);font-size:13px}

/* discovery */
.discovery{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:8px}
.disc{display:grid;grid-template-columns:48px 1fr;gap:12px;align-items:center;
  padding:11px 14px;border:1px solid var(--line);border-radius:10px;background:var(--panel-2)}
.disc-score{font-size:17px;font-weight:720;color:var(--info);text-align:center}
.disc-title{display:block;font-size:14.5px}
.disc-origin{display:block;font-size:12px;color:var(--muted);margin-top:2px}

/* claim limits */
.lim-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:14px}
.lim-col{border:1px solid var(--line);border-radius:11px;background:var(--panel-2);
  padding:16px 18px}
.lim-h{margin:0 0 12px;font-size:12px;letter-spacing:1.3px;text-transform:uppercase;
  font-weight:700}
.lim-h-yes{color:var(--ok)} .lim-h-no{color:var(--muted)}
.lim-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:10px}
.lim-list li{display:grid;grid-template-columns:20px 1fr;gap:8px;font-size:13.5px;
  color:var(--muted);line-height:1.55}
.lim-list li span:last-child{overflow-wrap:anywhere}
.lim-yes .lim-mark{color:var(--ok);font-weight:700}
.lim-no .lim-mark{color:var(--dim);font-weight:700}
.lim-yes span:last-child{color:var(--ink)}

.foot{margin-top:40px;padding-top:24px;border-top:1px solid var(--line)}
.foot-row{display:flex;justify-content:space-between;gap:14px;padding:6px 0;
  font-size:13px;color:var(--muted);border-bottom:1px solid rgba(30,46,66,.5)}
.foot-row span:last-child{color:var(--ink);overflow-wrap:anywhere;text-align:right}
.foot-note{margin:18px 0 0;color:var(--muted);font-size:12.5px;max-width:74ch}

@media print{
  body{background:#fff;color:#111}
  .page{max-width:none;padding:0}
  .panel,.glance,.verdict,.d-wrap,.journey,.ex,.lim-col{break-inside:avoid;border-color:#ccc;background:#fff}
  .g-v,.title,.verdict h2,.j-note,.ex-quote,.heal-prompt,.lim-yes span:last-child{color:#111}
  .foot-note{color:#555}
}
@media (max-width:640px){
  .page{padding:32px 16px 64px}
  .title{font-size:32px}
  .act{grid-template-columns:24px 1fr}
  .journey{gap:10px 22px}
  .j-stage:not(:last-child)::after{right:-17px}
}
</style>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receipt::{ApprovalRecord, RunDurations, ValidationSummary};
    use crate::run::{RunId, RunJournal, RunState};
    use crate::validate::{validate_payload, ValidationStatus};
    use crate::{BinarySource, CollectorId, ExtractionContract, SourceUrl};
    use serde_json::json;
    use sourcemender_foundation::{Fingerprint, UtcTimestamp};

    fn now() -> UtcTimestamp {
        UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()
    }

    fn broken_payload() -> Vec<u8> {
        serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T11:59:00Z"
        }]))
        .unwrap()
    }

    fn repaired_payload() -> Vec<u8> {
        serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "submission_deadline": "2026-08-23T23:59:59Z",
            "prize_type": "hardware",
            "hardware_prize": "NVIDIA DGX Spark",
            "source_evidence": [{
                "field": "hardware_prize",
                "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                "source_excerpt": "NVIDIA DGX Spark personal AI supercomputer"
            }],
            "extracted_at": "2026-08-17T12:14:00Z"
        }]))
        .unwrap()
    }

    fn healed_receipt() -> RunReceipt {
        let contract = ExtractionContract::hardware_grade();
        let report = validate_payload(&broken_payload(), &contract, now()).report;
        let url = SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap();
        let mut journal = RunJournal::new(
            RunId::parse("run-20260817-120000").unwrap(),
            &contract.contract_id,
            &url,
            false,
            now(),
        );
        journal.state = RunState::Accepted;
        journal.heal_rounds = 1;
        let mut receipt = RunReceipt::from_journal(&journal, RunMode::Live, BinarySource::Npx);
        receipt.brightdata_cli_version = Some("0.3.3".to_owned());
        receipt.collector_id = Some(crate::CollectorId::parse("c_sourcemenderdemo01").unwrap());
        receipt.initial_validation = Some(ValidationSummary::from_report(&report));
        receipt.heal_request_fingerprint = Some(Fingerprint::sha256(b"request"));
        receipt.heal_proposal_fingerprint = Some(Fingerprint::sha256(b"proposal"));
        receipt.approval = Some(ApprovalRecord {
            decision: crate::ApprovalDecision::Approve,
            proposal_fingerprint: Fingerprint::sha256(b"proposal"),
            decided_at: now(),
            auto_approved: false,
        });
        receipt.final_validation = Some(ValidationSummary {
            status: ValidationStatus::Passed,
            contract_id: contract.contract_id.clone(),
            record_count: 3,
            payload_fingerprint: Fingerprint::sha256(b"repaired"),
            issue_codes: Vec::new(),
            failing_fields: Vec::new(),
        });
        receipt.heal_rounds = 1;
        receipt.durations = RunDurations {
            collect_ms: Some(31_000),
            validate_ms: Some(4),
            heal_ms: Some(413_000),
            approve_ms: Some(52_000),
            recollect_ms: Some(29_000),
            ..RunDurations::default()
        };
        receipt
    }

    /// A bounded heal request derived — never hand-written — from the same
    /// rejection the healed receipt carries.
    fn heal_request() -> HealRequest {
        let contract = ExtractionContract::hardware_grade();
        let report = validate_payload(&broken_payload(), &contract, now()).report;
        HealRequest::from_report(
            &report,
            &contract,
            CollectorId::parse("c_sourcemenderdemo01").unwrap(),
            SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap(),
            now(),
        )
        .expect("the derived prompt is well-formed")
        .expect("a failed report yields a heal request")
    }

    fn accepted_document() -> ResearchDocument {
        serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "contract_id": "opportunity-hardware-grade",
            "collected_at": "2026-08-17T12:14:00Z",
            "records": [{
                "title": "Into the Scrape-Verse",
                "organizer": "WeMakeDevs",
                "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                "submission_deadline": "2026-08-23T23:59:59Z",
                "location_type": "remote",
                "location_name": "",
                "prize_type": "hardware",
                "hardware_prize": "NVIDIA DGX Spark",
                "requirements_summary": "",
                "eligibility_summary": "",
                "source_evidence": [
                    {
                        "field": "hardware_prize",
                        "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse?utm=tracker",
                        "source_excerpt": "Web-Slinger Track: NVIDIA DGX Spark personal AI supercomputer"
                    },
                    {
                        "field": "submission_deadline",
                        "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
                        "source_excerpt": "August 17-23, 2026"
                    }
                ],
                "extracted_at": "2026-08-17T12:14:00Z"
            }]
        }))
        .expect("the accepted document fixture is valid")
    }

    fn full_inputs<'a>(
        receipt: &'a RunReceipt,
        heal: &'a HealRequest,
        document: &'a ResearchDocument,
        diff: &'a RecordDiff,
    ) -> ReportInputs<'a> {
        let mut inputs = ReportInputs::new(receipt);
        inputs.heal_request = Some(heal);
        inputs.document = Some(document);
        inputs.diff = Some(diff);
        inputs
    }

    #[test]
    fn a_live_healed_run_renders_its_verdict_and_chain() {
        let html = render_html(&ReportInputs::new(&healed_receipt()));
        assert!(html.contains("LIVE"));
        assert!(html.contains("A real Bright Data self-heal"));
        assert!(html.contains("hardware_prize"));
        assert!(html.contains("bound to the step above"));
        assert!(html.contains("total recovery"));
        // Self-contained: no network reference of any kind.
        assert!(!html.contains("http://"));
        assert!(!html.contains("https://"));
        assert!(!html.contains("<script"));
        assert!(!html.contains("src="));
    }

    #[test]
    fn the_page_is_a_complete_html_document() {
        let receipt = healed_receipt();
        let html = render_html(&ReportInputs::new(&receipt));
        assert!(html.starts_with("<!doctype html>"), "standards mode");
        assert!(html.contains(r#"<html lang="en">"#));
        assert!(html.contains(r#"<meta charset="utf-8">"#));
        assert!(html.contains(r#"<meta name="viewport""#), "phone layout");
        assert!(html.contains("<title>SourceMender evidence — run-20260817-120000</title>"));
        assert!(html.ends_with("</html>\n"));
        // Exactly one h1: the sections below it are h2 landmarks.
        assert_eq!(html.matches("<h1").count(), 1);
    }

    #[test]
    fn the_journey_strip_tells_the_story_in_order() {
        let receipt = healed_receipt();
        let heal = heal_request();
        let document = accepted_document();
        let diff = build_record_diff(
            &broken_payload(),
            &repaired_payload(),
            &ExtractionContract::hardware_grade(),
        )
        .unwrap();
        let html = render_html(&full_inputs(&receipt, &heal, &document, &diff));
        let position = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle}"));
        let collect = position(">collect<");
        let gate = position(">gate<");
        let repair = position(">repair<");
        let approval = position(">approval<");
        let rerun = position(">re-run<");
        assert!(collect < gate && gate < repair && repair < approval && approval < rerun);
        assert!(html.contains("human approved"));
        assert!(html.contains("rejected — 4 fields named"));
    }

    #[test]
    fn the_story_precedes_the_field_table() {
        let receipt = healed_receipt();
        let heal = heal_request();
        let document = accepted_document();
        let diff = build_record_diff(
            &broken_payload(),
            &repaired_payload(),
            &ExtractionContract::hardware_grade(),
        )
        .unwrap();
        let html = render_html(&full_inputs(&receipt, &heal, &document, &diff));
        let acts = html.find("What happened").unwrap();
        let table = html.find("The repair itself").unwrap();
        assert!(
            acts < table,
            "the narrative should come before the field-level detail"
        );
    }

    #[test]
    fn the_exact_bounded_heal_prompt_is_shown_verbatim() {
        let receipt = healed_receipt();
        let heal = heal_request();
        let html = {
            let mut inputs = ReportInputs::new(&receipt);
            inputs.heal_request = Some(&heal);
            render_html(&inputs)
        };
        assert!(html.contains("the exact request, as sent to Scraper Studio"));
        // The derived prompt names the missing fields and the boundary rules.
        assert!(html.contains("The scraper output is incomplete."));
        assert!(html.contains("hardware_prize"));
        assert!(html.contains("do not remove fields from the schema"));
        assert!(html.contains("1 round used of a 1-round budget"));
        // Without the request, the act still renders — minus the quote.
        let without = render_html(&ReportInputs::new(&receipt));
        assert!(!without.contains("the exact request, as sent to Scraper Studio"));
        assert!(without.contains("Repair requested from Bright Data"));
    }

    #[test]
    fn the_approval_boundary_is_named_on_the_page() {
        let html = render_html(&ReportInputs::new(&healed_receipt()));
        assert!(html.contains("explicit approval boundary"));
        assert!(html.contains("Nothing is applied past this line without a decision."));
        assert!(html.contains("A human reviewed this."));
    }

    #[test]
    fn source_excerpts_render_without_a_fetchable_url() {
        let receipt = healed_receipt();
        let heal = heal_request();
        let document = accepted_document();
        let diff = build_record_diff(
            &broken_payload(),
            &repaired_payload(),
            &ExtractionContract::hardware_grade(),
        )
        .unwrap();
        let html = render_html(&full_inputs(&receipt, &heal, &document, &diff));
        assert!(html.contains("Where each claim was stated"));
        assert!(html.contains("Web-Slinger Track: NVIDIA DGX Spark personal AI supercomputer"));
        assert!(html.contains("August 17-23, 2026"));
        // The page stays inert: schemes are stripped, query strings are cut.
        assert!(!html.contains("https://"));
        assert!(!html.contains("utm=tracker"));
        assert!(html.contains("www.wemakedevs.org/hackathons/scrape-verse"));
    }

    #[test]
    fn hostile_excerpt_text_cannot_inject_markup() {
        let receipt = healed_receipt();
        let mut document = accepted_document();
        document.records[0].source_evidence[0].source_excerpt =
            "<script>alert(1)</script> prize".to_owned();
        let html = {
            let mut inputs = ReportInputs::new(&receipt);
            inputs.document = Some(&document);
            render_html(&inputs)
        };
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn the_completeness_readout_counts_required_fields_only() {
        let contract = ExtractionContract::hardware_grade();
        let diff = build_record_diff(&broken_payload(), &repaired_payload(), &contract).unwrap();
        let receipt = healed_receipt();
        let html = {
            let mut inputs = ReportInputs::new(&receipt);
            inputs.diff = Some(&diff);
            render_html(&inputs)
        };
        assert!(html.contains("required-field completeness"));
        assert!(html.contains("5 of 9"));
        assert!(html.contains("9 of 9"));
        assert!(html.contains("55.6% → 100%"));
    }

    #[test]
    fn the_page_states_its_claim_limits() {
        let html = render_html(&ReportInputs::new(&healed_receipt()));
        assert!(html.contains("Claim limits"));
        assert!(html.contains("This page proves"));
        assert!(html.contains("It does not prove"));
        assert!(html.contains("That every repair will succeed."));
        assert!(html.contains("Production-scale reliability."));
        assert!(html.contains("A person reviewed the proposed repair"));
    }

    #[test]
    fn fixture_limits_say_no_live_call_was_made() {
        let mut receipt = healed_receipt();
        receipt.mode = RunMode::Fixture;
        let html = render_html(&ReportInputs::new(&receipt));
        assert!(html.contains("made no Scraper Studio call"));
        assert!(!html.contains("One real Scraper Studio repair"));
    }

    #[test]
    fn an_operator_selected_target_is_disclosed_when_discovery_missed_it() {
        let receipt = healed_receipt();
        let discovery: DiscoveryReport = serde_json::from_value(json!({
            "schema_version": crate::DISCOVERY_SCHEMA_VERSION,
            "query": "hackathons with hardware prizes",
            "intent": "find hardware hackathons",
            "sources": [{
                "title": "Some Other Event",
                "url": "https://example.org/challenges/edge-ai-devkit",
                "relevance": 90
            }],
            "rejected": 2,
            "response_fingerprint": Fingerprint::sha256(b"discovery"),
            "discovered_at": "2026-08-17T11:50:00Z"
        }))
        .expect("discovery fixture is valid");
        let html = {
            let mut inputs = ReportInputs::new(&receipt);
            inputs.discovery = Some(&discovery);
            render_html(&inputs)
        };
        assert!(html.contains("the target was chosen by the operator"));
    }

    #[test]
    fn a_fixture_run_is_never_presented_as_live_evidence() {
        let mut receipt = healed_receipt();
        receipt.mode = RunMode::Fixture;
        let html = render_html(&ReportInputs::new(&receipt));
        assert!(html.contains("FIXTURE"));
        assert!(html.contains("no Bright Data call"));
        assert!(!html.contains("A real Bright Data self-heal"));
        assert!(html.contains("never presented as live evidence"));
    }

    #[test]
    fn an_auto_approved_repair_says_so_in_the_page() {
        let mut receipt = healed_receipt();
        receipt.approval.as_mut().unwrap().auto_approved = true;
        let html = render_html(&ReportInputs::new(&receipt));
        assert!(html.contains("Auto-approved without human review"));
        // The claim-limits column repeats it, so the caveat cannot be missed
        // by someone who reads only the ends of the page.
        assert!(html.contains("auto-approval"));
        assert!(!html.contains("A person reviewed the proposed repair"));
    }

    #[test]
    fn hostile_text_from_a_worker_cannot_inject_markup() {
        let mut receipt = healed_receipt();
        receipt.source_origin = "evil.test/<script>alert(1)</script>".to_owned();
        receipt.contract_id = "\"><img onerror=x>".to_owned();
        let html = render_html(&ReportInputs::new(&receipt));
        assert!(!html.contains("<script>alert"));
        assert!(!html.contains("<img onerror"));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn a_failed_verification_is_impossible_to_miss() {
        let receipt = healed_receipt();
        let verification = VerificationReport {
            schema_version: crate::VERIFICATION_SCHEMA_VERSION.to_owned(),
            run_id: "run-20260817-120000".to_owned(),
            mode: RunMode::Live,
            checks: vec![crate::VerificationCheck {
                id: crate::CheckId::Collect1Fingerprint,
                title: crate::CheckId::Collect1Fingerprint.title().to_owned(),
                status: CheckStatus::Failed,
                detail: "payload does not hash to the recorded value".to_owned(),
                expected: Some("aaaa".to_owned()),
                actual: Some("bbbb".to_owned()),
            }],
            verified_at: now(),
        };
        let mut inputs = ReportInputs::new(&receipt);
        inputs.verification = Some(&verification);
        let html = render_html(&inputs);
        assert!(html.contains("1 check FAILED"));
        assert!(html.contains("v-fail"));
        assert!(html.contains("expected"));
        // The journey strip carries the failure too.
        assert!(html.contains("1 check FAILED</span></li>"));
    }

    #[test]
    fn a_rejected_run_says_nothing_shipped() {
        let mut receipt = healed_receipt();
        receipt.final_validation = None;
        receipt.approval = None;
        receipt.heal_rounds = 0;
        let html = render_html(&ReportInputs::new(&receipt));
        assert!(html.contains("nothing shipped downstream"));
        // The glance stays honest: nothing was accepted, so the page says
        // what is missing instead of claiming a repair.
        assert!(
            html.contains(r#"<span class="g-v">0</span><span class="g-k">records accepted</span>"#)
        );
        assert!(html.contains("required fields missing"));
        assert!(!html.contains("fields repaired"));
    }
}
