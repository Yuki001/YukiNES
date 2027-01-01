#![allow(non_snake_case)]
//! MMC3-variant behaviour through the shared `Mmc3Core` + `Mmc3Variant` core.
//!
//! Unit and regression test suite.

use yukines_core::bus::Bus;
use yukines_core::machine::Machine;
use yukines_core::mappers::{registry, CpuBusCtx, PpuBusCtx};
use yukines_core::ppu::Mirroring;
use yukines_core::rom::{CartData, Cartridge};
use yukines_core::savestate::{StateReader, StateWriter};

fn create(
    mapper_number: u16,
    prg_banks8: usize,
    chr_banks1: usize,
    submapper: u8,
    chr_ram_size: usize,
) -> Bus {
    let mut prg = vec![0u8; prg_banks8 * 8192];
    for bank in 0..prg_banks8 {
        prg[bank * 8192] = bank as u8;
    }
    let mut chr = vec![0u8; chr_banks1 * 1024];
    for bank in 0..chr_banks1 {
        chr[bank * 1024] = bank as u8;
        chr[bank * 1024 + 1] = (bank >> 8) as u8;
    }
    let data = CartData {
        prg,
        chr_rom_size: chr.len(),
        chr_ram_size,
        chr,
        mapper_number,
        submapper,
        nes2: true,
        mirroring: Mirroring::Horizontal,
        ..CartData::default()
    };
    let mut cart = Cartridge::new(
        data,
        Box::new(yukines_core::mappers::m000_099::mapper000::MapperNrom::new()),
    );
    cart.mapper = registry::create_mapper(&mut cart.data).expect("mapper registered");
    Bus::new(cart, None, Machine::Ntsc)
}

fn write_bank(bus: &mut Bus, command: u8, value: u8) {
    bus.cpu_write(0x8000, command, 0);
    bus.cpu_write(0x8001, value, 0);
}

fn cart_ppu_read(bus: &mut Bus, addr: u16) -> u8 {
    let ctx = PpuBusCtx::default();
    bus.cart.ppu_read(addr, &ctx)
}

fn cart_ppu_write(bus: &mut Bus, addr: u16, value: u8) {
    let ctx = PpuBusCtx::default();
    bus.cart.ppu_write(addr, value, &ctx);
}

#[test]
fn mapper004_uses_shared_core_and_maps_two_kilobyte_chr_banks() {
    let mut bus = create(4, 128, 32, 0, 0);
    write_bank(&mut bus, 0, 2);
    assert_eq!(2, cart_ppu_read(&mut bus, 0x0000));
    assert_eq!(3, cart_ppu_read(&mut bus, 0x0400));
}

#[test]
fn mapper012_uses_expansion_chr_bits_and_routes_ffe_submapper() {
    let mut bus = create(12, 128, 512, 0, 0);
    bus.cpu_write(0x4100, 0x01, 0);
    write_bank(&mut bus, 0, 0);
    assert_eq!(1, cart_ppu_read(&mut bus, 0x0001)); // CHR bank 256 marker

    // NES 2.0 submapper 1 routes to the FFE board
    let ffe = create(12, 2, 8, 1, 0);
    assert_eq!(12, ffe.cart.data.mapper_number);
    // the mapper-12 FFE layout folds the CHR payload into the upper 256 KiB of
    // a 512 KiB PRG image
    assert_eq!(512 * 1024, ffe.cart.data.prg.len());
}

#[test]
fn mapper012_reset_toggles_language_protection_value() {
    let mut bus = create(12, 128, 512, 0, 0);
    let ctx = CpuBusCtx::default();
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        assert_eq!(1, mapper.cpu_read_exp(data, 0x4100, &ctx));
        mapper.reset(data);
        assert_eq!(0, mapper.cpu_read_exp(data, 0x4100, &ctx));
        mapper.reset(data);
        assert_eq!(1, mapper.cpu_read_exp(data, 0x4100, &ctx));
    }
}

#[test]
fn mapper052_hybrid_mode_uses_chr_ram() {
    let mut bus = create(52, 128, 512, 0, 8192);
    bus.cpu_write(0x6000, 0x03, 0); // low bits 11 select CHR RAM
    cart_ppu_write(&mut bus, 0x0123, 0xA5);
    assert_eq!(0xA5, cart_ppu_read(&mut bus, 0x0123));
}

#[test]
fn mapper044_leaves_standard_bank_data_writes_at8001() {
    let mut bus = create(44, 128, 64, 0, 0);
    write_bank(&mut bus, 0, 6);
    assert_eq!(6, cart_ppu_read(&mut bus, 0x0000));
}

#[test]
fn mapper076_maps_all_four_two_kilobyte_windows() {
    let mut bus = create(76, 128, 64, 0, 0);
    write_bank(&mut bus, 2, 3);
    write_bank(&mut bus, 3, 4);
    assert_eq!(6, cart_ppu_read(&mut bus, 0x0000));
    assert_eq!(7, cart_ppu_read(&mut bus, 0x0400));
    assert_eq!(8, cart_ppu_read(&mut bus, 0x0800));

    write_bank(&mut bus, 4, 5);
    write_bank(&mut bus, 5, 6);
    // R0/R1 are disconnected and D7 cannot invert the pattern tables.
    write_bank(&mut bus, 0x80, 2);
    write_bank(&mut bus, 0x81, 4);
    for slot in 0..8 {
        assert_eq!(6 + slot as u8, cart_ppu_read(&mut bus, slot * 0x400));
    }
}

#[test]
fn mapper114_c000_write_reaches_scrambled_bank_data_register() {
    let mut bus = create(114, 128, 64, 0, 0);
    bus.cpu_write(0xA000, 2, 0); // permutation selects R1
    bus.cpu_write(0xC000, 6, 0); // scrambled bank-data write
    assert_eq!(6, cart_ppu_read(&mut bus, 0x0800));
}

#[test]
fn mapper118_mirroring_changes_when_chr_register_changes() {
    let mut bus = create(118, 128, 128, 0, 0);
    let ctx = PpuBusCtx::default();
    write_bank(&mut bus, 0, 0x80);
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.write_nt(data, 0x0000, 0xA5);
    }

    write_bank(&mut bus, 0, 0x00);
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.write_nt(data, 0x0000, 0x5A);
    }

    write_bank(&mut bus, 0, 0x80);
    let Cartridge { data, mapper } = &mut bus.cart;
    assert_eq!(0xA5, mapper.read_nt(data, 0x0000, &ctx));
}

fn mapper197_submapper_chr_routing(submapper: u8, register: u8, value: u8, expected: u8) {
    let mut bus = create(197, 128, 128, submapper, 0);
    write_bank(&mut bus, register, value);
    assert_eq!(expected, cart_ppu_read(&mut bus, 0x0000));
}

#[test]
fn mapper197_submapper_chr_routing_matches_two_kilobyte_wiring__submapper_0_register_0_value_2_expected_4() {
    mapper197_submapper_chr_routing(0, 0, 2, 4);
}

#[test]
fn mapper197_submapper_chr_routing_matches_two_kilobyte_wiring__submapper_1_register_1_value_4_expected_8() {
    mapper197_submapper_chr_routing(1, 1, 4, 8);
}

#[test]
fn mapper197_submapper_chr_routing_matches_two_kilobyte_wiring__submapper_2_register_0_value_2_expected_4() {
    mapper197_submapper_chr_routing(2, 0, 2, 4);
}

#[test]
fn mapper245_prg_outer_bit_does_not_depend_on_last_ppu_read() {
    let mut bus = create(245, 128, 64, 0, 0);
    write_bank(&mut bus, 5, 0);
    write_bank(&mut bus, 0, 2);
    assert_eq!(64, bus.cpu_read(0x8000, 0));
    let _ = cart_ppu_read(&mut bus, 0x1C00);
    assert_eq!(64, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper115_custom_wram_read_is_visible_through_bus() {
    let mut bus = create(115, 128, 512, 0, 0);
    bus.cpu_write(0x6002, 0xA5, 0);
    assert_eq!(0xA5, bus.cpu_read(0x6002, 0));
}

#[test]
fn mapper254_wram_writes_survive_and_read_xor_is_applied() {
    let mut bus = create(254, 128, 512, 0, 0);
    bus.cpu_write(0x6000, 0x5A, 0);
    bus.cpu_write(0xA001, 0xFF, 0);
    assert_eq!(0xA5, bus.cpu_read(0x6000, 0));
    bus.cpu_write(0x8000, 0, 0);
    assert_eq!(0x5A, bus.cpu_read(0x6000, 0));
}

#[test]
fn mapper049_load_state_recomputes_cached_prg_mode() {
    let mut bus = create(49, 128, 512, 0, 0);
    bus.cpu_write(0x6000, 0x10, 0); // 32 KiB bank 1

    let state = {
        let mut w = StateWriter::new();
        bus.cart.mapper.save_state(&mut w);
        w.into_bytes()
    };

    bus.cpu_write(0x6000, 0x01, 0); // MMC3 mode, bank 0 at $8000
    assert_eq!(0, bus.cpu_read(0x8000, 0));

    {
        let mut r = StateReader::new(&state);
        bus.cart
            .mapper
            .load_state(&mut bus.cart.data, &mut r, 1)
            .expect("state loads");
    }
    assert_eq!(4, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper182_c000_write_uses_remapped_bank_data_address() {
    let mut bus = create(182, 128, 64, 0, 0);
    bus.cpu_write(0xA000, 0, 0); // remaps to $8000, select R0
    bus.cpu_write(0xC000, 4, 0); // remaps to $8001
    assert_eq!(4, cart_ppu_read(&mut bus, 0x0000));
}
