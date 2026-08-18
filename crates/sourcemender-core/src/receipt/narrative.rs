//! Human-readable rendering of the receipt's evidence sequence.

use crate::brightdata::ApprovalDecision;

use super::RunReceipt;

/// Maximum lines contributed by the fixed receipt story stages below.
const MAX_NARRATIVE_LINES: usize = 9;

pub(super) fn lines(receipt: &RunReceipt) -> Vec<String> {
    let mut lines = Vec::with_capacity(MAX_NARRATIVE_LINES);
    lines.push(format!("Mode: {}", receipt.mode.banner()));
    add_producer(&mut lines, receipt);
    add_initial_verdict(&mut lines, receipt);
    add_repair(&mut lines, receipt);
    add_final_verdict(&mut lines, receipt);
    add_recovery_time(&mut lines, receipt);
    lines
}

fn add_producer(lines: &mut Vec<String>, receipt: &RunReceipt) {
    if let Some(version) = &receipt.brightdata_cli_version {
        lines.push(format!(
            "Bright Data CLI {version} ({})",
            receipt.brightdata_binary_source.as_str()
        ));
    }
    if let Some(collector) = &receipt.collector_id {
        lines.push(format!("Collector {}", collector.as_str()));
    }
    lines.push(format!("Source {}", receipt.source_origin));
}

fn add_initial_verdict(lines: &mut Vec<String>, receipt: &RunReceipt) {
    let Some(initial) = &receipt.initial_validation else {
        return;
    };
    if initial.status.passed() {
        lines.push(format!(
            "First run passed with {} record(s)",
            initial.record_count
        ));
        return;
    }

    if initial.failing_fields.is_empty() {
        let reason = initial
            .issue_codes
            .first()
            .map_or("unusable output", |code| code.summary());
        lines.push(format!("First run REJECTED: {reason}"));
        return;
    }

    let mut line = "First run REJECTED: missing ".to_owned();
    for (index, field) in initial.failing_fields.iter().enumerate() {
        if index != 0 {
            line.push_str(", ");
        }
        line.push_str(field);
    }
    lines.push(line);
}

fn add_repair(lines: &mut Vec<String>, receipt: &RunReceipt) {
    if receipt.heal_rounds > 0 {
        lines.push(format!(
            "Self-healing requested ({} round(s))",
            receipt.heal_rounds
        ));
    }
    if let Some(approval) = &receipt.approval {
        let decision = match approval.decision {
            ApprovalDecision::Approve => "APPROVED",
            ApprovalDecision::Reject => "REJECTED",
        };
        let attendance = if approval.auto_approved {
            " (auto-approved, unattended)"
        } else {
            ""
        };
        lines.push(format!(
            "Repair {decision} at {}{attendance}",
            approval.decided_at
        ));
    }
}

fn add_final_verdict(lines: &mut Vec<String>, receipt: &RunReceipt) {
    let Some(final_validation) = &receipt.final_validation else {
        return;
    };
    let status = if final_validation.status.passed() {
        "PASSED"
    } else {
        "still failed"
    };
    lines.push(format!(
        "Repaired run {status} with {} record(s) against the same contract `{}`",
        final_validation.record_count, final_validation.contract_id
    ));
}

fn add_recovery_time(lines: &mut Vec<String>, receipt: &RunReceipt) {
    if let Some(recovery) = receipt.durations.total_recovery_ms() {
        lines.push(format!(
            "Total recovery time {:.1}s",
            recovery as f64 / 1000.0
        ));
    }
}
