//! Unmodified Rainwarrior measurement drivers, through 6502 PLAY and the 48 kHz mixer.
use yukines_core::Emulator;
use yukines_tests::testrom_path;

// RMS, absolute peak (signed 16-bit mixer units), fraction of AC power at >= 6 kHz.
fn metrics(pcm: &[i16]) -> [f64; 3] {
    let rms = (pcm.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
    let peak = pcm.iter().map(|x| x.unsigned_abs()).max().unwrap();
    // Average short Hann-windowed periodograms, so noise is not judged by a single bin.
    const N: usize = 256;
    let roots: Vec<_> = (0..N)
        .map(|i| (std::f64::consts::TAU * i as f64 / N as f64).sin_cos())
        .collect();
    let mut total = 0.0;
    let mut high = 0.0;
    for block in pcm.chunks_exact(N) {
        let window = std::array::from_fn::<_, N, _>(|i| f64::from(block[i]) * (1.0 - roots[i].1));
        for k in 1..=N / 2 {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, x) in window.iter().enumerate() {
                let (sin, cos) = roots[i * k % N];
                re += x * cos;
                im += x * sin;
            }
            let power = (re * re + im * im) * if k == N / 2 { 0.5 } else { 1.0 };
            total += power;
            if k >= N / 8 {
                high += power;
            }
        }
    }
    [rms, f64::from(peak), high / total]
}

fn check(name: &str, actual: [f64; 3], expected: [f64; 3]) {
    // Allow small rounding differences, including very quiet harmonic tails.
    for (i, (value, target)) in actual.into_iter().zip(expected).enumerate() {
        let tolerance = if i == 2 {
            (target * 0.05).max(0.000_001)
        } else {
            target * 0.01
        };
        assert!(
            (value - target).abs() <= tolerance,
            "{name}: {actual:?}, expected {expected:?}"
        );
    }
}

fn measure(name: &str, start: usize, expected: [f64; 3]) {
    let mut emu = Emulator::new();
    let path = testrom_path(&format!("nes-audio-tests/{name}.nsf"));
    emu.load_nsf(path.to_str().unwrap()).unwrap();
    assert_eq!(emu.bus().apu.sample_rate(), 48000);
    let mut buf = [0i16; 2048];
    let mut pcm = Vec::new();
    let mut apu = Vec::new();
    for frame in 0..start + 10 {
        emu.step_frame_with_video(false);
        let n = emu.bus_mut().apu.read_samples(&mut buf);
        if frame >= start {
            pcm.extend_from_slice(&buf[..n]);
        } else if name.starts_with("db_") && (110..120).contains(&frame) {
            apu.extend_from_slice(&buf[..n]);
        }
    }
    assert!((7900..8100).contains(&pcm.len()));
    let result = metrics(&pcm);
    check(name, result, expected);
    eprintln!("{name} {start} {result:.7?}");
    if name.starts_with("db_") {
        let reference = metrics(&apu);
        check("APU", reference, [3595.0, 4792.0, 0.0192]);
        eprintln!(
            "{name} APU {reference:.7?} dB {:.3}",
            20.0 * (result[0] / reference[0]).log10()
        );
    }
}

// The NSF builds skip the cartridge swap wait. Discard the remaining ~14-frame DMC marker.
// db_* then waits 60, plays the APU for 120, waits 60 and plays the expansion.
macro_rules! signal {
    ($name:ident, $start:expr, $expected:expr) => {
        #[test]
        fn $name() {
            measure(stringify!($name), $start, $expected);
        }
    };
}
signal!(db_vrc6, 290, [3596.0, 4792.0, 0.019159]);
signal!(db_vrc7, 290, [13199.0, 16811.0, 0.000589]);
signal!(db_n163, 290, [21579.0, 28827.0, 0.019456]);
signal!(db_mmc5, 290, [3595.0, 4792.0, 0.019146]);
signal!(db_fds, 290, [6089.0, 8118.0, 0.019041]);
signal!(db_5b, 290, [3095.0, 4126.0, 0.019224]);
// Cross a phase restart, then isolate the first saw envelope and each chip's noise.
signal!(phase_5b, 631, [355.0, 2165.0, 0.009260]);
signal!(envelope_5b, 1060, [5180.0, 14632.0, 0.066143]);
signal!(noise_5b, 680, [2474.0, 4031.0, 0.669998]);
signal!(noise_vrc7, 350, [5735.0, 13965.0, 0.372665]);
// Last TONE3 burst before triangle overlay, and the two-voice sine before
// the final i16 mixer saturates. Test the amplifier rails separately.
signal!(clip_5b, 2195, [13204.0, 15438.0, 0.031971]);
signal!(clip_vrc7, 109, [19222.0, 27387.0, 0.0000002]);

#[test]
fn vrc7_driver_write_spacing() {
    // These drivers use the Lagrange Point delay subroutine. Both stores
    // are four-cycle absolute instructions, so their start-to-start timing
    // equals the spacing at the pins. Trace the register clear loop.
    for name in ["db_vrc7", "noise_vrc7", "clip_vrc7"] {
        let mut emu = Emulator::new();
        let path = testrom_path(&format!("nes-audio-tests/{name}.nsf"));
        emu.load_nsf(path.to_str().unwrap()).unwrap();
        emu.step_frame();
        let mut last = None;
        let mut gaps = [i64::MAX; 2];
        let mut count = 0;
        for _ in 0..150_000 {
            let pc = emu.cpu().pc;
            if matches!(emu.bus().peek(pc), 0x8c | 0x8e) && emu.bus().peek(pc + 2) == 0x90 {
                let port = match emu.bus().peek(pc + 1) {
                    0x10 => 0,
                    0x30 => 1,
                    _ => panic!("unexpected FM port"),
                };
                if let Some((previous, cycle)) = last {
                    gaps[previous] = i64::min(gaps[previous], emu.cpu().cycle - cycle);
                }
                last = Some((port, emu.cpu().cycle));
                count += 1;
                if count == 128 {
                    break;
                }
            }
            emu.step_cpu();
        }
        eprintln!("{name}: {count} stores, minimum gaps {gaps:?}");
        assert_eq!(count, 128);
        assert!(gaps[0] >= 6 && gaps[1] >= 42);
    }
}
