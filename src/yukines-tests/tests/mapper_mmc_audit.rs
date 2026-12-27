//! MMC board wiring and memory protection regressions.

use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.load_battery_from_disk = false;
    e.config.auto_save_battery = false;
    e.load_rom_from_bytes(rom, "mmc.nes").unwrap();
    e
}

fn write(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 0);
}

fn check_read(e: &mut Emulator, addr: u16, expected: u8) {
    assert_eq!(e.bus().peek(addr), expected, "peek at {addr:04X}");
    assert_eq!(
        e.bus_mut().cpu_read(addr, 0),
        expected,
        "read at {addr:04X}"
    );
}

fn chr0(e: &mut Emulator, value: u8) {
    for bit in 0..5 {
        write(e, 0xA000, (value >> bit) & 1);
    }
}

fn check_mixed_ram(rom: &[u8], select: u8) {
    let mut e = load(rom);
    assert_eq!(e.cart().data.wram.len(), 16384);
    write(&mut e, 0x6000, 0x35);
    chr0(&mut e, select);
    write(&mut e, 0x6000, 0x69);
    let state = e.save_state().unwrap();
    let battery = e.cart().battery_bytes();
    assert_eq!(battery.len(), 12 + 8192);
    assert_eq!(battery[12], 0x69);

    e.reset();
    check_read(&mut e, 0x6000, 0);
    chr0(&mut e, select);
    check_read(&mut e, 0x6000, 0x69);

    let mut fresh = load(rom);
    fresh.cart_mut().load_battery_bytes(&battery).unwrap();
    check_read(&mut fresh, 0x6000, 0);
    chr0(&mut fresh, select);
    check_read(&mut fresh, 0x6000, 0x69);
    chr0(&mut fresh, 0);
    fresh.load_state(&state).unwrap();
    check_read(&mut fresh, 0x6000, 0x69);
    chr0(&mut fresh, 0x18 ^ select);
    check_read(&mut fresh, 0x6000, 0x35);
}

#[test]
fn mmc1_mixed_ram_backs_only_the_high_selection_on_sorom_and_szrom() {
    for (chr_banks8k, select) in [(0, 8), (8, 16)] {
        let rom = build(Spec {
            mapper: 1,
            chr_banks8k,
            battery: true,
            prg_ram_byte10: 0x77,
            ..Spec::default()
        });
        check_mixed_ram(&rom, select);
    }
}

fn unif_sorom() -> Vec<u8> {
    let mut rom = b"UNIF".to_vec();
    rom.resize(32, 0);
    rom.extend_from_slice(b"MAPR\x09\0\0\0NES-SOROM");
    rom.extend_from_slice(b"PRG0\0\x80\0\0");
    rom.resize(rom.len() + 32768, 0);
    rom
}

#[test]
fn unif_sorom_allocates_both_chips_with_or_without_a_battery() {
    let mut rom = unif_sorom();
    let mut e = load(&rom);
    write(&mut e, 0x6000, 0x35);
    chr0(&mut e, 8);
    check_read(&mut e, 0x6000, 0);
    write(&mut e, 0x6000, 0x69);
    e.reset();
    check_read(&mut e, 0x6000, 0);
    chr0(&mut e, 8);
    check_read(&mut e, 0x6000, 0);
    rom.extend_from_slice(b"BATR\x01\0\0\0\x01");
    check_mixed_ram(&rom, 8);
}

#[test]
fn unif_sorom_can_restore_a_legacy_single_chip_state() {
    let rom = unif_sorom();
    let mut old = load(&rom);
    old.cart_mut().data.wram.truncate(8192);
    old.cart_mut().data.wram[0] = 0x41;
    old.cart_mut().data.chr[0] = 0x57;
    chr0(&mut old, 8);
    let state = old.save_state().unwrap();
    let mut fresh = load(&rom);
    fresh.load_state(&state).unwrap();
    assert_eq!(fresh.cart().data.chr[0], 0x57);
    check_read(&mut fresh, 0x6000, 0x41);
    write(&mut fresh, 0x6000, 0x69);
    chr0(&mut fresh, 0);
    check_read(&mut fresh, 0x6000, 0x41);
}

#[test]
fn mmc6_master_disable_clears_both_grants_and_blocks_preloading() {
    let mut e = load(&build(Spec {
        mapper: 4,
        submapper: 1,
        prg_ram_byte10: 4,
        ..Spec::default()
    }));
    write(&mut e, 0x8000, 0x20);
    write(&mut e, 0xA001, 0xF0);
    write(&mut e, 0x7000, 0x35);
    write(&mut e, 0x7200, 0x69);
    for preload in [false, true] {
        write(&mut e, 0x9FFE, 0);
        if preload {
            write(&mut e, 0xBFFF, 0xF0);
        }
        let state = e.save_state().unwrap();
        e.load_state(&state).unwrap();
        write(&mut e, 0x8000, 0x20);
        check_read(&mut e, 0x7000, 0x20);
        write(&mut e, 0x7000, 0x5A);
        write(&mut e, 0x7200, 0x5A);
        write(&mut e, 0xA001, 0xF0);
        check_read(&mut e, 0x7000, 0x35);
        check_read(&mut e, 0x7200, 0x69);
    }
    e.soft_reset();
    write(&mut e, 0x8000, 0x20);
    check_read(&mut e, 0x7000, 0x20);
}

#[test]
fn mapper45_new_year_menu_selects_one_active_low_line_and_leaves_d1_d7_floating() {
    let mut e = load(&build(Spec {
        mapper: 45,
        ..Spec::default()
    }));
    for dip in 0..8 {
        for bit in 0..8 {
            for bus in [0x52, 0xA5] {
                write(&mut e, 0, bus);
                check_read(&mut e, 0x4FFF, bus);
                let d0 = u8::from(bit != dip);
                check_read(&mut e, 0x5000 | (0x10 << bit), (bus & 0xFE) | d0);
            }
        }
        let state = e.save_state().unwrap();
        e.soft_reset();
        e.load_state(&state).unwrap();
        assert_eq!(e.bus().peek(0x5000 | (0x10 << dip)) & 1, 0);
        e.soft_reset();
    }
    assert_eq!(e.bus().peek(0x5010) & 1, 0);
}

#[test]
fn mapper45_disconnected_prg_preserves_the_cpu_bus() {
    let mut e = load(&build(Spec {
        mapper: 45,
        ..Spec::default()
    }));
    e.soft_reset();
    for byte in [0, 0x80, 0x0F, 0] {
        write(&mut e, 0x6000, byte);
    }
    write(&mut e, 0, 0xA5);
    check_read(&mut e, 0x8000, 0xA5);
    write(&mut e, 0, 0x5A);
    check_read(&mut e, 0xFFFF, 0x5A);
    e.soft_reset();
    check_read(&mut e, 0x8000, 0);
}

#[test]
fn mapper118_nametable_peek_and_read_follow_ciram_selection_after_state_load() {
    let mut e = load(&build(Spec {
        mapper: 118,
        ..Spec::default()
    }));
    write(&mut e, 0x8000, 0);
    write(&mut e, 0x8001, 0x80);
    e.cart_mut().write_nt(0x2010, 0x57);
    e.cart_mut().write_nt(0x2810, 0x36);
    let state = e.save_state().unwrap();
    write(&mut e, 0x8001, 0);
    assert_eq!(e.cart().peek_nt(0x2010, &Default::default()), 0x36);
    e.cart_mut().write_nt(0x2010, 0);
    e.load_state(&state).unwrap();
    for (addr, byte) in [
        (0x2010, 0x57),
        (0x2410, 0x57),
        (0x2810, 0x36),
        (0x2C10, 0x36),
    ] {
        assert_eq!(e.cart().peek_nt(addr, &Default::default()), byte);
        assert_eq!(e.cart_mut().read_nt(addr, &Default::default()), byte);
    }
}
