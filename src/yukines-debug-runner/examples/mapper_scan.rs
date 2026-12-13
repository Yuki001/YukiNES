//! Read-only .nes smoke test. Run with --release --example mapper_scan -- FRAMES [JOBS] [--reset|--reset-at N] [--input|--input-alt] [--list FILE] PATH...
//! Four workers by default, capped at the number of selected files.
//! Use --limit N to bound the sample and --dry-run to list it.
//! Instead of paths, --from-tsv FILE accepts a previous report
//! with optional --mapper ID[.SUB] and/or --crc HEX filters (repeatable).
//! --flagged limits a previous report to replay or load errors, blank
//! phases, changed power-on vectors and possible CPU jams.
//! --reset runs FRAMES followed by a three-frame replay before each reset.
//! --reset-at triggers the first reset exactly N frames after boot, testing
//! restoration across that edge without advancing the original machine.
//! Rows are emitted as each file finishes. Single-colour frames and repeated
//! PCs are leads for manual inspection, not a verdict on playability.
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use yukines_core::cpu::ops::MNEMONICS;
use yukines_core::emulator::Emulator;
use yukines_core::error::EmuResult;

fn collect(path: &Path, paths: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            if !entry.file_type()?.is_symlink() {
                collect(&entry.path(), paths)?;
            }
        }
    } else if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nes"))
    {
        paths.push(path.to_owned());
    }
    Ok(())
}

fn load(bytes: &[u8]) -> EmuResult<Emulator> {
    let mut emu = Emulator::new();
    emu.config.auto_patch = false;
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(bytes, "scan.nes")?;
    Ok(emu)
}

fn same_cpus(a: &yukines_core::cpu::Cpu6502, b: &yukines_core::cpu::Cpu6502) -> bool {
    (a.pc, a.a, a.x, a.y, a.s, a.p(), a.cycle) == (b.pc, b.a, b.x, b.y, b.s, b.p(), b.cycle)
}

fn same_peer(a: &Emulator, b: &Emulator) -> bool {
    match (a.vs_peer(), b.vs_peer()) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            same_cpus(&x.cpu, &y.cpu)
                && x.bus.ram == y.bus.ram
                && x.bus.ppu.framebuffer == y.bus.ppu.framebuffer
                && x.bus.ppu.oam == y.bus.ppu.oam
                && x.bus.cart.data.wram == y.bus.cart.data.wram
                && x.bus.cart.data.mirroring == y.bus.cart.data.mirroring
        }
        _ => false,
    }
}

fn replay(emu: &mut Emulator, bytes: &[u8], reset_now: bool) -> EmuResult<bool> {
    let state = emu.save_state();
    if reset_now {
        // Preserve the trigger even if the save or the second load fails.
        emu.soft_reset();
    }
    let mut restored = load(bytes)?;
    restored.load_state(&state?)?;
    if reset_now {
        restored.soft_reset();
        return Ok(emu.save_state()? == restored.save_state()?);
    }
    let mut matched = true;
    for _ in 0..3 {
        emu.step_frame();
        restored.step_frame();
        if !same_cpus(emu.cpu(), restored.cpu())
            || !same_peer(emu, &restored)
            || emu.bus().ram != restored.bus().ram
            || emu.bus().ppu.oam != restored.bus().ppu.oam
            || emu.cart().irq_line() != restored.cart().irq_line()
            || emu.cart().data.wram != restored.cart().data.wram
            || (emu.cart().data.chr_is_ram && emu.cart().data.chr != restored.cart().data.chr)
            || emu.cart().data.mirroring != restored.cart().data.mirroring
            || emu.framebuffer_size() != restored.framebuffer_size()
            || emu.frame_view().pixels != restored.frame_view().pixels
        {
            matched = false;
        }
    }
    Ok(matched)
}

// Repeated Start, movement and action-button bursts exercise menu exits,
// bank switches and controller strobing without relying on game-specific RAM.
#[derive(Clone, Copy)]
enum Input {
    None,
    Repeated,
    Spaced,
}

fn drive(emu: &mut Emulator, frame: usize, input: Input) {
    if frame == 60 && emu.is_vs_system() {
        emu.insert_vs_coin(0);
        emu.insert_vs_coin(1);
    }
    let pad = match input {
        Input::None => return,
        Input::Repeated => match frame % 240 {
            90..=95 | 150..=155 => 8,
            165..=188 => 0x81,
            195..=218 => 0x42,
            225..=230 => 1,
            _ => 0,
        },
        // Let the menu initialize and release A before pressing Start.
        Input::Spaced => match frame {
            180..=188 => 1,
            359..=370 => 8,
            _ => 0,
        },
    };
    emu.set_buttons1(pad);
    if emu.vs_peer().is_some() {
        emu.bus_mut().input.controller3.set_buttons(pad);
    }
}

fn observe(emu: &mut Emulator, frames: usize, input: Input) -> String {
    if emu.playchoice_seconds() == Some(0) {
        emu.insert_vs_coin(0);
    }
    let start = emu.frame_count();
    let entry = emu.cpu().pc;
    let mut visible = 0;
    let mut repeated = 0;
    let mut blank_tail = 0;
    let mut frozen = 0;
    let mut previous_pixels = Vec::new();
    for frame in 0..frames {
        if !matches!(input, Input::None) {
            drive(emu, frame, input);
        }
        let previous = emu.cpu().pc;
        emu.step_frame();
        repeated = if previous == emu.cpu().pc {
            repeated + 1
        } else {
            0
        };
        // A solid colour on each CRT is still a blank pair of screens.
        let visible_screen = |pixels: &[u32]| pixels.iter().any(|&p| p != pixels[0]);
        let shown = if let Some(peer) = emu.vs_peer() {
            visible_screen(emu.framebuffer())
                || (emu.cart().data.vs_hardware_type == 5
                    && visible_screen(&peer.bus.ppu.framebuffer[..]))
        } else {
            visible_screen(emu.frame_view().pixels)
        };
        if shown {
            visible += 1;
            blank_tail = 0;
        } else {
            blank_tail += 1;
        }
        let pixels = emu.frame_view().pixels;
        if pixels == previous_pixels {
            frozen += 1;
        } else {
            frozen = 0;
            previous_pixels.clear();
            previous_pixels.extend_from_slice(pixels);
        }
    }
    let pc = emu.cpu().pc;
    let op = emu.bus().peek(pc);
    let mut hash = DefaultHasher::new();
    emu.framebuffer_size().hash(&mut hash);
    emu.frame_view().pixels.hash(&mut hash);
    let last = hash.finish();
    format!(
        "{entry:04X}\t{}\t{visible}\t{pc:04X}\t{op:02X}\t{repeated}\t{last:016X}\t{blank_tail}\t{frozen}",
        emu.frame_count() - start
    )
}

fn scan(
    path: &Path,
    frames: usize,
    reset: bool,
    reset_at: Option<usize>,
    input: Input,
) -> EmuResult<String> {
    let bytes = fs::read(path)?;
    let mut emu = load(&bytes)?;
    let cart = &emu.cart().data;
    let mut row = format!(
        "{}\t{}\t{:08X}\t",
        cart.mapper_number, cart.submapper, cart.rom_crc32
    );
    row.push_str(&observe(&mut emu, reset_at.unwrap_or(frames), input));
    let mut failures = Vec::new();
    let mut check =
        |emu: &mut Emulator, phase: &str, reset_now| match replay(emu, &bytes, reset_now) {
            Ok(true) => {}
            Ok(false) => failures.push(format!("{phase} mismatch")),
            Err(e) => failures.push(format!("{phase} state: {e}")),
        };
    check(&mut emu, "cold", reset_at.is_some());
    if reset {
        if reset_at.is_none() {
            emu.soft_reset();
        }
        row.push('\t');
        row.push_str(&observe(&mut emu, frames, input));
        check(&mut emu, "soft", false);
        emu.reset();
        row.push('\t');
        row.push_str(&observe(&mut emu, frames, input));
        check(&mut emu, "hard", false);
    }
    let result = if failures.is_empty() {
        "ok".to_owned()
    } else {
        failures.join(", ")
    };
    Ok(format!("{row}\t{result}"))
}

/// Recheck the same warning signs as the compatibility report. Also accept
/// older/no-reset reports, which may omit optional columns or entire phases.
fn flagged(header: &[&str], row: &[&str]) -> bool {
    let field = |name: &str| header.iter().position(|s| *s == name).map(|i| row[i]);
    if field("replay").is_some_and(|s| s != "ok")
        || field("entry")
            .zip(field("hard_entry"))
            .is_some_and(|(a, b)| a != b)
    {
        return true;
    }
    for prefix in ["", "soft_", "hard_"] {
        let count = |key: &str| field(&format!("{prefix}{key}"))?.parse::<usize>().ok();
        // --reset-at 0 skips the cold phase by design.
        if count("frames") == Some(0) {
            continue;
        }
        if count("visible") == Some(0) {
            return true;
        }
        if count("repeated").is_some_and(|n| n > 10)
            && field(&format!("{prefix}op"))
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .is_some_and(|op| MNEMONICS[op as usize] == "*JAM")
        {
            return true;
        }
    }
    false
}

/// Select from a prior scan without walking the ROM tree, loading a
/// cartridge or assuming the directory name matches the decoded mapper.
#[derive(Default)]
struct Selection {
    mappers: Vec<(u16, Option<u8>)>,
    crcs: Vec<u32>,
    flagged_only: bool,
}

impl Selection {
    fn collect(
        &self,
        report: &Path,
        paths: &mut Vec<PathBuf>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let tsv = fs::read_to_string(report)?;
        let mut lines = tsv.trim_start_matches('\u{feff}').lines();
        let header: Vec<_> = lines
            .next()
            .ok_or("empty scan report")?
            .split('\t')
            .collect();
        let column = |name: &str| {
            header
                .iter()
                .position(|s| *s == name)
                .ok_or("invalid scan report")
        };
        let (id, sub, crc, path) = (
            column("mapper")?,
            column("sub")?,
            column("crc")?,
            column("path")?,
        );
        for line in lines {
            let row: Vec<_> = line.split('\t').collect();
            // A stopped process can leave an incomplete last row.
            if row.len() != header.len()
                || !Path::new(row[path])
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("nes"))
            {
                continue;
            }
            if !self.mappers.is_empty() {
                let mapper = row[id].parse::<u16>().ok();
                let submapper = row[sub].parse::<u8>().ok();
                if !self
                    .mappers
                    .iter()
                    .any(|&(m, s)| mapper == Some(m) && (s.is_none() || s == submapper))
                {
                    continue;
                }
            }
            if !self.crcs.is_empty()
                && !u32::from_str_radix(row[crc], 16).is_ok_and(|c| self.crcs.contains(&c))
            {
                continue;
            }
            if !self.flagged_only || flagged(&header, &row) {
                paths.push(PathBuf::from(row[path]));
            }
        }
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1).peekable();
    let frames = args.next().ok_or("missing frame count")?.parse::<usize>()?;
    let jobs = if args
        .peek()
        .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        args.next().unwrap().parse::<usize>()?
    } else {
        4
    };
    let mut selection = Selection::default();
    let mut report = None;
    let mut limit = usize::MAX;
    let mut dry_run = false;
    let mut paths = Vec::new();
    let mut reset = false;
    let mut reset_at = None;
    let mut input = Input::None;
    while let Some(root) = args.next() {
        match root.as_str() {
            "--limit" => limit = args.next().ok_or("missing sample size")?.parse()?,
            "--dry-run" => dry_run = true,
            "--flagged" => selection.flagged_only = true,
            "--from-tsv" => report = Some(args.next().ok_or("missing report path")?),
            "--mapper" => {
                let arg = args.next().ok_or("missing mapper ID")?;
                let mut parts = arg.splitn(2, '.');
                selection.mappers.push((
                    parts.next().unwrap().parse()?,
                    parts.next().map(str::parse).transpose()?,
                ));
            }
            "--crc" => selection.crcs.push(u32::from_str_radix(
                &args.next().ok_or("missing payload CRC32")?,
                16,
            )?),
            "--reset" => reset = true,
            "--reset-at" => {
                reset = true;
                reset_at = Some(
                    args.next()
                        .ok_or("missing frame count after --reset-at")?
                        .parse()?,
                );
            }
            "--input" => input = Input::Repeated,
            "--input-alt" => input = Input::Spaced,
            "--list" => {
                let list = args.next().ok_or("missing path after --list")?;
                let content = fs::read_to_string(list)?;
                for line in content
                    .trim_start_matches('\u{feff}')
                    .lines()
                    .filter(|s| !s.is_empty())
                {
                    collect(Path::new(line), &mut paths)?;
                }
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}").into()),
            _ => collect(Path::new(&root), &mut paths)?,
        }
    }
    if let Some(report) = report {
        if !paths.is_empty() {
            return Err("use either --from-tsv or explicit paths".into());
        }
        selection.collect(Path::new(&report), &mut paths)?;
    } else if selection.flagged_only || !selection.mappers.is_empty() || !selection.crcs.is_empty()
    {
        return Err("--flagged, --mapper and --crc filter a prior --from-tsv report".into());
    }
    if frames == 0 || jobs == 0 || limit == 0 {
        return Err("frame, worker and sample counts must be positive".into());
    }
    if paths.is_empty() {
        return Err("no matching .nes files".into());
    }
    paths.sort_unstable();
    paths.dedup();
    let matched = paths.len();
    paths.truncate(limit);
    let jobs = jobs.min(paths.len());
    eprintln!(
        "Selected {} of {matched} files, {jobs} worker(s)",
        paths.len()
    );
    if dry_run {
        for path in paths {
            println!("{}", path.display());
        }
        return Ok(());
    }
    let next = AtomicUsize::new(0);
    let mut header = String::from("mapper\tsub\tcrc");
    for prefix in ["", "soft_", "hard_"]
        .iter()
        .take(if reset { 3 } else { 1 })
    {
        for field in [
            "entry",
            "frames",
            "visible",
            "pc",
            "op",
            "repeated",
            "last_frame",
            "blank_tail",
            "frozen",
        ] {
            header.push_str(&format!("\t{prefix}{field}"));
        }
    }
    let empty = "\t".repeat(header.split('\t').count());
    println!("{header}\treplay\tpath");
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let row = match std::panic::catch_unwind(|| {
                        scan(path, frames, reset, reset_at, input)
                    }) {
                        Ok(Ok(row)) => row,
                        Ok(Err(e)) => format!("{empty}load: {e}"),
                        Err(_) => format!("{empty}panic"),
                    };
                    println!("{}\t{}", row.replace(['\r', '\n'], " "), path.display());
                }
            });
        }
    });
    Ok(())
}
