//! Phase 3D: run history, JSON/CSV export and personal best selection.
//!
//! History is written only when a run finishes or is deleted — never on the
//! emulation hot path — and always via the existing atomic writer.

use super::splits::{RunCategory, SplitRecord};
use super::timer_commands::TimingMethod;
use crate::config::atomic_write;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const CHECKSUM_SCOPE: &str = "CRC32 over the loaded ROM image";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub game_name: Option<String>,
    pub rom_crc32: Option<u32>,
    pub checksum_scope: String,
    pub mapper: Option<u16>,
    pub submapper: Option<u8>,
    pub region: Option<String>,
    pub emulator_version: String,
    /// Wall-clock timestamps for the log only; never used for timer accumulation.
    pub started_on: Option<String>,
    pub finished_on: Option<String>,
    pub real_time_ms: i128,
    pub emulation_time_ms: i128,
    pub total_frames: u64,
    pub lag_frames: u64,
    pub splits: Vec<SplitRecord>,
    pub completed: bool,
    pub practice: bool,
    pub rta_mode: bool,
    pub timing_method: TimingMethod,
    pub rules_version: u32,
    /// Compact summary of Phase 2 anomaly kinds (e.g. `["LoadState", "Rewind"]`).
    pub anomalies: Vec<String>,
}

impl RunRecord {
    pub fn category(&self) -> RunCategory {
        RunCategory {
            rom_crc32: self.rom_crc32,
            rta_mode: self.rta_mode,
            timing_method: self.timing_method,
            practice: self.practice,
        }
    }

    pub fn is_clean(&self) -> bool {
        self.anomalies.is_empty()
    }

    pub fn eligible_for_pb(&self, category: &RunCategory) -> bool {
        self.completed
            && !self.practice
            && self.rta_mode
            && self.time_for(category.timing_method) > 0
            && self.is_clean()
            && &self.category() == category
    }

    pub fn time_for(&self, method: TimingMethod) -> i128 {
        match method {
            TimingMethod::RealTime => self.real_time_ms,
            TimingMethod::EmulationTime => self.emulation_time_ms,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RunHistory {
    pub records: Vec<RunRecord>,
}

impl RunHistory {
    pub const FILE_NAME: &'static str = "rta_history.json";

    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        atomic_write(path, &bytes).map_err(|error| error.to_string())
    }

    pub fn export_json(&self, path: &Path) -> Result<(), String> {
        self.save(path)
    }

    pub fn export_csv(&self, path: &Path) -> Result<(), String> {
        let mut csv = String::from(
            "game_name,rom_crc32,mapper,submapper,region,emulator_version,started_on,finished_on,\
             real_time_ms,emulation_time_ms,total_frames,lag_frames,splits,completed,practice,\
             rta_mode,timing_method,rules_version,anomalies\n",
        );
        for r in &self.records {
            let method = format!("{:?}", r.timing_method);
            csv.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                csv_escape(r.game_name.as_deref().unwrap_or("")),
                r.rom_crc32.map_or_else(String::new, |v| format!("{v:08X}")),
                csv_opt(r.mapper),
                csv_opt(r.submapper),
                csv_escape(r.region.as_deref().unwrap_or("")),
                csv_escape(&r.emulator_version),
                csv_escape(r.started_on.as_deref().unwrap_or("")),
                csv_escape(r.finished_on.as_deref().unwrap_or("")),
                r.real_time_ms,
                r.emulation_time_ms,
                r.total_frames,
                r.lag_frames,
                r.splits.len(),
                r.completed,
                r.practice,
                r.rta_mode,
                method,
                r.rules_version,
                csv_escape(&r.anomalies.join("|")),
            ));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        atomic_write(path, csv.as_bytes()).map_err(|error| error.to_string())
    }

    /// Inserts a finished/abandoned run and returns true if it became the PB.
    pub fn add(&mut self, record: RunRecord) -> bool {
        let category = record.category();
        let better = record.eligible_for_pb(&category)
            && self
                .personal_best(&category)
                .is_none_or(|best| record.time_for(category.timing_method) < best.time_for(category.timing_method));
        self.records.push(record);
        better
    }

    pub fn personal_best(&self, category: &RunCategory) -> Option<&RunRecord> {
        self.records
            .iter()
            .filter(|r| r.eligible_for_pb(category))
            .min_by_key(|r| r.time_for(category.timing_method))
    }

    pub fn delete(&mut self, index: usize) -> Option<RunRecord> {
        if index < self.records.len() {
            Some(self.records.remove(index))
        } else {
            None
        }
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join(Self::FILE_NAME)
    }
}

fn csv_opt<T: std::fmt::Display>(value: Option<T>) -> String {
    value.map_or_else(String::new, |v| v.to_string())
}

fn csv_escape(input: &str) -> String {
    if input.contains(',') || input.contains('"') || input.contains('\n') {
        format!("\"{}\"", input.replace('"', "\"\""))
    } else {
        input.to_string()
    }
}
