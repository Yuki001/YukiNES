//! Phase 2: racing session lifecycle and operation log.
//!
//! A `RaceSession` is owned by the desktop frontend (never by the emulation
//! thread's hot loop) and records emulator-level events that can affect the
//! integrity of a RTA attempt: savestate load, rewind, cheat changes and
//! resets. The log survives a timer `Reset` so an anomalous run is never
//! silently promoted to a clean personal best.

use super::history::RunRecord;
use super::timer::{RtaTimer, TimeSource};
use super::timer_commands::{TimerEvent, TimerState, TimerTriggerSource};
use crate::app_session::RtaMediaInfo;
use std::collections::BTreeMap;

/// Emulator operations relevant to a speedrun attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RaceEventKind {
    RomLoaded,
    RomClosed,
    SoftReset,
    HardReset,
    PowerCycle,
    SaveState,
    LoadState,
    Rewind,
    MovieStarted,
    MovieStopped,
    CheatChanged,
    FirstInput,
}

impl RaceEventKind {
    /// Operations that invalidate a clean run. Reset and save-state creation
    /// are logged but do not, by default, mark the run anomalous.
    pub fn is_anomaly(self) -> bool {
        matches!(self, Self::LoadState | Self::Rewind | Self::CheatChanged)
    }

    /// Unlocalized machine key for JSON history and CSV export.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RomLoaded => "RomLoaded",
            Self::RomClosed => "RomClosed",
            Self::SoftReset => "SoftReset",
            Self::HardReset => "HardReset",
            Self::PowerCycle => "PowerCycle",
            Self::SaveState => "SaveState",
            Self::LoadState => "LoadState",
            Self::Rewind => "Rewind",
            Self::MovieStarted => "MovieStarted",
            Self::MovieStopped => "MovieStopped",
            Self::CheatChanged => "CheatChanged",
            Self::FirstInput => "FirstInput",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaceEvent {
    pub seq: u64,
    pub frame: u64,
    pub kind: RaceEventKind,
    pub source: TimerTriggerSource,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RaceSession {
    pub active: bool,
    pub rom_id: Option<String>,
    pub events: Vec<RaceEvent>,
    pub started_frame: u64,
    next_seq: u64,
    // Eligibility covers the whole session, even after the recent log rolls over.
    anomaly_counts: BTreeMap<&'static str, usize>,
}

impl RaceSession {
    pub fn start(&mut self, rom_id: Option<String>, frame: u64) {
        self.active = true;
        self.rom_id = rom_id;
        self.started_frame = frame;
        self.events.clear();
        self.anomaly_counts.clear();
    }

    pub fn record(
        &mut self,
        kind: RaceEventKind,
        source: TimerTriggerSource,
        frame: u64,
        detail: Option<String>,
    ) -> RaceEvent {
        self.next_seq += 1;
        let event = RaceEvent {
            seq: self.next_seq,
            frame,
            kind,
            source,
            detail,
        };
        if kind.is_anomaly() {
            *self.anomaly_counts.entry(kind.as_str()).or_default() += 1;
        }
        if self.events.len() >= 512 {
            self.events.remove(0);
        }
        self.events.push(event.clone());
        event
    }

    pub fn finish(&mut self) {
        self.active = false;
    }

    /// Timer reset clears the running attempt but preserves recorded anomalies
    /// until a new ROM/session explicitly starts.
    pub fn mark_timer_reset(&mut self) {
        self.active = false;
    }

    pub fn anomalies(&self) -> impl Iterator<Item = &RaceEvent> {
        self.events.iter().filter(|e| e.kind.is_anomaly())
    }

    pub fn anomaly_count(&self) -> usize {
        self.anomaly_counts.values().sum()
    }

    pub fn has_anomalies(&self) -> bool {
        self.anomaly_count() > 0
    }

    /// Compact, localizable summary: (event key, count) pairs sorted by key.
    pub fn summary_counts(&self) -> Vec<(&'static str, usize)> {
        self.anomaly_counts.iter().map(|(&key, &n)| (key, n)).collect()
    }

    /// Consume completion once, whether triggered directly or by a final split.
    /// On a media change a still-running attempt is saved as incomplete.
    pub fn take_run<T: TimeSource>(
        &self,
        timer: &mut RtaTimer<T>,
        media: Option<&RtaMediaInfo>,
        media_changed: bool,
    ) -> Option<RunRecord> {
        let finished = timer
            .drain_events()
            .iter()
            .any(|event| matches!(event, TimerEvent::Finished { .. }));
        let interrupted = media_changed
            && matches!(
                timer.state(),
                TimerState::Running | TimerState::Countdown | TimerState::Paused
            );
        if !timer.config().enabled || !(finished || interrupted) {
            return None;
        }
        let anomalies = self
            .summary_counts()
            .into_iter()
            .map(|(kind, count)| format!("{kind}x{count}"))
            .collect();
        Some(timer.run_record(
            media.and_then(|info| info.rom_name.clone()),
            media.and_then(|info| info.region.clone()),
            media.and_then(|info| info.mapper),
            media.and_then(|info| info.submapper),
            anomalies,
        ))
    }
}
