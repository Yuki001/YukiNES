//! Register wiring, externally driven signals and save-state continuity.

use yukines_core::{mappers::PpuBusCtx, ppu::Mirroring, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn image(mapper: u16, submapper: u8, ram: u8) -> Vec<u8> {
    build(Spec {
        mapper,
        submapper,
        prg_banks16k: 16,
        chr_banks8k: 16,
        prg_ram_byte10: ram,
        ..Spec::default()
    })
}

fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.load_battery_from_disk = false;
    e.config.auto_save_battery = false;
    e.config.auto_patch = false;
    e.load_rom_from_bytes(rom, "registers.nes").unwrap();
    e
}

fn restore(e: &Emulator, rom: &[u8]) -> Emulator {
    let mut other = load(rom);
    other.load_state(&e.save_state().unwrap()).unwrap();
    other
}

fn write(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 0);
}

fn read(e: &mut Emulator, addr: u16) -> u8 {
    let peek = e.bus().peek(addr);
    assert_eq!(peek, e.bus_mut().cpu_read(addr, 0), "peek at {addr:04X}");
    peek
}

fn chr(e: &mut Emulator, addr: u16) -> u8 {
    e.cart_mut().ppu_read(addr, &PpuBusCtx::default())
}

fn serial(e: &mut Emulator, addr: u16, value: u8) {
    for i in 0..5 {
        write(e, addr, (value >> i) & 1);
    }
}

#[test]
fn vrc1_four_screen_is_wired_independently_of_chr_high_bits() {
    let mut rom = image(75, 0, 0);
    rom[6] |= 8;
    let mut e = load(&rom);
    assert_eq!(e.cart().data.mirroring, Mirroring::FourScreen);
    for mode in 0..8 {
        write(&mut e, 0x9000, mode);
        assert_eq!(e.cart().data.mirroring, Mirroring::FourScreen);
        assert_eq!(chr(&mut e, 0), (mode & 2) << 5);
        assert_eq!(chr(&mut e, 0x1000), (mode & 4) << 4);
    }
    e = restore(&e, &rom);
    assert_eq!(e.cart().data.mirroring, Mirroring::FourScreen);
    e.reset();
    assert_eq!(e.cart().data.mirroring, Mirroring::FourScreen);
}

#[test]
fn mmc2_and_mmc4_latch_only_after_the_selected_reads() {
    for m in [9, 10] {
        let mut rom = image(m, 0, 0);
        for (i, bank) in rom[16 + 262144..].chunks_mut(4096).enumerate() {
            bank.fill(i as u8);
        }
        let mut e = load(&rom);
        for i in 0..4 {
            write(&mut e, 0xB000 + i * 4096, i as u8 + 1);
        }
        for (base, fd, fe) in [(0, 1, 2), (0x1000, 3, 4)] {
            for offset in 0..16 {
                let selects = offset == 8 || (offset > 8 && (m == 10 || base != 0));
                let trigger = base + 0xFD0 + offset;
                chr(&mut e, base + 0xFE8);
                e.cart_mut().ppu_write(trigger, 0, &PpuBusCtx::default());
                e.cart_mut().ppu_read(
                    trigger,
                    &PpuBusCtx {
                        display_only: true,
                        ..Default::default()
                    },
                );
                assert_eq!(chr(&mut e, trigger), fe);
                assert_eq!(chr(&mut e, base), if selects { fd } else { fe });
                chr(&mut e, base + 0xFD8);
                assert_eq!(chr(&mut e, trigger + 16), fd);
                assert_eq!(chr(&mut e, base), if selects { fe } else { fd });
            }
        }
        chr(&mut e, 0xFD8);
        chr(&mut e, 0x1FE8);
        e = restore(&e, &rom);
        assert_eq!([chr(&mut e, 0), chr(&mut e, 0x1000)], [1, 4]);
        chr(&mut e, 0xFE8);
        write(&mut e, 0x2006, 0x0F);
        write(&mut e, 0x2006, 0xD8);
        for expected in [None, Some(2), Some(1)] {
            for _ in 0..12 {
                e.bus_mut().tick_ppu();
            }
            let byte = e.bus_mut().cpu_read(0x2007, 0);
            if let Some(value) = expected {
                assert_eq!(byte, value);
            }
        }
    }
}

#[test]
fn txrom_protection_and_bank_registers_survive_reset_button() {
    for m in [4, 118, 119] {
        let rom = image(m, 0, 7);
        let mut e = load(&rom);
        write(&mut e, 0x8000, 6);
        write(&mut e, 0x8001, 5);
        write(&mut e, 0xA001, 0x80);
        write(&mut e, 0x6001, 0x5A);
        write(&mut e, 0xA001, 0xC0);
        e.soft_reset();
        e = restore(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), 5);
        write(&mut e, 0x6001, 0x47);
        assert_eq!(read(&mut e, 0x6001), 0x5A);
        write(&mut e, 0xA001, 0);
        write(&mut e, 0x6001, 0x99);
        write(&mut e, 0x44, 0xB6);
        assert_eq!(read(&mut e, 0x6001), 0xB6);
        write(&mut e, 0xA001, 0x80);
        assert_eq!(read(&mut e, 0x6001), 0x5A);
        e.reset();
        assert_eq!(read(&mut e, 0x8000), 0);
    }
}

#[test]
fn external_work_ram_requires_a_populated_socket_on_nes2_boards() {
    for m in [
        1, 4, 9, 10, 24, 26, 64, 65, 67, 73, 75, 76, 85, 88, 118, 119, 154, 155, 206,
    ] {
        for size in [0, 7, 0x70] {
            let rom = image(m, 0, size);
            let mut e = load(&rom);
            match m {
                4 | 118 | 119 => write(&mut e, 0xA001, 0x80),
                24 | 26 => write(&mut e, 0xB003, 0x80),
                85 => write(&mut e, 0xE000, 0x80),
                _ => {}
            }
            write(&mut e, 0x6001, 0x5A);
            write(&mut e, 0x44, 0xB6);
            assert_eq!(
                read(&mut e, 0x6001),
                if size == 0 { 0xB6 } else { 0x5A },
                "mapper {m}, RAM {size}"
            );
            if size == 0 {
                assert_ne!(e.cart().data.wram[1], 0x5A);
            }
        }
    }
    for flag in [0, 2, 4] {
        let mut rom = image(4, 0, 0);
        rom[6] |= flag;
        if flag == 0 {
            rom[7] &= !8;
        } else if flag == 4 {
            rom.splice(16..16, [0x55; 512]);
        }
        let mut e = load(&rom);
        write(&mut e, 0x7001, 0x39);
        write(&mut e, 0x44, 0xB6);
        assert_eq!(read(&mut e, 0x7001), 0x39);
    }
}

#[test]
fn mmc1a_a17_and_consecutive_writes_include_the_fixed_bank_and_state() {
    let rom = image(155, 0, 7);
    let mut e = load(&rom);
    for mode in 0..4 {
        serial(&mut e, 0x8000, mode << 2);
        for prg in 0..32 {
            serial(&mut e, 0xE000, prg);
            let mut expected = match mode {
                0 | 1 => [prg & 14, prg | 1],
                2 => [0, prg],
                _ => [prg, 15],
            };
            for bank in &mut expected {
                *bank &= 15;
                if prg & 16 != 0 {
                    *bank = (*bank & 7) | (prg & 8);
                }
            }
            assert_eq!(
                [read(&mut e, 0x8000) / 2, read(&mut e, 0xC000) / 2],
                expected
            );
        }
    }
    e.reset();
    e.bus_mut().cpu_write(0xE000, 1, 1);
    e = restore(&e, &rom);
    for (t, v) in [(2, 1), (9, 0), (12, 0), (15, 0), (18, 0)] {
        e.bus_mut().cpu_write(0xE000, v, t);
    }
    assert_eq!(read(&mut e, 0x8000), 2);
}

#[test]
fn chr_ram_writes_use_the_selected_read_bank() {
    for (m, s, reg, page) in [
        (9, 0, 0xC000, 1),
        (10, 0, 0xC000, 1),
        (18, 0, 0xA000, 2),
        (21, 1, 0xB000, 2),
        (22, 0, 0xB000, 4),
        (23, 2, 0xB000, 2),
        (23, 3, 0xB000, 2),
        (25, 1, 0xB000, 2),
        (65, 0, 0xB000, 2),
        (67, 0, 0x8800, 1),
        (75, 0, 0xE000, 1),
        (88, 0, 0x8001, 2),
        (154, 0, 0x8001, 2),
        (155, 0, 0xA000, 1),
        (206, 0, 0x8001, 2),
    ] {
        let mut rom = image(m, s, 0);
        rom.truncate(16 + 262144);
        rom[5] = 0;
        rom[11] = 7;
        let mut e = load(&rom);
        let select = |e: &mut Emulator, v| {
            if m == 155 {
                serial(e, 0x8000, 0x1C);
                serial(e, reg, v);
            } else {
                write(e, reg, v);
            }
        };
        select(&mut e, 0);
        let old = chr(&mut e, 0x23);
        select(&mut e, page);
        let new = old ^ 0x5A;
        e.cart_mut().ppu_write(0x23, new, &PpuBusCtx::default());
        assert_eq!(chr(&mut e, 0x23), new, "mapper {m}.{s}");
        e = restore(&e, &rom);
        assert_eq!(chr(&mut e, 0x23), new, "mapper {m}.{s}");
        select(&mut e, 0);
        assert_eq!(chr(&mut e, 0x23), old, "mapper {m}.{s}");
    }
}

#[test]
fn vrc4_mirroring_alias_follows_wiring_and_leaves_mode_separate() {
    for (m, s, a0, a1) in [
        (21, 1, 2, 4),
        (21, 2, 64, 128),
        (23, 1, 1, 2),
        (23, 2, 4, 8),
        (25, 1, 2, 1),
        (25, 2, 8, 4),
    ] {
        let rom = image(m, s, 0);
        let mut e = load(&rom);
        write(&mut e, 0x9000, 0);
        write(&mut e, 0x9000 | a0, 1);
        write(&mut e, 0x9000 | a1, 2);
        assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
        assert_eq!(
            restore(&e, &rom).cart().data.mirroring,
            Mirroring::Horizontal
        );
    }
}

#[test]
fn namco_register_range_and_separate_mirror_latch() {
    for m in [76, 88, 154, 206] {
        let rom = image(m, 0, 0);
        let mut e = load(&rom);
        write(&mut e, 0x9FFE, 6);
        write(&mut e, 0x9FFF, 2);
        for addr in [0xA001, 0xC001, 0xE001, 0xFFFF] {
            write(&mut e, addr, 5);
            assert_eq!(read(&mut e, 0x8000), 2, "mapper {m}");
        }
        if m == 154 {
            write(&mut e, 0x8000, 0x40);
            assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
            write(&mut e, 0x8001, 0);
            assert_eq!(e.cart().data.mirroring, Mirroring::SingleLow);
            write(&mut e, 0xFFFF, 0x40);
            assert_eq!(
                restore(&e, &rom).cart().data.mirroring,
                Mirroring::SingleHigh
            );
        }
        if matches!(m, 88 | 154) {
            write(&mut e, 0x8000, 0);
            write(&mut e, 0x8001, 0x43);
            assert_eq!(chr(&mut e, 0), 2);
            assert_eq!(chr(&mut e, 0x400), 3);
            assert_eq!(chr(&mut e, 0x1000), 64);
        }
    }
}

#[test]
fn ss88006_ignores_a11_for_both_banking_register_groups() {
    let rom = image(18, 0, 0);
    let mut e = load(&rom);
    for (addr, value) in [
        (0x8000, 2),
        (0x8002, 3),
        (0x8800, 5),
        (0xA000, 4),
        (0xA002, 8),
        (0xA800, 12),
    ] {
        write(&mut e, addr, value);
    }
    e = restore(&e, &rom);
    assert_eq!([read(&mut e, 0x8000), read(&mut e, 0xA000)], [5, 3]);
    assert_eq!([chr(&mut e, 0), chr(&mut e, 0x400)], [12, 8]);
}

#[test]
fn x1005_mirrors_128_bytes_and_imports_legacy_battery_blocks() {
    let mut rom = image(80, 0, 0x10);
    rom[6] |= 2;
    let mut e = load(&rom);
    write(&mut e, 0x7EF8, 0xA3);
    write(&mut e, 0x7F12, 0x5A);
    assert_eq!(read(&mut e, 0x7F92), 0x5A);
    write(&mut e, 0x7F92, 0xAB);
    e = restore(&e, &rom);
    assert_eq!(read(&mut e, 0x7F12), 0xAB);
    let saved = e.cart().battery_bytes();
    for (data, v) in [
        (vec![0x19; 128], 0x19),
        (vec![0x37; 256], 0x37),
        (saved, 0xAB),
    ] {
        e.cart_mut().load_battery_bytes(&data).unwrap();
        assert_eq!(read(&mut e, 0x7F92), v);
        assert_eq!(read(&mut e, 0x7F12), v);
    }
}

#[test]
fn vrc3_enabling_loads_both_bytes_before_a_mode_change() {
    let rom = image(73, 0, 0);
    let mut e = load(&rom);
    for (addr, value) in [
        (0x8000, 12),
        (0x9000, 15),
        (0xA000, 15),
        (0xB000, 15),
        (0xC000, 7),
    ] {
        write(&mut e, addr, value);
    }
    e.bus_mut().tick_cart();
    e = restore(&e, &rom);
    write(&mut e, 0xC000, 1);
    write(&mut e, 0xD000, 0);
    for irq in [false, false, true] {
        e.bus_mut().tick_cart();
        assert_eq!(e.cart().irq_line(), irq);
    }
}

#[test]
fn fcg12_counter_continues_through_underflow() {
    let rom = image(16, 4, 0);
    let mut e = load(&rom);
    for (addr, value) in [(0x600B, 1), (0x600C, 0), (0x600A, 1)] {
        write(&mut e, addr, value);
    }
    e.bus_mut().tick_cart();
    assert!(!e.cart().irq_line());
    e.bus_mut().tick_cart();
    assert!(e.cart().irq_line());
    write(&mut e, 0x600A, 1);
    e = restore(&e, &rom);
    for _ in 0..65535 {
        e.bus_mut().tick_cart();
        assert!(!e.cart().irq_line());
    }
    e.bus_mut().tick_cart();
    assert!(e.cart().irq_line());
}
