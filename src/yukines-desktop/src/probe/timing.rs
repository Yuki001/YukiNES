use crate::desktop_view::DesktopView;
use crate::emu_thread::session_worker::{Engine, SessionWorker};
use crate::probe::avi::movi_packets;
use crate::recording;
use crate::video::readback::OffscreenRecorder;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use yukines_bridge::tools::Palette;
use yukines_bridge::{BootConfig, LiveConfig};
use yukines_desktop::avi_recorder::strict_verify_avi_riff;
use yukines_desktop::config::Config;
use yukines_desktop::input::InputState;
use yukines_desktop::skin::{definition::LoadedSkin, manager};
use yukines_desktop::wav_writer::AudioFormat;
use yukines_native_ui::host::{pump_once, GameWindow, MenuBar};
use yukines_native_ui::sdl_host::{SdlApp, SdlWindow, SdlWindowOptions};
use yukines_native_ui::{pause_bits, MenuSpec, PauseWakeHandle, UiEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    FastForward,
    Unlimited,
    SlowMotion,
    Pause,
    RecordingBackpressure,
}

#[derive(Debug, Clone, Copy)]
struct Case {
    region: u8,
    audio: bool,
    vsync: bool,
    mode: Mode,
    hz: u32,
}

impl Case {
    fn region(self) -> &'static str {
        match self.region {
            1 => "NTSC",
            2 => "PAL",
            _ => "Dendy",
        }
    }

    fn timeout(self) -> Duration {
        match self.mode {
            Mode::Pause => Duration::from_millis(400),
            Mode::RecordingBackpressure => Duration::from_secs(10),
            _ => Duration::from_secs(6),
        }
    }
}

struct Harness<'a> {
    view: DesktopView,
    host: GameWindow,
    sdl: &'a SdlApp,
    window: &'a SdlWindow,
    worker: SessionWorker,
    tx: mpsc::Sender<UiEvent>,
    rx: mpsc::Receiver<UiEvent>,
    rom: PathBuf,
    out: PathBuf,
    measured_hz: Option<f32>,
}

pub fn run(
    rom: &Path,
    out: &Path,
    cases: &mut yukines_desktop::probe_report::Cases,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let mut source = std::fs::File::open(rom).map_err(|e| format!("{rom:?}: {e}"))?;
    let mut digest = Sha256::new();
    std::io::copy(&mut source, &mut digest).map_err(|e| e.to_string())?;
    cases.pass("timing.rom", format!("{:x}", digest.finalize()));
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let report_path = out.join("timing_report.txt");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let artifacts = out.join(format!("run-{timestamp}-{}", std::process::id()));
    std::fs::create_dir(&artifacts).map_err(|e| e.to_string())?;
    let mut report = format!(
        "YukiNES M2 timing probe\nROM: {}\nAVI files: {}\nThe 60/144 Hz rows schedule display attempts at those cadences. VSync uses the actual window monitor.\n",
        rom.display(), artifacts.display()
    );
    let result = run_matrix(rom, artifacts, &mut report, &report_path, cases);
    if let Err(error) = &result {
        let _ = writeln!(report, "\nFAIL: {error}");
    } else {
        report.push_str("\nPASS\n");
    }
    std::fs::write(&report_path, &report).map_err(|e| format!("{}: {e}", report_path.display()))?;
    println!("{}", report_path.display());
    result
}

fn run_matrix(
    rom: &Path,
    out: PathBuf,
    report: &mut String,
    report_path: &Path,
    cases: &mut yukines_desktop::probe_report::Cases,
) -> Result<(), String> {
    let sdl = SdlApp::init()?;
    let window = SdlWindow::create(
        &sdl,
        SdlWindowOptions {
            title: "YukiNES M2 timing probe",
            width: 560,
            height: 460,
            resizable: false,
            hidden: false,
            transparent: false,
            borderless: false,
        },
    )?;
    yukines_native_ui::probe::timing_window(&window)?;
    let menu = MenuBar::build(&MenuSpec { items: Vec::new() })?;
    let (tx, rx) = mpsc::channel();
    let host = GameWindow::attach(window.window()?, &menu, tx.clone())?;
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let mut harness = Harness {
        view: DesktopView::new()?,
        host,
        sdl: &sdl,
        window: &window,
        worker: SessionWorker::start(pause, true, &out)?,
        tx,
        rx,
        rom: std::path::absolute(rom).map_err(|e| e.to_string())?,
        out,
        measured_hz: window.refresh_rate(),
    };
    let _ = writeln!(
        report,
        "Monitor refresh at startup: {:?} Hz",
        harness.measured_hz
    );
    let mut failures = 0usize;
    for hz in [60, 144] {
        for region in 1..=3 {
            for audio in [false, true] {
                for vsync in [false, true] {
                    for mode in [
                        Mode::Normal,
                        Mode::FastForward,
                        Mode::Unlimited,
                        Mode::SlowMotion,
                        Mode::Pause,
                        Mode::RecordingBackpressure,
                    ] {
                        let case = Case {
                            region,
                            audio,
                            vsync,
                            mode,
                            hz,
                        };
                        let id = format!(
                            "timing.{}.{hz}.audio-{audio}.vsync-{vsync}.{mode:?}",
                            case.region()
                        );
                        let result = harness.case(case, report);
                        cases.check(
                            &id,
                            result.is_ok(),
                            result
                                .as_ref()
                                .err()
                                .cloned()
                                .unwrap_or_else(|| format!("{case:?}")),
                        );
                        if let Err(error) = result {
                            failures += 1;
                            let _ = writeln!(report, "  FAILED {case:?}: {error}");
                        }
                        std::fs::write(report_path, &report).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
    }
    let result = harness.record_speed_changes(report);
    cases.check(
        "timing.speed_changes",
        result.is_ok(),
        result
            .as_ref()
            .err()
            .cloned()
            .unwrap_or_else(|| "Matching AVI/WAV PCM at native rate".into()),
    );
    if let Err(error) = result {
        failures += 1;
        let _ = writeln!(report, "  FAILED speed changes: {error}");
    }
    let result = harness.long_skin_run(report);
    cases.check(
        "timing.skin",
        result.is_ok(),
        result
            .as_ref()
            .err()
            .cloned()
            .unwrap_or_else(|| "62s skin and audio restart".into()),
    );
    if let Err(error) = result {
        failures += 1;
        let _ = writeln!(report, "  FAILED long skin / device restart: {error}");
    }
    if failures == 0 {
        Ok(())
    } else {
        Err(format!("{failures} timing scenarios failed"))
    }
}

impl Harness<'_> {
    fn open(&self, case: Case) -> Result<(), String> {
        let rom = self.rom.clone();
        self.worker.pause.set_bits(pause_bits::USER);
        self.worker.set_input(
            InputState {
                fast: matches!(case.mode, Mode::FastForward | Mode::Unlimited),
                slow: case.mode == Mode::SlowMotion,
                ..InputState::default()
            },
            false,
        );
        self.worker.call(move |engine| {
            let mut live = LiveConfig {
                sample_rate: 48_000,
                stereo: true,
                ..LiveConfig::default()
            };
            let mut cfg = Config::default();
            cfg.set("EnableAudio", false);
            if case.mode != Mode::Unlimited {
                cfg.set("FastForwardSpeed", 2);
            }
            cfg.set("FastForwardVolume", 25);
            cfg.set("VideoVSync", case.vsync);
            cfg.set("DynamicRateControl", true);
            engine.configure_audio(&mut live, &cfg);
            if case.audio {
                cfg.set("EnableAudio", true);
                engine.configure_audio(&mut live, &cfg);
            }
            let boot = BootConfig {
                region_mode: case.region,
                ..BootConfig::default()
            };
            engine
                .app
                .open(rom, &boot, live, Palette::default(), false)?;
            engine.after_media_change()
        })?;
        let actual = self
            .worker
            .published
            .lock()
            .expect("frame poisoned")
            .media
            .region
            .clone();
        if !actual.eq_ignore_ascii_case(case.region()) {
            return Err(format!("Expected {}, got {actual}", case.region()));
        }
        Ok(())
    }

    fn case(&mut self, case: Case, report: &mut String) -> Result<(), String> {
        self.open(case)?;
        let (rect, _) = self.host.sync_layout();
        if self.view.skin.is_some() || self.view.layout.target_w == 1 {
            self.view.normal(
                self.host.render_target(),
                rect.w as u32,
                rect.h as u32,
                case.vsync,
            )?;
        } else {
            self.view.resize(rect.w as u32, rect.h as u32, case.vsync)?;
        }
        let mut cfg = Config::default();
        cfg.set("VideoVSync", case.vsync);
        let present_mode = self.view.present_mode();
        self.view.settings(&cfg, false)?;
        if case.mode == Mode::Pause {
            let _ = self.worker.take_stats()?;
            self.worker.call(|engine| {
                engine.advance_limit = Some(8);
                Ok(())
            })?;
            self.worker.pause.clear_bits(pause_bits::USER);
            let warmup = Instant::now();
            while !self.worker.pause.is_paused() && warmup.elapsed() < Duration::from_secs(3) {
                self.pump(None)?;
                self.view.present(&self.worker, false)?;
                self.sdl.delay_precise(2_000_000);
            }
            if !self.worker.pause.is_paused() {
                self.worker.pause.set_bits(pause_bits::USER);
                return Err("Pause scenario could not finish its running warmup".into());
            }
            let (warmup, _) = self.worker.take_stats()?;
            if warmup.completed != 8 {
                return Err(format!(
                    "Pause scenario warmup completed {} of 8 frames",
                    warmup.completed
                ));
            }
        }
        self.view.counters = Default::default();
        let frames = match case.mode {
            Mode::Normal => 90,
            Mode::FastForward => 72,
            Mode::Unlimited => 120,
            Mode::SlowMotion => 32,
            Mode::RecordingBackpressure => 56,
            Mode::Pause => 0,
        };
        let _ = self.worker.take_stats()?;
        let mut recorder = if matches!(
            case.mode,
            Mode::Normal | Mode::SlowMotion | Mode::RecordingBackpressure
        ) {
            let delay = if case.mode == Mode::RecordingBackpressure {
                Duration::from_millis(45)
            } else {
                Duration::ZERO
            };
            let path = self.out.join(format!(
                "{}-{}hz-a{}-v{}-{:?}.avi",
                case.region(),
                case.hz,
                u8::from(case.audio),
                u8::from(case.vsync),
                case.mode
            ));
            Some(recording::start(
                &self.worker,
                path,
                1,
                yukines_desktop::avi_recorder::AviCodec::default(),
                delay,
            )?)
        } else {
            None
        };

        let video_progress = |worker: &SessionWorker| {
            let frame = worker.published.lock().expect("frame poisoned");
            (frame.video_sequence, frame.video_count, frame.revision)
        };
        let (sequence, count, revision) = video_progress(&self.worker);
        if frames > 0 {
            self.worker.call(move |engine| {
                engine.advance_limit = Some(frames);
                Ok(())
            })?;
            self.worker.pause.clear_bits(pause_bits::USER);
        }
        let started = Instant::now();
        let mut next_display = started;
        let period = Duration::from_secs_f64(1.0 / f64::from(case.hz));
        let mut elapsed = Duration::ZERO;
        let simulation = (|| {
            loop {
                self.pump(recorder.as_mut())?;
                let now = Instant::now();
                if now >= next_display {
                    self.view.present(&self.worker, case.mode != Mode::Unlimited)?;
                    next_display = (next_display + period).max(now);
                }
                elapsed = started.elapsed();
                if frames > 0 && self.worker.pause.is_paused() {
                    if case.mode == Mode::Unlimited {
                        self.view.present(&self.worker, false)?;
                    }
                    break;
                }
                if elapsed >= case.timeout() {
                    break;
                }
                self.sdl.delay_precise(900_000);
            }
            Ok::<(), String>(())
        })();
        self.worker.pause.set_bits(pause_bits::USER);
        // Inspect the stop frame before any worker command can flush the preview.
        let stopped = video_progress(&self.worker);
        let recording = recorder
            .map(|recorder| recording::finish(&self.worker, recorder))
            .transpose();
        let (mut stats, audio) = self.worker.take_stats()?;
        let failure = self
            .worker
            .published
            .lock()
            .expect("frame poisoned")
            .error
            .take();
        stats.intervals.sort_unstable_by_key(|frame| frame.elapsed);
        let p95 = stats.intervals.len().checked_sub(1).map(|_| {
            milliseconds(stats.intervals[(stats.intervals.len() * 95).div_ceil(100) - 1].elapsed)
        });
        let (p95_limit, outlier_ms) = if case.region == 1 {
            (18.0, 25)
        } else {
            (21.5, 28)
        };
        let outlier_ms = if case.mode == Mode::SlowMotion {
            outlier_ms * 2
        } else {
            outlier_ms
        };
        let over_limit = stats
            .intervals
            .iter()
            .filter(|frame| frame.elapsed > Duration::from_millis(outlier_ms));
        let outliers = over_limit.clone().count();
        let max_ms = stats
            .intervals
            .last()
            .map(|frame| milliseconds(frame.elapsed));
        let _ = writeln!(report,
            "{} {}Hz audio={} vsync={} mode={present_mode:?} {:?}: elapsed={:.3}s sim={} published={} display_submits={} present_returns={} discontinuities={} producer_waits={} intervals={} waiter={:?} scheduling={:?} p95_ms={p95:?} max_ms={max_ms:?} >{outlier_ms}ms={outliers} audio={audio:?}",
            case.region(), case.hz, case.audio, case.vsync, case.mode, elapsed.as_secs_f64(), stats.completed,
            stats.published, self.view.counters.submissions, self.view.counters.present_returns, stats.core_discontinuities, stats.record_blocked,
            stats.intervals.len(), stats.wait_backend, stats.scheduling);
        if self.view.counters.offscreen > 0 {
            let _ = writeln!(report, "  offscreen={}", self.view.counters.offscreen);
        }
        if case.mode == Mode::Normal {
            // Separate scheduler jitter from the time spent in the core.
            let percentile = |mut times: Vec<Duration>| {
                times.sort_unstable();
                times
                    .len()
                    .checked_sub(1)
                    .map(|_| milliseconds(times[(times.len() * 95).div_ceil(100) - 1]))
            };
            let wake = percentile(
                stats
                    .intervals
                    .iter()
                    .filter_map(|f| f.wake_lateness)
                    .collect(),
            );
            let sim = percentile(stats.intervals.iter().map(|f| f.simulation).collect());
            let _ = writeln!(
                report,
                "  wake_late_p95_ms={wake:?} simulation_p95_ms={sim:?}"
            );
        }
        for frame in over_limit {
            let _ = writeln!(report,
                "  gap ending_frame={} elapsed_ms={:.3} wake_late_ms={:?} start_late_ms={:.3} sim_ms={:.3} previous_post_ms={:.3}",
                frame.ending_frame, milliseconds(frame.elapsed), frame.wake_lateness.map(milliseconds),
                milliseconds(frame.start_lateness), milliseconds(frame.simulation), milliseconds(frame.previous_post_frame));
        }
        if let Ok(Some((accepted, summary))) = &recording {
            let _ = writeln!(
                report,
                "  AVI accepted={accepted} written={} last_seq={} seq_errors={:?}",
                summary.total_frames, summary.last_seq, summary.bad_seq_errors
            );
        }
        simulation?;
        if let Some(error) = failure {
            return Err(error);
        }
        if stats.completed != frames || stats.core_discontinuities != 0 {
            return Err(format!("Expected {frames} consecutive simulation completions"));
        }
        if case.mode == Mode::Unlimited {
            if stats.wait_backend.is_some()
                || stats.published != frames.div_ceil(20)
                || stopped != (sequence + frames, count + frames as usize, revision + frames)
            {
                return Err("Unlimited fast-forward waited or lost the last frame".into());
            }
        } else if stats.published != frames {
            return Err(format!("Expected {frames} published frames"));
        }
        if stats.intervals.len() as u64 != frames.saturating_sub(1) {
            return Err(format!(
                "Expected {} measured intervals for {frames} completions, got {}",
                frames.saturating_sub(1),
                stats.intervals.len()
            ));
        }
        if self.view.counters.submissions == 0
            || self.view.counters.submissions != self.view.counters.present_returns
        {
            return Err(
                "No completed surface presentation or mismatched submit/return counts".into(),
            );
        }
        if let Some((accepted, summary)) = recording? {
            if accepted != frames
                || summary.total_frames != frames
                || summary.last_seq != frames
                || !summary.bad_seq_errors.is_empty()
                || summary.failure_reason.is_some()
                || summary.volumes.is_empty()
            {
                return Err(format!("AVI sequence mismatch: {summary:?}"));
            }
            for volume in &summary.volumes {
                let audit = strict_verify_avi_riff(&volume.path)?;
                if audit.audio != Some(AudioFormat::new(48_000, true)) || audit.audio_frames == 0 {
                    return Err(format!("Missing or invalid AVI PCM: {audit:?}"));
                }
            }
        }
        if case.mode == Mode::RecordingBackpressure && stats.record_blocked == 0 {
            return Err("Slow disk never caused producer backpressure".into());
        }
        if case.mode == Mode::Normal
            && !case.vsync
            && (p95.is_none_or(|p| p >= p95_limit) || outliers != 0)
        {
            return Err(format!(
                "Normal-speed timing exceeds p95 < {p95_limit} ms, zero gaps > {outlier_ms} ms"
            ));
        }
        if matches!(
            case.mode,
            Mode::Normal | Mode::FastForward | Mode::SlowMotion
        ) {
            let expected = (frames - 1) as f64 / if case.region == 1 { 60.1 } else { 50.0 };
            let expected = match case.mode {
                Mode::FastForward => expected / 2.0,
                Mode::SlowMotion => expected * 2.0,
                _ => expected,
            };
            if (elapsed.as_secs_f64() - expected).abs() > expected * 0.22 {
                return Err(format!(
                    "Simulation speed differs from target duration {expected:.3}s"
                ));
            }
        }
        if case.mode == Mode::SlowMotion {
            let expected_ms = if case.region == 1 {
                2000.0 / 60.1
            } else {
                40.0
            };
            let median_ms = milliseconds(stats.intervals[stats.intervals.len() / 2].elapsed);
            let _ = writeln!(
                report,
                "  Slow 50% median_ms={median_ms:.3} target_ms={expected_ms:.3}"
            );
            if (median_ms - expected_ms).abs() > expected_ms * 0.10 || audio.rate_adjustments != 0 {
                return Err("Slow motion cadence or dynamic rate mismatch".into());
            }
        }
        if case.audio && case.mode == Mode::Normal && case.vsync != (audio.rate_adjustments > 0) {
            return Err("Dynamic audio rate did not follow VSync".into());
        }
        if case.audio
            && matches!(
                case.mode,
                Mode::Normal | Mode::FastForward | Mode::Unlimited | Mode::SlowMotion
            )
            && (audio.min_bytes.is_none() || audio.max_bytes == 0)
        {
            return Err("No samples reached the SDL playback stream".into());
        }
        Ok(())
    }

    fn pump(&self, recorder: Option<&mut OffscreenRecorder>) -> Result<(), String> {
        let mut events = Vec::new();
        pump_once(self.sdl, None, &mut events);
        events.extend(self.rx.try_iter());
        if events
            .iter()
            .any(|e| matches!(e, UiEvent::QuitRequested | UiEvent::CloseRequested))
        {
            return Err("Timing probe window closed".into());
        }
        if let Some(recorder) = recorder {
            recording::pump(&self.worker, recorder)?;
        }
        Ok(())
    }

    fn record_speed_changes(&mut self, report: &mut String) -> Result<(), String> {
        self.open(Case {
            region: 2,
            audio: true,
            vsync: false,
            mode: Mode::Normal,
            hz: 60,
        })?;
        let wav = self.out.join("speed-changes.wav");
        let path = wav.clone();
        self.worker.take_stats()?;
        self.worker.call(move |engine| {
            let mut cfg = Config::default();
            cfg.set("SlowMotionSpeedPermille", 125);
            let mut live = engine.app.host.live_config().clone();
            engine.configure_audio(&mut live, &cfg);
            engine.advance_limit = Some(24);
            engine.start_wav(&path)
        })?;
        let mut recorder = recording::start(
            &self.worker,
            self.out.join("speed-changes.avi"),
            1,
            Default::default(),
            Duration::ZERO,
        )?;
        self.worker.pause.clear_bits(pause_bits::USER);
        let start = Instant::now();
        let mut entered = false;
        let mut released = None;
        let mut latency = None;
        while !self.worker.pause.is_paused() && start.elapsed() < Duration::from_secs(4) {
            self.pump(Some(&mut recorder))?;
            let count = self.worker.queue.last_produced();
            if !entered && count >= 6 {
                self.worker.set_input(
                    InputState {
                        slow: true,
                        ..Default::default()
                    },
                    false,
                );
                entered = true;
            } else if released.is_none() && count >= 12 {
                released = Some((Instant::now(), count));
                self.worker.set_input(InputState::default(), false);
            } else if let Some((instant, frame)) = released {
                if count > frame && latency.is_none() {
                    latency = Some(instant.elapsed());
                }
            }
            self.sdl.delay_precise(900_000);
        }
        self.worker.pause.set_bits(pause_bits::USER);
        self.worker.call(Engine::stop_wav)?;
        let (accepted, summary) = recording::finish(&self.worker, recorder)?;
        let (stats, audio) = self.worker.take_stats()?;
        let pcm = std::fs::read(wav).map_err(|e| e.to_string())?;
        let samples = pcm.get(44..).ok_or("Truncated WAV header")?;
        let frames = samples.len() / 4;
        let [volume] = summary.volumes.as_slice() else {
            return Err(format!("Unexpected AVI volumes during speed changes: {summary:?}"));
        };
        let audit = strict_verify_avi_riff(&volume.path)?;
        let avi = std::fs::read(&volume.path).map_err(|e| e.to_string())?;
        let packets = movi_packets(&avi, &audit, b"01wb")?;
        if audit.audio != Some(AudioFormat::new(48_000, true))
            || audit.audio_frames as usize != frames
            || !packets.into_iter().flatten().eq(samples)
        {
            return Err(format!("AVI PCM differs from simultaneous WAV ({frames} sample frames): {audit:?}"));
        }
        let _ = writeln!(report,
            "Speed changes PAL 100%/12.5%/100%: release={latency:?} AVI={accepted} matching AVI/WAV PCM frames={frames} audio={audio:?}");
        if accepted != 24
            || summary.total_frames != 24
            || summary.last_seq != 24
            || !summary.bad_seq_errors.is_empty()
            || summary.failure_reason.is_some()
            || volume.fps != 50
            || pcm.get(22..24) != Some(&2u16.to_le_bytes()[..])
            || pcm.get(24..28) != Some(&48_000u32.to_le_bytes()[..])
            || frames.abs_diff(24 * 960) > 480
            || !stats
                .intervals
                .iter()
                .any(|f| f.elapsed >= Duration::from_millis(140))
            || latency.is_none_or(|delay| delay >= Duration::from_millis(100))
            || audio.rate_adjustments != 0
            || audio.high_hits != 0
        {
            return Err("Speed transition, audio queue or native recording cadence failed".into());
        }
        Ok(())
    }

    fn long_skin_run(&mut self, report: &mut String) -> Result<(), String> {
        let case = Case {
            region: 1,
            audio: true,
            vsync: false,
            mode: Mode::Normal,
            hz: 60,
        };
        self.open(case)?;
        let skin = LoadedSkin::load(&manager::skins_dir().join("famicom-girl/skin.json"))?;
        let mut cfg = Config::default();
        cfg.set("Scale", 0.65);
        self.view
            .install_skin(&skin, &cfg, self.tx.clone(), (140, 90))?;
        self.window.hide();
        self.view.settings(&cfg, false)?;
        self.view.counters = Default::default();
        let mut video_ready = self.worker.video_notifications()?;
        let mut wakeups = 0u64;
        let mut skipped = 0u64;
        let mut last_sequence = self.view.presented_video_sequence();
        let mut last_return = None;
        let mut intervals = Vec::with_capacity(3800);
        let _ = self.worker.take_stats()?;
        self.worker.pause.clear_bits(pause_bits::USER);

        let started = Instant::now();
        let mut restart_time = None;
        let mut restart_interval = None;
        let duration = Duration::from_secs(62);
        while started.elapsed() < duration {
            self.pump(None)?;
            self.view.present(&self.worker, false)?;
            let sequence = self.view.presented_video_sequence();
            if sequence != last_sequence {
                let now = Instant::now();
                if let Some(prev) = last_return.replace(now) {
                    skipped += sequence.saturating_sub(last_sequence).saturating_sub(1);
                    let interval = now.duration_since(prev);
                    if restart_time.is_some() && restart_interval.is_none() {
                        restart_interval = Some(interval);
                    }
                    intervals.push(interval);
                }
                last_sequence = sequence;
            }
            if restart_time.is_none() && started.elapsed() >= duration / 2 {
                let restart = Instant::now();
                self.worker.call(Engine::restart_audio)?;
                restart_time = Some(restart.elapsed());
            }
            wakeups += u64::from(crate::desktop::wait_for_video(self.sdl, &mut video_ready, true));
        }
        self.worker.pause.set_bits(pause_bits::USER);
        let (stats, audio) = self.worker.take_stats()?;
        // Report host presentation jitter separately from emulation timing.
        intervals.sort_unstable();
        if let Some(p99) = intervals.get(intervals.len() * 99 / 100) {
            let on_time = intervals.partition_point(|&d| d <= Duration::from_millis(25));
            let _ = writeln!(
                report,
                "Skin presentation: wakeups={wakeups} skipped={skipped} intervals={} p99_ms={:.3} max_ms={:.3} >25ms={}",
                intervals.len(),
                milliseconds(*p99),
                milliseconds(intervals[intervals.len() - 1]),
                intervals.len() - on_time,
            );
        }
        if let (Some(restart), Some(interval)) = (restart_time, restart_interval) {
            let _ = writeln!(
                report,
                "Audio restart: call_ms={:.3} presentation_interval_ms={:.3}",
                milliseconds(restart),
                milliseconds(interval),
            );
        }
        let _ = writeln!(report, "Long skin run: elapsed={:.3}s sim={} published={} display_submits={} present_returns={} audio={audio:?}",
            started.elapsed().as_secs_f64(), stats.completed, stats.published, self.view.counters.submissions, self.view.counters.present_returns);
        // The initial stream and the replacement must both finish prefill.
        if restart_interval.is_none()
            || audio.opens != 1
            || audio.resumes < 2
            || stats.core_discontinuities != 0
            || stats.completed != stats.published
            || stats.completed < 3500
            || self.view.counters.present_returns == 0
            || audio.max_bytes == 0
        {
            return Err(
                "Skin run did not sustain simulation, presentation and SDL device restart".into(),
            );
        }
        Ok(())
    }
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}
