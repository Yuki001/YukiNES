//! NES 2.0 byte 10 (PRG RAM/NVRAM size) decoding and the SOROM/SXROM banked
//! WRAM behaviour of MMC1 (P2/T08 gate).

use yukines_core::mappers::CpuBusCtx;
use yukines_core::rom::{loader, Cartridge};
use yukines_tests::synthetic_rom::{build, Spec};
use yukines_tests::TempDirGuard;

fn load(dir: &TempDirGuard, name: &str, battery: bool, prg_ram_byte10: u8) -> Cartridge {
    let data = build(Spec {
        mapper: 1,
        prg_banks16k: 16,
        chr_banks8k: 8,
        battery,
        prg_ram_byte10,
        ..Spec::default()
    });
    let path = dir.join(&format!("{name}.nes"));
    std::fs::write(&path, data).unwrap();
    loader::load(&path, false).expect("synthetic ROM loads")
}

fn write_serial(cart: &mut Cartridge, addr: u16, mut value: i32) {
    let ctx = CpuBusCtx::default();
    for _ in 0..5 {
        let Cartridge { data, mapper } = &mut *cart;
        mapper.cpu_write(data, addr, (value & 1) as u8, &ctx);
        value >>= 1;
    }
}

fn write_wram(cart: &mut Cartridge, addr: u16, value: u8) {
    let ctx = CpuBusCtx::default();
    let Cartridge { data, mapper } = &mut *cart;
    mapper.cpu_write_wram(data, addr, value, &ctx);
}

fn read_wram(cart: &mut Cartridge, addr: u16) -> u8 {
    let ctx = CpuBusCtx::default();
    let Cartridge { data, mapper } = &mut *cart;
    mapper.cpu_read_wram(data, addr, &ctx)
}

#[test]
fn nes2_byte10_grows_wram_save_nibble() {
    let dir = TempDirGuard::new("nes2wram32");
    // byte 10 = 0x90: save NVRAM nibble 9 -> 64 << 9 = 32KB (SXROM style)
    let cart = load(&dir, "nes2wram32", false, 0x90);
    assert_eq!(64 << 9, cart.data.prg_ram_save_size);
    assert_eq!(0, cart.data.prg_ram_size);
    assert_eq!(32768, cart.data.wram.len());
}

#[test]
fn nes2_byte10_grows_wram_volatile_plus_save() {
    let dir = TempDirGuard::new("nes2wram24");
    // byte 10 = 0x87: volatile 64<<7=8KB + save 64<<8=16KB -> 24KB total
    let cart = load(&dir, "nes2wram24", false, 0x87);
    assert_eq!(8192, cart.data.prg_ram_size);
    assert_eq!(16384, cart.data.prg_ram_save_size);
    assert_eq!(24576, cart.data.wram.len());
}

#[test]
fn nes2_byte10_zero_keeps_default_8kb() {
    let dir = TempDirGuard::new("nes2wram0");
    let cart = load(&dir, "nes2wram0", false, 0);
    assert_eq!(8192, cart.data.wram.len());
    assert!(!cart.mapper.wram_enabled()); // allocated storage, no chip selected
}

#[test]
fn mmc1_sxrom_32kb_banks_wram_via_chr_reg0_bits23() {
    let dir = TempDirGuard::new("nes2sxrom");
    let mut cart = load(&dir, "nes2sxrom", true, 0x90);
    assert!(!cart.mapper.wram_enabled()); // banked path takes over from the bus

    write_wram(&mut cart, 0x6000, 0xA0);
    assert_eq!(0xA0, cart.data.wram[0x0000]);

    write_serial(&mut cart, 0xA000, 1 << 2); // CHR reg0 bits 2-3 -> page 1
    write_wram(&mut cart, 0x6000, 0xB1);
    assert_eq!(0xB1, cart.data.wram[0x2000]);
    assert_eq!(0xA0, cart.data.wram[0x0000]);
    // back to page 0 reads page 0
    write_serial(&mut cart, 0xA000, 0);
    assert_eq!(0xA0, read_wram(&mut cart, 0x6000));

    write_serial(&mut cart, 0xA000, 3 << 2); // page 3
    write_wram(&mut cart, 0x6000, 0xC3);
    assert_eq!(0xC3, cart.data.wram[0x6000]);
    assert_eq!(0xB1, cart.data.wram[0x2000]);
}

#[test]
fn mmc1_sorom_16kb_banks_wram_via_chr_reg0_bit3() {
    let dir = TempDirGuard::new("nes2sorom");
    let mut cart = load(&dir, "nes2sorom", true, 0x80);
    assert_eq!(16384, cart.data.wram.len());

    write_wram(&mut cart, 0x6000, 0x55);
    write_serial(&mut cart, 0xA000, 1 << 3); // SOROM: bit 3 selects the page
    write_wram(&mut cart, 0x6000, 0x66);
    assert_eq!(0x55, cart.data.wram[0x0000]);
    assert_eq!(0x66, cart.data.wram[0x2000]);
    write_serial(&mut cart, 0xA000, 0);
    assert_eq!(0x55, read_wram(&mut cart, 0x6000));
}

#[test]
fn mmc1_8kb_keeps_fast_path() {
    let dir = TempDirGuard::new("nes2mmc1_8k");
    let cart = load(&dir, "nes2mmc1_8k", false, 7);
    assert!(cart.mapper.wram_enabled()); // unbanked: bus writes WRAM directly
}
