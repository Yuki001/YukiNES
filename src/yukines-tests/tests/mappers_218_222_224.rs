#![allow(non_snake_case)]
//! Mappers 218 (CIRAM-as-CHR + 16 KiB PRG mirror), 222 (VRC2-like protection
//! IRQ) and 224 (KT-008 / mapper 268 wiring).
//!
//! Unit and regression test suite.

use yukines_core::bus::Bus;
use yukines_core::machine::Machine;
use yukines_core::mappers::{registry, PpuBusCtx};
use yukines_core::ppu::Mirroring;
use yukines_core::rom::loader::load_from_bytes;
use yukines_core::rom::{CartData, Cartridge};
use yukines_core::savestate::{StateReader, StateWriter};

fn create(mapper: u16, chr_ram: bool, extra_chr_ram: usize) -> Bus {
    let mut prg = vec![0u8; 1024 * 1024];
    for bank in 0..prg.len() / 8192 {
        for i in 0..8192 {
            prg[bank * 8192 + i] = bank as u8;
        }
    }
    let mut chr = vec![0u8; 256 * 1024];
    for bank in 0..chr.len() / 1024 {
        for i in 0..1024 {
            chr[bank * 1024 + i] = bank as u8;
        }
    }
    let data = CartData {
        mapper_number: mapper,
        nes2: true,
        prg,
        chr,
        chr_is_ram: chr_ram,
        chr_ram_size: extra_chr_ram,
        chr_rom_size: 256 * 1024,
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

fn cart_ppu_read(bus: &mut Bus, addr: u16) -> u8 {
    let ctx = PpuBusCtx::default();
    bus.cart.ppu_read(addr, &ctx)
}

fn cart_ppu_write(bus: &mut Bus, addr: u16, value: u8) {
    let ctx = PpuBusCtx::default();
    bus.cart.ppu_write(addr, value, &ctx);
}

fn save_mapper(bus: &Bus) -> Vec<u8> {
    let mut w = StateWriter::new();
    bus.cart.mapper.save_state(&mut w);
    w.into_bytes()
}

fn load_mapper(bus: &mut Bus, state: &[u8]) {
    let mut r = StateReader::new(state);
    bus.cart
        .mapper
        .load_state(&mut bus.cart.data, &mut r, 1)
        .expect("state loads");
}

fn mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg(flags: u8, page_bit: u32, mirror: Mirroring) {
    let mut rom = vec![0u8; 16 + 16384];
    rom[0] = b'N';
    rom[1] = b'E';
    rom[2] = b'S';
    rom[3] = 0x1A;
    rom[4] = 1;
    rom[6] = 0xA0 | flags;
    rom[7] = 0xD8;
    rom[16 + 0x3FFC] = 0xA5;
    let cart = load_from_bytes(&rom, "ciram.nes").expect("mapper 218 ROM loads");
    let mut bus = Bus::new(cart, None, Machine::Ntsc);
    assert_eq!(mirror, bus.cart.data.mirroring);
    assert_eq!(0xA5, bus.cpu_read(0xBFFC, 0));
    assert_eq!(0xA5, bus.cpu_read(0xFFFC, 0));

    let mut addr = 0u16;
    while addr < 0x2000 {
        let value = (((addr as u32) >> page_bit) & 1) as u8 + 0x40;
        cart_ppu_write(&mut bus, addr + 0x23, value);
        addr += 0x400;
    }
    let mut addr = 0u16;
    while addr < 0x2000 {
        assert_eq!(
            (((addr as u32) >> page_bit) & 1) as u8 + 0x40,
            cart_ppu_read(&mut bus, addr + 0x23)
        );
        addr += 0x400;
    }

    // Route through PPU $2007 so nametable and pattern paths both participate.
    bus.ppu.write_register(6, 0x20, &mut bus.cart, None);
    bus.ppu.write_register(6, 0x23, &mut bus.cart, None);
    for _ in 0..3 {
        bus.tick_ppu(); // delayed PPUADDR transfer
    }
    bus.ppu.write_register(7, 0xCC, &mut bus.cart, None);
    if page_bit != 13 {
        assert_eq!(0xCC, cart_ppu_read(&mut bus, 0x23));
    }
    assert_eq!(0xCC, bus.peek_nametable(0x2023));

    let state = save_mapper(&bus);
    {
        let ctx = PpuBusCtx::default();
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.write_nt(data, 0x23, 0);
        let _ = ctx;
    }
    load_mapper(&mut bus, &state);
    assert_eq!(0xCC, bus.peek_nametable(0x2023));
}

#[test]
fn mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg__flags_0_pagebit_11_mirror_horizontal() {
    mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg(0, 11, Mirroring::Horizontal);
}

#[test]
fn mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg__flags_1_pagebit_10_mirror_vertical() {
    mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg(1, 10, Mirroring::Vertical);
}

#[test]
fn mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg__flags_8_pagebit_12_mirror_singlelow() {
    mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg(8, 12, Mirroring::SingleLow);
}

#[test]
fn mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg__flags_9_pagebit_13_mirror_singlehigh() {
    mapper218_shares_ciram_and_mirrors_sixteen_ki_bprg(9, 13, Mirroring::SingleHigh);
}

#[test]
fn mapper222_writes_whole_chr_banks_and_ignores_odd_addresses() {
    let mut bus = create(222, false, 0);
    for slot in 0..8u16 {
        let addr = 0xB000 + (slot / 2) * 0x1000 + (slot % 2) * 2;
        bus.cpu_write(addr, (0x80 + slot) as u8, 0);
        bus.cpu_write(addr | 1, 0xFF, 0);
        assert_eq!((0x80 + slot) as u8, cart_ppu_read(&mut bus, slot * 1024));
    }
    bus.cpu_write(0x8000, 0xE5, 0);
    assert_eq!(5, bus.cpu_read(0x8000, 0));
    assert_eq!(30, bus.cpu_read(0xC000, 0));
    assert_eq!(31, bus.cpu_read(0xE000, 0));
    bus.cpu_write(0x9003, 1, 0);
    let state = save_mapper(&bus);
    bus.cpu_write(0x9000, 0, 0);
    load_mapper(&mut bus, &state);
    assert_eq!(Mirroring::Horizontal, bus.cart.data.mirroring);
}

#[test]
fn mapper222_protection_irq_survives_state_restore_and_acknowledgement() {
    let mut bus = create(222, false, 0);
    bus.cpu_write(0xF000, 0, 0);
    bus.cpu_write(0xF001, 0xEE, 0);
    bus.cpu_write(0xF002, 0, 0);
    {
        let ctx = yukines_core::mappers::CpuBusCtx::default();
        let Cartridge { data, mapper } = &mut bus.cart;
        for _ in 0..63 {
            mapper.cpu_tick(data, &ctx);
        }
        assert!(!mapper.irq_line());
    }
    let state = save_mapper(&bus);
    {
        let ctx = yukines_core::mappers::CpuBusCtx::default();
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_tick(data, &ctx);
        assert!(mapper.irq_line());
    }
    load_mapper(&mut bus, &state);
    assert!(!bus.cart.mapper.irq_line());
    {
        let ctx = yukines_core::mappers::CpuBusCtx::default();
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_tick(data, &ctx);
        assert!(mapper.irq_line());
    }
    bus.cpu_write(0xF001, 0, 0);
    {
        let ctx = yukines_core::mappers::CpuBusCtx::default();
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.cpu_tick(data, &ctx);
        assert!(!mapper.irq_line());
        mapper.power_on(data);
        assert!(!mapper.irq_line());
    }
}

#[test]
fn mapper224_uses_expansion_registers_without_corrupting_wram() {
    let mut bus = create(224, true, 0);
    bus.cpu_write(0xA001, 0x80, 0);
    bus.cpu_write(0x6000, 0x04, 0); // must remain WRAM, not outer bank 0
    assert_eq!(4, bus.cpu_read(0x6000, 0));
    assert_eq!(0, bus.cpu_read(0x8000, 0));
    bus.cpu_write(0x5000, 0x04, 0);
    assert_eq!(64, bus.cpu_read(0x8000, 0));
    assert_eq!(65, bus.cpu_read(0xA000, 0));
    assert_eq!(126, bus.cpu_read(0xC000, 0));
    assert_eq!(127, bus.cpu_read(0xE000, 0));
    bus.cpu_write(0x8000, 0x46, 0);
    bus.cpu_write(0x8001, 3, 0);
    assert_eq!(126, bus.cpu_read(0x8000, 0));
    assert_eq!(67, bus.cpu_read(0xC000, 0));
    bus.cpu_write(0xA001, 0xC0, 0);
    bus.cpu_write(0x6000, 0xAA, 0);
    assert_eq!(4, bus.cpu_read(0x6000, 0));
    bus.cpu_write(0xA001, 0x20, 0);
    bus.cpu_write(0x6000, 0xBB, 0);
    assert_eq!(0xBB, bus.cpu_read(0x6000, 0));

    let state = save_mapper(&bus);
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.reset(data);
    }
    assert_eq!(0, bus.cpu_read(0x8000, 0));
    load_mapper(&mut bus, &state);
    assert_eq!(67, bus.cpu_read(0xC000, 0));
    {
        let Cartridge { data, mapper } = &mut bus.cart;
        mapper.power_on(data);
    }
    assert_eq!(0, bus.cpu_read(0x8000, 0));
}

#[test]
fn mapper224_locks_outer_bank_but_allows_gnrom_chr_selection() {
    let mut bus = create(224, true, 0);
    bus.cpu_write(0x5000, 0x44, 0); // disable PRG A17 from MMC3 registers
    bus.cpu_write(0x5001, 0x82, 0); // disable PRG A18 from MMC3 registers
    bus.cpu_write(0x5003, 0x90, 0);
    bus.cpu_write(0x5000, 0, 0);
    assert_eq!(64, bus.cpu_read(0x8000, 0));
    assert_eq!(65, bus.cpu_read(0xA000, 0));
    assert_eq!(66, bus.cpu_read(0xC000, 0));
    assert_eq!(67, bus.cpu_read(0xE000, 0));
    bus.cpu_write(0x5002, 3, 0);
    cart_ppu_write(&mut bus, 0x0023, 0xA5);
    assert_eq!(0xA5, bus.cart.data.chr[24 * 1024 + 0x23]);
}

#[test]
fn mapper224_chr_rom_can_overlay_declared_chr_ram() {
    let mut bus = create(224, false, 8192);
    bus.cpu_write(0x8000, 2, 0);
    bus.cpu_write(0x8001, 0x10, 0);
    bus.cpu_write(0x5004, 0x11, 0);
    cart_ppu_write(&mut bus, 0x1023, 0xA5);
    assert_eq!(0xA5, cart_ppu_read(&mut bus, 0x1023));
    let state = save_mapper(&bus);
    cart_ppu_write(&mut bus, 0x1023, 0);
    load_mapper(&mut bus, &state);
    assert_eq!(0xA5, cart_ppu_read(&mut bus, 0x1023));
    bus.cpu_write(0x5004, 0, 0);
    assert_eq!(0x10, cart_ppu_read(&mut bus, 0x1023));
}
