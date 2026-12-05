#![allow(non_snake_case)]
//! Mapper factory/banking regressions.
//!
//! Unit and regression test suite.

use yukines_core::bus::Bus;
use yukines_core::machine::Machine;
use yukines_core::mappers::{registry, CpuBusCtx, PpuBusCtx};
use yukines_core::ppu::Palette;
use yukines_core::ppu::Mirroring;
use yukines_core::rom::loader::parse_ines;
use yukines_core::rom::{CartData, Cartridge};

fn create(
    mapper: u16,
    prg_banks16: usize,
    chr_banks8: usize,
    chr_ram: bool,
    trainer: bool,
    mirroring: Mirroring,
    submapper: u8,
) -> Bus {
    let mut prg = vec![0u8; prg_banks16 * 16384];
    for bank in 0..prg.len() / 8192 {
        prg[bank * 8192] = bank as u8;
    }
    let mut chr = vec![0u8; chr_banks8 * 8192];
    for bank in 0..chr.len() / 1024 {
        chr[bank * 1024] = bank as u8;
    }
    let data = CartData {
        mapper_number: mapper,
        prg,
        chr,
        chr_is_ram: chr_ram,
        chr_ram_size: if chr_ram { chr_banks8 * 8192 } else { 0 },
        chr_rom_size: if chr_ram { 0 } else { chr_banks8 * 8192 },
        trainer,
        mirroring,
        nes2: true,
        submapper,
        ..CartData::default()
    };
    let mut cart = Cartridge::new(
        data,
        Box::new(yukines_core::mappers::m000_099::mapper000::MapperNrom::new()),
    );
    cart.mapper = registry::create_mapper(&mut cart.data).expect("mapper registered");
    Bus::new(cart, None, Machine::Ntsc)
}

fn create_default(mapper: u16) -> Bus {
    create(mapper, 16, 8, false, false, Mirroring::Horizontal, 0)
}

#[test]
fn mmc3_hblank_irq_clocks_during_visible_sprite_fetch() {
    for (mapper, selector, mode) in [(342, 0x5006, 0x14), (446, 0x5000, 0x84)] {
        let mut bus = create_default(mapper);
        bus.cpu_write(selector, mode, 0);
        bus.cpu_write(0xC000, 0, 2);
        bus.cpu_write(0xC001, 0, 4);
        bus.cpu_write(0xE001, 0, 6);

        for _ in 0..341 {
            bus.tick_ppu();
        }
        assert!(!bus.cart.irq_line(), "forced blank must not clock the IRQ");

        bus.cpu_write(0x2001, 0x18, 8);
        for scanline in [240, 241, bus.ppu.pre_render_scanline()] {
            bus.ppu.scanline = scanline;
            bus.ppu.dot = 0;
            for _ in 0..260 {
                bus.tick_ppu();
            }
            assert!(!bus.cart.irq_line(), "non-visible scanline {scanline}");
        }

        bus.ppu.scanline = 239;
        bus.ppu.dot = 0;
        for _ in 0..259 {
            bus.tick_ppu();
        }
        assert!(!bus.cart.irq_line(), "IRQ fired before dot 260");
        bus.tick_ppu();
        assert!(bus.cart.irq_line(), "IRQ missing at dot 260");
    }
}

#[test]
fn remaining_hblank_boards_clock_only_at_visible_rendered_dot_260() {
    fn assert_rendered_hblank_only(bus: &mut Bus, label: &str) {
        for _ in 0..341 {
            bus.tick_ppu();
        }
        assert!(!bus.cart.irq_line(), "{label}: forced blank must not clock IRQ");

        bus.cpu_write(0x2001, 0x18, 100);
        for scanline in [240, 241, bus.ppu.pre_render_scanline()] {
            bus.ppu.scanline = scanline;
            bus.ppu.dot = 0;
            for _ in 0..260 {
                bus.tick_ppu();
            }
            assert!(
                !bus.cart.irq_line(),
                "{label}: non-visible scanline {scanline} must not clock IRQ"
            );
        }

        bus.ppu.scanline = 239;
        bus.ppu.dot = 0;
        for _ in 0..259 {
            bus.tick_ppu();
        }
        assert!(!bus.cart.irq_line(), "{label}: IRQ fired before dot 260");
        bus.tick_ppu();
        assert!(bus.cart.irq_line(), "{label}: IRQ missing at dot 260");
    }

    // Mapper 256 (OneBus): $4101 masks bit 0 (`val & 0xFE`), rev-A semantics:
    // 1st visible HBlank reloads 2, 2nd decrements 2->1, 3rd fires at dot 260.
    let mut bus256 = create_default(256);
    bus256.cpu_write(0x4101, 2, 0);
    bus256.cpu_write(0x4102, 0, 2);
    bus256.cpu_write(0x4104, 0, 4);
    for _ in 0..341 {
        bus256.tick_ppu();
    }
    assert!(!bus256.cart.irq_line(), "OneBus: forced blank must not clock IRQ");
    bus256.cpu_write(0x2001, 0x18, 100);
    // Prime two visible rendered HBlanks: reload 2, then decrement 2 -> 1.
    for scanline in [237, 238] {
        bus256.ppu.scanline = scanline;
        bus256.ppu.dot = 0;
        for _ in 0..341 {
            bus256.tick_ppu();
        }
        assert!(
            !bus256.cart.irq_line(),
            "OneBus: priming scanline {scanline} must not fire IRQ"
        );
    }
    // Non-visible scanlines must not decrement counter 1 -> 0.
    for scanline in [240, 241, bus256.ppu.pre_render_scanline()] {
        bus256.ppu.scanline = scanline;
        bus256.ppu.dot = 0;
        for _ in 0..260 {
            bus256.tick_ppu();
        }
        assert!(
            !bus256.cart.irq_line(),
            "OneBus: non-visible scanline {scanline} must not clock IRQ"
        );
    }
    bus256.ppu.scanline = 239;
    bus256.ppu.dot = 0;
    for _ in 0..259 {
        bus256.tick_ppu();
    }
    assert!(!bus256.cart.irq_line(), "OneBus: IRQ fired before dot 260");
    bus256.tick_ppu();
    assert!(bus256.cart.irq_line(), "OneBus: IRQ missing at dot 260");

    // Mapper 264 (Yoko): PPU scanline mode (flags bit 6), IRQ enable + down-counter ($8400 = 0xC0),
    // counter=8 (clocks 8 per HBlank -> fires on first visible HBlank at dot 260).
    let mut bus264 = create_default(264);
    bus264.cpu_write(0x8400, 0xC0, 0);
    bus264.cpu_write(0x8C18, 0x40, 2);
    bus264.cpu_write(0x8800, 8, 4);
    bus264.cpu_write(0x8801, 0, 6);
    assert_rendered_hblank_only(&mut bus264, "mapper 264 (Yoko)");

    // Mapper 369: MMC3 scanline IRQ mode (mode != 0x13), rev-A semantics:
    // 1st visible HBlank reloads 1, 2nd decrements 1->0 and fires at dot 260.
    let mut bus369 = create_default(369);
    bus369.cpu_write(0xC000, 1, 0);
    bus369.cpu_write(0xC001, 0, 2);
    bus369.cpu_write(0xE001, 0, 4);
    for _ in 0..341 {
        bus369.tick_ppu();
    }
    assert!(!bus369.cart.irq_line(), "mapper 369: forced blank must not clock IRQ");
    bus369.cpu_write(0x2001, 0x18, 100);
    bus369.ppu.scanline = 238;
    bus369.ppu.dot = 0;
    for _ in 0..341 {
        bus369.tick_ppu();
    }
    assert!(!bus369.cart.irq_line(), "mapper 369: reload scanline must not fire IRQ");
    for scanline in [240, 241, bus369.ppu.pre_render_scanline()] {
        bus369.ppu.scanline = scanline;
        bus369.ppu.dot = 0;
        for _ in 0..260 {
            bus369.tick_ppu();
        }
        assert!(
            !bus369.cart.irq_line(),
            "mapper 369: non-visible scanline {scanline} must not clock IRQ"
        );
    }
    bus369.ppu.scanline = 239;
    bus369.ppu.dot = 0;
    for _ in 0..259 {
        bus369.tick_ppu();
    }
    assert!(!bus369.cart.irq_line(), "mapper 369: IRQ fired before dot 260");
    bus369.tick_ppu();
    assert!(bus369.cart.irq_line(), "mapper 369: IRQ missing at dot 260");

    // UNIF 81-01-31-C and T-227-1: MMC3 line_irq_clock boards.
    for board in ["81-01-31-C", "T-227-1"] {
        let mut image = vec![0u8; 32];
        image[..4].copy_from_slice(b"UNIF");
        let mut name = board.as_bytes().to_vec();
        name.push(0);
        for (id, payload) in [
            (*b"MAPR", name.as_slice()),
            (*b"MIRR", &[0u8][..]),
            (*b"PRG0", &[0u8; 32768][..]),
            (*b"CHR0", &[0u8; 8192][..]),
        ] {
            image.extend_from_slice(&id);
            image.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            image.extend_from_slice(payload);
        }
        let parsed = yukines_core::rom::unif::parse(&image, "board.unf").expect("UNIF parses");
        let mut data = parsed.into_cart_data();
        let mapper = yukines_core::mappers::registry::create_mapper(&mut data)
            .expect("UNIF mapper builds");
        let cart = Cartridge::new(data, mapper);
        let mut bus = Bus::new(cart, None, Machine::Ntsc);
        bus.cpu_write(0xC000, 0, 0);
        bus.cpu_write(0xC001, 0, 2);
        bus.cpu_write(0xE001, 0, 4);
        assert_rendered_hblank_only(&mut bus, board);
    }
}

#[test]
fn factory_creates_newly_supported_mappers() {
    // the factory must produce a working board for each newly added id
    for mapper in [55u16, 100, 124, 127, 171] {
        let bus = create_default(mapper);
        assert_eq!(mapper, bus.cart.data.mapper_number);
        assert!(!bus.cart.data.prg.is_empty());
    }
}

#[test]
fn nes2_extended_chr_size_is_not_discarded() {
    const PRG_SIZE: usize = 16 * 1024;
    const CHR_SIZE: usize = 256 * 8192;
    let mut rom = vec![0u8; 16 + PRG_SIZE + CHR_SIZE];
    rom[0] = b'N';
    rom[1] = b'E';
    rom[2] = b'S';
    rom[3] = 0x1A;
    rom[4] = 1;
    rom[5] = 0;
    rom[6] = 0xC0; // mapper 124 low nibble
    rom[7] = 0x78; // mapper 124 high nibble + NES 2.0 marker
    rom[9] = 0x10; // CHR bank-count high nibble = 1
    let last = rom.len() - 1;
    rom[last] = 0xA5;

    let cart = parse_ines(&rom, "extended-size.nes").expect("loads");

    assert_eq!(CHR_SIZE, cart.chr_rom_size);
    assert_eq!(CHR_SIZE, cart.chr.len());
    assert!(!cart.chr_is_ram);
    assert_eq!(0xA5, cart.chr[cart.chr.len() - 1]);
}

#[test]
fn nes2_exponent_multiplier_rom_size_is_decoded_in_bytes() {
    const PRG_SIZE: usize = 3 * 16384;
    let mut rom = vec![0u8; 16 + PRG_SIZE];
    rom[0] = b'N';
    rom[1] = b'E';
    rom[2] = b'S';
    rom[3] = 0x1A;
    rom[4] = (14 << 2) | 1; // 2^14 * (2*1+1)
    rom[7] = 0x08;
    rom[9] = 0x0F;

    let cart = parse_ines(&rom, "exponent-size.nes").expect("loads");

    assert_eq!(PRG_SIZE, cart.prg.len());
}

#[test]
fn mapper103_maps_prg_into_wram_window_and_writes_chr_ram() {
    let mut bus = create(103, 16, 8, true, false, Mirroring::Horizontal, 0);
    bus.cpu_write(0x8000, 3, 0);
    bus.cpu_write(0xF000, 0x10, 0);
    assert_eq!(3, bus.cpu_read(0x6000, 0));

    let ctx = PpuBusCtx::default();
    bus.cart.ppu_write(0x0123, 0xA5, &ctx);
    assert_eq!(0xA5, bus.cart.ppu_read(0x0123, &ctx));
}

#[test]
fn mapper111_chr_rom_variant_uses_direct_mmc1_registers() {
    let mut bus = create_default(111);
    bus.cpu_write(0xE000, 3, 0);
    bus.cpu_write(0xA000, 4, 0);

    assert_eq!(6, bus.cpu_read(0x8000, 0));
    let ctx = PpuBusCtx::default();
    assert_eq!(16, bus.cart.ppu_read(0x0000, &ctx));
}

#[test]
fn mapper116_mmc1_thirty_two_kmode_maps_both_halves_safely() {
    let mut bus = create_default(116);
    {
        let cpu = CpuBusCtx::default();
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_write_exp(data, 0x4100, 2, &cpu);
    }
    for _ in 0..5 {
        bus.cpu_write(0x8000, 0, 0);
    }
    for bit in [1u8, 1, 0, 0, 0] {
        bus.cpu_write(0xE000, bit, 0);
    }

    assert_eq!(4, bus.cpu_read(0x8000, 0));
    assert_eq!(6, bus.cpu_read(0xC000, 0));
}

#[test]
fn mapper127_maps_prg_chr_nametables_and_raises_irq() {
    let mut bus = create_default(127);
    bus.cpu_write(0x8000, 3, 0);
    bus.cpu_write(0x8010, 5, 0);
    assert_eq!(3, bus.cpu_read(0x8000, 0));
    let ctx = PpuBusCtx::default();
    assert_eq!(5, bus.cart.ppu_read(0x0000, &ctx));

    bus.cpu_write(0x8050, 1, 0);
    bus.cpu_write(0x8051, 0, 0);
    {
        let _ = &ctx;
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.write_nt(data, 0x0000, 0x11);
        mapper.write_nt(data, 0x0400, 0x22);
        let data_ref = &bus.cart.data;
        let _ = data_ref;
    }
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        assert_eq!(0x11, mapper.read_nt(data, 0x0000, &ctx));
        assert_eq!(0x22, mapper.read_nt(data, 0x0400, &ctx));
    }

    bus.cpu_write(0x8030, 0, 0);
    let cpu_ctx = CpuBusCtx::default();
    let Cartridge { data, mapper } = &mut bus.cart;
    for _ in 0..256 {
        mapper.cpu_tick(data, &cpu_ctx);
    }
    assert!(mapper.irq_line());
}

#[test]
fn mapper124_chr_ram_overlay_is_controlled_by_second_outer_register() {
    let mut bus = create_default(124);
    let ctx = PpuBusCtx::default();
    bus.cart.data.chr[0x123] = 0xB6;
    bus.cart.ppu_write(0x0123, 0xA5, &ctx);
    assert_eq!(0xA5, bus.cart.ppu_read(0x0123, &ctx));

    let cpu_ctx = CpuBusCtx::default();
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_write_exp(data, 0x5001, 0x40, &cpu_ctx);
    }
    assert_eq!(0xB6, bus.cart.ppu_read(0x0123, &ctx));
}

#[test]
fn mapper124_mmc1_ignores_back_to_back_writes_and_keeps_wram_enabled() {
    let mut bus = create_default(124);
    let cpu_ctx = CpuBusCtx::default();
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_write_exp(data, 0x5000, 0x20, &cpu_ctx); // MMC1 mode
        mapper.cpu_write_exp(data, 0x5001, 0xC0, &cpu_ctx); // release boot overlays
    }

    // Each zero is the second write of an RMW instruction and must be ignored.
    for i in 0..5 {
        let cycle = 10 + i * 2;
        bus.cpu_write(0xE000, 1, cycle);
        bus.cpu_write(0xE000, 0, cycle + 1);
    }

    assert_eq!(14, bus.cpu_read(0x8000, 0)); // MMC1 PRG register 0x1F, bank 7
    bus.cpu_write(0x6000, 0xA5, 0);
    assert_eq!(0xA5, bus.cpu_read(0x6000, 0)); // MMC1A: RAM always on
}

#[test]
fn small_prg_mappers_fold_banks_instead_of_indexing_past_rom() {
    let mut a = create(145, 1, 8, false, false, Mirroring::Horizontal, 0);
    assert_eq!(0, a.cpu_read(0x8000, 0));
    let mut b = create(173, 1, 8, false, false, Mirroring::Horizontal, 0);
    assert_eq!(0, b.cpu_read(0x8000, 0));
}

#[test]
fn mapper158_routes_each_nametable_quadrant_from_chr_register_bit_seven() {
    let mut bus = create_default(158);
    bus.cpu_write(0x8000, 0, 0);
    bus.cpu_write(0x8001, 0x00, 0);
    bus.cpu_write(0x8000, 1, 0);
    bus.cpu_write(0x8001, 0x80, 0);

    let ctx = PpuBusCtx::default();
    let Cartridge { data, mapper } = &mut bus.cart;
    mapper.write_nt(data, 0x0000, 0x11);
    mapper.write_nt(data, 0x0800, 0x22);
    assert_eq!(0x11, mapper.read_nt(data, 0x0400, &ctx));
    assert_eq!(0x22, mapper.read_nt(data, 0x0C00, &ctx));
}

#[test]
fn mapper168_irq_handshake_unlocks_chr_ram() {
    let mut bus = create(168, 16, 8, true, false, Mirroring::Horizontal, 0);
    let ctx = PpuBusCtx::default();
    bus.cart.ppu_write(0x0123, 0x11, &ctx);
    assert_eq!(0, bus.cart.ppu_read(0x0123, &ctx));

    bus.cpu_write(0xF080, 0, 0);
    bus.cpu_write(0xF000, 0, 0);
    bus.cart.ppu_write(0x0123, 0xA5, &ctx);
    assert_eq!(0xA5, bus.cart.ppu_read(0x0123, &ctx));

    let cpu_ctx = CpuBusCtx::default();
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        for _ in 0..1024 {
            mapper.cpu_tick(data, &cpu_ctx);
        }
        assert!(mapper.irq_line());
    }
    bus.cpu_write(0xF080, 0, 0);
    assert!(!bus.cart.mapper.irq_line());
}

#[test]
fn mapper167_keeps_header_mirroring_and_provides_work_ram() {
    let mut bus = create(167, 16, 8, true, false, Mirroring::Horizontal, 0);
    bus.cpu_write(0x8000, 1, 0);
    assert_eq!(Mirroring::Horizontal, bus.cart.data.mirroring);
    bus.cpu_write(0x6000, 0xA5, 0);
    assert_eq!(0xA5, bus.cpu_read(0x6000, 0));
}

#[test]
fn mapper187_uses_address_line_for_chr_high_bit_and_current_protection_register() {
    let mut bus = create(187, 16, 64, false, false, Mirroring::Horizontal, 0);
    let ctx = PpuBusCtx::default();
    bus.cart.data.chr[4 * 1024] = 0xA5;
    bus.cart.data.chr[260 * 1024] = 0xB6;
    bus.cpu_write(0x8000, 0x80, 0);
    assert_eq!(0xA5, bus.cart.ppu_read(0x0000, &ctx));

    let cpu_ctx = CpuBusCtx::default();
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_write_exp(data, 0x5000, 0x84, &cpu_ctx);
    }
    assert_eq!(8, bus.cpu_read(0x8000, 0));
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        assert_eq!(0x83, mapper.cpu_read_exp(data, 0x5000, &cpu_ctx));
    }
}

#[test]
fn mapper171_selects_independent_four_kchr_banks() {
    let mut bus = create_default(171);
    bus.cpu_write(0x8000, 2, 0);
    bus.cpu_write(0x8001, 3, 0);
    let ctx = PpuBusCtx::default();
    assert_eq!(8, bus.cart.ppu_read(0x0000, &ctx));
    assert_eq!(12, bus.cart.ppu_read(0x1000, &ctx));
}

#[test]
fn mapper199_chr_ram_slots_do_not_alias_one_kpage() {
    let mut bus = create(199, 64, 8, true, false, Mirroring::Horizontal, 0);
    assert_eq!(127, bus.cpu_read(0xE000, 0));
    let ctx = PpuBusCtx::default();
    for slot in 0..8u16 {
        bus.cart.ppu_write(slot * 0x400, (0x40 + slot) as u8, &ctx);
    }
    for slot in 0..8u16 {
        assert_eq!(
            (0x40 + slot) as u8,
            bus.cart.ppu_read(slot * 0x400, &ctx)
        );
    }
}

#[test]
fn mapper015_has_valid_power_on_prg_layout() {
    let mut bus = create_default(15);
    assert_eq!(0, bus.cpu_read(0x8000, 0));
    assert_eq!(1, bus.cpu_read(0xA000, 0));
    assert_eq!(2, bus.cpu_read(0xC000, 0));
    assert_eq!(3, bus.cpu_read(0xE000, 0));
}

#[test]
fn mapper034_trainer_variant_combines_nina_and_bnrom_registers() {
    let mut bus = create(34, 16, 8, false, true, Mirroring::Horizontal, 0);
    bus.cpu_write(0x7FFE, 3, 0);
    bus.cpu_write(0x8000, 2, 0);
    assert_eq!(8, bus.cpu_read(0x8000, 0));
    let ctx = PpuBusCtx::default();
    assert_eq!(12, bus.cart.ppu_read(0x0000, &ctx));
}

#[test]
fn mapper012_installs_trainer_in_ffe_ram_and_uses_bootstrap_entry() {
    let mut bus = create(12, 16, 8, false, true, Mirroring::Horizontal, 1);
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.load_trainer(data, &[0x4C, 0x34, 0x12]);
    }
    assert_eq!(0x4C, bus.cpu_read(0x7000, 0));
    let pc = {
        let Cartridge { data, mapper } = &bus.cart;
        mapper.hard_reset_pc(data)
    };
    assert_eq!(Some(0x5000), pc);
}

#[test]
fn mapper016_powers_on_with_identity_chr_banks_and_unsigned_irq_counter() {
    let mut bus = create(16, 16, 8, false, false, Mirroring::Horizontal, 4);
    let ctx = PpuBusCtx::default();
    assert_eq!(1, bus.cart.ppu_read(0x0400, &ctx));
    bus.cpu_write(0x600B, 0x00, 0);
    bus.cpu_write(0x600C, 0x80, 0);
    bus.cpu_write(0x600A, 0x01, 0);
    let cpu_ctx = CpuBusCtx::default();
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_tick(data, &cpu_ctx);
        assert!(!mapper.irq_line());
    }
}

#[test]
fn mapper055_maps_prg_window_and_private_ram() {
    let mut bus = create_default(55);
    assert_eq!(4, bus.cpu_read(0x6000, 0));
    bus.cpu_write(0x7000, 0xA5, 0);
    assert_eq!(0xA5, bus.cpu_read(0x7000, 0));
    assert_eq!(0, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper100_accepts_extended_prg_commands() {
    let mut bus = create_default(100);
    bus.cpu_write(0x8000, 0x46, 0);
    bus.cpu_write(0x8001, 5, 0);
    assert_eq!(5, bus.cpu_read(0xC000, 0));
    bus.cpu_write(0x8000, 0x47, 0);
    bus.cpu_write(0x8001, 7, 0);
    assert_eq!(7, bus.cpu_read(0xA000, 0));
}

#[test]
fn mapper029_writes_selected_chr_ram_bank() {
    let mut bus = create(29, 16, 4, true, false, Mirroring::Horizontal, 0);
    bus.cpu_write(0x6000, 3, 0);
    let ctx = PpuBusCtx::default();
    bus.cart.ppu_write(0x0000, 0xA5, &ctx);
    assert_eq!(0xA5, bus.cart.data.chr[3 * 8192]);
    assert_eq!(0xA5, bus.cart.ppu_read(0x0000, &ctx));
}

#[test]
fn mapper096_attribute_fetch_does_not_change_chr_latch() {
    let mut bus = create(96, 16, 4, true, false, Mirroring::Horizontal, 0);
    let ctx = PpuBusCtx::default();
    bus.cart.ppu_clock(0x2200, &ctx);
    bus.cart.ppu_write(0x0000, 0x55, &ctx);
    bus.cart.ppu_clock(0x23C0, &ctx);
    bus.cart.ppu_write(0x0001, 0x66, &ctx);
    assert_eq!(0x55, bus.cart.data.chr[2 * 4096]);
    assert_eq!(0x66, bus.cart.data.chr[2 * 4096 + 1]);
}

#[test]
fn mapper062_reset_clears_multicart_latches() {
    let mut bus = create(62, 128, 128, false, false, Mirroring::Horizontal, 0);
    bus.cpu_write(0x81A1, 3, 0);
    assert_eq!(Mirroring::Horizontal, bus.cart.data.mirroring);
    assert_eq!(2, bus.cpu_read(0x8000, 0));

    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.reset(data);
    }

    assert_eq!(Mirroring::Vertical, bus.cart.data.mirroring);
    assert_eq!(0, bus.cpu_read(0x8000, 0));
    let ctx = PpuBusCtx::default();
    assert_eq!(0, bus.cart.ppu_read(0x0000, &ctx));
}

#[test]
fn mapper083_uses_true32_kmode_and_pu_nes_chr_outer_mask() {
    let mut bus = create(83, 64, 256, false, false, Mirroring::Horizontal, 2);
    let ctx = PpuBusCtx::default();
    bus.cart.data.chr[1025 * 1024] = 0xA5;
    bus.cpu_write(0x8000, 0x40, 0);
    bus.cpu_write(0x8310, 1, 0);
    assert_eq!(1, bus.cart.ppu_read(0x0000, &ctx));

    bus.cpu_write(0x8000, 2, 0);
    bus.cpu_write(0x8100, 0x08, 0);
    assert_eq!(4, bus.cpu_read(0x8000, 0));
    assert_eq!(6, bus.cpu_read(0xC000, 0));
}

#[test]
fn mapper083_reset_resynchronizes_and_known_dump_forces_solder_pad() {
    let mut bus = create_default(83);
    bus.cpu_write(0x8100, 1, 0);
    assert_eq!(Mirroring::Horizontal, bus.cart.data.mirroring);
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.reset(data);
    }
    assert_eq!(Mirroring::Vertical, bus.cart.data.mirroring);

    let data = CartData {
        mapper_number: 83,
        prg: vec![0u8; 128 * 1024],
        chr: vec![0u8; 256 * 1024],
        chr_rom_size: 256 * 1024,
        nes2: true,
        rom_crc32: 0x3903_73DA,
        mirroring: Mirroring::Horizontal,
        ..CartData::default()
    };
    let mut forced = Cartridge::new(
        data,
        Box::new(yukines_core::mappers::m000_099::mapper000::MapperNrom::new()),
    );
    forced.mapper = registry::create_mapper(&mut forced.data).expect("mapper 83 registered");
    let mut forced_bus = Bus::new(forced, None, Machine::Ntsc);
    assert_eq!(1, forced_bus.cpu_read(0x5000, 0));
    {
        let Cartridge { data, mapper } = &mut forced_bus.cart;
        mapper.reset(data);
    }
    assert_eq!(1, forced_bus.cpu_read(0x5000, 0));
}

#[test]
fn mapper083_irq_still_clocks_when_direction_bit_is_set() {
    let mut bus = create_default(83);
    bus.cpu_write(0x8100, 0xC0, 0);
    bus.cpu_write(0x8200, 1, 0);
    bus.cpu_write(0x8201, 0, 0);
    let cpu_ctx = CpuBusCtx::default();
    let Cartridge { data, mapper } = &mut bus.cart;
    mapper.cpu_tick(data, &cpu_ctx);
    assert!(mapper.irq_line());
}

#[test]
fn mapper099_mirrors_vs_ram_and_protection_board_ignores_bank_select() {
    let mut bus = create(99, 4, 2, false, false, Mirroring::Horizontal, 0);
    bus.cart.data.console_type = 1;
    bus.cart.data.vs_hardware_type = 6;
    bus.cpu_write(0x6000, 0xA5, 0);
    assert_eq!(0xA5, bus.cpu_read(0x6800, 0));
    bus.cpu_write(0x4016, 4, 0);
    assert_eq!(0, bus.cpu_read(0x8000, 0));

    bus.cart.data.vs_hardware_type = 0;
    assert_eq!(4, bus.cpu_read(0x8000, 0));
}

#[test]
fn vs2_c04_palette_uses_hardware_color_code_wiring() {
    assert_eq!(0xFFFF_B6B6u32, Palette::lookup_vs(0, 0, 2));
    let palette = Palette::default();
    assert_ne!(palette.lookup(0, 0), Palette::lookup_vs(0, 0, 2));
}

#[test]
fn vs2_c05_swaps_control_registers_and_forces_status_signature() {
    let mut bus = create_default(99);
    bus.cart.data.console_type = 1;
    bus.cart.data.vs_ppu_model = 8;
    bus.cpu_write(0x2000, 0x18, 0);
    assert!(bus.ppu.render_enabled());
    assert_eq!(0x1B, bus.cpu_read(0x2002, 0) & 0x3F);
}

#[test]
fn four_screen_mirroring_keeps_all_nametables_independent() {
    let mut bus = create(0, 16, 8, false, false, Mirroring::FourScreen, 0);
    let addresses = [0x2000u16, 0x2400, 0x2800, 0x2C00];
    for (i, addr) in addresses.iter().enumerate() {
        bus.cpu_write(0x2006, (addr >> 8) as u8, 0);
        bus.cpu_write(0x2006, *addr as u8, 0);
        bus.tick_ppu();
        bus.tick_ppu();
        bus.tick_ppu();
        bus.cpu_write(0x2007, (0x40 + i) as u8, 0);
    }
    for (i, addr) in addresses.iter().enumerate() {
        assert_eq!((0x40 + i) as u8, bus.peek_nametable(*addr));
    }
}
