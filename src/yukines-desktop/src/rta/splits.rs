//! Manual split plan and split records (Phase 3D).

use super::timer_commands::{TimerTriggerSource, TimingMethod};
use serde::{Deserialize, Serialize};

pub const TIMER_RULES_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitPlanMode {
    Free,
    Preset,
}

impl Default for SplitPlanMode {
    fn default() -> Self {
        Self::Free
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitRecord {
    pub index: usize,
    pub name: String,
    pub cumulative_real_ms: i128,
    pub cumulative_emulation_ms: i128,
    pub split_real_ms: i128,
    pub split_emulation_ms: i128,
    pub cumulative_frames: u64,
    pub split_frames: u64,
    pub lag_frames: u64,
    pub skipped: bool,
    pub source: TimerTriggerSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitPlan {
    pub mode: SplitPlanMode,
    pub names: Vec<String>,
}

impl Default for SplitPlan {
    fn default() -> Self {
        Self {
            mode: SplitPlanMode::Free,
            names: Vec::new(),
        }
    }
}

impl SplitPlan {
    /// Editable example based on the common Mega Man structure; never enforced
    /// on a particular game by the timer itself.
    pub fn mega_man_example() -> Self {
        let names = [
            "Stage 1", "Stage 2", "Stage 3", "Stage 4", "Stage 5", "Stage 6",
            "Stage 7", "Stage 8", "Wily 1", "Wily 2", "Wily 3", "Wily 4",
            "Final Boss",
        ];
        Self {
            mode: SplitPlanMode::Preset,
            names: names.iter().map(|name| (*name).to_string()).collect(),
        }
    }

    pub fn name_for(&self, index: usize) -> String {
        match self.mode {
            SplitPlanMode::Free => format!("Split {}", index + 1),
            SplitPlanMode::Preset => self
                .names
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("Split {}", index + 1)),
        }
    }

    pub fn is_last(&self, index: usize) -> bool {
        self.mode == SplitPlanMode::Preset && self.names.len() == index + 1
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn from_json(input: &str) -> Result<Self, String> {
        if input.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(input).map_err(|error| error.to_string())
    }
}

/// Identifies the comparison bucket for personal bests and history filtering.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCategory {
    pub rom_crc32: Option<u32>,
    pub rta_mode: bool,
    pub timing_method: TimingMethod,
    pub practice: bool,
}
