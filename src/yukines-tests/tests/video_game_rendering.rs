//! End-to-end rendering tests: real homebrew/test games must boot, run and
//! render meaningful, varied graphics (P2/T06 gate).

use std::collections::HashSet;

use yukines_core::Emulator;
use yukines_tests::testrom_path;

fn run_and_analyze(rom: &std::path::Path, frames: usize) -> (usize, usize) {
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).expect("ROM loads");
    for _ in 0..frames {
        emu.step_frame();
    }
    let fb = emu.framebuffer();
    let distinct: HashSet<u32> = fb.iter().copied().collect();
    let non_black = fb.iter().filter(|c| (*c & 0x00FF_FFFF) != 0).count();
    (distinct.len(), non_black)
}

#[test]
fn ny2011_renders_varied_scene() {
    let (colors, non_black) = run_and_analyze(&testrom_path("games/ny2011.nes"), 300);
    assert!(colors >= 5, "expected >= 5 colors, got {colors}");
    assert!(
        non_black > 30000,
        "expected many non-black pixels, got {non_black}"
    );
}

#[test]
fn test_240pee_renders_suite() {
    let (colors, non_black) = run_and_analyze(&testrom_path("games/240pee.nes"), 300);
    assert!(colors >= 6, "240pee: expected >= 6 colors, got {colors}");
    assert!(
        non_black > 20000,
        "240pee: expected many non-black pixels, got {non_black}"
    );
}

#[test]
fn test_240pee_bnrom_renders_suite() {
    let (colors, non_black) = run_and_analyze(&testrom_path("games/240pee-bnrom.nes"), 300);
    assert!(
        colors >= 6,
        "240pee-bnrom: expected >= 6 colors, got {colors}"
    );
    assert!(
        non_black > 20000,
        "240pee-bnrom: expected many non-black pixels, got {non_black}"
    );
}

#[test]
fn framebuffer_contents_differ_between_games() {
    let mut emu1 = Emulator::new();
    emu1.load_rom(&testrom_path("games/ny2011.nes").to_string_lossy())
        .unwrap();
    for _ in 0..300 {
        emu1.step_frame();
    }

    let mut emu2 = Emulator::new();
    emu2.load_rom(&testrom_path("games/240pee.nes").to_string_lossy())
        .unwrap();
    for _ in 0..300 {
        emu2.step_frame();
    }

    // the two games must produce different frames (rendering is game-specific)
    assert_ne!(emu1.framebuffer(), emu2.framebuffer());
}
