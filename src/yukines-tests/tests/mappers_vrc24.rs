//! Konami VRC2/VRC4 register behavior tests.

use yukines_core::mappers::CpuBusCtx;
use yukines_core::rom::loader;
use yukines_tests::synthetic_rom::{build, Spec};
use yukines_tests::TempDirGuard;

fn load(dir: &TempDirGuard, name: &str, mapper: u16) -> yukines_core::rom::Cartridge {
    let data = build(Spec {
        mapper,
        prg_banks16k: 16,
        chr_banks8k: 8,
        ..Spec::default()
    });
    let path = dir.join(&format!("{name}.nes"));
    std::fs::write(&path, data).unwrap();
    loader::load(&path, false).expect("synthetic VRC24 ROM loads")
}

fn cart_read(cart: &mut yukines_core::rom::Cartridge, addr: u16) -> u8 {
    let ctx = CpuBusCtx::default();
    let yukines_core::rom::Cartridge { data, mapper } = &mut *cart;
    mapper.cpu_read(data, addr, &ctx)
}

fn cart_write(cart: &mut yukines_core::rom::Cartridge, addr: u16, value: u8) {
    let ctx = CpuBusCtx::default();
    let yukines_core::rom::Cartridge { data, mapper } = &mut *cart;
    mapper.cpu_write(data, addr, value, &ctx);
}

fn chr_read(cart: &mut yukines_core::rom::Cartridge, addr: u16) -> u8 {
    let ctx = yukines_core::mappers::PpuBusCtx::default();
    let yukines_core::rom::Cartridge { data, mapper } = &mut *cart;
    mapper.ppu_read(data, addr, &ctx)
}

#[test]
fn mapper21_prg_bank_switching() {
    let dir = TempDirGuard::new("vrc24_21");
    let mut cart = load(&dir, "vrc24_21", 21);
    // power-on: $8000 = bank 0, $C000 = second-to-last 8KB bank (0x1E)
    assert_eq!(0, cart_read(&mut cart, 0x8000));
    assert_eq!(30, cart_read(&mut cart, 0xC000));
    assert_eq!(31, cart_read(&mut cart, 0xE000));
    // write PRG bank reg $8000 -> 5
    cart_write(&mut cart, 0x8000, 5);
    assert_eq!(5, cart_read(&mut cart, 0x8000));
    assert_eq!(5, cart.data.prg[5 * 8192]);
    // $A000 bank reg
    cart_write(&mut cart, 0xA000, 7);
    assert_eq!(7, cart_read(&mut cart, 0xA000));
}

#[test]
fn mapper21_chr_bank_switching() {
    let dir = TempDirGuard::new("vrc24_21c");
    let mut cart = load(&dir, "vrc24_21c", 21);
    // default CHR: identity; write low nibble of CHR reg 0 ($B000, A0/A1 =
    // 0x42/0x84 -> index 0)
    cart_write(&mut cart, 0xB000, 0x0A);
    assert_eq!(10, chr_read(&mut cart, 0x0000));
    // high nibble write ($B000 with A0 -> index 0 high)
    cart_write(&mut cart, 0xB002, 0x00); // keeps bank 10
    assert_eq!(10, chr_read(&mut cart, 0x0000));
}

#[test]
fn mapper21_irq_counter_fires() {
    let dir = TempDirGuard::new("vrc24_21i");
    let path = dir.join("vrc24_21i.nes");
    let data = build(Spec {
        mapper: 21,
        prg_banks16k: 16,
        chr_banks8k: 8,
        ..Spec::default()
    });
    std::fs::write(&path, data).unwrap();

    let mut emu = yukines_core::Emulator::new();
    emu.load_rom(&path.to_string_lossy()).unwrap();
    // latch = 250, enable IRQ (mode=2). Mapper 21's default variant decodes the
    // register index from A1|A6 and A2|A7: $F000/$F002/$F004 = idx 0/1/2
    emu.bus_mut().cpu_write(0xF000, 0x0A, 0); // latch low nibble (0xFA = 250)
    emu.bus_mut().cpu_write(0xF002, 0x0F, 0); // latch high nibble
    emu.bus_mut().cpu_write(0xF004, 2, 0); // mode: enable, scanline mode
    // run enough CPU cycles: prescaler 341/3 ~ 113.67 CPU cycles per count;
    // (256-250)=6 counts needed -> ~700 CPU cycles.
    for _ in 0..2000 {
        if emu.bus().irq_line() {
            break;
        }
        emu.step_cpu();
    }
    assert!(emu.bus().irq_line(), "no IRQ after CPU stepping");
}

#[test]
fn mapper22_chr_banks_shifted() {
    let dir = TempDirGuard::new("vrc2_22");
    let mut cart = load(&dir, "vrc2_22", 22);
    cart_write(&mut cart, 0xB000, 0x0A); // VRC2: CHR bank = reg >> 1
    assert_eq!(5, chr_read(&mut cart, 0x0000));
}
