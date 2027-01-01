//! Measure the same input with and without desktop history, then hold rewind.
//! Run from the workspace with Rust 1.88 in release mode, e.g.
//!
//!     cargo run --release --locked -p yukines-tests --example history_perf -- yukines-tests/testroms/games/ny2011.nes 120 1200 49:8:8,150:128:180:250
//!
//! Each optional pad-1 event is start:mask:duration[:period], in decimal,
//! with zero-based frames from power-on. Simultaneous masks are ORed.
//! Compare timings on the same machine and build profile. Verification and
//! digest generation are outside the timer. Battery storage stays in memory.

use std::error::Error;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};
use yukines_bridge::{BatteryMode, FrameInput, HostSession};
use yukines_desktop::history::{History, STRIDE};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Press {
    start: usize,
    buttons: u8,
    duration: usize,
    period: usize,
}

fn press(spec: &str) -> Result<Press> {
    let mut fields = spec.split(':');
    let start = fields.next().ok_or("missing start")?.parse()?;
    let buttons = fields.next().ok_or("missing button mask")?.parse()?;
    let duration = fields.next().ok_or("missing duration")?.parse()?;
    let period = fields
        .next()
        .map(str::parse)
        .transpose()?
        .unwrap_or(usize::MAX);
    if fields.next().is_some() || period == 0 || duration == 0 {
        return Err(format!("invalid event {spec}").into());
    }
    Ok(Press {
        start,
        buttons,
        duration,
        period,
    })
}

fn input(events: &[Press], frame: usize) -> FrameInput {
    let mut input = FrameInput::default();
    for e in events {
        if frame >= e.start && (frame - e.start) % e.period < e.duration {
            input.pad[0] |= e.buttons;
        }
    }
    input
}

fn report(label: &str, times: &mut [Duration]) {
    if times.is_empty() {
        return;
    }
    times.sort_unstable();
    let n = times.len();
    let ms = |t: Duration| t.as_secs_f64() * 1000.0;
    println!(
        "{label} n={n} mean={:.4} p50={:.4} p99={:.4} max={:.4} ms",
        ms(times.iter().sum()) / n as f64,
        ms(times[n / 2]),
        ms(times[(n * 99).div_ceil(100) - 1]),
        ms(times[n - 1]),
    );
}

fn fingerprint(host: &HostSession) -> Result<u64> {
    let mut digest = DefaultHasher::new();
    host.framebuffer()?.hash(&mut digest);
    host.save_replay()?.hash(&mut digest);
    Ok(digest.finish())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let rom = args
        .next()
        .ok_or("usage: history_perf ROM WARMUP FRAMES [EVENTS]")?;
    let warmup: usize = args.next().ok_or("missing warmup")?.parse()?;
    let frames: usize = args.next().ok_or("missing frame count")?.parse()?;
    let events = args
        .next()
        .map(|s| s.split(',').map(press).collect::<Result<Vec<_>>>())
        .transpose()?
        .unwrap_or_default();
    if frames == 0 || args.next().is_some() {
        return Err("expected a positive frame count and at most one schedule".into());
    }
    let end = warmup.checked_add(frames).ok_or("frame count overflow")?;
    let mut reference = None;
    let mut targets = Vec::new();
    // Power on for every run so the transient audio filters start in the
    // same state as well. Alternate order to reduce warm-cache bias.
    for (round, enabled) in [true, false, false, true].into_iter().enumerate() {
        let mut host = HostSession::new();
        host.set_battery_mode(BatteryMode::HostManaged);
        host.load_file(&rom)?;
        let fps = host.target_fps();
        if round == 0 {
            println!(
                "{:?} {fps:.5} Hz, warmup={warmup}, measured={frames}",
                host.machine()
            );
        }
        for f in 0..warmup {
            host.apply_input(&input(&events, f))?;
            host.step_frame()?;
            host.read_audio_stereo_frames()?;
        }
        let mut history = if enabled {
            History::default()
        } else {
            History::new(0, 0)
        };
        let mut digest = DefaultHasher::new();
        let mut times = Vec::with_capacity(frames);
        let mut before_frame = Vec::new();
        let mut lagged = 0;
        for f in warmup..end {
            let pad = input(&events, f);
            let start = Instant::now();
            history.before_frame(&host)?;
            let before = start.elapsed();
            host.apply_input(&pad)?;
            host.step_frame()?;
            let samples = host.read_audio_stereo_frames()?;
            history.after_frame(pad, fps);
            times.push(start.elapsed());
            samples.hash(&mut digest);
            host.framebuffer()?.hash(&mut digest);
            host.last_frame_lagged().hash(&mut digest);
            lagged += usize::from(host.last_frame_lagged());
            if enabled {
                before_frame.push(before);
            }
            let distance = end - (f + 1);
            if round == 1 && distance > 0 && distance <= 60 * STRIDE && distance % STRIDE == 0 {
                targets.push(fingerprint(&host)?);
            }
        }
        let trace = (digest.finish(), fingerprint(&host)?);
        if *reference.get_or_insert(trace) != trace {
            return Err(
                "history changed the video, audio, input polling or final machine state".into(),
            );
        }
        println!(
            "history={enabled} lag={lagged} retained={} bytes={} digest={:016x} state={:016x}",
            history.len(),
            history.bytes(),
            trace.0,
            trace.1
        );
        report("frame", &mut times);
        report("before_frame", &mut before_frame);
        if round == 3 {
            // Check the last recorded run against a run without history.
            let mut times = Vec::new();
            for &expected in targets.iter().rev() {
                if history.len() <= STRIDE {
                    break;
                }
                let start = Instant::now();
                history.takeover(&mut host, history.len() - STRIDE)?;
                times.push(start.elapsed());
                if fingerprint(&host)? != expected {
                    return Err(format!("rewind mismatch at frame {}", host.frame_count()).into());
                }
            }
            report("held rewind", &mut times);
        }
    }
    Ok(())
}
