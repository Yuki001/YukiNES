//! Phase 2: racing session lifecycle and operation log.
//!
//! A `RaceSession` is owned by the desktop frontend (never by the emulation
//! thread's hot loop) and records emulator-level events that can affect the
//! integrity of a RTA attempt: savestate load, rewind, cheat changes and
//! resets. The log survives a timer `Reset` so an anomalous run is never
//! silently promoted to a clean personal best.

use super::timer_commands::TimerTriggerSource;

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
}

impl RaceSession {
    pub fn start(&mut self, rom_id: Option<String>, frame: u64) {
        self.active = true;
        self.rom_id = rom_id;
        self.started_frame = frame;
        self.events.clear();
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
        self.anomalies().count()
    }

    pub fn has_anomalies(&self) -> bool {
        self.anomaly_count() > 0
    }

    /// Compact, localizable summary: (event key, count) pairs sorted by key.
    pub fn summary_counts(&self) -> Vec<(&'static str, usize)> {
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        for event in self.anomalies() {
            let key = event.kind.as_str();
            if let Some(entry) = counts.iter_mut().find(|(k, _)| *k == key) {
                entry.1 += 1;
            } else {
                counts.push((key, 1));
            }
        }
        counts.sort_unstable_by_key(|(key, _)| *key);
        counts
    }
}
