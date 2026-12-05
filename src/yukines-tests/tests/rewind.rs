//! Rewind ring buffer tests.

use yukines_core::Emulator;
use yukines_tests::testrom_path;

#[test]
fn rewind_restores_earlier_state() {
    let rom = testrom_path("games/240pee.nes");
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).unwrap();
    emu.config.rewind_interval = 1;

    emu.step_frame();
    emu.update_rewind();
    let f1 = emu.frame_count();

    for _ in 0..5 {
        emu.step_frame();
        emu.update_rewind();
    }
    assert_eq!(f1 + 5, emu.frame_count());
    assert!(emu.rewind_count() >= 5);

    // drain snapshots: each step goes back one frame
    assert!(emu.rewind_step());
    assert_eq!(f1 + 4, emu.frame_count());
    while emu.rewind_step() {}
    assert_eq!(f1, emu.frame_count());
    assert!(!emu.rewind_step()); // empty

    // deterministic replay: state restored exactly
    for _ in 0..5 {
        emu.step_frame();
    }
    let a = emu.framebuffer().to_vec();
    emu.config.rewind_interval = 1;

    // reload a clean emulator and replay the same frames for comparison
    let mut emu2 = Emulator::new();
    emu2.load_rom(&rom.to_string_lossy()).unwrap();
    for _ in 0..6 {
        emu2.step_frame();
    }
    assert_eq!(emu2.framebuffer(), a.as_slice());
}

#[test]
fn rewind_respects_capacity() {
    let rom = testrom_path("games/240pee.nes");
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).unwrap();
    emu.config.rewind_interval = 1;
    emu.config.rewind_capacity = 4;
    for _ in 0..10 {
        emu.step_frame();
        emu.update_rewind();
    }
    assert_eq!(4, emu.rewind_count());
}
