//! JY-010, Maxi-15 prototype and 24-in-1 variants.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m051_rev1_outer_lines() {
    assert_case_passes(
        "extended/mapper_multicart_subtypes.json",
        "m051_rev1_outer_lines",
    );
}

#[test]
fn m234_prototype_read_window() {
    assert_case_passes(
        "extended/mapper_multicart_subtypes.json",
        "m234_prototype_read_window",
    );
}

#[test]
fn m234_small_prototype() {
    assert_case_passes(
        "extended/mapper_multicart_subtypes.json",
        "m234_small_prototype",
    );
}

#[test]
fn m235_fixed_upper_and_pattern_write() {
    assert_case_passes(
        "extended/mapper_multicart_subtypes.json",
        "m235_fixed_upper_and_pattern_write",
    );
}

#[test]
fn prototype_peek_and_restore_preserve_the_remaining_window() {
    use yukines_core::Emulator;
    use yukines_tests::synthetic_rom::{build, Spec};

    let mut rom = build(Spec {
        mapper: 234,
        submapper: 1,
        prg_banks16k: 32,
        chr_banks8k: 64,
        ..Spec::default()
    });
    rom[16] = 0;
    rom[16 + 0x120] = 3;
    rom[16 + 3 * 32768] = 99;
    let machine = || {
        let mut e = Emulator::new();
        e.config.auto_patch = false;
        e.config.auto_save_battery = false;
        e.config.load_battery_from_disk = false;
        e.load_rom_from_bytes(&rom, "maxi.nes").unwrap();
        e
    };
    let mut e = machine();
    let b = e.bus_mut();
    b.peek(0x4180);
    b.cpu_read(0x8120, 0);
    assert_eq!(b.peek(0x8000), 0);
    b.cpu_read(0x4180, 1);
    b.tick_cart();
    b.tick_cart();
    assert_eq!(b.peek(0x8120), 3);
    assert_eq!(b.peek(0x8000), 0);
    let save = e.save_state().unwrap();
    for ticks in [4, 5, 6] {
        let mut other = machine();
        other.load_state(&save).unwrap();
        let b = other.bus_mut();
        for _ in 2..ticks {
            b.tick_cart();
        }
        b.cpu_read(0x8120, ticks);
        assert_eq!(b.peek(0x8000), if ticks < 5 { 99 } else { 0 });
    }
}
