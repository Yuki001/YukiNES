#![allow(non_snake_case)]
//! Targeted behavioral tests for representative ported mappers.
//!
//! Unit and regression test suite.

use yukines_core::emulator::Emulator;
use yukines_core::mappers::PpuBusCtx;
use yukines_core::ppu::Mirroring;
use yukines_tests::synthetic_rom::{self, Spec};

fn load(mapper: u16, prg16: usize, chr8: usize) -> Emulator {
    let data = synthetic_rom::build(Spec {
        mapper,
        prg_banks16k: prg16,
        chr_banks8k: chr8,
        prg_ram_byte10: if mapper == 5 { 10 } else { 0 },
        ..Spec::default()
    });
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&data, "synthetic.nes")
        .expect("synthetic ROM loads");
    emu
}

fn cart_ppu_read(emu: &mut Emulator, addr: u16) -> u8 {
    let ctx = PpuBusCtx::default();
    let cart = emu.cart_mut();
    let yukines_core::rom::Cartridge { data, mapper } = cart;
    mapper.ppu_read(data, addr, &ctx)
}

#[test]
fn mapper005_multiplier_and_wram_banks() {
    let mut emu = load(5, 16, 8);
    let bus = emu.bus_mut();
    // multiplier $5205/$5206 = 7 * 3 (exp-area regs via the bus)
    bus.cpu_write(0x5205, 7, 0);
    bus.cpu_write(0x5206, 3, 0);
    assert_eq!(21u8, bus.cpu_read(0x5205, 0));
    assert_eq!(0u8, bus.cpu_read(0x5206, 0)); // 21 >> 8

    // WRAM page select + write/read through $6000-$7FFF
    bus.cpu_write(0x5113, 1, 0);
    bus.cpu_write(0x5102, 2, 0);
    bus.cpu_write(0x5103, 1, 0);
    bus.cpu_write(0x6000, 0xAB, 0);
    assert_eq!(0xAB, bus.cpu_read(0x6000, 0));
}

#[test]
fn mapper005_sixteen_k_prg_modes_expose_both_eight_k_halves() {
    let mut emu = load(5, 16, 8);
    let bus = emu.bus_mut();

    // SyntheticRom marks every 8 KiB PRG page with its page number.
    // Mode 1 maps a switchable 16 KiB bank at $8000 and a fixed 16 KiB ROM
    // bank at $C000. Both halves must remain distinct.
    bus.cpu_write(0x5100, 1, 0);
    bus.cpu_write(0x5115, 0x84, 0); // 16 KiB ROM bank 2 (8 KiB pages 4/5)
    bus.cpu_write(0x5117, 0x86, 0); // 16 KiB ROM bank 3 (8 KiB pages 6/7)
    assert_eq!(4, bus.cpu_read(0x8000, 0));
    assert_eq!(5, bus.cpu_read(0xA000, 0));
    assert_eq!(6, bus.cpu_read(0xC000, 0));
    assert_eq!(7, bus.cpu_read(0xE000, 0));

    // Mode 2 retains the same 16 KiB mapping in the lower half.
    bus.cpu_write(0x5100, 2, 0);
    assert_eq!(4, bus.cpu_read(0x8000, 0));
    assert_eq!(5, bus.cpu_read(0xA000, 0));
}

#[test]
fn mapper005_eight_by_eight_sprites_use_chr_set_a_even_when_set_b_was_written_last() {
    let mut emu = load(5, 16, 8);
    {
        let bus = emu.bus_mut();
        bus.cpu_write(0x5101, 3, 0); // 1 KiB CHR banks
        bus.cpu_write(0x5120, 2, 0); // set A, page 0 -> bank 2
        bus.cpu_write(0x5128, 5, 0); // set B written last

        // $2000 bit 5 clear selects 8x8 sprites; rendered patterns still use A.
        bus.cpu_write(0x2000, 0x00, 0);
    }
    assert_eq!(2, cart_ppu_read(&mut emu, 0x0000));

    // In 8x16 mode, background fetches use B and sprite fetches use A.
    emu.bus_mut().cpu_write(0x2000, 0x20, 0);
    let bg_ctx = PpuBusCtx {
        sprite_16: true, // $2000 bit 5
        ..PpuBusCtx::default()
    };
    {
        let cart = emu.cart_mut();
        let yukines_core::rom::Cartridge { data, mapper } = cart;
        assert_eq!(5, mapper.ppu_read(data, 0x0000, &bg_ctx));
    }

    let ctx = PpuBusCtx {
        sprite_fetch: true,
        sprite_16: true,
        ..PpuBusCtx::default()
    };
    let cart = emu.cart_mut();
    let yukines_core::rom::Cartridge { data, mapper } = cart;
    assert_eq!(2, mapper.ppu_read(data, 0x0000, &ctx));
}

#[test]
fn mapper005_extended_attributes_select_per_tile_four_k_chr_bank() {
    let mut emu = load(5, 16, 8);
    {
        let bus = emu.bus_mut();
        bus.cpu_write(0x5104, 1, 0); // extended-attribute mode
        bus.cpu_write(0x5105, 0, 0); // nametable 0 uses internal CIRAM page 0
        bus.cpu_write(0x5C00, 0x82, 0); // palette 2, 4 KiB CHR bank 2
    }

    let ctx = PpuBusCtx::default();
    let cart = emu.cart_mut();
    let yukines_core::rom::Cartridge { data, mapper } = cart;
    assert_eq!(0, mapper.read_nt(data, 0, &ctx));
    assert_eq!(0xAA, mapper.read_nt(data, 0x3C0, &ctx));

    // Place the synthetic access in a rendered background-fetch window.
    {
        let bus = emu.bus_mut();
        bus.cpu_write(0x2001, 0x08, 0);
        bus.ppu.scanline = 0;
        bus.ppu.dot = 6;
    }
    // $2001 = 0x08 with dot 6 puts the fetch inside the rendered background
    // window the mapper keys the extended-attribute bank on.
    let bg_ctx = PpuBusCtx {
        render_enabled: true,
        scanline: 0,
        dot: 6,
        ..PpuBusCtx::default()
    };
    let cart = emu.cart_mut();
    let yukines_core::rom::Cartridge { data, mapper } = cart;
    assert_eq!(8, mapper.ppu_read(data, 0x0000, &bg_ctx));
}

#[test]
fn mapper064_rambo1_bank_switching() {
    let mut emu = load(64, 16, 8);
    let bus = emu.bus_mut();
    // RAMBO-1 command/data pairs
    bus.cpu_write(0x8000, 6, 0); // select PRG reg 6 ($8000)
    bus.cpu_write(0x8001, 5, 0);
    assert_eq!(5, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper065_h3001_prg_layout_mirroring_and_irq() {
    let mut emu = load(65, 16, 8);
    {
        let bus = emu.bus_mut();

        // H3001 powers up with two switchable pages followed by the last two.
        assert_eq!(0, bus.cpu_read(0x8000, 0));
        assert_eq!(1, bus.cpu_read(0xA000, 0));
        assert_eq!(30, bus.cpu_read(0xC000, 0));
        assert_eq!(31, bus.cpu_read(0xE000, 0));

        // $9000 bit 7 swaps the first switchable page with the fixed $C000 page.
        bus.cpu_write(0x8007, 5, 0);
        bus.cpu_write(0x9000, 0x80, 0);
        assert_eq!(30, bus.cpu_read(0x8000, 0));
        assert_eq!(5, bus.cpu_read(0xC000, 0));
    }

    // $9001 bits 7-6 select V, single-screen 0, H, single-screen 0.
    emu.bus_mut().cpu_write(0x9001, 0x00, 0);
    assert_eq!(Mirroring::Vertical, emu.cart().data.mirroring);
    emu.bus_mut().cpu_write(0x9001, 0x40, 0);
    assert_eq!(Mirroring::SingleLow, emu.cart().data.mirroring);
    emu.bus_mut().cpu_write(0x9001, 0x80, 0);
    assert_eq!(Mirroring::Horizontal, emu.cart().data.mirroring);

    // The IRQ asserts one CPU cycle after the down-counter reaches zero.
    {
        let bus = emu.bus_mut();
        bus.cpu_write(0x9005, 0x00, 0);
        bus.cpu_write(0x9006, 0x02, 0);
        bus.cpu_write(0x9004, 0x00, 0);
        bus.cpu_write(0x9003, 0x80, 0);
    }
    let ctx = yukines_core::mappers::CpuBusCtx::default();
    let cart = emu.cart_mut();
    let yukines_core::rom::Cartridge { data, mapper } = cart;
    mapper.cpu_tick(data, &ctx);
    mapper.cpu_tick(data, &ctx);
    assert!(!mapper.irq_line());
    mapper.cpu_tick(data, &ctx);
    assert!(mapper.irq_line());
}

#[test]
fn mapper069_fme7_bank_switching() {
    let mut emu = load(69, 16, 8);
    let bus = emu.bus_mut();
    // FME-7: $8000 command, $A000 data; command 0x09 = PRG bank at $8000
    bus.cpu_write(0x8000, 0x09, 0);
    bus.cpu_write(0xA000, 5, 0);
    assert_eq!(5, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper019_namco163_internal_ram() {
    let mut emu = load(19, 16, 8);
    let bus = emu.bus_mut();
    // N163 address register $F800, data port $4800
    bus.cpu_write(0xF800, 0x00, 0);
    bus.cpu_write(0x4800, 0x42, 0);
    bus.cpu_write(0xF800, 0x80, 0); // increment on
    bus.cpu_write(0xF800, 0x00, 0);
    assert_eq!(0x42, bus.cpu_read(0x4800, 0));
}

#[test]
fn mapper018_jaleco_ss88006_banks() {
    let mut emu = load(18, 16, 8);
    let bus = emu.bus_mut();
    bus.cpu_write(0x8000, 5, 0); // low nibble of preg[0] (nibble-addressed regs)
    assert_eq!(5, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper032_irem_g101_mirroring() {
    let mut emu = load(32, 16, 8);
    // IREM G-101 mirroring register is $9000-$9FFF; bit0=1 -> Horizontal
    emu.bus_mut().cpu_write(0x9000, 1, 0);
    assert_eq!(Mirroring::Horizontal, emu.cart().data.mirroring);
    emu.bus_mut().cpu_write(0x9000, 0, 0);
    assert_eq!(Mirroring::Vertical, emu.cart().data.mirroring);
}

#[test]
fn mapper007_axrom_native_unaffected() {
    let mut emu = load(7, 8, 2);
    emu.bus_mut().cpu_write(0x8000, 0x0B, 0);
    assert_eq!(Mirroring::SingleLow, emu.cart().data.mirroring);
    emu.bus_mut().cpu_write(0x8000, 0x1B, 0);
    assert_eq!(Mirroring::SingleHigh, emu.cart().data.mirroring);
}

#[test]
fn mapper024_vrc6_prg_banks() {
    let mut emu = load(24, 16, 8);
    let bus = emu.bus_mut();
    bus.cpu_write(0x8000, 5, 0);
    // VRC6 uses 16 KiB PRG units: bank 5 covers 8 KiB banks 10 and 11
    assert_eq!(10, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper163_chr_latch_mirrors_one4k_bank_across_both_halves() {
    use yukines_core::bus::Bus;
    use yukines_core::machine::Machine;
    use yukines_core::mappers::registry;
    use yukines_core::rom::{CartData, Cartridge};

    let mut prg = vec![0u8; 32768];
    for bank in 0..4 {
        prg[bank * 8192] = bank as u8;
    }
    let mut chr = vec![0x11u8; 4096];
    chr.extend_from_slice(&vec![0x22u8; 4096]);
    let data = CartData {
        prg,
        chr,
        chr_is_ram: true,
        chr_ram_size: 8192,
        mapper_number: 163,
        mirroring: Mirroring::Vertical,
        ..CartData::default()
    };
    let mut cart = Cartridge::new(
        data,
        Box::new(yukines_core::mappers::m000_099::mapper000::MapperNrom::new()),
    );
    cart.mapper = registry::create_mapper(&mut cart.data).expect("mapper 163 registered");
    let mut bus = Bus::new(cart, None, Machine::Ntsc);

    // The two halves are independent before enabling the automatic switch.
    let ctx = PpuBusCtx::default();
    {
        let yukines_core::rom::Cartridge { data, mapper } = &mut bus.cart;
        assert_eq!(0x11, mapper.ppu_read(data, 0x0000, &ctx));
        assert_eq!(0x22, mapper.ppu_read(data, 0x1000, &ctx));
    }

    // Drive both A9 values on a single line via PPUADDR. Lower A13
    // in between so each name address produces a fresh rising edge.
    bus.cpu_write(0x5000, 0x80, 0);
    bus.ppu.scanline = 30;
    bus.ppu.dot = 0;
    for (high, expected) in [(0x22, 0x22), (0x20, 0x11)] {
        for page in [0, high] {
            bus.cpu_write(0x2006, page, 0);
            bus.cpu_write(0x2006, 0, 0);
            for _ in 0..6 {
                bus.tick_ppu();
            }
        }
        assert_eq!(bus.ppu.scanline, 30);
        assert_eq!(bus.cart.ppu_read(0x0000, &ctx), expected);
        assert_eq!(bus.cart.ppu_read(0x1000, &ctx), expected);
    }
}

#[test]
fn mapper235_data_bit5_does_not_select_unrom_mode() {
    let mut emu = load(235, 192, 0);
    assert_eq!(Mirroring::Vertical, emu.cart().data.mirroring);

    // Address bit 0 selects 32 KiB bank 1. Data bit 5 is unrelated to UNROM
    // mode; that mode only toggles on reset for specific ROM sizes.
    emu.bus_mut().cpu_write(0x8001, 0x20, 0);
    assert_eq!(4, emu.bus_mut().cpu_read(0x8000, 0));
}

// ----------------------------------------------------------------------
// Regression guards for boards that only surfaced with real-ROM testing
// (iNES 118 nametable ownership, the datalatch mirroring family, and the
// X1-017 / Sunsoft-3 register windows).
// ----------------------------------------------------------------------

#[test]
fn mapper118_owns_its_nametable_ram() {
    // TKS-ROM keeps a private 2 KiB nametable RAM selected per CHR slot; the
    // PPU only consults it when the board reports `handles_nametables`.
    let mut emu = load(118, 8, 8);
    let cart = emu.cart_mut();
    assert!(cart.mapper.handles_nametables());
}

#[test]
fn datalatch_boards_without_mirroring_registers_keep_the_header_mirroring() {
    // 87/70/86/184 only latch PRG/CHR banks; forcibly assigning the board's
    // default mirroring here used to flip vertical ROMs to horizontal.
    for mapper in [13u16, 70, 86, 87, 93, 101, 184, 203] {
        let data = synthetic_rom::build(Spec {
            mapper,
            prg_banks16k: 4,
            chr_banks8k: 2,
            vertical: true,
            ..Spec::default()
        });
        let mut emu = Emulator::new();
        emu.load_rom_from_bytes(&data, "synthetic.nes").unwrap();
        assert_eq!(
            Mirroring::Vertical,
            emu.cart_mut().data.mirroring,
            "mapper {mapper} must keep the header mirroring"
        );
        emu.bus_mut().cpu_write(0x8000, 0x00, 0);
        assert_eq!(
            Mirroring::Vertical,
            emu.cart_mut().data.mirroring,
            "mapper {mapper} latch write must not touch mirroring"
        );
    }
}

#[test]
fn datalatch_boards_with_a_mirroring_register_still_drive_it() {
    let mut emu = load(89, 4, 2);
    emu.bus_mut().cpu_write(0x8000, 0x08, 0);
    assert_eq!(Mirroring::SingleHigh, emu.cart_mut().data.mirroring);
    emu.bus_mut().cpu_write(0x8000, 0x00, 0);
    assert_eq!(Mirroring::SingleLow, emu.cart_mut().data.mirroring);
}

#[test]
fn mapper067_ignores_every_window_except_f800() {
    // 8 KiB PRG banks are tagged with their index at offset 0.
    let mut emu = load(67, 8, 8);
    let bus = emu.bus_mut();
    assert_eq!(0u8, bus.cpu_read(0x8000, 0));
    // $8000-$87FF and friends are not the PRG register (they used to be).
    for addr in [0x8000u16, 0x8800, 0x9000, 0xA800, 0xD000, 0xE000] {
        bus.cpu_write(addr, 0x05, 0);
        assert_eq!(0u8, bus.cpu_read(0x8000, 0), "addr {addr:04x} must not bank PRG");
    }
    // Sunsoft-3 banks PRG in 16 KiB units: bank 1 is 8 KiB tag 2.
    bus.cpu_write(0xF800, 0x01, 0);
    assert_eq!(2u8, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper082_ignores_7ef7_7ef8_7ef9() {
    // SD Keiji stores scratch bytes at $7EF7/$7EF8; treating them as the PRG
    // bank register sends $C000-$DFFF to a garbage bank.
    let mut emu = load(82, 8, 8);
    let bus = emu.bus_mut();
    assert_eq!(0u8, bus.cpu_read(0xC000, 0));
    bus.cpu_write(0x7EF7, 0xCA, 0);
    bus.cpu_write(0x7EF8, 0x69, 0);
    bus.cpu_write(0x7EF9, 0x00, 0);
    assert_eq!(0u8, bus.cpu_read(0xC000, 0));
    // $7EFC is the real register: 0x1C >> 2 == 7.
    bus.cpu_write(0x7EFC, 0x1C, 0);
    assert_eq!(7u8, bus.cpu_read(0xC000, 0));
}

#[test]
fn mapper144_ignores_writes_to_8000() {
    let mut emu = load(144, 4, 8);
    emu.bus_mut().cpu_write(0x8000, 0x21, 0);
    assert_eq!(0, emu.bus_mut().cpu_read(0x8000, 0));
    assert_eq!(0, cart_ppu_read(&mut emu, 0x0000));

    emu.bus_mut().cpu_write(0x8001, 0x21, 0);
    assert_eq!(4, emu.bus_mut().cpu_read(0x8000, 0));
    assert_eq!(16, cart_ppu_read(&mut emu, 0x0000));
}

#[test]
fn mapper227_battery_cartridges_expose_wram() {
    let data = synthetic_rom::build(Spec {
        mapper: 227,
        prg_banks16k: 4,
        chr_banks8k: 1,
        battery: true,
        ..Spec::default()
    });
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&data, "mapper227.nes").unwrap();
    assert!(emu.cart().mapper.wram_enabled());
    emu.bus_mut().cpu_write(0x6000, 0xA5, 0);
    assert_eq!(0xA5, emu.bus_mut().cpu_read(0x6000, 0));

    let plain = load(227, 4, 1);
    assert!(!plain.cart().mapper.wram_enabled());
}
