#![allow(non_snake_case)]

//! Save-state round-trip: restoring must reproduce the exact future emulation
//! (deterministic replay from the saved state) — P3/T09.

use yukines_core::Emulator;
use yukines_tests::testrom_path;

fn save_load_reproduces_identical_frames(rom: &str) {
    let path = testrom_path(rom);

    let mut emu = Emulator::new();
    emu.load_rom(&path.to_string_lossy()).unwrap();
    for _ in 0..100 {
        emu.step_frame();
    }

    let state = emu.save_state().expect("state saves");

    // continue and capture reference frames
    for _ in 0..50 {
        emu.step_frame();
    }
    let reference = emu.framebuffer().to_vec();
    let ref_frame = emu.frame_count();

    // restore and replay the same 50 frames
    let mut emu2 = Emulator::new();
    emu2.load_rom(&path.to_string_lossy()).unwrap();
    for _ in 0..100 {
        emu2.step_frame();
    }
    emu2.load_state(&state).expect("state loads");
    for _ in 0..50 {
        emu2.step_frame();
    }

    assert_eq!(ref_frame, emu2.frame_count());
    assert_eq!(reference, emu2.framebuffer());
}

#[test]
fn save_load_reproduces_identical_frames__rom_games_240pee_nes() {
    save_load_reproduces_identical_frames("games/240pee.nes");
}

#[test]
fn save_load_reproduces_identical_frames__rom_games_ny2011_nes() {
    save_load_reproduces_identical_frames("games/ny2011.nes");
}

#[test]
fn save_state_contains_magic() {
    let mut emu = Emulator::new();
    emu.load_rom(&testrom_path("games/ny2011.nes").to_string_lossy())
        .unwrap();
    for _ in 0..10 {
        emu.step_frame();
    }
    let state = emu.save_state().expect("state saves");
    assert!(state.len() > 1000);
    assert_eq!(b"YUKISTAT", &state[0..8]);
    let mut bad_magic = state.clone();
    bad_magic[0..8].copy_from_slice(&[0x4E, 0x45, 0x53, 0x53, 0x54, 0x41, 0x54, 0x45]);
    assert!(emu.load_state(&bad_magic).is_err());
}

#[test]
fn save_load_reproduces_identical_frames__rom_mmc3_5_mmc3_nes() {
    save_load_reproduces_identical_frames("mmc3/5-MMC3.nes");
}
