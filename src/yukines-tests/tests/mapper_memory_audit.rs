//! Cartridge RAM, serial memory and register decoding on the CPU/PPU buses.

use yukines_core::{
    ppu::Mirroring, savestate::CURRENT_STATE_VERSION, Emulator, StateReader, StateWriter,
};
use yukines_tests::synthetic_rom::{build, Spec};

fn machine(spec: Spec) -> Emulator {
    load_image(&build(spec), "mapper-memory.nes")
}

fn load_image(bytes: &[u8], path: &str) -> Emulator {
    let mut emu = Emulator::new();
    emu.config.auto_patch = false;
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(bytes, path).unwrap();
    emu
}

fn write(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 10);
}

const MIXED_CHR_BOARDS: [u16; 10] = [262, 351, 372, 393, 410, 460, 480, 544, 599, 616];

fn select_pattern_ram(e: &mut Emulator) {
    match e.cart().data.mapper_number {
        id @ (74 | 119 | 191 | 192) => {
            let base = match id {
                119 => 0x40,
                191 => 0x80,
                _ => 8,
            };
            for (reg, page) in [0, 2, 4, 5, 6, 7].into_iter().enumerate() {
                write(e, 0x8000, reg as u8);
                write(e, 0x8001, base | page);
            }
        }
        262 => write(e, 0x4100, 0x40),
        351 => write(e, 0x5002, 1),
        id @ (372 | 410) => {
            for value in [0, 0, if id == 372 { 0x20 } else { 0x40 }, 0] {
                write(e, 0x6000, value);
            }
        }
        393 => write(e, 0x6008, 0),
        480 => write(e, 0x6020, 0),
        544 => {
            for (addr, value) in [(0xb400, 2), (0xb000, 8), (0xbc00, 2), (0xb800, 9)] {
                write(e, addr, value);
            }
        }
        616 => {
            write(e, 0xa001, 0x80);
            write(e, 0x6004, 0);
        }
        _ => {} // RAM is already mapped at reset.
    }
}

#[test]
fn mixed_chr_boards_clear_volatile_pages_and_save_only_the_nvram_tail() {
    for id in MIXED_CHR_BOARDS.into_iter().chain([
        74, 77, 119, 165, 191, 192, 194, 195, 199, 223, 252, 253, 356, 547,
    ]) {
        let mut rom = build(Spec {
            mapper: id,
            submapper: u8::from(id == 480),
            prg_banks16k: 32,
            chr_banks8k: 32,
            battery: true,
            ..Spec::default()
        });
        // The two probes fall on different sides of
        // the volatile / battery boundary. Some boards map only a few slots.
        let (header, lo, hi) = match id {
            74 | 191 | 194 | 544 => (0x44, 0x0027, 0x07ff),
            165 | 192 | 195 => (0x55, 0x0027, 0x0fff),
            77 => (0x56, 0x0827, 0x1fff),
            252 => (0x44, 0x1827, 0x1fff),
            253 => (0x44, 0x1027, 0x17ff),
            _ => (0x66, 0x0027, 0x1fff),
        };
        rom[11] = header;
        let pattern =
            |e: &mut Emulator| [lo, hi].map(|a| e.cart_mut().ppu_read(a, &Default::default()));
        let mut e = load_image(&rom, "mixed.nes");
        select_pattern_ram(&mut e);
        for (addr, value) in [(lo, 0x35), (hi, 0xe1)] {
            e.cart_mut().ppu_write(addr, value, &Default::default());
        }
        assert_eq!(pattern(&mut e), [0x35, 0xe1], "mapper {id} write");
        let state = e.save_state().unwrap();
        let battery = e.cart().battery_bytes();
        e.soft_reset();
        select_pattern_ram(&mut e);
        assert_eq!(pattern(&mut e), [0x35, 0xe1], "mapper {id} soft reset");
        e.reset();
        select_pattern_ram(&mut e);
        assert_eq!(pattern(&mut e), [0, 0xe1], "mapper {id} power");
        let mut fresh = load_image(&rom, "mixed.nes");
        fresh.cart_mut().load_battery_bytes(&battery).unwrap();
        select_pattern_ram(&mut fresh);
        assert_eq!(pattern(&mut fresh), [0, 0xe1], "mapper {id} import");
        let raw = vec![0x69; 64 << (header >> 4)];
        fresh.cart_mut().load_battery_bytes(&raw).unwrap();
        assert_eq!(pattern(&mut fresh), [0, 0x69], "mapper {id} raw");
        fresh.load_state(&state).unwrap();
        assert_eq!(pattern(&mut fresh), [0x35, 0xe1], "mapper {id} state");
    }
}

#[test]
fn mixed_chr_boards_keep_the_main_chip_battery_when_there_is_no_rom() {
    for id in MIXED_CHR_BOARDS
        .into_iter()
        .chain([74, 119, 165, 191, 192, 194, 195, 327, 353, 555, 666])
    {
        let mut rom = build(Spec {
            mapper: id,
            submapper: u8::from(id == 480),
            prg_banks16k: 32,
            chr_banks8k: 0,
            battery: true,
            ..Spec::default()
        });
        rom[11] = 0x70;
        let mut e = load_image(&rom, "pattern-ram.nes");
        // MMC3 boards with RAM in low slots still use the main chip at $1400.
        let addr = if matches!(id, 165 | 194 | 195) {
            0x1427
        } else {
            0x27
        };
        e.cart_mut().ppu_write(addr, 0x53, &Default::default());
        assert_eq!(
            e.cart_mut().ppu_read(addr, &Default::default()),
            0x53,
            "mapper {id} write"
        );
        let mut fresh = load_image(&rom, "pattern-ram.nes");
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        assert_eq!(
            fresh.cart_mut().ppu_read(addr, &Default::default()),
            0x53,
            "mapper {id} import"
        );
    }
}

#[test]
fn copier_chr_power_pattern_preserves_the_nvram_tail() {
    for id in [561, 562] {
        let mut rom = build(Spec {
            mapper: id,
            prg_banks16k: 32,
            chr_banks8k: 0,
            battery: true,
            ..Spec::default()
        });
        rom[11] = 0x66;
        let mut e = load_image(&rom, "copier.nes");
        let sample = |e: &mut Emulator| {
            [0x0fff, 0x1000].map(|a| e.cart_mut().ppu_read(a, &Default::default()))
        };
        e.cart_mut().ppu_write(0x0fff, 0x12, &Default::default());
        e.cart_mut().ppu_write(0x1000, 0x34, &Default::default());
        let state = e.save_state().unwrap();
        let battery = e.cart().battery_bytes();
        e.soft_reset();
        assert_eq!(sample(&mut e), [0x12, 0x34], "mapper {id} soft reset");
        let mut fresh = load_image(&rom, "copier.nes");
        fresh.cart_mut().load_battery_bytes(&battery).unwrap();
        assert_eq!(sample(&mut fresh), [0xff, 0x34], "mapper {id} import");
        e.reset();
        assert_eq!(sample(&mut e), [0xff, 0x34], "mapper {id} power");
        fresh.load_state(&state).unwrap();
        assert_eq!(sample(&mut fresh), [0x12, 0x34], "mapper {id} state");
    }
}

#[test]
fn ling_tong_counts_each_chr_ram_page_once_when_expanding_the_bios_window() {
    let mut rom = build(Spec {
        mapper: 767,
        prg_banks16k: 32,
        chr_banks8k: 0,
        battery: true,
        ..Spec::default()
    });
    // 8 KiB volatile + 16 KiB backed, rounded up to the four BIOS pages.
    rom[11] = 0x87;
    let mut e = load_image(&rom, "ling-tong.nes");
    assert_eq!(e.cart().data.chr.len(), 32768);
    assert_eq!(e.cart().data.chr_ram_size, 32768);
    let sample = |e: &mut Emulator| {
        [0, 1, 2, 3, 4].map(|page| {
            write(e, 0x5388, page);
            e.cart_mut().ppu_read(0x321, &Default::default())
        })
    };
    for page in 0..4 {
        write(&mut e, 0x5388, page);
        e.cart_mut()
            .ppu_write(0x321, 0x40 + page, &Default::default());
    }
    let state = e.save_state().unwrap();
    let battery = e.cart().battery_bytes();
    e.soft_reset();
    assert_eq!(sample(&mut e), [0x40, 0x41, 0x42, 0x43, 0x40]);
    e.reset();
    assert_eq!(sample(&mut e), [0, 0, 0x42, 0x43, 0]);
    let mut fresh = load_image(&rom, "ling-tong.nes");
    fresh.cart_mut().load_battery_bytes(&battery).unwrap();
    assert_eq!(sample(&mut fresh), [0, 0, 0x42, 0x43, 0]);
    fresh.load_state(&state).unwrap();
    assert_eq!(sample(&mut fresh), [0x40, 0x41, 0x42, 0x43, 0x40]);
}

#[test]
fn private_nametables_survive_reset_and_state_but_lose_power() {
    for id in [118, 326, 330, 342, 353, 370, 489, 527, 542, 544, 559] {
        let mut e = machine(Spec {
            mapper: id,
            prg_banks16k: 32,
            chr_banks8k: 32,
            ..Spec::default()
        });
        let addrs = [0x2001, 0x2432, 0x2863, 0x2ff4];
        let read = |e: &Emulator| addrs.map(|a| e.bus().peek_nametable(a));
        let initial = read(&e);
        let bus = e.bus_mut();
        for (addr, value) in addrs.into_iter().zip([1, 2, 3, 4]) {
            bus.ppu.poke_nametable(&mut bus.cart, None, addr, value);
        }
        assert_eq!(read(&e), [1, 2, 3, 4], "mapper {id} write");
        let state = e.save_state().unwrap();
        e.soft_reset();
        assert_eq!(read(&e), [1, 2, 3, 4], "mapper {id} soft reset");
        e.reset();
        assert_eq!(read(&e), initial, "mapper {id} power");
        e.load_state(&state).unwrap();
        assert_eq!(read(&e), [1, 2, 3, 4], "mapper {id} restore");
    }
}

#[test]
fn multicart_373_preserves_only_the_battery_backed_prefix_on_power() {
    let spec = Spec {
        mapper: 373,
        prg_banks16k: 32,
        chr_banks8k: 32,
        battery: true,
        prg_ram_byte10: 0x66,
        ..Spec::default()
    };
    let mut e = machine(spec);
    for byte in [0, 0, 0x0f, 0x40] {
        write(&mut e, 0x6000, byte);
    }
    write(&mut e, 0x6fff, 0x54);
    write(&mut e, 0x7000, 0x98);
    let state = e.save_state().unwrap();
    let mut fresh = machine(spec);
    fresh
        .cart_mut()
        .load_battery_bytes(&e.cart().battery_bytes())
        .unwrap();
    assert_eq!(read(&mut fresh, 0x6fff), 0x54);
    assert_eq!(read(&mut fresh, 0x7000), 0);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x7000), 0x98);
    e.reset();
    assert_eq!(read(&mut e, 0x6fff), 0x54);
    assert_eq!(read(&mut e, 0x7000), 0);
    e.load_state(&state).unwrap();
    assert_eq!(read(&mut e, 0x7000), 0x98);
}

#[test]
fn private_work_ram_obeys_the_battery_boundary_on_power() {
    for (id, enable, value) in [
        (342, 0x5007, 1),
        (392, 0x6000, 0x10),
        (446, 0x5000, 0x88),
        (523, 0xa001, 0x80),
    ] {
        for header in [0x07, 0x66, 0x70] {
            // CoolGirl saves its SRAM as a single block alongside the flash.
            if id == 342 && header == 0x66 {
                continue;
            }
            let spec = Spec {
                mapper: id,
                prg_banks16k: 32,
                chr_banks8k: 32,
                battery: header != 0x07,
                prg_ram_byte10: header,
                ..Spec::default()
            };
            let sample = |e: &mut Emulator| [0x6fff, 0x7000].map(|a| read(e, a));
            let expected = match header {
                0x07 => [0, 0],
                0x66 => [0x54, 0],
                _ => [0x54, 0x98],
            };
            let mut e = machine(spec);
            write(&mut e, enable, value);
            write(&mut e, 0x6fff, 0x54);
            write(&mut e, 0x7000, 0x98);
            let state = e.save_state().unwrap();
            e.soft_reset();
            write(&mut e, enable, value);
            assert_eq!(sample(&mut e), [0x54, 0x98], "mapper {id} soft reset");
            if spec.battery {
                let mut fresh = machine(spec);
                fresh
                    .cart_mut()
                    .load_battery_bytes(&e.cart().battery_bytes())
                    .unwrap();
                write(&mut fresh, enable, value);
                assert_eq!(sample(&mut fresh), expected, "mapper {id} import");
                if header == 0x66 {
                    fresh.cart_mut().load_battery_bytes(&[0x69; 4096]).unwrap();
                    assert_eq!(sample(&mut fresh), [0x69, 0], "mapper {id} raw");
                }
            }
            e.reset();
            write(&mut e, enable, value);
            assert_eq!(sample(&mut e), expected, "mapper {id} power {header:02x}");
            e.load_state(&state).unwrap();
            assert_eq!(sample(&mut e), [0x54, 0x98], "mapper {id} state");
        }
    }
}

#[test]
fn unif_famicombox_loses_all_four_expansion_ram_windows_on_power() {
    let mut e = load_image(&super::mappers_unif::unif_image("SSS-NROM-256"), "box.unf");
    let addrs = [0x0821, 0x1021, 0x1821, 0x6021, 0x7fff];
    let sample = |e: &mut Emulator| addrs.map(|a| read(e, a));
    for (a, v) in addrs.into_iter().zip(1..=5) {
        write(&mut e, a, v);
    }
    let state = e.save_state().unwrap();
    e.soft_reset();
    assert_eq!(sample(&mut e), [1, 2, 3, 4, 5]);
    e.reset();
    assert_eq!(sample(&mut e), [0; 5]);
    e.load_state(&state).unwrap();
    assert_eq!(sample(&mut e), [1, 2, 3, 4, 5]);
}

#[test]
fn unif_810131c_restores_latched_mirroring_and_powers_up_on_the_first_ppu_slot() {
    let mut e = load_image(
        &super::mappers_unif::unif_image("BMC-81-01-31-C"),
        "bmc.unf",
    );
    for _ in 0..2 {
        write(&mut e, 0xa001, 0x80);
        write(&mut e, 0x8000, 2);
        write(&mut e, 0x8001, 0x80);
        write(&mut e, 0x6008, 0);
        assert_eq!(e.cart().data.mirroring, Mirroring::SingleLow);
        e.cart_mut().ppu_clock(0x1000, &Default::default());
        assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
        e.soft_reset();
        assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
        let state = e.save_state().unwrap();
        write(&mut e, 0xa000, 1);
        e.load_state(&state).unwrap();
        assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
        e.reset();
    }
}

#[test]
fn unif_810131c_loses_both_pattern_and_nametable_ram_on_power() {
    let mut e = load_image(
        &super::mappers_unif::unif_image("BMC-81-01-31-C"),
        "bmc.unf",
    );
    let select = |e: &mut Emulator| {
        write(e, 0xa001, 0x80);
        write(e, 0x6010, 0);
    };
    let sample = |e: &mut Emulator| {
        [
            e.cart_mut().ppu_read(0x123, &Default::default()),
            e.bus().peek_nametable(0x2321),
        ]
    };
    select(&mut e);
    e.cart_mut().ppu_write(0x123, 0x36, &Default::default());
    let bus = e.bus_mut();
    bus.ppu.poke_nametable(&mut bus.cart, None, 0x2321, 0xe3);
    let state = e.save_state().unwrap();
    e.soft_reset();
    select(&mut e);
    assert_eq!(sample(&mut e), [0x36, 0xe3]);
    e.reset();
    select(&mut e);
    assert_eq!(sample(&mut e), [0; 2]);
    e.load_state(&state).unwrap();
    assert_eq!(sample(&mut e), [0x36, 0xe3]);
}

fn read(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}

fn multicart(mapper: u16, submapper: u8, banks: usize) -> Emulator {
    machine(Spec {
        mapper,
        submapper,
        prg_banks16k: banks,
        chr_banks8k: if matches!(mapper, 200 | 204) { 8 } else { 0 },
        ..Spec::default()
    })
}

#[test]
fn empty_socket_follows_each_bus_value_across_peeks_reads_and_state_restore() {
    for (mapper, sub, latch) in [
        (63, 0, 0x8080),
        (63, 1, 0x8080),
        (221, 0, 0x8080),
        (221, 1, 0x8080),
        (235, 0, 0x81ff),
        (235, 1, 0x8118),
    ] {
        let mut e = multicart(mapper, sub, 32);
        let boot = e.bus().peek(0x8000);
        write(&mut e, latch, 0x66);
        let state = e.save_state().unwrap();
        for pass in 0..2 {
            if pass == 1 {
                e.load_state(&state).unwrap();
            }
            for (addr, bus) in [(0xc002, 0xc0), (0x8010, 0x5a), (0xfffc, 0x27)] {
                e.bus_mut().dma_drive_bus(bus);
                assert_eq!(e.bus().peek(addr), bus, "peek {mapper}.{sub}");
                assert_eq!(read(&mut e, addr), bus, "read {mapper}.{sub}");
            }
            write(&mut e, 0x8000, !boot);
            assert_eq!(read(&mut e, 0x8000), boot);
        }
    }
}

#[test]
fn empty_socket_releases_prg_on_reset_into_the_extra_unrom_chip() {
    let mut e = multicart(235, 0, 72);
    e.cart_mut().data.prg[64 * 0x4000] = 0x64;
    e.cart_mut().data.prg[71 * 0x4000] = 0x71;
    write(&mut e, 0x82ff, 0);
    e.bus_mut().dma_drive_bus(0xa4);
    assert_eq!(e.bus().peek(0x8000), 0xa4);
    // No CPU read between selecting the empty socket and changing chips.
    e.soft_reset();
    assert_eq!(read(&mut e, 0x8000), 0x64);
    assert_eq!(read(&mut e, 0xc000), 0x71);
}

#[test]
fn menu_pads_do_not_replace_game_code_on_ordinary_bank_writes() {
    for mapper in [200, 204] {
        let mut e = multicart(mapper, 0, 8);
        e.cart_mut().data.prg[0x1f250] = 0xa9;
        e.cart_mut().data.prg[0x1f251] = 0x22;
        e.cart_mut().data.prg[0xa3f] = 0x5a;
        e.soft_reset();
        write(&mut e, 0xf008, 0);
        e.bus_mut().dma_drive_bus(0xca);
        assert_eq!(read(&mut e, 0xca3f), 0xca);
        let state = e.save_state().unwrap();
        write(&mut e, 0x9f0f, 0);
        assert_eq!(read(&mut e, 0xf250), 0xa9);
        assert_eq!(read(&mut e, 0xf251), 0x22);
        e.reset();
        write(&mut e, 0xf008, 0);
        assert_eq!(read(&mut e, 0xca3f), 0x5a);
        e.load_state(&state).unwrap();
        e.bus_mut().dma_drive_bus(0xec);
        assert_eq!(read(&mut e, 0xca3f), 0xec);
    }
}

#[test]
fn menu_pad_tables_wrap_at_the_wired_width() {
    for (mapper, sub, banks, latch, table, width) in [
        (200, 0, 8, 0xf008, 0x700, 32),
        (242, 0, 40, 0x80c0, 0x80b00, 16),
        (242, 1, 40, 0x8800, 0x80b00, 16),
        (242, 2, 32, 0xf100, 0xd00, 32),
    ] {
        let mut e = multicart(mapper, sub, banks);
        for i in 0..32 {
            e.cart_mut().data.prg[table + i] = (i + 0x80) as u8;
        }
        let addr = 0xc000 | (table as u16 & 0x3fff);
        for step in 0..=32 {
            write(&mut e, latch, 0);
            let expected = 0x80 + step % width;
            assert_eq!(e.bus().peek(addr), expected);
            assert_eq!(read(&mut e, addr), expected);
            if step == 11 {
                let state = e.save_state().unwrap();
                e.reset();
                write(&mut e, latch, 0);
                assert_eq!(read(&mut e, addr), 0x80);
                e.load_state(&state).unwrap();
                assert_eq!(read(&mut e, addr), expected);
            }
            e.soft_reset();
        }
    }
}

#[test]
fn menu_pad_221_restores_both_address_latches_and_legacy_readback() {
    for sub in [0, 1] {
        let mut e = multicart(221, sub, 32);
        e.cart_mut().data.prg[11 * 0x4000] = 0x6b;
        for option in 0..4 {
            assert_eq!(read(&mut e, 0x6000), option);
            e.soft_reset();
        }
        write(&mut e, 0x8021, 0);
        write(&mut e, 0xc003, 0);
        assert_eq!(e.bus().peek(0x8000), 0x6b);
        let state = e.save_state().unwrap();
        e.reset();
        assert_eq!(read(&mut e, 0x7fff), 0);
        e.load_state(&state).unwrap();
        assert_eq!(read(&mut e, 0x6000), 4);
        assert_eq!(read(&mut e, 0x8000), 0x6b);
        assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);

        // Legacy records ended after the two addresses. Leave the next field intact.
        let mut r = StateReader::new(&[0x21, 0x80, 3, 0xc0, 0x71]);
        let c = e.cart_mut();
        c.mapper
            .load_state(&mut c.data, &mut r, CURRENT_STATE_VERSION)
            .unwrap();
        assert_eq!(r.read_u8().unwrap(), 0x71);
        assert_eq!(read(&mut e, 0x6000), 0xff);
        assert_eq!(read(&mut e, 0x8000), 0x6b);
        e.soft_reset();
        assert_eq!(read(&mut e, 0x6000), 0);
    }
}

#[test]
fn vrc2_floating_bits_and_serial_pin_survive_bus_changes_and_restore() {
    let mut e = multicart(23, 3, 8);
    write(&mut e, 0x6123, 0x85);
    let state = e.save_state().unwrap();
    write(&mut e, 0x6000, 0x44);
    e.bus_mut().dma_drive_bus(0x37);
    assert_eq!(read(&mut e, 0x6fff), 0x36);
    e.load_state(&state).unwrap();
    write(&mut e, 0x7000, 0x08);
    for bus in 0..=255 {
        e.bus_mut().dma_drive_bus(bus);
        assert_eq!(e.bus().peek(0x7000), bus);
        assert_eq!(e.bus().peek(0x60b1), bus | 1);
        assert_eq!(read(&mut e, 0x7fff), bus);
        assert_eq!(read(&mut e, 0x6000), bus | 1);
    }
    e.reset();
    e.bus_mut().dma_drive_bus(0xba);
    assert_eq!(read(&mut e, 0x6000), 0xba);
}

#[test]
fn vrc4_small_ram_wraps_and_disabled_or_missing_ram_floats() {
    for (mapper, sub, control) in [
        (21, 1, 0x9004),
        (21, 2, 0x9080),
        (23, 1, 0x9002),
        (23, 2, 0x9008),
        (25, 1, 0x9001),
        (25, 2, 0x9004),
    ] {
        let mut e = machine(Spec {
            mapper,
            submapper: sub,
            prg_banks16k: 8,
            chr_banks8k: 16,
            prg_ram_byte10: 5,
            ..Spec::default()
        });
        write(&mut e, control, 1);
        write(&mut e, 0x67ff, 0x47);
        for addr in [0x6fff, 0x77ff, 0x7fff] {
            assert_eq!(read(&mut e, addr), 0x47);
        }
        write(&mut e, control, 2);
        write(&mut e, 0x77ff, 0x91);
        e.bus_mut().dma_drive_bus(0x35);
        assert_eq!(e.bus().peek(0x67ff), 0x35);
        assert_eq!(read(&mut e, 0x7fff), 0x35);
        let state = e.save_state().unwrap();
        e.reset();
        e.load_state(&state).unwrap();
        write(&mut e, control, 3);
        assert_eq!(read(&mut e, 0x6fff), 0x47);

        let mut empty = multicart(mapper, sub, 8);
        write(&mut empty, control, 1);
        write(&mut empty, 0x6281, 0xea);
        empty.bus_mut().dma_drive_bus(0xb1);
        assert_eq!(read(&mut empty, 0x6281), 0xb1);
    }
}

#[test]
fn vrc4_prg_swap_keeps_the_trainer_executable() {
    let mut image = build(Spec {
        mapper: 25,
        submapper: 2,
        prg_banks16k: 16,
        chr_banks8k: 8,
        prg_ram_byte10: 7,
        ..Spec::default()
    });
    let prg = &mut image[16..16 + 16 * 16384];
    let last = prg.len() - 8192;
    // LDA #2 / STA $9004 / JMP $7030
    prg[last..last + 8].copy_from_slice(&[0xa9, 2, 0x8d, 4, 0x90, 0x4c, 0x30, 0x70]);
    prg[last + 0x1ffc..last + 0x1ffe].copy_from_slice(&0xe000u16.to_le_bytes());
    let mut trainer = [0; 512];
    trainer[0x30..0x34].copy_from_slice(&[0xa9, 0x5c, 0x85, 0x33]);
    image[6] |= 4;
    image.splice(16..16, trainer);
    let mut e = load_image(&image, "vrc4-trainer.nes");
    for _ in 0..3 {
        e.step_cpu();
    }
    assert_eq!(e.cpu().pc, 0x7030);
    let state = e.save_state().unwrap();
    e.reset();
    e.load_state(&state).unwrap();
    e.step_cpu();
    e.step_cpu();
    assert_eq!(e.cpu().pc, 0x7034);
    assert_eq!(e.bus().ram[0x33], 0x5c);
}

#[test]
fn vrc4_legacy_battery_ram_and_parodius_missing_size() {
    use yukines_core::mappers::registry;
    use yukines_core::rom::CartData;

    let mut rom = build(Spec {
        mapper: 23,
        prg_banks16k: 16,
        chr_banks8k: 16,
        battery: true,
        ..Spec::default()
    });
    rom[7] &= !0x0c;
    rom[8..16].fill(0);
    let mut e = load_image(&rom, "vrc4-legacy.nes");
    write(&mut e, 0x9008, 0);
    write(&mut e, 0x6400, 0x49);
    write(&mut e, 0x7400, 0xb1);
    assert_eq!(read(&mut e, 0x6400), 0x49);
    assert_eq!(read(&mut e, 0x7400), 0xb1);

    for (crc, size, expected) in [(0xa24c_6e22, 0, 2048), (0xa24c_6e22, 8192, 8192), (0, 0, 0)] {
        let mut data = CartData {
            nes2: true,
            mapper_number: 23,
            submapper: 2,
            rom_crc32: crc,
            prg_ram_size: size,
            ..CartData::default()
        };
        let _mapper = registry::create_mapper(&mut data).unwrap();
        assert_eq!(data.prg_ram_size, expected);
    }
}

fn waixing_vrc4(mapper: u16) -> Emulator {
    let mut rom = build(Spec {
        mapper,
        prg_banks16k: 16,
        chr_banks8k: 64,
        prg_ram_byte10: 0x70,
        battery: true,
        ..Spec::default()
    });
    rom[11] = 5; // 2 KiB of volatile CHR RAM alongside CHR ROM.
    load_image(&rom, "waixing.nes")
}

#[test]
fn waixing_vrc4_power_restores_board_selector_after_protection_writes() {
    for (mapper, initial, trigger, selected) in [(252, 6u8, 0xc8, 4), (253, 4u8, 0x88, 0x4c)] {
        let mut e = waixing_vrc4(mapper);
        let addr = u16::from(initial) << 10;
        let ctx = Default::default();
        e.cart_mut().ppu_write(addr, 0x36, &ctx);
        write(&mut e, 0xb000, trigger & 15);
        write(&mut e, 0xb004, trigger >> 4);
        e.cart_mut().ppu_write(0, 0xa6, &ctx);
        write(&mut e, 0xb000, selected & 15);
        write(&mut e, 0xb004, selected >> 4);
        assert_eq!(e.cart_mut().ppu_read(0, &ctx), 0x36);
        assert_eq!(e.cart_mut().ppu_read(addr, &ctx), initial);
        write(&mut e, 0x9000, 3);
        let state = e.save_state().unwrap();
        e.reset();
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        assert_eq!(e.cart_mut().ppu_read(addr, &ctx), 0);
        assert_eq!(e.cart_mut().ppu_read(addr ^ 0x800, &ctx), initial ^ 2);
        e.load_state(&state).unwrap();
        assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
        assert_eq!(e.cart_mut().ppu_read(0, &ctx), 0x36);
        assert_eq!(e.cart_mut().ppu_read(addr, &ctx), initial);
        e.reset();
        assert_eq!(e.cart_mut().ppu_read(addr, &ctx), 0);
        assert_eq!(e.cart_mut().ppu_read(addr ^ 0x800, &ctx), initial ^ 2);
    }
}

#[test]
fn waixing_vrc4_legacy_chr_windows_follow_their_mapped_pages() {
    for (mapper, initial) in [(252, 6u8), (253, 4u8)] {
        for alternate in [false, true] {
            let mut e = waixing_vrc4(mapper);
            let mut w = StateWriter::new();
            w.write_bytes(&[0; 2]);
            // The even page is hidden. Two windows may show the odd page.
            for slot in 0..8 {
                w.write_u16(if slot == 2 || (alternate && slot == 1) {
                    u16::from(initial + 1)
                } else {
                    0x33
                });
            }
            w.write_bytes(&[0, 1, 0xfe, initial]);
            for slot in 0..8 {
                let value = if alternate && (slot == initial || slot == 1) {
                    0
                } else {
                    0x50 + slot
                };
                w.write_bytes(&[value; 1024]);
            }
            w.write_bytes(&[0xa3, 0, 0x70, 0, 0, 1, 0x39]);
            let bytes = w.into_bytes();
            let mut r = StateReader::new(&bytes);
            let cart = e.cart_mut();
            cart.mapper
                .load_state(&mut cart.data, &mut r, CURRENT_STATE_VERSION)
                .unwrap();
            assert_eq!(r.read_u8().unwrap(), 0x39);
            assert!(cart.mapper.irq_line());
            let ctx = Default::default();
            assert_eq!(cart.ppu_read(0xbff, &ctx), 0x52);
            write(&mut e, 0xb004, 0);
            write(&mut e, 0xb000, initial);
            assert_eq!(
                e.cart_mut().ppu_read(0x3ff, &ctx),
                if alternate { 0x50 } else { 0x50 + initial }
            );
            let state = e.save_state().unwrap();
            e.reset();
            e.load_state(&state).unwrap();
            write(&mut e, 0xb000, initial + 1);
            assert_eq!(e.cart_mut().ppu_read(0x3ff, &ctx), 0x52);
        }
    }
}

#[test]
fn fong_shen_bang_consumes_both_legacy_ram_layouts_without_exposing_the_extra_page() {
    for tagged in [false, true] {
        let mut e = multicart(246, 0, 32);
        let mut w = StateWriter::new();
        w.write_bytes(&[0; 8]);
        if tagged {
            w.write_bytes(b"246W");
            write(&mut e, 0x6800, 0x63);
        } else {
            w.write_bytes(&[0x22; 0x800]);
            w.write_bytes(&[0x63; 0x800]);
        }
        w.write_bytes(&[0x91; 0x1000]);
        w.write_u8(0x77);
        let old = w.into_bytes();
        let mut r = StateReader::new(&old);
        let c = e.cart_mut();
        c.mapper
            .load_state(&mut c.data, &mut r, CURRENT_STATE_VERSION)
            .unwrap();
        assert_eq!(r.read_u8().unwrap(), 0x77);
        assert_eq!(read(&mut e, 0x6800), 0x63);
        write(&mut e, 0x7800, 0xb7);
        let state = e.save_state().unwrap();
        e.load_state(&state).unwrap();
        e.bus_mut().dma_drive_bus(0x40);
        assert_eq!(read(&mut e, 0x7800), 0x40);
        assert_eq!(read(&mut e, 0x6800), 0x63);
    }
}

fn x1017(mapper: u16) -> Emulator {
    machine(Spec {
        mapper,
        prg_banks16k: 8,
        chr_banks8k: 16,
        battery: true,
        prg_ram_byte10: 0x70,
        ..Spec::default()
    })
}

#[test]
fn x1017_ram_keys_gate_distinct_banks_and_leave_the_register_area_unmapped() {
    for mapper in [82, 552] {
        let mut e = x1017(mapper);
        let banks = [
            (0x7ef7, 0xca, 0x6000, 0x67ff),
            (0x7ef8, 0x69, 0x6800, 0x6fff),
            (0x7ef9, 0x84, 0x7000, 0x73ff),
        ];
        for (reg, key, start, end) in banks {
            write(&mut e, reg, key);
            write(&mut e, start + 1, key);
            write(&mut e, end, !key);
            write(&mut e, reg, !key);
            write(&mut e, start + 1, 0x18);
            e.bus_mut().dma_drive_bus(0xab);
            assert_eq!(read(&mut e, start + 1), 0);
            for (r, _, _, other) in banks {
                assert_eq!(read(&mut e, other), 0, "bank at ${r:04x}");
            }
        }
        let locked = e.save_state().unwrap();
        for (reg, key, start, end) in banks {
            write(&mut e, reg, key);
            assert_eq!(read(&mut e, start + 1), key);
            assert_eq!(read(&mut e, end), !key);
        }
        for a in [0x7400, 0x7eef, 0x7ef0, 0x7efd, 0x7fff] {
            write(&mut e, a, 0x38);
            assert_eq!(read(&mut e, a), 0);
            assert_eq!(e.bus().peek(a), 0);
        }
        let mut fresh = x1017(mapper);
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        e.load_state(&locked).unwrap();
        for target in [&mut e, &mut fresh] {
            for (reg, key, start, end) in banks {
                assert_eq!(read(target, start + 1), 0);
                write(target, reg, key);
                assert_eq!(read(target, start + 1), key);
                assert_eq!(read(target, end), !key);
            }
        }
    }
}

#[test]
fn x1017_each_kib_has_a_data_latch_unaffected_by_debug_reads() {
    for mapper in [82, 552] {
        let mut e = x1017(mapper);
        for (reg, value) in [(0x7ef7, 0xca), (0x7ef8, 0x69), (0x7ef9, 0x84)] {
            write(&mut e, reg, value);
        }
        for i in 0..5u8 {
            let page = 0x6000 + u16::from(i) * 1024;
            write(&mut e, page + 1, 0x51 + i);
            write(&mut e, page + 2, 0x91 + i);
        }
        let state = e.save_state().unwrap();
        let mut fresh = x1017(mapper);
        fresh.load_state(&state).unwrap();
        for i in 0..5u8 {
            let page = 0x6000 + u16::from(i) * 1024;
            assert_eq!(fresh.bus().peek(page + 1), 0x51 + i);
            assert_eq!(read(&mut fresh, page), 0x91 + i);
            assert_eq!(read(&mut fresh, page + 1), 0x51 + i);
            assert_eq!(read(&mut fresh, page), 0x51 + i);
        }
        fresh.reset();
        assert_eq!(read(&mut fresh, 0x6001), 0);
        write(&mut fresh, 0x7ef7, 0xca);
        assert_eq!(read(&mut fresh, 0x6000), 0);
        assert_eq!(read(&mut fresh, 0x6001), 0x51);
    }
}

#[test]
fn x1017_old_states_keep_access_to_saved_ram() {
    for mapper in [82, 552] {
        let mut e = x1017(mapper);
        let mut w = StateWriter::new();
        e.cart().mapper.save_state(&mut w);
        let mut legacy = w.into_bytes();
        let offset = legacy.windows(4).rposition(|s| s == b"X117").unwrap();
        legacy.truncate(offset);
        legacy.push(0x81);
        let c = e.cart_mut();
        c.data.wram[0] = 0xa4;
        c.data.wram[0x13ff] = 0x73;
        let mut r = StateReader::new(&legacy);
        c.mapper
            .load_state(&mut c.data, &mut r, CURRENT_STATE_VERSION)
            .unwrap();
        assert_eq!(r.read_u8().unwrap(), 0x81);
        assert_eq!(read(&mut e, 0x6000), 0xa4);
        assert_eq!(read(&mut e, 0x73ff), 0x73);
        assert!(!e.cart().irq_line());
    }
}

fn split_board(mapper: u16, memory: u8) -> Emulator {
    machine(Spec {
        mapper,
        prg_banks16k: 32,
        chr_banks8k: 0,
        battery: memory & 0xf0 != 0,
        prg_ram_byte10: memory,
        ..Spec::default()
    })
}

#[test]
fn yancheng_serial_only_boards_leave_the_cpu_ram_window_open() {
    for mapper in [164, 558] {
        let mut e = split_board(mapper, 0x30);
        for a in [0x6000, 0x67ff, 0x7000, 0x7fff] {
            write(&mut e, a, 0x31);
            e.bus_mut().open_bus = 0xcd;
            assert_eq!(e.bus().peek(a), 0xcd);
            assert_eq!(read(&mut e, a), 0xcd);
            assert_eq!(e.cart().data.wram[usize::from(a & 0x1fff)], 0);
        }
        let state = e.save_state().unwrap();
        e.load_state(&state).unwrap();
        e.bus_mut().open_bus = 0x5b;
        assert_eq!(read(&mut e, 0x6000), 0x5b);
    }
}

#[test]
fn yancheng_two_kib_ram_mirrors_and_eight_kib_ram_keeps_all_four_pages() {
    for mapper in [164, 558] {
        let mut small = split_board(mapper, 0x35);
        let mut full = split_board(mapper, 0x37);
        for page in 0..4 {
            let addr = 0x67ff + page * 2048;
            write(&mut small, addr, page as u8 + 1);
            write(&mut full, addr, page as u8 + 1);
        }
        let state = small.save_state().unwrap();
        small.reset();
        assert_eq!(read(&mut small, 0x7fff), 0);
        small.load_state(&state).unwrap();
        for page in 0..4 {
            let addr = 0x67ff + page * 2048;
            assert_eq!(small.bus().peek(addr), 4);
            assert_eq!(read(&mut small, addr), 4);
            assert_eq!(read(&mut full, addr), page as u8 + 1);
        }
        small.cart_mut().load_trainer(&[0x57; 512]);
        for addr in [0x6000, 0x69ff, 0x7000, 0x79ff] {
            assert_eq!(read(&mut small, addr), 0x57);
        }
        assert_eq!(read(&mut small, 0x7200), 0);
    }
}

#[test]
fn yancheng_pec9588_without_serial_memory_reads_clock_and_floats_outside_port() {
    let mut e = split_board(164, 0x07);
    assert!(e.cart().mapper.get_battery_blocks().is_empty());
    for data in [0x01, 0x04, 0x10, 0x15, 0x00] {
        write(&mut e, 0x52ff, data);
        for a in [0x5400, 0x5500, 0x57ff] {
            assert_eq!(read(&mut e, a), data & 4);
        }
    }
    for a in [0x4fff, 0x5000, 0x53ff, 0x5800, 0x5fff] {
        e.bus_mut().open_bus = 0x2d;
        assert_eq!(e.bus().peek(a), 0x2d);
        assert_eq!(read(&mut e, a), 0x2d);
    }
}

#[test]
fn nametable_edge_controls_pattern_fetches_and_survives_mid_tile_saves() {
    use yukines_core::mappers::PpuBusCtx;
    let ctx = PpuBusCtx::default();
    let display = PpuBusCtx {
        display_only: true,
        ..ctx
    };

    for mapper in [162, 163, 164, 558] {
        let mut e = split_board(mapper, 7);
        for (addr, value) in [(2, 0x19), (10, 0x39), (0x1002, 0x6f), (0x100a, 0x49)] {
            e.cart_mut().ppu_write(addr, value, &ctx);
        }
        // Latch A9 and A0 on the name byte, before enabling the mode.
        e.cart_mut().ppu_clock(0x2201, &ctx);
        write(&mut e, 0x5000, 0x80);
        let expected = if mapper == 164 { 0x49 } else { 0x6f };
        let state = e.save_state().unwrap();
        let mut copy = split_board(mapper, 7);
        copy.load_state(&state).unwrap();
        for board in [&mut e, &mut copy] {
            let c = board.cart_mut();
            // A display-only pattern read cannot arm another A13 edge.
            c.ppu_read(2, &display);
            c.ppu_clock(0x2000, &ctx);
            assert_eq!(c.ppu_read(2, &ctx), expected, "mapper {mapper}");
            assert_eq!(c.ppu_read(0x100a, &ctx), 0x49);

            // A second nametable byte while A13 is high is an attribute fetch.
            c.ppu_clock(0x2000, &ctx);
            c.ppu_clock(0x23c1, &ctx);
            assert_eq!(c.ppu_read(0x1002, &ctx), 0x19);
            let second_plane = if mapper == 164 { 0x19 } else { 0x39 };
            assert_eq!(c.ppu_read(0x100a, &ctx), second_plane);

            // The auto-switch affects reads. Writes use the PPU address.
            c.ppu_write(0x1002, 0x52, &ctx);
            assert_eq!(c.ppu_read(2, &ctx), 0x19);
            write(board, 0x5000, 0);
            assert_eq!(board.cart_mut().ppu_read(0x1002, &ctx), 0x52);
        }
    }
}

#[test]
fn nametable_latch_uses_scrolled_address_independently_of_the_scanline() {
    use yukines_core::mappers::PpuBusCtx;
    for mapper in [162, 163, 164, 558] {
        let mut e = split_board(mapper, 7);
        write(&mut e, 0x5000, 0x80);
        let c = e.cart_mut();
        c.data.chr[0] = 0x45;
        c.data.chr[0x1000] = 0xb6;
        for (scanline, nt, expected) in [(20, 0x2200, 0xb6), (190, 0x2000, 0x45)] {
            let ctx = PpuBusCtx {
                scanline,
                dot: 320,
                render_enabled: true,
                ..PpuBusCtx::default()
            };
            c.ppu_clock(nt, &ctx);
            c.ppu_clock(0, &ctx);
            assert_eq!(c.ppu_read(0, &ctx), expected);
            assert_eq!(c.ppu_read(0x1000, &ctx), expected);
        }
    }
}

#[test]
fn nametable_latch_observes_blank_period_addresses_without_a_memory_read() {
    use yukines_core::mappers::PpuBusCtx;
    let ctx = PpuBusCtx::default();
    for mapper in [162, 163, 164, 558] {
        let mut e = split_board(mapper, 7);
        write(&mut e, 0x5000, 0x80);
        let c = e.cart_mut();
        c.data.chr[0] = 0x2a;
        c.data.chr[0x1000] = 0x55;
        // With rendering off, PPUADDR still drives A13 even without PPUDATA.
        for addr in [0x2000, 0x23ff, 0x0000, 0x3f00, 0x0000] {
            c.ppu_clock(addr, &ctx);
        }
        assert_eq!(c.ppu_read(0, &ctx), 0x55);
        c.ppu_clock(0x2000, &ctx);
        assert_eq!(c.ppu_read(0x1000, &ctx), 0x2a);
    }
}

#[test]
fn nametable_latch_recovers_the_selected_half_from_legacy_scanline_saves() {
    use yukines_core::mappers::PpuBusCtx;
    let ctx = PpuBusCtx::default();
    for mapper in [162, 163] {
        let mut e = split_board(mapper, 7);
        let c = e.cart_mut();
        c.data.chr[0] = 0x11;
        c.data.chr[0x1000] = 0x88;
        for (line, expected) in [(126, 0x11), (127, 0x88), (238, 0x88), (239, 0x11)] {
            let mut writer = StateWriter::new();
            writer.write_bytes(&[0x80, 0, 0, 0]);
            writer.write_i32(line);
            writer.write_u8(0xbc);
            let bytes = writer.into_bytes();
            let mut reader = StateReader::new(&bytes);
            c.mapper
                .load_state(&mut c.data, &mut reader, CURRENT_STATE_VERSION)
                .unwrap();
            assert_eq!(reader.read_u8().unwrap(), 0xbc);
            assert_eq!(c.ppu_read(0, &ctx), expected);
            c.ppu_clock(0x2000, &ctx);
            assert_eq!(c.ppu_read(0x1000, &ctx), 0x11);
        }
    }
}

#[test]
fn nanjing_protection_port_releases_the_bus_outside_its_window() {
    let mut e = split_board(163, 7);
    for a in [0x4020, 0x4fff, 0x5800, 0x5fff] {
        e.bus_mut().open_bus = 0x3c;
        assert_eq!(e.bus().peek(a), 0x3c);
        assert_eq!(read(&mut e, a), 0x3c);
    }
    assert_eq!(read(&mut e, 0x57ff), 4);
}

fn serial_board(mapper: u16) -> Emulator {
    let mut e = machine(Spec {
        mapper,
        prg_banks16k: 32,
        chr_banks8k: if mapper == 529 { 32 } else { 0 },
        battery: true,
        prg_ram_byte10: if mapper == 529 { 0x20 } else { 0x30 },
        ..Spec::default()
    });
    if mapper == 558 {
        write(&mut e, 0x5300, 1); // Present CLK and DI in their natural order.
    }
    e
}

fn serial_pins(e: &mut Emulator, pins: u8) {
    match e.cart().data.mapper_number {
        529 => write(e, 0xffe0 | u16::from(pins), 0),
        164 => write(e, 0x5200, (pins & 4) << 2 | (pins & 2) << 1 | (pins & 1)),
        _ => write(e, 0x5200, pins),
    }
}

fn serial_shift(e: &mut Emulator, data: u32, width: usize) {
    for bit in (0..width).rev() {
        let pins = 4 | ((data >> bit) & 1) as u8;
        serial_pins(e, pins);
        serial_pins(e, pins | 2);
    }
}

fn serial_command(e: &mut Emulator, command: u32, width: usize) {
    serial_shift(e, command, width);
    serial_pins(e, 0);
}

fn serial_output(e: &mut Emulator) -> u8 {
    match e.cart().data.mapper_number {
        529 => read(e, 0x5000),
        164 => (read(e, 0x5500) >> 2) ^ 1,
        _ => read(e, 0x5000) >> 2,
    }
}

fn serial_read(e: &mut Emulator, width: usize) -> u32 {
    let mut value = 0;
    for _ in 0..width {
        serial_shift(e, 0, 1);
        value = value << 1 | u32::from(serial_output(e));
    }
    value
}

#[test]
fn microwire_writes_require_enable_and_a_complete_selected_command() {
    let mut e = serial_board(529);
    let first = |e: &Emulator| e.cart().mapper.get_battery_blocks()[0][..2].to_vec();
    serial_command(&mut e, 0x5001234, 27); // WRITE before EWEN
    assert_eq!(first(&e), [0xff; 2]);
    serial_command(&mut e, 0x4c0, 11);
    serial_command(&mut e, 0x5001234 >> 1, 26); // Missing the last data bit.
    serial_command(&mut e, 0x5001234 << 1, 28); // Extra clock before deselect.
    serial_shift(&mut e, 0x5005678, 27);
    assert_eq!(first(&e), [0xff; 2]);
    let pending = e.save_state().unwrap();
    serial_pins(&mut e, 0);
    assert_eq!(first(&e), [0x78, 0x56]);
    e.reset();
    serial_command(&mut e, 0x500abcd, 27);
    assert_eq!(first(&e), [0x78, 0x56]);
    e.load_state(&pending).unwrap();
    assert_eq!(first(&e), [0xff; 2]);
    serial_pins(&mut e, 0);
    serial_command(&mut e, 0x400, 11); // EWDS
    serial_command(&mut e, 0x4401234, 27); // WRAL
    serial_command(&mut e, 0x480, 11); // ERAL
    serial_command(&mut e, 0x700, 11); // ERASE
    assert_eq!(first(&e), [0x78, 0x56]);
}

#[test]
fn microwire_write_all_and_sequential_reads_wrap_at_the_physical_capacity() {
    for (mapper, width, enable, all, last, read_last) in [
        (529, 16, 0x4c0, 0x440, 0x57f, 0x6ff),
        (164, 8, 0x980, 0x880, 0xbff, 0xdff),
        (558, 8, 0x980, 0x880, 0xbff, 0xdff),
    ] {
        let mut e = serial_board(mapper);
        let bits = if mapper == 529 { 11 } else { 12 };
        let mask = (1u32 << width) - 1;
        let fill = 0x3519 & mask;
        let tail = 0xa2fe & mask;
        serial_command(&mut e, enable, bits);
        serial_command(&mut e, all << width | fill, bits + width);
        let bytes = e.cart().mapper.get_battery_blocks().remove(0);
        assert_eq!(bytes.len(), if mapper == 529 { 256 } else { 512 });
        assert!(bytes
            .chunks_exact(width / 8)
            .all(|cell| cell == &fill.to_le_bytes()[..width / 8]));
        serial_command(&mut e, last << width | tail, bits + width);
        // A7 of a 128-word 93C56 is unconnected. Read through its upper alias.
        serial_shift(&mut e, read_last, bits);
        assert_eq!(serial_output(&mut e), 0); // Dummy bit
        assert_eq!(serial_read(&mut e, width), tail);
        let snapshot = e.save_state().unwrap();
        assert_eq!(serial_read(&mut e, width), fill);
        let mut other = serial_board(mapper);
        other.load_state(&snapshot).unwrap();
        assert_eq!(serial_read(&mut other, width), fill);
        serial_pins(&mut other, 0);
        assert_eq!(other.cart().battery_bytes(), e.cart().battery_bytes());

        // Dropping CS midway through a read must release the port immediately.
        serial_shift(&mut other, read_last, bits);
        serial_read(&mut other, 3);
        serial_pins(&mut other, 0);
        serial_shift(&mut other, if mapper == 529 { 0x600 } else { 0xc00 }, bits);
        assert_eq!(serial_read(&mut other, width), fill);
    }
}

#[test]
fn microwire_battery_keeps_only_the_cells_and_reads_legacy_ram_prefixes() {
    for (mapper, size) in [(529, 256), (558, 512), (164, 512)] {
        let mut e = serial_board(mapper);
        let cells: Vec<_> = (0..size).map(|i| (i ^ 0xa5) as u8).collect();
        e.cart_mut().data.wram[..size].fill(0x55);
        e.cart_mut().load_battery_bytes(&cells).unwrap();
        let battery = e.cart().battery_bytes();
        assert_eq!(battery.len(), 16 + size, "mapper {mapper}");
        assert_eq!(&battery[8..12], &0u32.to_le_bytes());
        assert_eq!(&battery[16..], cells);
        let mut legacy = battery[..8].to_vec();
        legacy.extend_from_slice(&(size as u32).to_le_bytes());
        legacy.extend_from_slice(&vec![0x38; size]);
        legacy.extend_from_slice(&battery[12..]);
        let mut other = serial_board(mapper);
        other.cart_mut().data.wram[..size].fill(0x66);
        other.cart_mut().load_battery_bytes(&legacy).unwrap();
        assert_eq!(other.cart().battery_bytes(), battery);
        assert!(other.cart().data.wram[..size].iter().all(|&v| v == 0x66));
    }
}

#[test]
fn microwire_pec9588_inverts_d2_and_retains_the_latch_only_across_soft_reset() {
    let mut e = serial_board(164);
    serial_command(&mut e, 0xa0097, 20);
    assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0);
    serial_command(&mut e, 0x980, 12);
    e.soft_reset();
    serial_shift(&mut e, 0xa00a6 >> 4, 16);
    let pending = e.save_state().unwrap();
    serial_pins(&mut e, 0);
    assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0);
    e.load_state(&pending).unwrap();
    serial_command(&mut e, 6, 4);
    e.reset();
    serial_command(&mut e, 0xa005a, 20);
    serial_shift(&mut e, 0xc00, 12);
    assert_eq!(read(&mut e, 0x5500), 4);
    serial_shift(&mut e, 0, 1);
    assert_eq!(read(&mut e, 0x5500), 0);
    assert_eq!(serial_read(&mut e, 7), 0x26);
}

#[test]
fn yancheng_snapshot_restores_cells_and_legacy_snapshot_preserves_current_battery() {
    let mut e = serial_board(558);
    serial_command(&mut e, 0x980, 12);
    serial_command(&mut e, 0xa00a6, 20);
    let state = e.save_state().unwrap();
    let mut restored = serial_board(558);
    restored.load_state(&state).unwrap();
    assert_eq!(restored.cart().mapper.get_battery_blocks()[0][0], 0xa6);

    let mut w = StateWriter::new();
    e.cart().mapper.save_state(&mut w);
    let mut legacy = w.into_bytes();
    let offset = legacy.windows(4).position(|tag| tag == b"558E").unwrap();
    assert_eq!(&legacy[offset..offset + 4], b"558E");
    legacy.truncate(offset);
    legacy.push(0xbf);
    serial_command(&mut e, 0xa0053, 20);
    let c = e.cart_mut();
    let mut reader = StateReader::new(&legacy);
    c.mapper
        .load_state(&mut c.data, &mut reader, CURRENT_STATE_VERSION)
        .unwrap();
    assert_eq!(reader.read_u8().unwrap(), 0xbf);
    assert_eq!(c.mapper.get_battery_blocks()[0][0], 0x53);
    e.load_state(&state).unwrap();
    assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0xa6);
}

#[test]
fn yancheng_power_cycle_retains_cells_and_clears_write_enable() {
    for prg_banks16k in [32, 64] {
        let board = || {
            machine(Spec {
                mapper: 558,
                prg_banks16k,
                battery: true,
                prg_ram_byte10: 0x30,
                ..Spec::default()
            })
        };
        let mut e = board();
        write(&mut e, 0x5300, 7);
        serial_command(&mut e, 0x9ff, 12); // EWEN
        serial_command(&mut e, 0xa005a, 20); // WRITE address 0
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0x5a);
        let state = e.save_state().unwrap();
        serial_command(&mut e, 0x800, 12); // EWDS
        serial_command(&mut e, 0xbffa5, 20); // WRITE address 511
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][511], 0);
        // Save states restore the serial interface, including EWEN.
        e.load_state(&state).unwrap();
        serial_command(&mut e, 0xbffa5, 20);
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][511], 0xa5);
        e.soft_reset();
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0x5a);
        e.reset();
        write(&mut e, 0x5300, 7);
        serial_command(&mut e, 0xa00fe, 20);
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0x5a);
        let mut fresh = board();
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        fresh.reset();
        assert_eq!(fresh.cart().mapper.get_battery_blocks()[0][0], 0x5a);
    }
}

#[test]
fn sango_battery_ram_is_visible_to_cpu_debugger_and_new_cartridge() {
    for mapper in [330, 559] {
        let board = || {
            machine(Spec {
                mapper,
                prg_banks16k: 16,
                chr_banks8k: 32,
                battery: true,
                prg_ram_byte10: 0x70,
                ..Spec::default()
            })
        };
        let mut e = board();
        let cells = [
            (0x6000, 0x18),
            (0x6f41, 0xf0),
            (0x6f3f, 0x80),
            (0x7fff, 0x27),
        ];
        for (addr, value) in cells {
            write(&mut e, addr, value);
            assert_eq!(read(&mut e, addr), value, "mapper {mapper}");
            assert_eq!(e.bus().peek(addr), value);
        }
        let state = e.save_state().unwrap();
        write(&mut e, 0x6f41, 0);
        e.load_state(&state).unwrap();
        let mut fresh = board();
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        fresh.reset();
        for (addr, value) in cells {
            assert_eq!(read(&mut fresh, addr), value);
        }
    }
}

#[test]
fn sango_last_registers_decode_all_ten_low_address_bits_as_mirrors() {
    let mut e = machine(Spec {
        mapper: 330,
        prg_banks16k: 16,
        chr_banks8k: 32,
        ..Spec::default()
    });
    write(&mut e, 0xc000, 1);
    for (offset, value) in [(0, 1), (1, 2), (0x3ff, 3)] {
        write(&mut e, 0xf000 + offset, value);
        write(&mut e, 0xb800 + offset, value);
        write(&mut e, 0xd800 + offset, value);
        assert_eq!(read(&mut e, 0xc000), value);
        assert_eq!(e.cart_mut().ppu_read(0x1c00, &Default::default()), value);
        e.cart_mut().write_nt(0x2c00, value);
        assert_eq!(
            e.cart_mut().read_nt(0x2000, &Default::default()) == value,
            value & 1 != 0
        );
    }
}

#[test]
fn lz93d50_ignores_low_window_and_idle_clocks() {
    for (mapper, submapper, prg_ram_byte10) in [(16, 5, 0x20), (159, 0, 0x10)] {
        let board = || {
            machine(Spec {
                mapper,
                submapper,
                prg_banks16k: 16,
                battery: true,
                prg_ram_byte10,
                ..Spec::default()
            })
        };
        let mut e = board();
        write(&mut e, 0x8008, 3);
        write(&mut e, 0x6008, 4);
        assert_eq!(read(&mut e, 0x8000), 6);
        let mut blocks = e.cart().mapper.get_battery_blocks();
        blocks[0][0] = 0x35;
        e.cart_mut().mapper.set_battery_blocks(&blocks);
        for _ in 0..8 {
            write(&mut e, 0x800d, 0x40);
            write(&mut e, 0x800d, 0x60);
        }
        let state = e.save_state().unwrap();
        e.load_state(&state).unwrap();
        let mut fresh = board();
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        assert_eq!(fresh.cart().mapper.get_battery_blocks(), blocks);
    }
}

#[test]
fn sunsoft_3r_bus_conflicts_gate_chr_ram() {
    let mut e = machine(Spec {
        mapper: 93,
        prg_banks16k: 8,
        chr_banks8k: 0,
        ..Spec::default()
    });
    let fixed = 7 * 16384;
    e.cart_mut().data.prg[fixed + 1] = 0xff;
    e.cart_mut().data.prg[fixed + 2] = 0x20;
    write(&mut e, 0xc001, 0x51);
    assert_eq!(read(&mut e, 0x8000), 10);
    e.cart_mut().ppu_write(0x142, 0x47, &Default::default());
    write(&mut e, 0xc002, 0x71);
    assert_eq!(read(&mut e, 0x8000), 4);
    let state = e.save_state().unwrap();
    write(&mut e, 0xc001, 1);
    e.load_state(&state).unwrap();
    e.cart_mut().ppu_write(0x142, 0x53, &Default::default());
    assert_eq!(e.cart_mut().ppu_read(0x142, &Default::default()), 0x42);
    write(&mut e, 0xc001, 1);
    assert_eq!(e.cart_mut().ppu_read(0x142, &Default::default()), 0x47);
}

#[test]
fn hes_ntd8_mirroring_and_banks_only_change_on_decoded_writes() {
    let mut e = machine(Spec {
        mapper: 113,
        prg_banks16k: 16,
        chr_banks8k: 16,
        ..Spec::default()
    });
    write(&mut e, 0x4120, 0xd8);
    let state = e.save_state().unwrap();
    write(&mut e, 0x5fff, 0x08);
    assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
    assert_eq!(read(&mut e, 0x8000), 4);
    e.load_state(&state).unwrap();
    for addr in [0x4200, 0x5e00, 0x6000, 0x6100, 0x7fff, 0x8000] {
        write(&mut e, addr, 0x08);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        assert_eq!(read(&mut e, 0x8000), 12);
        assert_eq!(e.cart_mut().ppu_read(0, &Default::default()), 64);
    }
}

fn check_reset_games(mut e: Emulator, modes: &[Mirroring]) {
    let check = |e: &mut Emulator, slot: usize| {
        let bus = e.bus_mut();
        assert_eq!(bus.peek(0x8000), bus.cart.data.prg[slot * 32768]);
        assert_eq!(bus.cart.ppu_read(0, &Default::default()), (slot * 8) as u8);
        assert_eq!(bus.cart.data.mirroring, modes[slot]);

        let addresses = [0x2011, 0x2411, 0x2811, 0x2c11];
        for (addr, value) in addresses.into_iter().zip([1, 2, 3, 4]) {
            bus.ppu.poke_nametable(&mut bus.cart, None, addr, value);
        }
        let expected = match modes[slot] {
            Mirroring::Horizontal => [2, 2, 4, 4],
            Mirroring::Vertical => [3, 4, 3, 4],
            Mirroring::SingleLow | Mirroring::SingleHigh => [4; 4],
            Mirroring::FourScreen => [1, 2, 3, 4],
        };
        assert_eq!(
            addresses.map(|addr| bus.ppu.peek_nametable(&bus.cart, None, addr)),
            expected,
            "game {slot}"
        );
    };
    check(&mut e, 0);
    e.soft_reset();
    check(&mut e, 1);
    let state = e.save_state().unwrap();
    for slot in 2..=modes.len() {
        e.soft_reset();
        check(&mut e, slot % modes.len());
    }
    e.load_state(&state).unwrap();
    check(&mut e, 1);
    e.soft_reset();
    check(&mut e, 2 % modes.len());
    e.soft_reset();
    e.reset();
    check(&mut e, 0);
}

fn mapper352(submapper: u8, vertical: bool) -> Emulator {
    machine(Spec {
        mapper: 352,
        submapper,
        vertical,
        prg_banks16k: 8,
        chr_banks8k: 4,
        ..Spec::default()
    })
}

#[test]
fn mapper352_only_submapper_zero_switches_mirroring_with_the_game() {
    use Mirroring::{Horizontal as H, Vertical as V};
    for (vertical, fixed) in [(false, H), (true, V)] {
        check_reset_games(mapper352(0, vertical), &[H, V, H, V]);
        check_reset_games(mapper352(1, vertical), &[fixed; 4]);
    }
}

#[test]
fn unif_ks106c_switches_soft_mirroring_without_affecting_resetnrom() {
    use yukines_tests::nes2_spec::{parse_json, synthesize_unif};
    use Mirroring::{FourScreen, Horizontal as H, SingleHigh, SingleLow, Vertical as V};
    let board = |name: &str, mode: &str| {
        let spec = parse_json(&format!(
            r#"{{"board":"{name}","mirroring":"{mode}","prg_kb":128,"chr_kb":32}}"#
        ))
        .unwrap();
        load_image(&synthesize_unif(&spec).unwrap(), "mapper-memory.unf")
    };
    for mode in ["H", "V", "mapper_controlled"] {
        check_reset_games(board("BMC-KS106C", mode), &[H, V, H, V]);
    }
    for (mode, fixed) in [("0", SingleLow), ("1", SingleHigh), ("4", FourScreen)] {
        check_reset_games(board("BMC-KS106C", mode), &[fixed; 4]);
    }
    check_reset_games(board("BMC-RESETNROM-XIN1", "V"), &[V, V]);
}

#[test]
fn mapper352_legacy_page_table_uses_the_saved_game_for_mirroring() {
    let mut e = mapper352(0, false);
    e.soft_reset();
    let mut w = StateWriter::new();
    e.cart().mapper.save_state(&mut w);
    let mut legacy = w.into_bytes();
    legacy[1] = 0; // The old page table kept the header's horizontal flag in slot 1.
    e.reset();
    let cart = e.cart_mut();
    cart.mapper
        .load_state(
            &mut cart.data,
            &mut StateReader::new(&legacy),
            CURRENT_STATE_VERSION,
        )
        .unwrap();
    assert_eq!(cart.data.mirroring, Mirroring::Vertical);
    assert_eq!(e.bus().peek(0x8000), 4);
}

fn mapper519() -> Emulator {
    machine(Spec {
        mapper: 519,
        prg_banks16k: 8,
        chr_banks8k: 16,
        ..Spec::default()
    })
}

#[test]
fn mapper519_scratch_decodes_four_nibbles_independently_of_the_bank_lock() {
    let mut e = mapper519();
    for (addr, value) in (0x5800..).zip([0xa5, 0x3c, 0xe7, 0xb2]) {
        write(&mut e, addr, value);
    }
    for addr in [0x4800, 0x5000, 0x57ff, 0x6000] {
        write(&mut e, addr, 0xff);
        e.bus_mut().dma_drive_bus(0xd1);
        assert_eq!(e.bus().peek(addr), 0xd1);
        assert_eq!(read(&mut e, addr), 0xd1);
    }
    for addr in 0x5800..=0x5fff {
        let expected = [5, 12, 7, 2][usize::from(addr & 3)];
        e.bus_mut().dma_drive_bus(0x5f);
        assert_eq!(e.bus().peek(addr), expected);
        assert_eq!(read(&mut e, addr), expected);
    }
    write(&mut e, 0x8102, 4); // Select and lock the second 32 KiB game.
    write(&mut e, 0x5ff8, 0x6d);
    write(&mut e, 0x8000, 1);
    assert_eq!(read(&mut e, 0x8000), 4);
    assert_eq!(e.cart_mut().ppu_read(0, &Default::default()), 40);
    let cells = |e: &mut Emulator| [0x5800, 0x5ffd, 0x5802, 0x5fff].map(|addr| read(e, addr));
    assert_eq!(cells(&mut e), [13, 12, 7, 2]);
    let state = e.save_state().unwrap();
    e.soft_reset();
    assert_eq!(cells(&mut e), [13, 12, 7, 2]);
    e.reset();
    assert_eq!(cells(&mut e), [0; 4]);
    e.load_state(&state).unwrap();
    assert_eq!(cells(&mut e), [13, 12, 7, 2]);
    assert_eq!(read(&mut e, 0x8000), 4);
}

#[test]
fn mapper519_legacy_state_clears_scratch_without_consuming_peripheral_data() {
    let mut e = mapper519();
    let mut w = StateWriter::new();
    e.cart().save_state(&mut w);
    let mut legacy = w.into_bytes();
    assert!(legacy.ends_with(b"S519\0\0\0\0"));
    legacy.truncate(legacy.len() - 8);
    legacy.extend_from_slice(&[0x42; 16]);
    for addr in 0x5800..=0x5803 {
        write(&mut e, addr, 0xaf);
    }
    let mut r = StateReader::new(&legacy);
    e.cart_mut()
        .load_state(&mut r, CURRENT_STATE_VERSION)
        .unwrap();
    assert_eq!(r.remaining(), 16);
    for addr in 0x5800..=0x5803 {
        assert_eq!(read(&mut e, addr), 0);
    }
}
