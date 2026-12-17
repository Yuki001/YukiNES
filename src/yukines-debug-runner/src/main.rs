//! Headless ROM runner and YMV replay with optional JSONL trace comparison.
//!
//! Reports the blargg `$6000` result, the nametable console text and can dump
//! the framebuffer to a BMP file.
//!
//! ```text
//! yukines-debug-runner <rom> [maxFrames] [bmpOut]
//! yukines-debug-runner <rom> --movie <file.ymv> [--auto-patch]
//!     [--write-trace <out.jsonl>] [--compare-trace <baseline.jsonl>]
//! ```
//!
//! Named arguments:
//! `--input "Right:3.0,A:5.5"` timed button presses (seconds; 2-frame press)
//! `--seconds N` stop after N seconds (default: frame limit)
//! `--ac-results` dump the `$400-$4FF` AccuracyCoin result table
//! `--nt-hex` dump raw nametable bytes
//! `--studybox <cassette>` mount `.studybox` media after the mapper-186 BIOS
//! `--fds-bios <disksys.rom>` use an explicit 8192-byte FDS BIOS
//! `--studybox-bios <bios.nes>` use the mapper-186 BIOS for a `.studybox` file
//! Buttons: A B Select Start Up Down Left Right (bits 0-7).
//!
//! Environment: `BENCH=1` (benchmark mode), `PPU_OFFSET=n` (pre-run n dots),
//! `FORCE_FRAMES=1` (never stop early), `WAV=out.wav`, `CHMASK=p1,p2,t,n,d`.

use std::io::Write;

use yukines_core::emulator::Emulator;

const NTSC_FPS: f64 = 60.0988;

fn usage() -> ! {
    eprintln!(
        "usage: yukines-debug-runner <rom> [maxFrames=2000] [bmpOut]\n\
         \x20      yukines-debug-runner <rom> --movie <file.ymv> [--auto-patch]\n\
         \x20          [--write-trace <out.jsonl>] [--compare-trace <baseline.jsonl>]\n\
         \x20      optional: --input \"A:5.5,Right:3.0\" --seconds N --ac-results\n\
         \x20                --studybox <cassette> --fds-bios <disksys.rom>\n\
         \x20                --studybox-bios <bios.nes>\n\
         env: BENCH=1 PPU_OFFSET=n FORCE_FRAMES=1 WAV=out.wav CHMASK=p1,p2,t,n,d"
    );
    std::process::exit(2);
}

fn button_bit(name: &str) -> u8 {
    match name {
        "A" => 0x01,
        "B" => 0x02,
        "Select" => 0x04,
        "Start" => 0x08,
        "Up" => 0x10,
        "Down" => 0x20,
        "Left" => 0x40,
        "Right" => 0x80,
        _ => 0,
    }
}

/// Pending timed button press (frame index, bit mask).
type InputEvent = (i64, u8);

fn parse_input(spec: &str) -> Vec<InputEvent> {
    let mut events = Vec::new();
    for ev in spec.split(',').filter(|s| !s.is_empty()) {
        let mut parts = ev.split(':');
        let name = parts.next().unwrap_or("");
        let seconds: f64 = parts
            .next()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| {
                eprintln!("yukines-debug-runner: bad --input entry {ev:?}");
                std::process::exit(2);
            });
        events.push(((seconds * NTSC_FPS) as i64, button_bit(name)));
    }
    events
}

/// Writes a top-down 24-bit BMP image.
fn write_bmp(path: &str, fb: &[u32]) -> std::io::Result<()> {
    const W: usize = 256;
    const H: usize = 240;
    let row_size = W * 3;
    let img_size = row_size * H;
    let mut out = Vec::with_capacity(54 + img_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + img_size) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&(-(H as i32)).to_le_bytes()); // top-down
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(img_size as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in 0..H {
        for x in 0..W {
            let c = fb[y * W + x];
            out.push((c & 0xFF) as u8); // B
            out.push(((c >> 8) & 0xFF) as u8); // G
            out.push(((c >> 16) & 0xFF) as u8); // R
        }
    }
    std::fs::write(path, out)
}

/// WAV header rewrite (RIFF size at 4, data size at 40).
fn patch_wav_sizes(path: &str, data_bytes: u32) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    use std::io::{Seek, SeekFrom};
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&(36 + data_bytes).to_le_bytes())?;
    file.seek(SeekFrom::Start(40))?;
    file.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}

fn write_wav_header(file: &mut std::fs::File, sample_rate: i32) -> std::io::Result<()> {
    file.write_all(b"RIFF")?;
    file.write_all(&0u32.to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?; // PCM
    file.write_all(&1u16.to_le_bytes())?; // mono
    file.write_all(&(sample_rate as u32).to_le_bytes())?;
    file.write_all(&((sample_rate * 2) as u32).to_le_bytes())?;
    file.write_all(&2u16.to_le_bytes())?; // block align
    file.write_all(&16u16.to_le_bytes())?; // bits per sample
    file.write_all(b"data")?;
    file.write_all(&0u32.to_le_bytes())?;
    Ok(())
}

fn movie_run(args: &[String]) -> std::io::Result<i32> {
    use std::fs::File;
    use std::io::{BufRead, BufReader, BufWriter, Read};
    use yukines_bridge::movie::{MovieError, MAX_FILE};
    use yukines_bridge::trace::{replay, Outcome};

    let mut movie = None;
    let mut output = None;
    let mut baseline = None;
    let mut auto_patch = false;
    let mut flags = args[1..].iter();
    while let Some(flag) = flags.next() {
        let slot = match flag.as_str() {
            "--movie" => &mut movie,
            "--write-trace" => &mut output,
            "--compare-trace" => &mut baseline,
            "--auto-patch" if !auto_patch => {
                auto_patch = true;
                continue;
            }
            _ => usage(),
        };
        let path = flags
            .next()
            .filter(|s| !s.starts_with("--") && !s.is_empty())
            .unwrap_or_else(|| usage());
        if slot.replace(path).is_some() {
            usage();
        }
    }
    let path = movie.unwrap_or_else(|| usage());
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut data)?;
    let mut reader = baseline.map(File::open).transpose()?.map(BufReader::new);
    let mut writer: Box<dyn Write> = if let Some(dest) = output {
        if let Ok(target) = std::fs::canonicalize(dest) {
            for source in [&args[0], path].into_iter().chain(baseline) {
                if target == std::fs::canonicalize(source)? {
                    usage();
                }
            }
        }
        Box::new(BufWriter::new(File::create(dest)?))
    } else {
        Box::new(std::io::sink())
    };
    let result = replay(
        &args[0],
        &data,
        auto_patch,
        &mut writer,
        reader.as_mut().map(|r| r as &mut dyn BufRead),
    );
    let report = match result {
        Ok(report) => report,
        Err(error) => {
            eprintln!("YMV replay: {error:?}");
            return Ok(match error {
                MovieError::Mismatch => 4,
                MovieError::StateIncompatible(_) => 3,
                _ => 2,
            });
        }
    };
    if let Some(note) = report.version_note {
        eprintln!("{note}");
    }
    Ok(match report.outcome {
        Outcome::Match { frames } => {
            println!(
                "{}: {frames} frames",
                if baseline.is_some() {
                    "Match"
                } else {
                    "Replayed"
                }
            );
            0
        }
        Outcome::Divergence {
            index,
            fields,
            expected,
            actual,
        } => {
            eprintln!(
                "Divergence index={index} fields={}\nbaseline: {expected:?}\nactual: {actual:?}",
                fields.join(",")
            );
            1
        }
        Outcome::ConfigMismatch(reason) => {
            eprintln!("ConfigMismatch: {reason}");
            4
        }
        Outcome::StateIncompatible(reason) => {
            eprintln!("StateIncompatible: {reason}");
            3
        }
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }

    if args[0].starts_with("--") { usage(); }
    if args.iter().any(|s| matches!(s.as_str(), "--movie" | "--write-trace" | "--compare-trace")) {
        std::process::exit(movie_run(&args).unwrap_or_else(|e| {
            eprintln!("YMV replay: {e}");
            2
        }));
    }
    let rom = args[0].clone();
    let mut auto_patch = false;
    let mut max_frames: i64 = 2000;
    let mut bmp_out: Option<String> = None;
    let mut first_named = 1usize;
    if let Some(v) = args.get(first_named) {
        if !v.starts_with("--") {
            if let Ok(mf) = v.parse::<i64>() {
                max_frames = mf;
                first_named += 1;
            }
        }
    }
    if let Some(v) = args.get(first_named) {
        if !v.starts_with("--") {
            bmp_out = Some(v.clone());
            first_named += 1;
        }
    }

    let mut input_events: Vec<InputEvent> = Vec::new();
    let mut seconds_limit: Option<f64> = None;
    let mut dump_ac_results = false;
    let mut dump_nt_hex = false;
    let mut wav_arg: Option<String> = None;
    let mut chmask_arg: Option<String> = None;
    let mut studybox_arg: Option<String> = None;
    let mut fds_bios_arg: Option<String> = None;
    let mut studybox_bios_arg: Option<String> = None;

    let mut i = first_named;
    while i < args.len() {
        match args[i].as_str() {
            "--auto-patch" => auto_patch = true,
            "--input" if i + 1 < args.len() => {
                i += 1;
                input_events.extend(parse_input(&args[i]));
            }
            "--seconds" if i + 1 < args.len() => {
                i += 1;
                seconds_limit = args[i].parse().ok();
            }
            "--ac-results" => dump_ac_results = true,
            "--nt-hex" => dump_nt_hex = true,
            "--wav" if i + 1 < args.len() => {
                i += 1;
                wav_arg = Some(args[i].clone());
            }
            "--chmask" if i + 1 < args.len() => {
                i += 1;
                chmask_arg = Some(args[i].clone());
            }
            "--studybox" if i + 1 < args.len() => {
                i += 1;
                studybox_arg = Some(args[i].clone());
            }
            "--fds-bios" if i + 1 < args.len() => {
                i += 1;
                fds_bios_arg = Some(args[i].clone());
            }
            "--studybox-bios" if i + 1 < args.len() => {
                i += 1;
                studybox_bios_arg = Some(args[i].clone());
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(seconds) = seconds_limit {
        max_frames = (seconds * NTSC_FPS) as i64;
    }

    let mut emu = Emulator::new();
    emu.config.fds_bios_path = fds_bios_arg.clone().unwrap_or_default();
    emu.config.study_box_bios_path = studybox_bios_arg.clone().unwrap_or_default();
    emu.config.auto_patch = auto_patch;
    if let Err(err) = emu.load_rom(&rom) {
        eprintln!("yukines-debug-runner: {err}");
        std::process::exit(1);
    }
    if let Some(tape) = studybox_arg.as_deref() {
        if let Err(err) = emu.load_study_box_tape(tape) {
            eprintln!("yukines-debug-runner: {err}");
            std::process::exit(1);
        }
    }
    if let Ok(offset) = std::env::var("PPU_OFFSET") {
        if let Ok(n) = offset.parse::<i32>() {
            let bus = emu.bus_mut();
            for _ in 0..n {
                bus.tick_ppu();
            }
        }
    }

    if std::env::var("BENCH").as_deref() == Ok("1") {
        let bench_frames: i64 = args
            .get(1)
            .and_then(|v| v.parse().ok())
            .unwrap_or(600);
        let start = std::time::Instant::now();
        for _ in 0..bench_frames {
            emu.step_frame();
        }
        let elapsed = start.elapsed().as_secs_f64();
        println!(
            "bench: {bench_frames} frames in {elapsed:.2}s = {:.1} fps",
            bench_frames as f64 / elapsed
        );
        return;
    }

    let mut seen_running = false;
    let force_frames =
        std::env::var("FORCE_FRAMES").as_deref() == Ok("1") || !input_events.is_empty();

    // optional WAV dump: WAV=out.wav; CHMASK e.g. "p1,n" keeps pulse1+noise
    let wav_path = std::env::var("WAV").ok().or(wav_arg);
    let ch_mask = std::env::var("CHMASK").ok().or(chmask_arg);
    let mut wav_file: Option<std::fs::File> = None;
    let mut wav_bytes: u32 = 0;
    if let Some(path) = wav_path.as_deref() {
        {
            let apu = &mut emu.bus_mut().apu;
            apu.enable_pulse1 = ch_mask.as_deref().is_none_or(|m| m.contains("p1"));
            apu.enable_pulse2 = ch_mask.as_deref().is_none_or(|m| m.contains("p2"));
            apu.enable_triangle = ch_mask.as_deref().is_none_or(|m| m.contains('t'));
            apu.enable_noise = ch_mask.as_deref().is_none_or(|m| m.contains('n'));
            apu.enable_dmc = ch_mask.as_deref().is_none_or(|m| m.contains('d'));
            let rate = apu.sample_rate();
            let mut file = std::fs::File::create(path).unwrap_or_else(|err| {
                eprintln!("yukines-debug-runner: cannot create {path}: {err}");
                std::process::exit(1);
            });
            write_wav_header(&mut file, rate).expect("wav header");
            wav_file = Some(file);
        }
    }

    let mut sample_buf = vec![0i16; 4096];
    let mut frames: i64 = 0;
    let mut status: u8 = 0;
    for f in 0..max_frames {
        let mut buttons = 0u8;
        for &(ef, eb) in &input_events {
            if f >= ef && f < ef + 2 {
                buttons |= eb;
            }
        }
        emu.set_buttons1(buttons);
        emu.step_frame();
        if let Some(file) = wav_file.as_mut() {
            loop {
                let n = emu.bus_mut().apu.read_samples(&mut sample_buf);
                if n == 0 {
                    break;
                }
                let mut bytes = Vec::with_capacity(n * 2);
                for sample in &sample_buf[..n] {
                    bytes.extend_from_slice(&sample.to_le_bytes());
                }
                file.write_all(&bytes).expect("wav write");
                wav_bytes += (n * 2) as u32;
            }
        }
        status = emu.test_result();
        if !seen_running {
            if status == 0x80 || status >= 0x81 {
                seen_running = true;
            }
        } else if !force_frames && status < 0x80 {
            frames = f + 1;
            break;
        }
        frames = f + 1;
    }

    println!(
        "status: 0x{status:02X} frames: {frames} frameCount: {}",
        emu.frame_count()
    );
    println!("message: {}", emu.test_message());

    if let Some(path) = wav_path.as_deref() {
        drop(wav_file.take());
        patch_wav_sizes(path, wav_bytes).expect("wav sizes");
        println!("wrote {path}");
    }

    if dump_ac_results {
        // AccuracyCoin per-test result bytes at $400-$4FF:
        // $FF=skipped, $00=not run, bit0 set=pass, else fail code is r>>2
        let (mut pass, mut fail, mut skip, mut unrun) = (0, 0, 0, 0);
        let mut hex = String::from("AC_RESULTS_HEX: ");
        for a in 0x400u16..0x500 {
            let r = emu.bus().peek(a);
            hex.push_str(&format!("{r:02X}"));
            if r == 0xFF {
                skip += 1;
            } else if r == 0 {
                unrun += 1;
            } else if (r & 1) == 1 {
                pass += 1;
            } else {
                fail += 1;
            }
        }
        println!("{hex}");
        println!("AC_RESULTS: pass={pass} fail={fail} skip={skip} unrun={unrun}");
    }

    let fb = emu.framebuffer().to_vec();
    let colors: std::collections::HashSet<u32> = fb.iter().copied().collect();
    let non_black = fb.iter().filter(|c| (**c & 0xFFFFFF) != 0).count();
    println!(
        "framebuffer: {} distinct colors, {} non-black pixels",
        colors.len(),
        non_black
    );

    if let Some(path) = bmp_out.as_deref() {
        write_bmp(path, &fb).unwrap_or_else(|err| {
            eprintln!("yukines-debug-runner: cannot write {path}: {err}");
            std::process::exit(1);
        });
        println!("wrote {path}");
    }

    if dump_nt_hex {
        // Raw nametable bytes dump.
        for (label, base) in [("NT0", 0x2000u16), ("NT1", 0x2400u16)] {
            let mut hex = String::new();
            for a in base..base + 0x400 {
                hex.push_str(&format!("{:02x}", emu.bus().peek_nametable(a)));
            }
            println!("{label}: {hex}");
        }
        println!(
            "mirror={:?} frame={}",
            emu.cart().data.mirroring,
            emu.frame_count()
        );
    }

    println!("--- nametable console text ---");
    let mut text = String::new();
    for y in 0..30u16 {
        let mut line = String::new();
        for x in 0..32u16 {
            let b = emu.bus().peek_nametable(0x2000 + y * 32 + x);
            line.push(if b == 0 { ' ' } else { b as char });
        }
        let trimmed = line.trim_end();
        if !trimmed.is_empty() {
            text.push_str(trimmed);
            text.push('\n');
        }
    }
    // Prints the joined text with a trailing newline
    // newline the mapper loop already added (so the output ends with a blank line).
    println!("{text}");
}
