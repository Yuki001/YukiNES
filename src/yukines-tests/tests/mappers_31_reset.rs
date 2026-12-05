#![allow(non_snake_case)]
//! Mapper 31 hard/soft reset behaviour.
//!
//! Unit and regression test suite.

use yukines_core::emulator::Emulator;

fn create() -> Emulator {
    let mut rom = vec![0u8; 16 + 65536];
    rom[0] = b'N';
    rom[1] = b'E';
    rom[2] = b'S';
    rom[3] = 0x1A;
    rom[4] = 4;
    rom[6] = 0xF0;
    rom[7] = 0x10;
    for bank in 0..16usize {
        for i in 0..4096 {
            rom[16 + bank * 4096 + i] = bank as u8;
        }
    }
    let len = rom.len();
    rom[len - 4] = 0;
    rom[len - 3] = 0xF0;
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "mapper31-reset.nes")
        .expect("mapper 31 ROM loads");
    emu
}

#[test]
fn hard_reset_restores_power_on_banks_before_reading_reset_vector() {
    let mut emu = create();
    for slot in 0..8u16 {
        emu.bus_mut().cpu_write(0x5000 + slot, (slot + 1) as u8, 0);
    }

    emu.reset();

    for slot in 0..7u16 {
        assert_eq!(0, emu.bus_mut().cpu_read(0x8000 + slot * 4096, 0));
    }
    assert_eq!(15, emu.bus_mut().cpu_read(0xF000, 0));
    assert_eq!(0xF000, emu.cpu().pc);
}

#[test]
fn soft_reset_preserves_bank_registers_and_ram() {
    let mut emu = create();
    for slot in 0..7u16 {
        emu.bus_mut().cpu_write(0x5000 + slot, (slot + 1) as u8, 0);
    }
    emu.bus_mut().cpu_write(0x0055, 0xAB, 0);

    emu.soft_reset();

    for slot in 0..7u16 {
        assert_eq!(
            (slot + 1) as u8,
            emu.bus_mut().cpu_read(0x8000 + slot * 4096, 0)
        );
    }
    assert_eq!(0xAB, emu.bus_mut().cpu_read(0x0055, 0));
    assert_eq!(0xF000, emu.cpu().pc);
}
