//! MMC1 CHR-bank regression tests (P2/T08 gate).

use yukines_core::mappers::PpuBusCtx;
use yukines_core::rom::{CartData, Cartridge};

fn make_mapper(chr: Vec<u8>) -> Cartridge {
    let data = CartData {
        prg: vec![0u8; 32768],
        chr,
        mapper_number: 1,
        ..CartData::default()
    };
    let mapper = yukines_core::mappers::m000_099::mapper001::MapperMmc1::new(&data);
    Cartridge::new(data, Box::new(mapper))
}

fn write_serial(cart: &mut Cartridge, addr: u16, mut value: i32) {
    let ctx = yukines_core::mappers::CpuBusCtx::default();
    for _ in 0..5 {
        let Cartridge { data, mapper } = &mut *cart;
        mapper.cpu_write(data, addr, (value & 1) as u8, &ctx);
        value >>= 1;
    }
}

fn ppu_read(cart: &mut Cartridge, addr: u16) -> u8 {
    let ctx = PpuBusCtx::default();
    let Cartridge { data, mapper } = cart;
    mapper.ppu_read(data, addr, &ctx)
}

#[test]
fn mmc1_chr_bank0_is_applied_in_4kb_mode() {
    let mut chr = vec![0u8; 8192];
    chr[0] = 0x11; // bank 0 first byte
    chr[4096] = 0x22; // bank 1 first byte
    let mut cart = make_mapper(chr);

    assert_eq!(ppu_read(&mut cart, 0x0000), 0x11); // default bank 0

    // chrBank0 = 1; default control 0x0C keeps ChrMode = 0 (8KB mode), where
    // $0000 uses (bank & ~1) and therefore still maps bank 0.
    write_serial(&mut cart, 0xA000, 1);
    assert_eq!(ppu_read(&mut cart, 0x0000), 0x11);

    write_serial(&mut cart, 0x8000, 0x10 | 0x0C); // ChrMode = 1 (4KB)
    assert_eq!(ppu_read(&mut cart, 0x0000), 0x22); // now bank 1
    assert_eq!(ppu_read(&mut cart, 0x1000), 0x11); // chrBank1 = 0
}

#[test]
fn mmc1_chr_bank1_is_applied_in_4kb_mode() {
    let mut chr = vec![0u8; 8192];
    chr[0] = 0x11;
    chr[4096] = 0x22;
    let mut cart = make_mapper(chr);

    write_serial(&mut cart, 0x8000, 0x10 | 0x0C); // 4KB mode
    write_serial(&mut cart, 0xC000, 1); // chrBank1 = 1
    assert_eq!(ppu_read(&mut cart, 0x0000), 0x11);
    assert_eq!(ppu_read(&mut cart, 0x1000), 0x22);
}
