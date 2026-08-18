//! Bounded phase timings and the end-to-end recovery metric.

use serde::{Deserialize, Serialize};

/// Measured wall-clock cost of each phase, for the reliability report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunDurations {
    /// Initial collector execution time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collect_ms: Option<u64>,
    /// Most recently recorded deterministic validation time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validate_ms: Option<u64>,
    /// Time spent obtaining the repair proposal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heal_ms: Option<u64>,
    /// Time between proposal and operator decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approve_ms: Option<u64>,
    /// Repaired collector execution time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recollect_ms: Option<u64>,
    /// Model-analysis execution time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis_ms: Option<u64>,
    /// Narration synthesis time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narration_ms: Option<u64>,
    /// Final presentation render time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_ms: Option<u64>,
}

impl RunDurations {
    /// Fold in newly measured timings without erasing earlier ones.
    ///
    /// Each verb measures only its own stage, so a whole-run figure only exists
    /// if the verbs accumulate. Replacing the struct wholesale is what made the
    /// headline recovery time permanently blank: `approve` overwrote the
    /// `heal_ms` that `heal` had just recorded.
    pub fn merge_from(&mut self, other: &Self) {
        let fields: [(&mut Option<u64>, Option<u64>); 8] = [
            (&mut self.collect_ms, other.collect_ms),
            (&mut self.validate_ms, other.validate_ms),
            (&mut self.heal_ms, other.heal_ms),
            (&mut self.approve_ms, other.approve_ms),
            (&mut self.recollect_ms, other.recollect_ms),
            (&mut self.analysis_ms, other.analysis_ms),
            (&mut self.narration_ms, other.narration_ms),
            (&mut self.render_ms, other.render_ms),
        ];
        for (slot, measured) in fields {
            if let Some(value) = measured {
                *slot = Some(value);
            }
        }
    }

    /// Time from the first rejection to a passing revalidation.
    ///
    /// This is the number the submission actually cares about: how long the
    /// system took to notice it was broken and get itself working again.
    #[must_use]
    pub fn total_recovery_ms(&self) -> Option<u64> {
        let heal = self.heal_ms?;
        Some(
            heal.saturating_add(self.approve_ms.unwrap_or(0))
                .saturating_add(self.recollect_ms.unwrap_or(0))
                .saturating_add(self.validate_ms.unwrap_or(0)),
        )
    }
}
