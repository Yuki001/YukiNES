//! Phase 2 + Phase 3 acceptance coverage for the built-in RTA timer.
//!
//! Time is supplied by `ManualTimeSource`, so all state transitions, countdowns,
//! pause deductions and 1h/6h/24h formats are verified deterministically with
//! zero wall-clock sleeps.

use std::path::Path;
use std::time::Duration;
use yukines_desktop::{
    config::Config,
    osd::{self, OsdState, TimerHud},
    rta::{
        history::{RunHistory, RunRecord},
        session::{RaceEvent, RaceEventKind, RaceSession},
        splits::{RunCategory, SplitPlan, SplitPlanMode},
        timer::{emulation_frames_to_ms, ManualTimeSource, RtaTimer, TimerSnapshot},
        timer_commands::{
            action_for_command, command_from_action, TimerCommand, TimerEvent, TimerState,
            TimerTriggerSource, TimingMethod,
        },
        timer_config::{
            AutoStartMode, ResetProtection, TimerColors, TimerConfig, TimerFormat, TimerPosition,
            TimerStyle,
        },
        timer_display::{finish_summary_rows, format_time, timer_rows},
    },
    ui::settings::{self, SettingsState},
};
use yukines_tests::TempDirGuard;

fn timer(cfg: TimerConfig) -> (RtaTimer<ManualTimeSource>, ManualTimeSource) {
    let clock = ManualTimeSource::new();
    (RtaTimer::new(cfg, clock.clone()), clock)
}

fn event(kind: RaceEventKind) -> RaceEvent {
    RaceEvent {
        seq: 1,
        frame: 0,
        kind,
        source: TimerTriggerSource::System,
        detail: None,
    }
}

fn advance_frames(timer: &mut RtaTimer<ManualTimeSource>, clock: &ManualTimeSource, frames: u64) {
    let start = timer.snapshot().total_frames;
    timer.on_emulator_frame(start.saturating_sub(1), 0);
    for frame in start + 1..=start + frames {
        clock.advance(Duration::from_millis(16));
        timer.on_emulator_frame(frame, 0);
        timer.tick(&[]);
    }
}

fn make_record(real_ms: i128, anomalies: Vec<&str>, completed: bool, rta_mode: bool) -> RunRecord {
    RunRecord {
        game_name: Some("Mega Man 2".into()),
        rom_crc32: Some(0x1234_5678),
        checksum_scope: "CRC32 over the loaded ROM image".into(),
        mapper: Some(0),
        submapper: None,
        region: Some("Ntsc".into()),
        emulator_version: env!("CARGO_PKG_VERSION").into(),
        started_on: Some("2026-12-26 10:00:00Z".into()),
        finished_on: Some("2026-12-26 10:28:46Z".into()),
        real_time_ms: real_ms,
        emulation_time_ms: real_ms - 100,
        total_frames: 100_000,
        lag_frames: 128,
        splits: Vec::new(),
        completed,
        practice: !rta_mode,
        rta_mode,
        timing_method: TimingMethod::RealTime,
        rules_version: 1,
        anomalies: anomalies.into_iter().map(str::to_string).collect(),
    }
}

// 1–5: core state machine transitions and monotonic Real Time.
#[test]
fn timer_state_transitions_use_monotonic_instant_and_pause_deduction() {
    let (mut t, clock) = timer(TimerConfig {
        enabled: true,
        ..TimerConfig::default()
    });
    assert_eq!(t.state(), TimerState::Idle);
    assert_eq!(t.snapshot().real_time_ms, 0);

    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Running);
    clock.advance(Duration::from_millis(1_250));
    t.tick(&[]);
    assert_eq!(t.snapshot().real_time_ms, 1_250);

    t.execute(TimerCommand::Pause, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Paused);
    clock.advance(Duration::from_secs(30));
    t.tick(&[]);
    assert_eq!(t.snapshot().real_time_ms, 1_250);

    t.execute(TimerCommand::Resume, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Running);
    clock.advance(Duration::from_millis(750));
    t.tick(&[]);
    assert_eq!(t.snapshot().real_time_ms, 2_000);

    // Repeated pause/resume cycles never lose or double-count elapsed time.
    for _ in 0..5 {
        t.execute(TimerCommand::TogglePause, TimerTriggerSource::Keyboard);
        clock.advance(Duration::from_secs(2));
        t.execute(TimerCommand::TogglePause, TimerTriggerSource::Keyboard);
        clock.advance(Duration::from_millis(100));
    }
    t.tick(&[]);
    assert_eq!(t.snapshot().real_time_ms, 2_500);

    t.execute(TimerCommand::Finish, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Finished);
    clock.advance(Duration::from_secs(60));
    assert_eq!(t.snapshot().real_time_ms, 2_500);

    t.execute(TimerCommand::Reset, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Idle);
    assert_eq!(t.snapshot().real_time_ms, 0);
}

// 6–8: negative countdown across zero, positive preset offset, visual pause.
#[test]
fn start_offset_countdown_crosses_zero_and_visual_pause_only_freezes_display() {
    let (mut t, clock) = timer(TimerConfig {
        start_offset_ms: -3_000,
        ..TimerConfig::default()
    });
    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Countdown);
    assert_eq!(t.snapshot().display_real_time_ms, -3_000);
    clock.advance(Duration::from_millis(1_500));
    t.tick(&[]);
    assert_eq!(t.snapshot().display_real_time_ms, -1_500);
    assert_eq!(t.state(), TimerState::Countdown);
    clock.advance(Duration::from_millis(1_500));
    t.tick(&[]);
    assert_eq!(t.state(), TimerState::Running);
    assert_eq!(t.snapshot().display_real_time_ms, 0);

    let (mut p, clock) = timer(TimerConfig {
        start_offset_ms: 10_000,
        ..TimerConfig::default()
    });
    p.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    assert_eq!(p.state(), TimerState::Running);
    assert_eq!(p.snapshot().display_real_time_ms, 10_000);
    p.execute(TimerCommand::Pause, TimerTriggerSource::Menu);
    clock.advance(Duration::from_secs(5));
    p.execute(TimerCommand::Resume, TimerTriggerSource::Menu);
    assert_eq!(p.snapshot().display_real_time_ms, 10_000);

    let (mut v, clock) = timer(TimerConfig::default());
    v.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    clock.advance(Duration::from_millis(4_000));
    v.execute(TimerCommand::VisualPause, TimerTriggerSource::Keyboard);
    assert!(v.snapshot().visual_pause);
    assert_eq!(v.snapshot().display_real_time_ms, 4_000);
    clock.advance(Duration::from_secs(10));
    v.tick(&[]);
    // Display is frozen but the real timer continues accumulating.
    assert_eq!(v.snapshot().display_real_time_ms, 4_000);
    v.execute(TimerCommand::VisualPause, TimerTriggerSource::Keyboard);
    assert!(!v.snapshot().visual_pause);
    assert_eq!(v.snapshot().display_real_time_ms, 14_000);
    assert_eq!(v.state(), TimerState::Running);
}

#[test]
fn finish_applies_the_start_offset_once_and_rejects_nonpositive_bests() {
    for offset in [-3_000, 10_000] {
        let (mut t, clock) = timer(TimerConfig {
            enabled: true,
            start_offset_ms: offset,
            ..TimerConfig::default()
        });
        t.set_media_context(true, Some(1), false);
        t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
        clock.advance(Duration::from_secs(8));
        t.tick(&[]);
        t.execute(TimerCommand::Finish, TimerTriggerSource::Keyboard);
        clock.advance(Duration::from_secs(3));
        let expected = 8_000 + i128::from(offset);
        let snapshot = t.snapshot();
        let record = t.run_record(None, None, None, None, Vec::new());
        assert_eq!(snapshot.display_real_time_ms, expected);
        assert_eq!(snapshot.real_time_ms, expected);
        assert_eq!(record.real_time_ms, expected);
    }

    let (mut countdown, clock) = timer(TimerConfig {
        enabled: true,
        start_offset_ms: -3_000,
        ..TimerConfig::default()
    });
    countdown.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    clock.advance(Duration::from_secs(1));
    countdown.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    assert_eq!(countdown.snapshot().real_time_ms, 0);
    countdown.execute(TimerCommand::Reset, TimerTriggerSource::Keyboard);
    countdown.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    assert_eq!(countdown.snapshot().real_time_ms, -3_000);

    let mut history = RunHistory::default();
    for time in [-1_000, 0] {
        let record = make_record(time, Vec::new(), true, true);
        assert!(!history.add(record.clone()));
        assert!(history.personal_best(&record.category()).is_none());
    }
    let mut record = make_record(100, Vec::new(), true, true);
    record.timing_method = TimingMethod::EmulationTime;
    assert!(!history.add(record));
}

#[test]
fn visual_pause_freezes_both_clocks_and_frames_but_results_use_live_selected_time() {
    let mut cfg = TimerConfig {
        enabled: true,
        style: TimerStyle::Advanced,
        ..TimerConfig::default()
    };
    let (mut t, clock) = timer(cfg.clone());
    t.set_media_context(true, Some(1), false);
    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    t.on_emulator_frame(0, 0);
    t.on_emulator_frame(60, 2);
    clock.advance(Duration::from_secs(3));
    t.execute(TimerCommand::VisualPause, TimerTriggerSource::Keyboard);
    let frozen = timer_rows(&t.snapshot(), &cfg);
    clock.advance(Duration::from_secs(6));
    t.on_emulator_frame(120, 7);
    assert_eq!(timer_rows(&t.snapshot(), &cfg), frozen);

    cfg.timing_method = TimingMethod::EmulationTime;
    t.set_config(cfg.clone());
    let expected = emulation_frames_to_ms(120, false);
    t.set_personal_best(Some(expected + 1));
    t.execute(TimerCommand::Finish, TimerTriggerSource::Keyboard);
    let snapshot = t.snapshot();
    assert_eq!(snapshot.timing_method, TimingMethod::EmulationTime);
    assert_eq!(snapshot.display_real_time_ms, 3_000);
    assert_eq!(snapshot.display_emulation_time_ms, emulation_frames_to_ms(60, false));
    assert_eq!(snapshot.selected_time_ms(), expected);
    assert!(snapshot.is_pb);
    let record = t.run_record(None, None, None, None, Vec::new());
    assert_eq!(record.time_for(record.timing_method), expected);
    assert_eq!(record.real_time_ms, 9_000);
    assert_eq!(record.total_frames, 120);
    let summary = finish_summary_rows(&snapshot, "");
    assert!(summary[0].contains(&format_time(expected, TimerFormat::HhMmSsMmm, true, true)));
    t.set_personal_best(Some(expected - 250));
    let slower = t.snapshot();
    assert!(!slower.is_pb);
    assert!(finish_summary_rows(&slower, "")[1].contains("+00:00:00.250"));

    cfg.format = TimerFormat::Frames;
    let advanced = timer_rows(&snapshot, &cfg);
    assert!(advanced[0].0.contains("60 F"));
    assert!(advanced[1].0.starts_with("RTA "));
    cfg.style = TimerStyle::Classic;
    assert!(timer_rows(&snapshot, &cfg)[0].0.contains("60 F"));
    t.execute(TimerCommand::VisualPause, TimerTriggerSource::Keyboard);
    assert!(timer_rows(&t.snapshot(), &cfg)[0].0.contains("120 F"));
}

// 10 + 1h/6h/24h deterministic checks: exact duration and no drift.
#[test]
fn long_durations_format_past_24_hours_without_wrap_or_drift() {
    assert_eq!(format_time(0, TimerFormat::HhMmSsMmm, false, true), "00:00:00.000");
    assert_eq!(format_time(3_600_000, TimerFormat::HhMmSsMmm, false, true), "01:00:00.000");
    assert_eq!(format_time(21_600_000, TimerFormat::HhMmSsMmm, false, true), "06:00:00.000");
    assert_eq!(
        format_time(86_400_000, TimerFormat::HhMmSsMmm, false, true),
        "24:00:00.000"
    );
    assert_eq!(
        format_time(90_061_234, TimerFormat::HhMmSsMmm, true, true),
        "25:01:01.234"
    );
    assert_eq!(format_time(3_600_000, TimerFormat::MmSsMmm, false, true), "60:00.000");
    assert_eq!(format_time(1_234, TimerFormat::HhMmSsCc, false, true), "00:00:01.23");
    assert_eq!(format_time(1_234, TimerFormat::HhMmSs, false, false), "00:00:01");
    assert_eq!(format_time(-2_500, TimerFormat::HhMmSsMmm, false, true), "-00:00:02.500");

    for (label, hours) in [("1h", 1u64), ("6h", 6), ("24h", 24)] {
        let (mut t, clock) = timer(TimerConfig::default());
        t.execute(TimerCommand::Start, TimerTriggerSource::System);
        let millis = (hours * 3_600_000) as i64;
        // Split the advance into realistic 16 ms steps to verify zero drift.
        let steps = millis / 16;
        for _ in 0..steps {
            clock.advance(Duration::from_millis(16));
        }
        clock.advance(Duration::from_millis((millis % 16) as u64));
        t.tick(&[]);
        assert_eq!(t.snapshot().real_time_ms, millis as i128, "clock drift at {label}");
        assert_eq!(
            format_time(t.snapshot().display_real_time_ms, TimerFormat::HhMmSsMmm, false, true),
            format!("{hours:02}:00:00.000"),
            "format mismatch at {label}"
        );
        // Pause deduction stays exact after a long run.
        t.execute(TimerCommand::Pause, TimerTriggerSource::System);
        clock.advance(Duration::from_secs(99));
        t.execute(TimerCommand::Resume, TimerTriggerSource::System);
        assert_eq!(t.snapshot().real_time_ms, millis as i128, "pause drift at {label}");
    }
}

// 11–13 + 18: Real Time unaffected by fast/slow/emulator pause/skipped preview frames.
#[test]
fn real_time_is_independent_of_emulation_rate_and_preview_skips() {
    let (mut t, clock) = timer(TimerConfig::default());
    t.set_media_context(true, Some(0), true); // PAL/Dendy
    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    t.on_emulator_frame(0, 0);
    let mut frame = 0;
    let mut expected_ms = 0;
    for step in 0..100 {
        // Simulate variable display cadence, fast-forward and preview skips.
        let interval = if step % 3 == 0 { 33 } else { 8 };
        clock.advance(Duration::from_millis(interval));
        expected_ms += interval;
        let delta = if step % 5 == 0 { 4 } else { 1 };
        frame += delta;
        t.on_emulator_frame(frame, 0);
        t.tick(&[]);
    }
    let snap = t.snapshot();
    assert_eq!(snap.total_frames, frame);
    assert_eq!(snap.emulation_time_ms, emulation_frames_to_ms(frame, true));
    assert_eq!(snap.real_time_ms, expected_ms as i128);
    // Pausing the emulator does not stop the timer; no frames are added.
    clock.advance(Duration::from_secs(12));
    t.tick(&[]);
    assert_eq!(t.snapshot().total_frames, frame);
    assert_eq!(t.snapshot().real_time_ms, snap.real_time_ms + 12_000);
}

// 5 + 14–17: NTSC/PAL/Dendy exact frame conversion, no rollback on load/rewind/reset.
#[test]
fn emulation_time_uses_core_clock_ratios_and_never_rolls_back() {
    // Exact core clock ratios: 39375 NTSC frames = 655.171 s, 50157 PAL/Dendy frames = 1003 s.
    assert_eq!(emulation_frames_to_ms(39_375, false), 655_171);
    assert_eq!(emulation_frames_to_ms(50_157, true), 1_003_000);
    let (mut t, clock) = timer(TimerConfig::default());
    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    advance_frames(&mut t, &clock, 20);
    let before = t.snapshot();
    assert_eq!(before.total_frames, 20);
    assert_eq!(before.non_lag_frames, 20);

    // Rewind suppresses the re-simulation range without double counting.
    t.tick(&[event(RaceEventKind::Rewind)]);
    t.on_emulator_frame(3, 0);
    assert_eq!(t.snapshot().total_frames, 20);
    assert_eq!(t.snapshot().real_time_ms, before.real_time_ms);
    for frame in 4..=19 {
        t.on_emulator_frame(frame, 0);
    }
    assert_eq!(t.snapshot().total_frames, 20);
    clock.advance(Duration::from_millis(32));
    t.on_emulator_frame(22, 0); // resync after re-simulation
    t.on_emulator_frame(23, 1);
    t.tick(&[]);
    assert_eq!(t.snapshot().total_frames, 21);
    assert_eq!(t.snapshot().lag_frames, 1);
    assert_eq!(t.snapshot().non_lag_frames, 20);

    // LoadState arrives before the restored frame. Neither a backward nor
    // a forward jump may roll back or artificially increase the counters.
    for restored in [3, 2_000] {
        t.tick(&[event(RaceEventKind::Rewind)]);
        t.tick(&[event(RaceEventKind::LoadState)]);
        let before_load = t.snapshot();
        t.on_emulator_frame(restored, restored / 2);
        assert_eq!(t.snapshot().total_frames, before_load.total_frames);
        assert_eq!(t.snapshot().lag_frames, before_load.lag_frames);
        assert_eq!(t.snapshot().real_time_ms, before_load.real_time_ms);
        t.on_emulator_frame(restored + 1, restored / 2 + 1);
        assert_eq!(t.snapshot().total_frames, before_load.total_frames + 1);
        assert_eq!(t.snapshot().lag_frames, before_load.lag_frames + 1);
    }

    // Soft/hard/power-cycle keep running state by default.
    for kind in [RaceEventKind::SoftReset, RaceEventKind::HardReset, RaceEventKind::PowerCycle] {
        t.tick(&[event(kind)]);
        assert_eq!(t.state(), TimerState::Running);
    }
    // Timer reset clears run data but never affects the emulator clock.
    t.execute(TimerCommand::Reset, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Idle);
    assert_eq!(t.snapshot().total_frames, 0);
}

// 9, 19–22, 23: manual splits, undo, skip, last split finishes, source tracking.
#[test]
fn manual_splits_undo_skip_and_preset_finish_work_correctly() {
    let (mut t, clock) = timer(TimerConfig::default());
    t.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Running);
    clock.advance(Duration::from_millis(1_000));
    advance_frames(&mut t, &clock, 10);
    t.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Gamepad);
    assert_eq!(t.snapshot().splits.len(), 1);
    assert_eq!(t.snapshot().splits[0].source, TimerTriggerSource::Gamepad);
    assert_eq!(t.snapshot().splits[0].split_real_ms, 1_160);

    clock.advance(Duration::from_millis(2_000));
    t.execute(TimerCommand::UndoSplit, TimerTriggerSource::Menu);
    assert_eq!(t.snapshot().splits.len(), 0);
    t.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Keyboard);
    assert_eq!(t.snapshot().splits.len(), 1);

    let plan = SplitPlan {
        mode: SplitPlanMode::Preset,
        names: vec!["Stage 1".into(), "Stage 2".into(), "Stage 3".into()],
    };
    let (mut p, clock) = timer(TimerConfig::default());
    p.set_split_plan(plan.clone());
    assert_eq!(plan.name_for(0), "Stage 1");
    assert!(plan.is_last(2));
    p.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    p.execute(TimerCommand::SkipSplit, TimerTriggerSource::Keyboard);
    assert_eq!(p.snapshot().splits.len(), 1);
    assert!(p.snapshot().splits[0].skipped);
    assert_eq!(p.snapshot().splits[0].split_real_ms, -1);
    assert_eq!(p.snapshot().completed_splits, 0);
    assert_eq!(p.snapshot().skipped_splits, 1);
    p.execute(TimerCommand::UndoSplit, TimerTriggerSource::Keyboard);
    assert_eq!(p.snapshot().splits.len(), 0);
    assert_eq!(p.snapshot().skipped_splits, 0);

    clock.advance(Duration::from_millis(500));
    p.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Keyboard);
    clock.advance(Duration::from_millis(500));
    p.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Keyboard);
    assert_eq!(p.state(), TimerState::Running);
    clock.advance(Duration::from_millis(500));
    p.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Keyboard);
    assert_eq!(p.state(), TimerState::Finished);
    assert_eq!(p.snapshot().completed_splits, 3);
    assert!(p.drain_events().iter().any(|e| matches!(e, TimerEvent::Finished { .. })));
}

// 16–17, 24: automatic start modes and shortcut conflict/default mapping.
#[test]
fn auto_start_modes_and_shortcut_defaults_are_consistent_and_conflict_free() {
    for mode in [
        AutoStartMode::OnRomLoaded,
        AutoStartMode::OnPowerOn,
        AutoStartMode::OnReset,
        AutoStartMode::OnFirstInput,
    ] {
        let (mut t, _) = timer(TimerConfig {
            auto_start: mode,
            ..TimerConfig::default()
        });
        let trigger = match mode {
            AutoStartMode::OnRomLoaded | AutoStartMode::OnPowerOn => RaceEventKind::RomLoaded,
            AutoStartMode::OnReset => RaceEventKind::SoftReset,
            AutoStartMode::OnFirstInput => RaceEventKind::FirstInput,
            AutoStartMode::Manual => unreachable!(),
        };
        assert_eq!(t.state(), TimerState::Idle, "{mode:?} should wait");
        t.tick(&[event(trigger)]);
        assert_eq!(t.state(), TimerState::Idle, "{mode:?} is disabled");
        let mut cfg = t.config().clone();
        cfg.enabled = true;
        t.set_config(cfg.clone());
        t.tick(&[event(trigger)]);
        assert_eq!(t.state(), TimerState::Running, "{mode:?} should start");
        cfg.enabled = false;
        t.set_config(cfg);
        assert_eq!(t.state(), TimerState::Idle, "{mode:?} should stop");
    }
    // Manual mode ignores all automatic events.
    let (mut manual, _) = timer(TimerConfig {
        enabled: true,
        ..TimerConfig::default()
    });
    for kind in [
        RaceEventKind::RomLoaded,
        RaceEventKind::SoftReset,
        RaceEventKind::FirstInput,
    ] {
        manual.tick(&[event(kind)]);
    }
    assert_eq!(manual.state(), TimerState::Idle);

    let required = [
        "TimerStartOrSplit",
        "TimerTogglePause",
        "TimerReset",
        "TimerUndoSplit",
        "TimerSkipSplit",
        "TimerFinish",
        "TimerToggleVisibility",
        "TimerVisualPause",
        "TimerCycleMode",
    ];
    for action in required {
        assert!(
            settings::SHORTCUT_DEFAULTS.iter().any(|(a, _)| *a == action),
            "missing shortcut default {action}"
        );
        let cmd = command_from_action(action).expect("timer command");
        assert_eq!(action_for_command(cmd), action);
    }
    let keys: Vec<&str> = settings::SHORTCUT_DEFAULTS
        .iter()
        .filter(|(a, _)| a.starts_with("Timer"))
        .map(|(_, k)| *k)
        .collect();
    assert_eq!(keys.len(), required.len());
    for (i, key) in keys.iter().enumerate() {
        assert!(!key.is_empty());
        assert!(!keys[..i].contains(key), "duplicate timer shortcut {key}");
        // A well-formed label is not enough: the key name must actually parse
        // into a backend key code, otherwise the shortcut silently never fires.
        assert!(
            yukines_desktop::input::parse_shortcut(key).is_some_and(|(k, _)| k.is_some()),
            "timer shortcut {key} does not parse to a key code"
        );
    }
    for digit in 1..=9 {
        let legacy = format!("Num{digit}");
        assert_eq!(
            yukines_desktop::input::parse_shortcut(&legacy),
            yukines_desktop::input::parse_shortcut(&format!("D{digit}")),
            "legacy alias {legacy} must match the top-row digit key"
        );
    }
    assert_eq!(
        settings::SHORTCUT_DEFAULTS.len(),
        settings::GENERAL_SHORTCUT_COUNT + settings::SLOT_COUNT * 2
    );
}

#[test]
fn timer_auto_resets_on_reset_shortcut_and_finished_restart() {
    // A finished attempt restarts cleanly with StartOrSplit (no dead Finish state).
    let (mut t, clock) = timer(TimerConfig::default());
    t.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Running);
    clock.advance(Duration::from_millis(1_250));
    t.tick(&[]);
    t.execute(TimerCommand::Finish, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Finished);
    t.execute(TimerCommand::StartOrSplit, TimerTriggerSource::Keyboard);
    assert_eq!(t.state(), TimerState::Running);
    assert_eq!(t.snapshot().display_real_time_ms, 0);
    assert_eq!(t.snapshot().completed_splits, 0);

    // OnReset auto-start resets an active or finished run and begins a new one.
    let (mut reset, _) = timer(TimerConfig {
        enabled: true,
        auto_start: AutoStartMode::OnReset,
        ..TimerConfig::default()
    });
    reset.tick(&[event(RaceEventKind::RomLoaded)]);
    assert_eq!(reset.state(), TimerState::Idle);
    reset.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    assert_eq!(reset.state(), TimerState::Running);
    reset.tick(&[event(RaceEventKind::SoftReset)]);
    assert_eq!(reset.state(), TimerState::Running);
    assert_eq!(reset.snapshot().display_real_time_ms, 0);
    reset.execute(TimerCommand::Finish, TimerTriggerSource::Keyboard);
    reset.tick(&[event(RaceEventKind::HardReset)]);
    assert_eq!(reset.state(), TimerState::Running);
    assert_eq!(reset.snapshot().display_real_time_ms, 0);
}

// 25: config persistence round trip including custom colors.
#[test]
fn timer_config_round_trips_through_config_and_settings() {
    let dir = TempDirGuard::new("timer-config");
    let mut cfg = Config::default();
    let custom = TimerConfig {
        enabled: true,
        style: TimerStyle::Advanced,
        format: TimerFormat::MmSsCc,
        timing_method: TimingMethod::EmulationTime,
        position: TimerPosition::BottomLeft,
        offset_x: -12,
        offset_y: 24,
        scale_percent: 150,
        background_opacity: 30,
        fixed_hours: true,
        show_millis: false,
        show_mode_name: true,
        show_state: true,
        show_background: false,
        show_border: true,
        show_shadow: false,
        show_end_summary: false,
        auto_start: AutoStartMode::OnFirstInput,
        reset_protection: ResetProtection::Confirm,
        start_offset_ms: -5_000,
        colors: TimerColors {
            running: [1, 2, 3, 255],
            ..TimerColors::default()
        },
    };
    custom.write_to_config(&mut cfg);
    let restored = TimerConfig::from_config(&cfg);
    assert_eq!(restored, custom);

    let state = SettingsState::new(&cfg, false, None, dir.path());
    let spec = state.spec();
    assert_eq!(spec.tabs.len(), 8);
    assert_eq!(spec.tabs[settings::TAB_TIMER].title, "Timer");
    assert!(state.setting_count() >= 80);
}

// 26–28: history save/reload, CSV/JSON export, PB eligibility and anomaly isolation.
#[test]
fn history_persists_exports_and_anomalies_never_become_personal_best() {
    let dir = TempDirGuard::new("timer-history");
    let path = RunHistory::path_in(dir.path());
    let category = RunCategory {
        rom_crc32: Some(0x1234_5678),
        rta_mode: true,
        timing_method: TimingMethod::RealTime,
        practice: false,
    };
    let mut history = RunHistory::default();
    assert!(!history.add(make_record(999_000, vec!["LoadState"], true, true)));
    assert!(!history.add(make_record(888_000, Vec::new(), false, true)));
    assert!(!history.add(make_record(777_000, Vec::new(), true, false)));
    assert!(history.add(make_record(1_800_000, Vec::new(), true, true)));
    assert_eq!(
        history.personal_best(&category).map(|r| r.real_time_ms),
        Some(1_800_000)
    );
    // A faster clean official run becomes PB.
    assert!(history.add(make_record(1_200_000, Vec::new(), true, true)));
    assert_eq!(history.personal_best(&category).map(|r| r.real_time_ms), Some(1_200_000));
    // A faster anomalous run is still recorded but must not overwrite PB.
    assert!(!history.add(make_record(500_000, vec!["Rewind"], true, true)));
    assert_eq!(history.personal_best(&category).map(|r| r.real_time_ms), Some(1_200_000));

    history.save(&path).unwrap();
    let reloaded = RunHistory::load(&path);
    assert_eq!(reloaded.records.len(), 6);
    let json_path = dir.path().join("export.json");
    let csv_path = dir.path().join("export.csv");
    reloaded.export_json(&json_path).unwrap();
    reloaded.export_csv(&csv_path).unwrap();
    assert!(std::fs::read_to_string(&json_path).unwrap().contains("Mega Man 2"));
    let csv = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv.starts_with("game_name,rom_crc32,mapper,submapper,region"));
    assert!(csv.contains("LoadState"));
    let mut trimmed = reloaded;
    assert!(trimmed.delete(0).is_some());
    trimmed.clear();
    assert!(trimmed.records.is_empty());
}

// 29–30: Phase 1/2 regression, HUD styles, every 3x3 position, resolution/DPI/tip safety.
#[test]
fn timer_hud_renders_all_styles_positions_and_resolutions_without_overlap() {
    let cfg = TimerConfig::default();
    let (mut t, clock) = timer(TimerConfig {
        enabled: true,
        ..TimerConfig::default()
    });
    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    clock.advance(Duration::from_millis(28_000));
    advance_frames(&mut t, &clock, 1_200);
    let snapshot: TimerSnapshot = t.snapshot();
    for style in [
        TimerStyle::Classic,
        TimerStyle::Compact,
        TimerStyle::Frame,
        TimerStyle::Advanced,
    ] {
        let rows = timer_rows(
            &snapshot,
            &TimerConfig {
                style,
                show_state: true,
                show_mode_name: true,
                ..cfg.clone()
            },
        );
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|(text, _)| !text.is_empty()));
    }
    assert!(finish_summary_rows(&snapshot, "LoadStatex1").iter().any(|r| r.contains("LoadState")));

    let hud = TimerHud {
        rows: timer_rows(&snapshot, &cfg),
        position: TimerPosition::BottomRight.index() as u8,
        offset_x: 0,
        offset_y: 0,
        scale_percent: 100,
        background_opacity: 55,
        show_background: true,
        show_border: true,
        show_shadow: true,
    };
    for (w, h) in [(256, 240), (512, 448), (512, 480), (769, 720)] {
        for position in 0..9u8 {
            let mut state = OsdState {
                enabled: true,
                rta: true,
                show_input: true,
                input_players: 4,
                show_fps: true,
                show_frame_counter: true,
                show_lag_counter: true,
                show_movie_status: true,
                timer: Some(TimerHud {
                    position,
                    ..hud.clone()
                }),
                ..OsdState::default()
            };
            let layout = osd::layout_with_tip(&state, w, h, Some(("Opened Settings", false)));
            assert!(!layout.text.is_empty(), "timer HUD missing at {w}x{h} pos {position}");
            assert!(
                layout.text.iter().all(|t| t.x >= 0 && t.y >= 0 && t.x < w && t.y < h),
                "timer text out of bounds at {w}x{h} pos {position}"
            );
            // Controller widgets stay in the legacy bottom-left anchor.
            state.timer = None;
            let legacy = osd::layout_with_tip(&state, w, h, None);
            let legacy_pads: Vec<_> = legacy.fills
                .iter()
                .filter(|f| f.rgba == [255, 255, 255, 51])
                .map(|f| (f.x, f.y))
                .collect();
            let with_timer = osd::layout_with_tip(
                &OsdState {
                    timer: Some(TimerHud { position, ..hud.clone() }),
                    ..state.clone()
                },
                w,
                h,
                None,
            );
            let pads: Vec<_> = with_timer.fills
                .iter()
                .filter(|f| f.rgba == [255, 255, 255, 51])
                .map(|f| (f.x, f.y))
                .collect();
            assert_eq!(pads, legacy_pads, "timer moved the gamepad HUD at {w}x{h}");
        }
    }
}

#[test]
fn completion_is_consumed_once_for_finish_and_last_split_and_not_on_load() {
    use yukines_desktop::app_session::RtaMediaInfo;

    let mut session = RaceSession::default();
    let media = RtaMediaInfo {
        rom_name: Some("Game A".into()),
        crc32: Some(0x12345678),
        region: Some("Pal".into()),
        mapper: Some(1),
        ..Default::default()
    };
    session.start(Some("12345678".into()), 0);
    let (mut t, clock) = timer(TimerConfig { enabled: true, ..Default::default() });
    t.set_media_context(true, media.crc32, true);
    t.set_split_plan(SplitPlan { mode: SplitPlanMode::Preset, names: vec!["Goal".into()] });
    for command in [TimerCommand::Finish, TimerCommand::Split] {
        t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
        clock.advance(Duration::from_secs(2));
        t.execute(command, TimerTriggerSource::Keyboard);
        let record = session.take_run(&mut t, Some(&media), false).unwrap();
        assert!(record.completed);
        assert_eq!(record.real_time_ms, 2000);
        assert!(session.take_run(&mut t, Some(&media), false).is_none());
        assert!(session.take_run(&mut t, Some(&media), true).is_none());
    }
    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    t.on_emulator_frame(0, 0);
    t.on_emulator_frame(100, 2);
    let load = session.record(RaceEventKind::LoadState, TimerTriggerSource::Menu, 100, None);
    t.tick(&[load]);
    assert!(session.take_run(&mut t, Some(&media), false).is_none());
    let interrupted = session.take_run(&mut t, Some(&media), true).unwrap();
    assert!(!interrupted.completed);
    assert_eq!(interrupted.game_name, media.rom_name);
    assert_eq!(interrupted.rom_crc32, media.crc32);
    assert_eq!(interrupted.emulation_time_ms, emulation_frames_to_ms(100, true));
    assert_eq!(interrupted.anomalies, ["LoadStatex1"]);
}

#[test]
fn split_plan_edits_validate_and_clear_to_free_splits() {
    let dir = TempDirGuard::new("timer-split-settings");
    let mut state = SettingsState::new(&Config::default(), false, None, dir.path());
    state.load_split_example();
    state.apply().unwrap();
    let saved = state.config.text("RtaTimerSplitPlanJson", "").to_owned();
    assert_eq!(SplitPlan::from_json(&saved).unwrap(), SplitPlan::mega_man_example());
    state.model.set_text(settings::ids::TIMER_SPLIT_PLAN_JSON, "{");
    assert!(state.apply().is_err());
    assert_eq!(state.config.text("RtaTimerSplitPlanJson", ""), saved);
    state.model.set_text(settings::ids::TIMER_SPLIT_PLAN_JSON, "");
    state.apply().unwrap();
    let cleared = state.config.text("RtaTimerSplitPlanJson", "");
    assert_eq!(SplitPlan::from_json(cleared).unwrap(), SplitPlan::default());
}

#[test]
fn phase_2_session_log_tracks_anomalies_and_survives_timer_reset() {
    let mut session = RaceSession::default();
    session.start(Some("12345678".into()), 10);
    session.record(RaceEventKind::LoadState, TimerTriggerSource::Menu, 20, None);
    session.record(RaceEventKind::Rewind, TimerTriggerSource::Keyboard, 30, None);
    session.record(RaceEventKind::SaveState, TimerTriggerSource::Menu, 40, None);
    assert_eq!(session.anomaly_count(), 2);
    assert_eq!(
        session.summary_counts(),
        vec![("LoadState", 1), ("Rewind", 1)]
    );
    session.mark_timer_reset();
    assert!(!session.active);
    assert_eq!(session.anomaly_count(), 2, "reset must not erase anomalies");
    session.finish();
    assert_eq!(session.events.len(), 3);
    for frame in 41..600 {
        session.record(RaceEventKind::SaveState, TimerTriggerSource::Menu, frame, None);
    }
    assert_eq!(session.events.len(), 512);
    assert_eq!(session.anomaly_count(), 2);
    assert_eq!(session.summary_counts(), [("LoadState", 1), ("Rewind", 1)]);
    session.start(Some("ABCDEF12".into()), 0);
    assert!(!session.has_anomalies());
}

#[test]
fn timer_disabled_has_zero_hud_impact_and_default_colors_match_spec() {
    let (mut t, clock) = timer(TimerConfig::default());
    t.execute(TimerCommand::Start, TimerTriggerSource::Keyboard);
    clock.advance(Duration::from_secs(5));
    let snapshot = t.snapshot();
    assert!(timer_rows(&snapshot, &TimerConfig::default()).len() == 1);
    assert_eq!(TimerColors::default().idle, [255, 255, 255, 255]);
    assert_eq!(TimerColors::default().countdown, [255, 170, 51, 255]);
    assert_eq!(TimerColors::default().running, [51, 255, 102, 255]);
    assert_eq!(TimerColors::default().paused, [255, 221, 68, 255]);
    assert_eq!(TimerColors::default().finished, [51, 221, 255, 255]);
    assert_eq!(TimerColors::default().warning, [255, 85, 85, 255]);
    assert_eq!(TimerColors::default().personal_best, [255, 215, 0, 255]);
    assert_eq!(TimerColors::parse_hex("#33FF66"), Some([51, 255, 102, 255]));
    assert_eq!(TimerColors::to_hex([51, 255, 102, 255]), "#33FF66");
    assert!(TimerColors::parse_hex("not-a-color").is_none());
    // Mega Man example is purely an editable preset, never auto-installed.
    assert!(SplitPlan::default().names.is_empty());
    assert_eq!(SplitPlan::mega_man_example().names.len(), 13);
    assert_eq!(SplitPlan::from_json(&SplitPlan::mega_man_example().to_json()).unwrap().names.len(), 13);
    assert!(SplitPlan::from_json("{bad json").is_err());
    let _ = Path::new("unused");
}
