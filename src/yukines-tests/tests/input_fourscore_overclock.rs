//! Four Score protocol and PPU overclock tests (P2/T08 gate).

use yukines_core::input::ControllerMode;
use yukines_core::Emulator;
use yukines_tests::testrom_path;

fn load_240pee() -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom(&testrom_path("games/240pee.nes").to_string_lossy())
        .expect("240pee loads");
    emu
}

#[test]
fn four_score_signature_and_pads34() {
    let mut emu = load_240pee();
    // The ROM database auto-selects a Zapper on port 2. This test uses a Four Score.
    emu.config.port2_device = "NesController".into();
    emu.reconnect_devices();
    emu.bus_mut().input.controller_mode = ControllerMode::FourScore;

    emu.bus_mut().input.controller1.set_buttons(0x01); // pad1 A
    emu.bus_mut().input.controller3.set_buttons(0x02); // pad3 B

    emu.bus_mut().cpu_write(0x4016, 1, 0);
    emu.bus_mut().cpu_write(0x4016, 0, 0); // strobe off -> index reset

    // reads 1-8: pad 1 (A pressed -> first read is 1)
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    for _ in 0..7 {
        assert_eq!(0, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    }

    // reads 9-16: pad 3 (B pressed -> second read is 1)
    assert_eq!(0, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    for _ in 0..6 {
        assert_eq!(0, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    }

    // reads 17-24: signature $10 shifted from bit 23 -> 0001 0000
    for expected in [0, 0, 0, 1, 0, 0, 0, 0] {
        assert_eq!(expected, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    }

    // beyond 24: returns 1
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);

    // port 2 signature is $20 -> 0010 0000
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    for _ in 0..16 {
        emu.bus_mut().cpu_read(0x4017, 0);
    }
    for expected in [0, 0, 1, 0, 0, 0, 0, 0] {
        assert_eq!(expected, emu.bus_mut().cpu_read(0x4017, 0) & 1);
    }
}

#[test]
fn nes_mode_still_uses_standard_controller() {
    let mut emu = load_240pee();
    emu.bus_mut().input.controller_mode = ControllerMode::Nes;
    emu.set_buttons1(0x01);
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    for _ in 0..4 {
        emu.step_cpu(); // strobe latches on a GET cycle
    }
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    emu.step_cpu();
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);
}

#[test]
fn overclock_extends_frame_length() {
    let mut emu = load_240pee();
    let c0 = emu.cpu().cycle;
    emu.step_frame();
    let base_len = emu.cpu().cycle - c0;

    emu.bus_mut().ppu.overclock_extra_lines = 100;
    let c1 = emu.cpu().cycle;
    emu.step_frame();
    let oc_len = emu.cpu().cycle - c1;

    // the overclocked frame additionally traverses the vblank region the base
    // measurement stopped at: delta ~= (121 lines * 341) / 3
    let delta = oc_len - base_len;
    assert!(
        (13400..=14300).contains(&delta),
        "overclock delta {delta} out of range"
    );
}
