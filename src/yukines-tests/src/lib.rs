//! Shared test support for the `yukines-tests` crate.
//!
//! Shared test helpers, ROM loaders, and assertion utilities live
//! here and is compiled exactly once: ROM path resolution, temporary-directory
//! guards, synthetic ROM builders, the Blargg `$6000` runner (P2) and the
//! `macro_rules!` replacements for xUnit `[Theory]`/`[MemberData]`.
//!
//! `yukines-core` deliberately contains no `#[cfg(test)]` modules: all tests
//! exercise the crate through its public API from here.

use std::path::{Path, PathBuf};

/// Resolves a path inside the crate's `testroms/` directory.
pub fn testrom_path(rel: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testroms")
        .join(rel);
    assert!(path.exists(), "missing testrom: {}", path.display());
    path
}

/// RAII temporary directory used by tests that really need files on disk
/// (patches, ZIPs, battery `.sav`, FDS BIOS, cassettes).
#[derive(Debug)]
pub struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    /// Creates a uniquely named temporary directory for this process/test.
    pub fn new(prefix: &str) -> TempDirGuard {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "yukines_test_{}_{}_{}",
            prefix,
            std::process::id(),
            unique
        ));
        std::fs::create_dir_all(&path).expect("create temp dir");
        TempDirGuard { path }
    }

    /// The directory path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Joins a relative name onto the temporary directory.
    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Synthetic iNES/NES 2.0 image builder.
/// iNES magic header ("NES" + $1A).
pub const NES_MAGIC: [u8; 4] = [b'N', b'E', b'S', 0x1A];

/// Declarative NES 2.0 mapper test case runner.
pub mod nes2_spec;

pub mod synthetic_rom {
    /// Image parameters.
    #[derive(Clone, Copy, Debug)]
    pub struct Spec {
        pub mapper: u16,
        pub prg_banks16k: usize,
        pub chr_banks8k: usize,
        pub submapper: u8,
        pub battery: bool,
        pub vertical: bool,
        pub nes2: bool,
        /// NES 2.0 byte 10 (PRG RAM / NVRAM), 0 for iNES 1.0 defaults.
        pub prg_ram_byte10: u8,
    }

    impl Default for Spec {
        fn default() -> Self {
            Spec {
                mapper: 0,
                prg_banks16k: 1,
                chr_banks8k: 1,
                submapper: 0,
                battery: false,
                vertical: false,
                nes2: true,
                prg_ram_byte10: 0,
            }
        }
    }

    /// Builds a ROM whose 8 KiB PRG banks are tagged with their index at
    /// offset 0 and whose 1 KiB CHR banks are tagged likewise.
    pub fn build(spec: Spec) -> Vec<u8> {
        let mut prg = vec![0u8; spec.prg_banks16k * 16384];
        for bank in 0..spec.prg_banks16k * 2 {
            prg[bank * 8192] = bank as u8;
        }
        let mut chr = vec![0u8; spec.chr_banks8k * 8192];
        for bank in 0..spec.chr_banks8k * 8 {
            chr[bank * 1024] = bank as u8;
        }

        let mut data = Vec::with_capacity(16 + prg.len() + chr.len());
        data.extend_from_slice(&crate::NES_MAGIC);
        data.push(spec.prg_banks16k as u8);
        data.push(spec.chr_banks8k as u8);
        let mut flags6 = ((spec.mapper & 0x0F) << 4) as u8;
        if spec.battery {
            flags6 |= 0x02;
        }
        if spec.vertical {
            flags6 |= 0x01;
        }
        data.push(flags6);
        let mut flags7 = (spec.mapper & 0xF0) as u8;
        if spec.nes2 {
            flags7 |= 0x08;
        }
        data.push(flags7);
        data.push((spec.submapper << 4) | ((spec.mapper >> 8) & 0x0F) as u8);
        data.push(0); // byte 9
        data.push(spec.prg_ram_byte10);
        data.push(0); // byte 11
        data.extend_from_slice(&[0u8; 4]); // bytes 12-15
        data.extend_from_slice(&prg);
        data.extend_from_slice(&chr);
        data
    }
}

/// A NES 2.0 OneBus ROM with reset/NMI/IRQ vectors at the top of PRG.
pub fn vt_test_rom(console: u8, mapper: u16, submapper: u8, program: &[u8]) -> Vec<u8> {
    use synthetic_rom::{build, Spec};

    let mut rom = build(Spec {
        mapper,
        submapper,
        prg_banks16k: 4,
        chr_banks8k: 0,
        ..Spec::default()
    });
    rom[7] |= 3;
    rom[13] = console;
    let bank = 16 + 0xE000;
    rom[bank..bank + program.len()].copy_from_slice(program);
    rom[bank + 0x1FFA..bank + 0x2000].copy_from_slice(&[0, 0xE0, 0, 0xE0, 0, 0xE0]);
    rom
}

/// VT369 draws a two-row, two-column pattern and reads RAM $0FFF to select HiRes.
/// RAM $0FFD/$0FFE expose the firmware's first byte and the SPU's shared-RAM marker.
pub fn vt369_frame_rom(hires: bool) -> Vec<u8> {
    let mut program = Vec::new();
    for (addr, value) in [
        (0x201Eu16, 1), // Enhanced mode.
        (0x5002, 0), (0x5003, 0x7C), // Red.
        (0x5004, 0xE0), (0x5005, 3), // Green.
        (0x5006, 0x1F), (0x5007, 0), // Blue.
        (0x5008, 0xFF), (0x5009, 0x7F), // White.
        (0x2001, 0x0A), // Show background.
        (0x0FFF, if hires { 4 } else { 0 }),
        (0x4FFC, 0x10), (0x4FFD, 0x40), // Sound CPU reset vector.
        (0x4162, 0x0D), // Start sound CPU.
    ] {
        let [lo, hi] = addr.to_le_bytes();
        program.extend([0xA9, value, 0x8D, lo, hi]); // LDA #value / STA addr.
    }
    let [lo, hi] = (0xE000 + program.len() as u16).to_le_bytes();
    #[rustfmt::skip]
    program.extend([
        0xAD, 0xFF, 0x0F, 0x29, 4, 0x09, 0x0A, 0x8D, 0x1C, 0x20, // Select frame mode.
        0xAD, 0, 0x10, 0x8D, 0xFD, 0x0F, // Read BIOS byte.
        0xAD, 0x20, 0x48, 0x8D, 0xFE, 0x0F, // Read SPU marker.
        0x4C, lo, hi,
    ]);
    let mut rom = vt_test_rom(0x0A, 425, 0, &program);
    for (index, byte) in rom[16..16 + 256].iter_mut().enumerate() {
        *byte = (index % 2 + index / 16 % 2 * 2 + 1) as u8;
    }
    rom
}

/// Blargg `$6000` result protocol runner.
pub mod blargg {
    use yukines_core::Emulator;

    /// Outcome of a Blargg-protocol run.
    #[derive(Debug)]
    pub struct Result {
        pub code: i32,
        pub message: String,
        pub frames_used: i32,
        pub timed_out: bool,
    }

    /// Runs a Blargg-style ROM, honouring the `$81` soft-reset protocol.
    pub fn run(
        rom: &std::path::Path,
        max_frames: i32,
        max_wall_secs: u64,
        configure: impl FnOnce(&mut Emulator),
    ) -> Result {
        let mut emu = Emulator::new();
        if let Err(e) = emu.load_rom(&rom.to_string_lossy()) {
            panic!("cannot load {}: {e}", rom.display());
        }
        configure(&mut emu);

        let started = std::time::Instant::now();
        let mut seen_running = false;
        let mut reset_delay = 0;
        let mut reset_done = false;
        for f in 0..max_frames {
            emu.step_frame();
            let status = emu.test_result();

            // blargg convention: $81 = "please reset the NES"; the ROM finishes
            // its register setup in the frames right after setting $81, so the
            // reset is delayed a few frames and ignored until the test re-enters
            // the running state.
            if status == 0x81 && !reset_done {
                reset_delay += 1;
                if reset_delay >= 5 {
                    emu.soft_reset(); // reset button: RAM must survive
                    emu.step_frame();
                    emu.step_frame();
                    seen_running = true;
                    reset_done = true;
                }
                continue;
            }
            if status != 0x81 {
                reset_done = false;
                reset_delay = 0; // re-arm the debounce for the next $81 phase
            }

            if !seen_running {
                if status == 0x80 || status > 0x81 {
                    seen_running = true;
                }
            } else if status < 0x80 {
                return Result {
                    code: status as i32,
                    message: emu.test_message(),
                    frames_used: f + 1,
                    timed_out: false,
                };
            }

            if started.elapsed().as_secs() > max_wall_secs {
                return Result {
                    code: -2,
                    message: format!(
                        "wall-clock timeout after {f} frames (status=0x{status:02X})"
                    ),
                    frames_used: f,
                    timed_out: true,
                };
            }
        }
        Result {
            code: -1,
            message: format!(
                "did not finish in {max_frames} frames (last status=0x{:02X})",
                emu.test_result()
            ),
            frames_used: max_frames,
            timed_out: true,
        }
    }

    /// Wall-clock cap for a single test, per the port plan: no test may run
    /// longer than ten seconds, so a hung ROM fails fast instead of blocking
    /// the whole batch.
    pub const MAX_WALL_SECS: u64 = 10;

    /// Asserts that the ROM reports pass (code 0).
    pub fn assert_pass(rom: &std::path::Path, max_frames: i32) {
        assert_pass_with(rom, max_frames, |_| {});
    }

    /// Asserts pass after applying a caller configuration (region, mapper mode).
    pub fn assert_pass_with(
        rom: &std::path::Path,
        max_frames: i32,
        configure: impl FnOnce(&mut yukines_core::Emulator),
    ) {
        let result = run(rom, max_frames, MAX_WALL_SECS, configure);
        assert_eq!(
            result.code, 0,
            "{} failed: code {} message {:?} (frames {})",
            rom.display(),
            result.code,
            result.message,
            result.frames_used
        );
    }
}

/// Runner for the 2005-framework test ROMs that print their results into the
/// on-screen text console (nametable `$2000`) instead of the `$6000` protocol.
pub mod console {
    use yukines_core::Emulator;

    /// Wall-clock cap shared by every console-protocol test (10 s rule).
    pub const MAX_WALL_SECS: u64 = 10;

    /// Reads the 30x32 text console out of nametable `$2000`.
    pub fn read_console(emu: &Emulator) -> String {
        let bus = emu.bus();
        let mut out = String::with_capacity(30 * 33);
        for y in 0..30 {
            for x in 0..32 {
                let b = bus.peek_nametable(0x2000 + y * 32 + x);
                out.push(if b == 0 { ' ' } else { b as char });
            }
            out.push('\n');
        }
        out
    }

    /// Steps frames until the console prints `passed`/`failed`, then returns it.
    pub fn run_and_get_console(
        rom: &std::path::Path,
        max_frames: i32,
        configure: impl FnOnce(&mut Emulator),
    ) -> String {
        let mut emu = Emulator::new();
        if let Err(e) = emu.load_rom(&rom.to_string_lossy()) {
            panic!("cannot load {}: {e}", rom.display());
        }
        configure(&mut emu);

        let started = std::time::Instant::now();
        for _ in 0..max_frames {
            emu.step_frame();
            let text = read_console(&emu);
            let lower = text.to_lowercase();
            if lower.contains("passed") || lower.contains("failed") {
                return text;
            }
            assert!(
                started.elapsed().as_secs() < MAX_WALL_SECS,
                "{}: wall-clock timeout, console=
{text}",
                rom.display()
            );
        }
        read_console(&emu)
    }

    /// Asserts that the console shows `passed` and never `failed`.
    pub fn assert_passed(
        rom: &std::path::Path,
        max_frames: i32,
        configure: impl FnOnce(&mut Emulator),
    ) {
        let text = run_and_get_console(rom, max_frames, configure);
        let lower = text.to_lowercase();
        assert!(
            lower.contains("passed") && !lower.contains("failed"),
            "{}: console=
{text}",
            rom.display()
        );
    }
}

/// Runner shared by accuracy ROM suites: step frames, poll the text
/// console for a verdict, and optionally drive input before each frame.
pub mod aprnes {
    use yukines_core::Emulator;

    /// Outcome of a run.
    pub struct Outcome {
        pub emulator: Emulator,
        pub console: String,
    }

    fn verdict(console: &str) -> bool {
        let lower = console.to_lowercase();
        lower.contains("passed")
            || lower.contains("failed")
            || lower.contains("all tests complete")
    }

    /// Runs until the console prints a verdict (or the frame budget expires).
    pub fn run(
        rom: &std::path::Path,
        max_frames: i32,
        mut before_frame: impl FnMut(&mut Emulator, i32),
        configure: impl FnOnce(&mut Emulator),
    ) -> Outcome {
        let mut emu = Emulator::new();
        if let Err(e) = emu.load_rom(&rom.to_string_lossy()) {
            panic!("cannot load {}: {e}", rom.display());
        }
        configure(&mut emu);

        let started = std::time::Instant::now();
        for frame in 0..max_frames {
            before_frame(&mut emu, frame);
            emu.step_frame();
            let text = crate::console::read_console(&emu);
            if verdict(&text) {
                return Outcome {
                    emulator: emu,
                    console: text,
                };
            }
            assert!(
                started.elapsed().as_secs() < crate::console::MAX_WALL_SECS,
                "{}: wall-clock timeout, console=
{text}",
                rom.display()
            );
        }
        let console = crate::console::read_console(&emu);
        Outcome {
            emulator: emu,
            console,
        }
    }

    /// Asserts a `passed` / `all tests complete` verdict without `failed`.
    pub fn assert_passed(rom: &std::path::Path, max_frames: i32) {
        let outcome = run(rom, max_frames, |_, _| {}, |_| {});
        let lower = outcome.console.to_lowercase();
        assert!(
            (lower.contains("passed") || lower.contains("all tests complete"))
                && !lower.contains("failed"),
            "{}: console=
{}",
            rom.display(),
            outcome.console
        );
    }
}

/// Expands one independent `#[test]` per ROM, mirroring xUnit `[MemberData]`.
///
/// A failing ROM therefore fails exactly one test, and `cargo test` (with its
/// default thread pool) runs the ROMs in parallel.
#[macro_export]
macro_rules! blargg_rom_tests {
    ($( $name:ident => $rom:expr $(, max_frames = $mf:expr )? ; )*) => {
        $(
            #[test]
            fn $name() {
                let frames = 1000 $( - 1000 + $mf )?;
                $crate::blargg::assert_pass(&$crate::testrom_path($rom), frames);
            }
        )*
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn testrom_path_finds_shared_roms() {
        assert!(testrom_path("nestest.nes").exists());
        assert!(testrom_path("nestest.log").exists());
    }

    #[test]
    fn temp_dir_guard_creates_and_cleans_up() {
        let dir = TempDirGuard::new("selfcheck");
        let file = dir.join("payload.bin");
        std::fs::write(&file, b"x").unwrap();
        assert!(file.exists());
        let path = dir.path().to_path_buf();
        drop(dir);
        assert!(!path.exists());
    }
}
