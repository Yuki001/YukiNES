//! Read-only .nes smoke test. Run with --release --example mapper_scan -- FRAMES JOBS [--reset|--reset-at N] [--input|--input-alt] [--list FILE] PATH...
//! --reset runs FRAMES followed by a three-frame replay before each reset.
//! --reset-at triggers the first reset exactly N frames after boot, testing
//! restoration across that edge without advancing the original machine.
//! Rows are emitted as each file finishes. Single-colour frames and repeated
//! PCs are leads for manual inspection, not a verdict on playability.
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let frames = args.next().ok_or("missing frame count")?.parse::<usize>()?;
    let jobs = args.next().ok_or("missing job count")?.parse::<usize>()?;
    let mut paths = Vec::new();
    let mut reset = false;
    let mut reset_at = None;
    let mut input = Input::None;
    while let Some(root) = args.next() {
        match root.as_str() {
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
            _ => collect(Path::new(&root), &mut paths)?,
        }
    }
    if paths.is_empty() || frames == 0 || jobs == 0 {
        return Err(
            "expected positive FRAMES JOBS and one or more .nes files or directories".into(),
        );
    }
    paths.sort_unstable();
    paths.dedup();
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
        for _ in 0..jobs.min(paths.len()) {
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
