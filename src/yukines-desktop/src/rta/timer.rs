//! Phase 3A: single-owner RTA timer state machine.
//!
//! Real Time is derived from a monotonic `Instant` (start instant minus paused
//! durations) and never from display FPS, frame counts or sleep loops.
//! Emulation Time is derived from accumulated simulated frames using the
//! core's exact NTSC / PAL / Dendy clock ratios (integer arithmetic, no
//! per-frame floating-point accumulation). A lightweight `TimerSnapshot` is
//! published to the OSD; there is no global mutable timer and no polling
//! thread.

use super::history::RunRecord;
use super::session::{RaceEvent, RaceEventKind};
use super::splits::{SplitPlan, SplitRecord, TIMER_RULES_VERSION};
use super::timer_commands::{TimerCommand, TimerEvent, TimerState, TimerTriggerSource, TimingMethod};
use super::timer_config::{AutoStartMode, TimerConfig};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Injectable monotonic clock for deterministic tests.
pub trait TimeSource {
    fn now(&self) -> Instant;
}

#[derive(Default, Clone, Copy)]
pub struct SystemTimeSource;

impl TimeSource for SystemTimeSource {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Deterministic clock whose handle can be advanced from a test without sleeping.
#[derive(Clone)]
pub struct ManualTimeSource {
    now: Arc<Mutex<Instant>>,
}

impl Default for ManualTimeSource {
    fn default() -> Self {
        Self::new()
    }
}

impl ManualTimeSource {
    pub fn new() -> Self {
        Self {
            now: Arc::new(Mutex::new(Instant::now())),
        }
    }

    pub fn advance(&self, delta: Duration) {
        let mut guard = self.now.lock().expect("manual clock poisoned");
        *guard += delta;
    }

    pub fn set(&self, now: Instant) {
        let mut guard = self.now.lock().expect("manual clock poisoned");
        *guard = now;
    }
}

impl TimeSource for ManualTimeSource {
    fn now(&self) -> Instant {
        *self.now.lock().expect("manual clock poisoned")
    }
}

/// Exact frame duration in milliseconds from the core's clock parameters:
/// NTSC = 655171 / 39375000 s/frame, PAL & Dendy = 1003 / 50157 s/frame.
/// The latter is the exact rational of `HostSession::target_fps()`'s
/// 50.0069789081886 Hz. Computed once per snapshot in integer arithmetic.
pub fn emulation_frames_to_ms(frames: u64, pal_or_dendy: bool) -> i128 {
    let (num, den): (i128, i128) = if pal_or_dendy {
        (1003, 50_157)
    } else {
        (655_171, 39_375_000)
    };
    (frames as i128) * num * 1000 / den
}

/// Read-only snapshot consumed by the OSD, history and future integrations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerSnapshot {
    pub state: TimerState,
    pub timing_method: TimingMethod,
    pub visible: bool,
    pub visual_pause: bool,
    pub real_time_ms: i128,
    pub display_real_time_ms: i128,
    pub emulation_time_ms: i128,
    pub display_emulation_time_ms: i128,
    pub total_frames: u64,
    pub display_total_frames: u64,
    pub lag_frames: u64,
    pub display_lag_frames: u64,
    pub non_lag_frames: u64,
    pub splits: Vec<SplitRecord>,
    pub completed_splits: usize,
    pub skipped_splits: usize,
    pub pb_ms: Option<i128>,
    pub is_pb: bool,
    pub anomaly_count: usize,
    pub rta_mode: bool,
    pub rom_crc32: Option<u32>,
    pub last_source: TimerTriggerSource,
}

impl Default for TimerSnapshot {
    fn default() -> Self {
        Self {
            state: TimerState::Idle,
            timing_method: TimingMethod::RealTime,
            visible: true,
            visual_pause: false,
            real_time_ms: 0,
            display_real_time_ms: 0,
            emulation_time_ms: 0,
            display_emulation_time_ms: 0,
            total_frames: 0,
            display_total_frames: 0,
            lag_frames: 0,
            display_lag_frames: 0,
            non_lag_frames: 0,
            splits: Vec::new(),
            completed_splits: 0,
            skipped_splits: 0,
            pb_ms: None,
            is_pb: false,
            anomaly_count: 0,
            rta_mode: false,
            rom_crc32: None,
            last_source: TimerTriggerSource::System,
        }
    }
}

impl TimerSnapshot {
    /// Final results always use the live clocks, even with the HUD frozen.
    pub fn selected_time_ms(&self) -> i128 {
        match self.timing_method {
            TimingMethod::RealTime => self.real_time_ms,
            TimingMethod::EmulationTime => self.emulation_time_ms,
        }
    }
}

#[derive(Clone, Copy)]
struct TimerReading {
    real_ms: i128,
    emulation_ms: i128,
    total_frames: u64,
    lag_frames: u64,
}

/// The single owner of racing timer state.
pub struct RtaTimer<T: TimeSource = SystemTimeSource> {
    cfg: TimerConfig,
    time: T,
    state: TimerState,
    visible: bool,
    frozen_display: Option<TimerReading>,
    run_offset_ms: i64,
    start_instant: Option<Instant>,
    paused_total: Duration,
    pause_start: Option<Instant>,
    finished_real_ms: Option<i128>,
    emulation_frames: u64,
    lag_frames: u64,
    total_frames: u64,
    last_emulator_frame: Option<u64>,
    last_emulator_lag: Option<u64>,
    suppress_until_frame: Option<u64>,
    rewind_origin: Option<u64>,
    split_plan: SplitPlan,
    splits: Vec<SplitRecord>,
    skipped_splits: usize,
    last_split_real_ms: i128,
    last_split_emulation_frames: u64,
    last_split_frames: u64,
    last_split_lag: u64,
    events: Vec<TimerEvent>,
    last_source: TimerTriggerSource,
    started_on: Option<String>,
    pb_ms: Option<i128>,
    rta_mode: bool,
    rom_crc32: Option<u32>,
    pal_or_dendy: bool,
    anomaly_count: usize,
}

impl Default for RtaTimer<SystemTimeSource> {
    fn default() -> Self {
        Self::new(TimerConfig::default(), SystemTimeSource)
    }
}

impl<T: TimeSource> RtaTimer<T> {
    pub fn new(cfg: TimerConfig, time: T) -> Self {
        Self {
            cfg,
            time,
            state: TimerState::Idle,
            visible: true,
            frozen_display: None,
            run_offset_ms: 0,
            start_instant: None,
            paused_total: Duration::ZERO,
            pause_start: None,
            finished_real_ms: None,
            emulation_frames: 0,
            lag_frames: 0,
            total_frames: 0,
            last_emulator_frame: None,
            last_emulator_lag: None,
            suppress_until_frame: None,
            rewind_origin: None,
            split_plan: SplitPlan::default(),
            splits: Vec::new(),
            skipped_splits: 0,
            last_split_real_ms: 0,
            last_split_emulation_frames: 0,
            last_split_frames: 0,
            last_split_lag: 0,
            events: Vec::new(),
            last_source: TimerTriggerSource::System,
            started_on: None,
            pb_ms: None,
            rta_mode: false,
            rom_crc32: None,
            pal_or_dendy: false,
            anomaly_count: 0,
        }
    }

    pub fn time_source(&self) -> &T {
        &self.time
    }

    pub fn state(&self) -> TimerState {
        self.state
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn config(&self) -> &TimerConfig {
        &self.cfg
    }

    pub fn set_config(&mut self, cfg: TimerConfig) {
        if self.cfg.enabled && !cfg.enabled {
            self.reset_state(TimerTriggerSource::System);
        }
        if self.cfg.timing_method != cfg.timing_method {
            self.pb_ms = None;
        }
        self.cfg = cfg;
    }

    pub fn set_split_plan(&mut self, plan: SplitPlan) {
        self.split_plan = plan;
    }

    pub fn split_plan(&self) -> &SplitPlan {
        &self.split_plan
    }

    pub fn set_media_context(&mut self, rta_mode: bool, rom_crc32: Option<u32>, pal_or_dendy: bool) {
        self.rta_mode = rta_mode;
        self.rom_crc32 = rom_crc32;
        self.pal_or_dendy = pal_or_dendy;
    }

    pub fn set_personal_best(&mut self, pb_ms: Option<i128>) {
        self.pb_ms = pb_ms;
    }

    pub fn set_anomaly_count(&mut self, count: usize) {
        self.anomaly_count = count;
    }

    pub fn drain_events(&mut self) -> Vec<TimerEvent> {
        std::mem::take(&mut self.events)
    }

    fn emit(&mut self, event: TimerEvent) {
        self.events.push(event);
    }

    fn real_time_ms(&self, now: Instant) -> i128 {
        if let Some(fixed) = self.finished_real_ms {
            return fixed;
        }
        let Some(start) = self.start_instant else {
            return i128::from(self.cfg.start_offset_ms);
        };
        let end = self.pause_start.unwrap_or(now);
        let elapsed = end.saturating_duration_since(start).saturating_sub(self.paused_total);
        elapsed.as_millis() as i128 + i128::from(self.run_offset_ms)
    }

    fn reading(&self, now: Instant) -> TimerReading {
        TimerReading {
            real_ms: self.real_time_ms(now),
            emulation_ms: emulation_frames_to_ms(self.emulation_frames, self.pal_or_dendy),
            total_frames: self.total_frames,
            lag_frames: self.lag_frames,
        }
    }

    fn transition(&mut self, to: TimerState, now: Instant, source: TimerTriggerSource) {
        let from = self.state;
        if from == to {
            return;
        }
        self.state = to;
        if to == TimerState::Finished {
            self.finished_real_ms = Some(self.real_time_ms(now));
            self.pause_start = None;
        }
        self.emit(TimerEvent::StateChanged { from, to, source });
    }

    fn begin_run(&mut self, now: Instant, source: TimerTriggerSource) {
        self.start_instant = Some(now);
        self.run_offset_ms = self.cfg.start_offset_ms;
        self.paused_total = Duration::ZERO;
        self.pause_start = None;
        self.finished_real_ms = None;
        self.emulation_frames = 0;
        self.lag_frames = 0;
        self.total_frames = 0;
        self.last_emulator_frame = None;
        self.last_emulator_lag = None;
        self.suppress_until_frame = None;
        self.rewind_origin = None;
        self.splits.clear();
        self.skipped_splits = 0;
        self.last_split_real_ms = 0;
        self.last_split_emulation_frames = 0;
        self.last_split_frames = 0;
        self.last_split_lag = 0;
        self.frozen_display = None;
        self.started_on = Some(utc_stamp());
        self.last_source = source;
        let to = if self.cfg.start_offset_ms < 0 {
            TimerState::Countdown
        } else {
            TimerState::Running
        };
        self.transition(to, now, source);
    }

    /// Executes a command with the timestamp of the trigger itself, before any
    /// display refresh. Returns the primary emitted event, if any.
    pub fn execute(
        &mut self,
        command: TimerCommand,
        source: TimerTriggerSource,
    ) -> Option<TimerEvent> {
        let now = self.time.now();
        let before = self.events.len();
        self.last_source = source;
        match command {
            TimerCommand::Start | TimerCommand::StartOrSplit
                if matches!(self.state, TimerState::Idle | TimerState::Finished) =>
            {
                // Starting after a finished run begins a fresh attempt without
                // requiring a separate reset shortcut.
                if self.state == TimerState::Finished {
                    self.reset_state(source);
                }
                self.begin_run(now, source);
            }
            TimerCommand::Start if self.state == TimerState::Countdown => {
                // Skip the remaining countdown.
                self.start_instant = Some(now);
                self.paused_total = Duration::ZERO;
                self.run_offset_ms = 0;
                self.transition(TimerState::Running, now, source);
            }
            TimerCommand::StartOrSplit | TimerCommand::Split
                if self.state == TimerState::Running =>
            {
                self.record_split(source, now);
            }
            TimerCommand::Pause
                if matches!(self.state, TimerState::Running | TimerState::Countdown) =>
            {
                self.pause_start = Some(now);
                self.transition(TimerState::Paused, now, source);
            }
            TimerCommand::Resume if self.state == TimerState::Paused => {
                if let Some(at) = self.pause_start.take() {
                    self.paused_total += now.saturating_duration_since(at);
                }
                let to = if self.real_time_ms(now) < 0 {
                    TimerState::Countdown
                } else {
                    TimerState::Running
                };
                self.transition(to, now, source);
            }
            TimerCommand::TogglePause => match self.state {
                TimerState::Running | TimerState::Countdown => {
                    return self.execute(TimerCommand::Pause, source);
                }
                TimerState::Paused => {
                    return self.execute(TimerCommand::Resume, source);
                }
                _ => {}
            },
            TimerCommand::Finish
                if matches!(
                    self.state,
                    TimerState::Running | TimerState::Countdown | TimerState::Paused
                ) =>
            {
                self.transition(TimerState::Finished, now, source);
                self.emit(TimerEvent::Finished { source });
            }
            TimerCommand::Reset => {
                self.reset_state(source);
                self.emit(TimerEvent::Reset { source });
            }
            TimerCommand::UndoSplit => self.undo_split(source),
            TimerCommand::SkipSplit => self.skip_split(source, now),
            TimerCommand::VisualPause => {
                self.frozen_display = self.frozen_display.is_none().then(|| self.reading(now));
                self.emit(TimerEvent::VisualPauseChanged {
                    frozen: self.frozen_display.is_some(),
                });
            }
            TimerCommand::ToggleVisibility => {
                self.visible = !self.visible;
                self.emit(TimerEvent::VisibilityChanged {
                    visible: self.visible,
                });
            }
            TimerCommand::CycleTimingMethod => {
                self.cfg.timing_method = self.cfg.timing_method.next();
                self.pb_ms = None;
                self.emit(TimerEvent::TimingMethodChanged {
                    method: self.cfg.timing_method,
                });
            }
            _ => {}
        }
        self.events.get(before).cloned()
    }

    fn reset_state(&mut self, source: TimerTriggerSource) {
        let from = self.state;
        self.state = TimerState::Idle;
        self.start_instant = None;
        self.paused_total = Duration::ZERO;
        self.pause_start = None;
        self.finished_real_ms = None;
        self.emulation_frames = 0;
        self.lag_frames = 0;
        self.total_frames = 0;
        self.last_emulator_frame = None;
        self.last_emulator_lag = None;
        self.suppress_until_frame = None;
        self.rewind_origin = None;
        self.splits.clear();
        self.skipped_splits = 0;
        self.frozen_display = None;
        self.started_on = None;
        self.last_source = source;
        if from != TimerState::Idle {
            self.emit(TimerEvent::StateChanged {
                from,
                to: TimerState::Idle,
                source,
            });
        }
    }

    fn record_split(&mut self, source: TimerTriggerSource, now: Instant) {
        let real_ms = self.real_time_ms(now);
        let index = self.splits.len();
        let record = SplitRecord {
            index,
            name: self.split_plan.name_for(index),
            cumulative_real_ms: real_ms,
            cumulative_emulation_ms: emulation_frames_to_ms(self.emulation_frames, self.pal_or_dendy),
            split_real_ms: real_ms - self.last_split_real_ms,
            split_emulation_ms: emulation_frames_to_ms(
                self.emulation_frames.saturating_sub(self.last_split_emulation_frames),
                self.pal_or_dendy,
            ),
            cumulative_frames: self.total_frames,
            split_frames: self.total_frames.saturating_sub(self.last_split_frames),
            lag_frames: self.lag_frames.saturating_sub(self.last_split_lag),
            skipped: false,
            source,
        };
        self.last_split_real_ms = real_ms;
        self.last_split_emulation_frames = self.emulation_frames;
        self.last_split_frames = self.total_frames;
        self.last_split_lag = self.lag_frames;
        self.splits.push(record);
        self.emit(TimerEvent::SplitRecorded { index, source });
        if self.split_plan.is_last(index) {
            self.transition(TimerState::Finished, now, source);
            self.emit(TimerEvent::Finished { source });
        }
    }

    fn undo_split(&mut self, source: TimerTriggerSource) {
        let Some(removed) = self.splits.pop() else {
            return;
        };
        if removed.skipped {
            self.skipped_splits = self.skipped_splits.saturating_sub(1);
        } else {
            let last = self.splits.last();
            self.last_split_real_ms = last.map_or(0, |s| s.cumulative_real_ms);
            self.last_split_frames = last.map_or(0, |s| s.cumulative_frames);
            self.last_split_emulation_frames = self.last_split_frames;
            self.last_split_lag = last.map_or(0, |s| s.lag_frames);
        }
        self.emit(TimerEvent::SplitUndone {
            index: removed.index,
            source,
        });
    }

    fn skip_split(&mut self, source: TimerTriggerSource, now: Instant) {
        if self.split_plan.mode != super::splits::SplitPlanMode::Preset
            || self.state != TimerState::Running
        {
            return;
        }
        let index = self.splits.len();
        let real_ms = self.real_time_ms(now);
        self.splits.push(SplitRecord {
            index,
            name: self.split_plan.name_for(index),
            cumulative_real_ms: real_ms,
            cumulative_emulation_ms: emulation_frames_to_ms(self.emulation_frames, self.pal_or_dendy),
            // A skipped split never produces a zero-time personal best segment.
            split_real_ms: -1,
            split_emulation_ms: -1,
            cumulative_frames: self.total_frames,
            split_frames: 0,
            lag_frames: 0,
            skipped: true,
            source,
        });
        self.skipped_splits += 1;
        self.emit(TimerEvent::SplitSkipped { index, source });
        if self.split_plan.is_last(index) {
            self.transition(TimerState::Finished, now, source);
            self.emit(TimerEvent::Finished { source });
        }
    }

    /// Feeds the monotonic emulator frame counter once per displayed frame.
    /// Rewinds and savestate loads never decrease accumulated counters.
    pub fn on_emulator_frame(&mut self, emulator_frame: u64, lag_count: u64) {
        let previous_frame = self.last_emulator_frame;
        let previous_lag = self.last_emulator_lag;
        if let Some(prev) = previous_frame {
            if emulator_frame < prev {
                self.rewind_origin = Some(prev);
            }
        }
        self.last_emulator_frame = Some(emulator_frame);
        self.last_emulator_lag = Some(lag_count);

        if let Some(until) = self.suppress_until_frame {
            if emulator_frame >= until {
                self.suppress_until_frame = None;
                self.last_emulator_frame = Some(emulator_frame);
                self.last_emulator_lag = Some(lag_count);
            }
            return;
        }
        if self.state != TimerState::Running {
            return;
        }
        let (Some(prev), Some(prev_lag)) = (previous_frame, previous_lag) else {
            return;
        };
        if emulator_frame < prev || lag_count < prev_lag {
            return;
        }
        let frame_delta = emulator_frame - prev;
        let lag_delta = lag_count - prev_lag;
        self.total_frames += frame_delta;
        self.emulation_frames += frame_delta;
        self.lag_frames += lag_delta;
    }

    /// Advances countdown transitions and applies Phase 2 emulator events.
    pub fn tick(&mut self, race_events: &[RaceEvent]) {
        let now = self.time.now();
        if self.state == TimerState::Countdown && self.real_time_ms(now) >= 0 {
            self.transition(TimerState::Running, now, TimerTriggerSource::System);
        }
        for event in race_events {
            self.apply_race_event(event);
        }
    }

    fn apply_race_event(&mut self, event: &RaceEvent) {
        let now = self.time.now();
        let auto_start = if self.cfg.enabled {
            self.cfg.auto_start
        } else {
            AutoStartMode::Manual
        };
        match event.kind {
            RaceEventKind::RomLoaded => {
                if matches!(
                    auto_start,
                    AutoStartMode::OnRomLoaded | AutoStartMode::OnPowerOn
                ) {
                    if self.state != TimerState::Idle {
                        self.reset_state(TimerTriggerSource::Automatic);
                    }
                    self.begin_run(now, TimerTriggerSource::Automatic);
                }
            }
            RaceEventKind::RomClosed => {
                if matches!(
                    self.state,
                    TimerState::Running | TimerState::Countdown | TimerState::Paused
                ) {
                    self.transition(TimerState::Finished, now, TimerTriggerSource::System);
                }
                self.reset_state(TimerTriggerSource::System);
            }
            RaceEventKind::SoftReset | RaceEventKind::HardReset => {
                if auto_start == AutoStartMode::OnReset {
                    // A reset starts a fresh attempt even when the previous
                    // run was still active or had already finished.
                    if self.state != TimerState::Idle {
                        self.reset_state(TimerTriggerSource::Automatic);
                    }
                    self.begin_run(now, TimerTriggerSource::Automatic);
                }
            }
            RaceEventKind::PowerCycle => {
                if matches!(
                    auto_start,
                    AutoStartMode::OnPowerOn | AutoStartMode::OnReset
                ) {
                    if self.state != TimerState::Idle {
                        self.reset_state(TimerTriggerSource::Automatic);
                    }
                    self.begin_run(now, TimerTriggerSource::Automatic);
                }
            }
            RaceEventKind::FirstInput => {
                if auto_start == AutoStartMode::OnFirstInput
                    && self.state == TimerState::Idle
                {
                    self.begin_run(now, TimerTriggerSource::Automatic);
                }
            }
            RaceEventKind::Rewind => {
                // Suppress up to the pre-rewind high-water frame so internal
                // re-simulation is never counted as forward progress.
                let origin = self.rewind_origin.take().or(self.last_emulator_frame);
                if let Some(until) = origin {
                    if self.suppress_until_frame.is_none() {
                        self.suppress_until_frame = Some(until);
                    }
                }
            }
            RaceEventKind::LoadState => {
                // The first frame in the restored timeline is a new baseline.
                self.last_emulator_frame = None;
                self.last_emulator_lag = None;
                self.suppress_until_frame = None;
                self.rewind_origin = None;
            }
            _ => {}
        }
    }

    /// Immutable state for the display layer. VisualPause freezes only the
    /// returned display values; the underlying run keeps accumulating.
    pub fn snapshot(&self) -> TimerSnapshot {
        let current = self.reading(self.time.now());
        let display = self.frozen_display.unwrap_or(current);
        let mut snapshot = TimerSnapshot {
            state: self.state,
            timing_method: self.cfg.timing_method,
            visible: self.visible,
            visual_pause: self.frozen_display.is_some(),
            real_time_ms: current.real_ms,
            display_real_time_ms: display.real_ms,
            emulation_time_ms: current.emulation_ms,
            display_emulation_time_ms: display.emulation_ms,
            total_frames: current.total_frames,
            display_total_frames: display.total_frames,
            lag_frames: current.lag_frames,
            display_lag_frames: display.lag_frames,
            non_lag_frames: self.total_frames.saturating_sub(self.lag_frames),
            splits: self.splits.clone(),
            completed_splits: self.splits.iter().filter(|s| !s.skipped).count(),
            skipped_splits: self.skipped_splits,
            pb_ms: self.pb_ms,
            is_pb: false,
            anomaly_count: self.anomaly_count,
            rta_mode: self.rta_mode,
            rom_crc32: self.rom_crc32,
            last_source: self.last_source,
        };
        let time_ms = snapshot.selected_time_ms();
        snapshot.is_pb = self.state == TimerState::Finished
            && self.rta_mode
            && self.anomaly_count == 0
            && time_ms > 0
            && self.pb_ms.is_none_or(|pb| time_ms < pb);
        snapshot
    }

    /// Builds a history record for a finished or abandoned run.
    pub fn run_record(
        &self,
        game_name: Option<String>,
        region: Option<String>,
        mapper: Option<u16>,
        submapper: Option<u8>,
        anomalies: Vec<String>,
    ) -> RunRecord {
        let now = self.time.now();
        RunRecord {
            game_name,
            rom_crc32: self.rom_crc32,
            checksum_scope: super::history::CHECKSUM_SCOPE.to_string(),
            mapper,
            submapper,
            region,
            emulator_version: env!("CARGO_PKG_VERSION").to_string(),
            started_on: self.started_on.clone(),
            finished_on: Some(utc_stamp()),
            real_time_ms: self.real_time_ms(now),
            emulation_time_ms: emulation_frames_to_ms(self.emulation_frames, self.pal_or_dendy),
            total_frames: self.total_frames,
            lag_frames: self.lag_frames,
            splits: self.splits.clone(),
            completed: self.state == TimerState::Finished,
            practice: !self.rta_mode,
            rta_mode: self.rta_mode,
            timing_method: self.cfg.timing_method,
            rules_version: TIMER_RULES_VERSION,
            anomalies,
        }
    }
}

/// Minimal UTC timestamp for history logs; never used for elapsed timing.
fn utc_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = secs / 86_400;
    let time = secs % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}
