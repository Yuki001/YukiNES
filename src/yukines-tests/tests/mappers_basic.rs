//! Basic discrete-logic mapper behaviour (P2/T08 gate): NROM/UxROM/CNROM/
//! AxROM/Color Dreams/NINA-001/BNROM/GxROM/BF909x/UN1ROM registers, bus
//! conflicts, mirroring and save-state restoration.

use yukines_core::bus::Bus;
use yukines_core::machine::Machine;
use yukines_core::mappers::{registry, CpuBusCtx, PpuBusCtx};
use yukines_core::ppu::Mirroring;
use yukines_core::rom::{CartData, Cartridge};
use yukines_core::savestate::{StateReader, StateWriter};

fn make_cart(
    mapper_number: u16,
    prg_banks16: usize,
    chr_banks8: usize,
    submapper: u8,
    chr_is_ram: bool,
) -> Cartridge {
    let mut prg = vec![0u8; prg_banks16 * 16384];
    for bank in 0..prg_banks16 * 2 {
        prg[bank * 8192] = bank as u8;
    }
    let mut chr = vec![0u8; chr_banks8 * 8192];
    for bank in 0..chr_banks8 * 8 {
        chr[bank * 1024] = bank as u8;
    }
    let data = CartData {
        prg,
        chr,
        chr_is_ram,
        chr_rom_size: if chr_is_ram { 0 } else { chr_banks8 * 8192 },
        chr_ram_size: if chr_is_ram { chr_banks8 * 8192 } else { 0 },
        submapper,
        nes2: true,
        mirroring: Mirroring::Horizontal,
        mapper_number,
        ..CartData::default()
    };
    let mut cart = Cartridge::new(data, Box::new(yukines_core::mappers::m000_099::mapper000::MapperNrom::new()));
    let mapper = registry::create_mapper(&mut cart.data).expect("mapper registered");
    cart.mapper = mapper;
    cart
}

fn bus_for(cart: Cartridge) -> Bus {
    Bus::new(cart, None, Machine::Ntsc)
}

/// Cartridge-level PPU read.
fn cart_ppu_read(cart: &mut Cartridge, addr: u16) -> u8 {
    let ctx = PpuBusCtx::default();
    let Cartridge { data, mapper } = cart;
    mapper.ppu_read(data, addr, &ctx)
}

#[test]
fn mapper011_uses_low_nibble_for_32k_prg_and_high_nibble_for_8k_chr() {
    let mut bus = bus_for(make_cart(11, 8, 16, 0, false));
    bus.cpu_write(0x8000, 0x21, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 4); // 32 KiB PRG bank 1
    assert_eq!(cart_ppu_read(&mut bus.cart, 0x0000), 16); // 8 KiB CHR bank 2
}

#[test]
fn mapper066_uses_high_nibble_for_prg_and_low_nibble_for_chr() {
    let mut bus = bus_for(make_cart(66, 8, 16, 0, false));
    bus.cpu_write(0x8000, 0x21, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 8);
    assert_eq!(cart_ppu_read(&mut bus.cart, 0x0000), 8);
}

#[test]
fn mapper071_separates_mirroring_and_prg_ports() {
    let mut bus = bus_for(make_cart(71, 16, 16, 1, true));
    bus.cpu_write(0xC000, 3, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 6);

    bus.cpu_write(0x9000, 0x10, 0);
    assert_eq!(bus.cart.data.mirroring, Mirroring::SingleHigh);
    assert_eq!(bus.cpu_read(0x8000, 0), 6);
}

#[test]
fn mapper094_decodes_bank_from_bits_two_and_above() {
    let mut bus = bus_for(make_cart(94, 16, 16, 0, true));
    bus.cart.data.prg[1] = 0xFF; // allow the write through the UN1ROM bus conflict
    bus.cpu_write(0x8001, 0x0C, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 6);
}

#[test]
fn mapper034_submapper1_maps_nina_prg_chr_and_wram_registers() {
    let mut bus = bus_for(make_cart(34, 16, 16, 1, false));
    bus.cpu_write(0x7FFD, 2, 0);
    bus.cpu_write(0x7FFE, 3, 0);
    bus.cpu_write(0x7FFF, 4, 0);

    assert_eq!(bus.cpu_read(0x8000, 0), 8);
    assert_eq!(cart_ppu_read(&mut bus.cart, 0x0000), 12);
    assert_eq!(cart_ppu_read(&mut bus.cart, 0x1000), 16);

    bus.cpu_write(0x6000, 0xA5, 0);
    assert_eq!(bus.cpu_read(0x6000, 0), 0xA5);
}

#[test]
fn mapper034_submapper2_uses_bnrom_bus_conflict() {
    let mut bus = bus_for(make_cart(34, 16, 16, 2, true));
    bus.cart.data.prg[1] = 0xFF;
    bus.cpu_write(0x8001, 2, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 8);
    assert_eq!(bus.cpu_read(0x6000, 0), 0xFF);
}

#[test]
fn mapper007_load_state_restores_mirroring_bit() {
    let mut bus = bus_for(make_cart(7, 16, 16, 0, true));
    bus.cpu_write(0x8000, 0x11, 0);

    let mut w = StateWriter::new();
    let ctx = CpuBusCtx::default();
    let Cartridge { data, mapper } = &bus.cart;
    mapper.save_state(&mut w);
    let state = w.into_bytes();
    let _ = (data, ctx);

    bus.cpu_write(0x8000, 0x00, 0);
    assert_eq!(bus.cart.data.mirroring, Mirroring::SingleLow);

    let mut r = StateReader::new(&state);
    let mut cart = &mut bus.cart;
    let Cartridge { data, mapper } = &mut cart;
    mapper.load_state(data, &mut r, 13).unwrap();

    assert_eq!(bus.cart.data.mirroring, Mirroring::SingleHigh);
    assert_eq!(bus.cpu_read(0x8000, 0), 4);
}

#[test]
fn mapper002_allows_nes2_banks_above_fifteen() {
    let mut bus = bus_for(make_cart(2, 32, 8, 0, true));
    bus.cpu_write(0x8000, 0x10, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 32);
}

#[test]
fn mapper002_submapper2_applies_bus_conflict() {
    let mut bus = bus_for(make_cart(2, 16, 8, 2, true));
    bus.cart.data.prg[1] = 0x03;
    bus.cpu_write(0x8001, 0x0F, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 6);
}

#[test]
fn mapper003_allows_oversize_chr_bank_numbers() {
    let mut bus = bus_for(make_cart(3, 16, 8, 0, false));
    bus.cpu_write(0x8000, 5, 0);
    assert_eq!(cart_ppu_read(&mut bus.cart, 0x0000), 40);
}

#[test]
fn mapper003_submapper2_applies_bus_conflict() {
    let mut bus = bus_for(make_cart(3, 16, 8, 2, false));
    bus.cart.data.prg[1] = 0x03;
    bus.cpu_write(0x8001, 0x07, 0);
    assert_eq!(cart_ppu_read(&mut bus.cart, 0x0000), 24);
}

#[test]
fn mapper007_submapper2_applies_bus_conflict_to_full_register() {
    let mut bus = bus_for(make_cart(7, 16, 16, 2, true));
    bus.cart.data.prg[1] = 0x11;
    bus.cpu_write(0x8001, 0x1F, 0);
    assert_eq!(bus.cpu_read(0x8000, 0), 4);
    assert_eq!(bus.cart.data.mirroring, Mirroring::SingleHigh);
}

#[test]
fn factory_uses_dedicated_implementations() {
    // 034/071/094 are distinguishable through their public save-state layout:
    // 3, 2 and 1 i32 registers respectively.
    for (id, expected_len) in [(34u16, 12usize), (71, 8), (94, 4)] {
        let cart = make_cart(id, 16, 16, 0, true);
        let mut w = StateWriter::new();
        cart.mapper.save_state(&mut w);
        assert_eq!(w.len(), expected_len, "mapper {id} state layout");
    }

    // Unsupported IDs must fail loudly rather than silently running NROM.
    let mut data = CartData {
        mapper_number: 4095,
        ..CartData::default()
    };
    assert!(registry::create_mapper(&mut data).is_err());
}

#[test]
fn nrom_masks_16k_and_32k_prg_images() {
    let mut bus16 = bus_for(make_cart(0, 1, 8, 0, false));
    assert_eq!(bus16.cpu_read(0x8000, 0), 0);
    let mut bus32 = bus_for(make_cart(0, 2, 8, 0, false));
    assert_eq!(bus32.cpu_read(0x8000, 0), 0);
    assert_eq!(bus32.cpu_read(0xC000, 0), 2);
}
