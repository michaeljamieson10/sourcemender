//! The human-facing evidence report.
//!
//! A receipt is JSON: complete, but nobody reads it. This renders the same
//! facts as one self-contained page a reviewer can actually skim — the run's
//! four acts in order, the exact field that failed, the fingerprint chain that
//! binds each step to the next, and the independent verification result.
//!
//! Everything here is a pure function of the receipt and the verification
//! report, and every value that came from a remote worker is HTML-escaped on
//! the way in. There is no script, no external stylesheet, and no network
//! reference: the page is one file that renders the same offline in five
//! years as it does today.

mod diff;

pub use diff::{build_record_diff, DiffRow, DiffState, RecordDiff};

use crate::analysis::ResearchAnalysis;
use crate::contract::ExtractionContract;
use crate::discover::DiscoveryReport;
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
        }
    }
}

/// Render the complete evidence page.
#[must_use]
pub fn render_html(inputs: &ReportInputs<'_>) -> String {
    let receipt = inputs.receipt;
    let live = matches!(receipt.mode, RunMode::Live);
    let healed = receipt.heal_rounds > 0;
    let final_passed = receipt
        .final_validation
        .as_ref()
        .is_some_and(|validation| validation.status.passed());

    let mut html = String::with_capacity(48 * 1024);
    html.push_str(&header(receipt, inputs.verification, live));
    html.push_str(&glance_section(inputs));
    html.push_str(&verdict_banner(
        receipt,
        inputs.verification,
        live,
        healed,
        final_passed,
    ));
    if let Some(diff) = inputs.diff {
        html.push_str(&diff_section(diff));
    }
    html.push_str(&acts_section(receipt));
    if let Some(contract) = inputs.contract {
        html.push_str(&contract_section(contract, receipt));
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
    html.push_str(&footer(receipt));
    html
}

/// Four numbers a reviewer can read in two seconds.
fn glance_section(inputs: &ReportInputs<'_>) -> String {
    let receipt = inputs.receipt;
    let records = receipt
        .final_validation
        .as_ref()
        .or(receipt.initial_validation.as_ref())
        .map_or(0, |validation| validation.record_count);
    let repaired = inputs.diff.map_or_else(
        || {
            receipt
                .initial_validation
                .as_ref()
                .map_or(0, |validation| validation.failing_fields.len())
        },
        |diff| diff.repaired_count,
    );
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
        r#"  <section class="glance">
    <div class="g-tile"><span class="g-v">{records}</span><span class="g-k">records accepted</span></div>
    <div class="g-tile"><span class="g-v g-gold">{repaired}</span><span class="g-k">fields repaired</span></div>
    <div class="g-tile"><span class="g-v">{recovery}</span><span class="g-k">recovery time</span></div>
    <div class="g-tile"><span class="g-v {checks_class}">{checks}</span><span class="g-k">checks verified</span></div>
  </section>
"#,
        checks_class = if checks_ok { "g-ok" } else { "g-fail" },
        checks = escape(&checks),
        recovery = escape(&recovery),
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
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">The repair itself</h2>
    <p class="panel-lede">The same record, as the collector returned it before and after. Matched by title, not position, because a repaired collector may reorder its results. {promise}</p>
    <div class="d-wrap">
      <table class="d-table">
        <thead>
          <tr><th scope="col">field</th><th scope="col">before the repair</th><th scope="col">after</th><th scope="col"></th></tr>
        </thead>
        <tbody>
{rows}        </tbody>
      </table>
    </div>
    <p class="d-caption">{title} &mdash; {count} record(s) in the repaired result.</p>
  </section>
"#,
        title = escape(&diff.title),
        count = diff.after_record_count,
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
    <p class="panel-lede"><code>{id}</code> &mdash; {label}. The fields marked in red are the ones the collector could not satisfy, and they are exactly what the heal request asked for.</p>
    <ul class="contract">
{chips}    </ul>
  </section>
"#,
        id = escape(&contract.contract_id),
        label = escape(&contract.label),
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
    <p class="panel-lede">Bright Data ranked these by AI-evaluated intent before any collector existed. {rejected} candidate(s) were rejected as unusable or duplicate rather than passed through.</p>
    <ol class="discovery">
{rows}    </ol>
  </section>
"#,
        rejected = discovery.rejected,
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
            format!("{passed} checks verified")
        } else {
            format!("{failed} checks FAILED")
        };
        format!(
            r#"<span class="chip {class}" title="{skipped} not applicable">{}</span>"#,
            escape(&label)
        )
    });
    format!(
        r#"{STYLE}
<div class="page">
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
        source = escape(&receipt.source_origin),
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
        format!(
            r#"<p class="verdict-verify">{}</p>"#,
            escape(&report.headline())
        )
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

fn acts_section(receipt: &RunReceipt) -> String {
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
        <p>{count} record(s) returned. {verdict}</p>
        {fields}
        <div class="codes">{codes}</div>
      </div>
    </li>
"#,
            state = if failed { "act-fail" } else { "act-ok" },
            suffix = if failed { " &mdash; and rejected" } else { "" },
            count = initial.record_count,
            verdict = if failed {
                "The deterministic gate named the exact fields that were missing."
            } else {
                "The result satisfied its contract."
            },
        ));
    }

    // Act II — the repair, and the boundary it stopped at.
    if receipt.heal_rounds > 0 {
        acts.push_str(&format!(
            r#"    <li class="act act-heal">
      <div class="act-rail"><span class="act-dot"></span></div>
      <div class="act-body">
        <h3>Repair requested from Bright Data</h3>
        <p>A bounded heal prompt was derived from the rejection &mdash; it can only ask for fields the validator actually named. {rounds} round(s) used.</p>
      </div>
    </li>
"#,
            rounds = receipt.heal_rounds,
        ));
    }
    if let Some(approval) = &receipt.approval {
        let approved = matches!(approval.decision, crate::ApprovalDecision::Approve);
        acts.push_str(&format!(
            r#"    <li class="act {state}">
      <div class="act-rail"><span class="act-dot"></span></div>
      <div class="act-body">
        <h3>{title}</h3>
        <p>Bound to proposal <code>{fingerprint}</code> at {when}.{unattended}</p>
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
                " A human reviewed this."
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
        <p>{count} record(s) {verdict} contract <code>{contract}</code> &mdash; the same contract the failure was judged against.</p>
      </div>
    </li>
"#,
            state = if passed { "act-ok" } else { "act-fail" },
            count = final_validation.record_count,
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
        <span class="v-mark">{mark}</span>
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
    format!(
        r#"  <section class="panel">
    <h2 class="panel-title">Independent verification</h2>
    <p class="panel-lede">Produced by <code>sourcemender signal verify</code>, which re-reads the stored evidence and re-derives every identity. The determinism checks re-run the validator on the stored bytes and require the identical verdict.</p>
    <ul class="verify">
{rows}    </ul>
  </section>
"#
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
</div>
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
}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--ink);font-family:var(--sans);
  -webkit-font-smoothing:antialiased;line-height:1.55}
.page{max-width:1100px;margin:0 auto;padding:56px 28px 96px}
.mono,code{font-family:var(--mono);font-size:.92em}
code{background:rgba(124,196,245,.09);border:1px solid rgba(124,196,245,.18);
  border-radius:5px;padding:1px 6px;color:#cfe6fa}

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
.fact-v{font-size:14px;word-break:break-word}

.verdict{margin:30px 0;padding:24px 26px;border-radius:14px;border:1px solid}
.verdict h2{margin:0 0 8px;font-size:24px;letter-spacing:-.4px}
.verdict p{margin:0;color:var(--muted);max-width:70ch}
.verdict-verify{margin-top:12px !important;font-family:var(--mono);font-size:13px}
.verdict-ok{border-color:rgba(111,211,148,.36);background:linear-gradient(180deg,rgba(111,211,148,.11),rgba(111,211,148,.03))}
.verdict-ok h2{color:var(--ok)}
.verdict-warn{border-color:rgba(230,184,92,.36);background:linear-gradient(180deg,rgba(230,184,92,.1),rgba(230,184,92,.03))}
.verdict-warn h2{color:var(--warn)}
.verdict-fail{border-color:rgba(230,103,103,.4);background:linear-gradient(180deg,rgba(230,103,103,.1),rgba(230,103,103,.03))}
.verdict-fail h2{color:var(--fail)}

.panel{margin:34px 0;padding:26px;background:var(--panel);
  border:1px solid var(--line);border-radius:14px}
.panel-title{margin:0 0 6px;font-size:13px;letter-spacing:1.6px;
  text-transform:uppercase;color:var(--muted);font-weight:700}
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
.act-fields{margin-top:8px !important}
.codes{display:flex;gap:7px;flex-wrap:wrap;margin-top:11px}
.code{font-family:var(--mono);font-size:11.5px;padding:4px 9px;border-radius:6px;
  color:var(--fail);border:1px solid rgba(230,103,103,.35);background:rgba(230,103,103,.08)}

.chain{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:12px}
.link{padding:15px 17px;border:1px solid var(--line);border-radius:11px;background:var(--panel-2)}
.link-bound{border-color:rgba(124,196,245,.34);position:relative}
.link-bound::before{content:"";position:absolute;left:26px;top:-13px;height:12px;width:2px;
  background:linear-gradient(180deg,transparent,var(--info))}
.link-head{display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap}
.link-label{font-size:12px;letter-spacing:1.2px;text-transform:uppercase;color:var(--muted);font-weight:700}
.link-badge{font-family:var(--mono);font-size:10.5px;color:var(--info);
  border:1px solid rgba(124,196,245,.3);border-radius:999px;padding:3px 9px}
.link-fp{display:block;margin:9px 0 7px;font-size:14px;color:#cfe6fa;word-break:break-all;
  background:none;border:none;padding:0}
.link-hint{margin:0;color:var(--muted);font-size:13.5px}

.verify{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:2px}
.v-row{display:grid;grid-template-columns:26px 1fr;gap:11px;padding:11px 12px;border-radius:9px}
.v-row:nth-child(odd){background:rgba(255,255,255,.016)}
.v-mark{font-size:15px;font-weight:700;line-height:1.4}
.v-ok .v-mark{color:var(--ok)} .v-fail .v-mark{color:var(--fail)} .v-skip .v-mark{color:var(--muted)}
.v-fail{background:rgba(230,103,103,.08) !important;border:1px solid rgba(230,103,103,.3)}
.v-title{font-size:14.5px}
.v-id{display:block;font-size:11px;color:var(--muted);margin-top:1px}
.v-detail{margin:5px 0 0;color:var(--muted);font-size:13px;word-break:break-word}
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
.g-v{font-size:34px;font-weight:760;letter-spacing:-1px;line-height:1}
.g-gold{color:var(--gold)} .g-ok{color:var(--ok)} .g-fail{color:var(--fail)}
.g-k{font-size:11.5px;letter-spacing:1.2px;text-transform:uppercase;color:var(--muted)}

/* the repair itself */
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
.d-null{color:var(--muted);opacity:.55;font-style:italic}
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

/* discovery */
.discovery{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:8px}
.disc{display:grid;grid-template-columns:48px 1fr;gap:12px;align-items:center;
  padding:11px 14px;border:1px solid var(--line);border-radius:10px;background:var(--panel-2)}
.disc-score{font-size:17px;font-weight:720;color:var(--info);text-align:center}
.disc-title{display:block;font-size:14.5px}
.disc-origin{display:block;font-size:12px;color:var(--muted);margin-top:2px}

.foot{margin-top:40px;padding-top:24px;border-top:1px solid var(--line)}
.foot-row{display:flex;justify-content:space-between;gap:14px;padding:6px 0;
  font-size:13px;color:var(--muted);border-bottom:1px solid rgba(30,46,66,.5)}
.foot-row span:last-child{color:var(--ink)}
.foot-note{margin:18px 0 0;color:var(--muted);font-size:12.5px;max-width:74ch}

@media print{
  body{background:#fff;color:#111}
  .page{max-width:none;padding:0}
  .panel,.glance,.verdict,.d-wrap{break-inside:avoid;border-color:#ccc;background:#fff}
  .g-v,.title,.verdict h2{color:#111}
  .foot-note{color:#555}
}
@media (max-width:640px){
  .page{padding:32px 16px 64px}
  .title{font-size:32px}
  .act{grid-template-columns:24px 1fr}
}
</style>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receipt::{ApprovalRecord, RunDurations, ValidationSummary};
    use crate::run::{RunId, RunJournal, RunState};
    use crate::validate::{validate_payload, ValidationStatus};
    use crate::{BinarySource, ExtractionContract, SourceUrl};
    use serde_json::json;
    use sourcemender_foundation::{Fingerprint, UtcTimestamp};

    fn now() -> UtcTimestamp {
        UtcTimestamp::parse("2026-08-17T12:00:00Z").unwrap()
    }

    fn healed_receipt() -> RunReceipt {
        let contract = ExtractionContract::hardware_grade();
        let broken = serde_json::to_vec(&json!([{
            "title": "Into the Scrape-Verse",
            "organizer": "WeMakeDevs",
            "event_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "source_url": "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extracted_at": "2026-08-17T11:59:00Z"
        }]))
        .unwrap();
        let report = validate_payload(&broken, &contract, now()).report;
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
        assert!(!html.contains("<script"));
        assert!(!html.contains("src="));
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
        assert!(html.contains("1 check(s) FAILED"));
        assert!(html.contains("v-fail"));
        assert!(html.contains("expected"));
    }

    #[test]
    fn a_rejected_run_says_nothing_shipped() {
        let mut receipt = healed_receipt();
        receipt.final_validation = None;
        receipt.approval = None;
        receipt.heal_rounds = 0;
        let html = render_html(&ReportInputs::new(&receipt));
        assert!(html.contains("nothing shipped downstream"));
    }
}
