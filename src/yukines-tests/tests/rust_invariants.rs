//! Architecture guard tests: tree ownership, `Send`, palette isolation and the
//! `has_exp_reads` capability-flag contract.

use yukines_core::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use yukines_core::ppu::Palette;
use yukines_core::rom::{CartData, Cartridge};
use yukines_core::{Emulator, Machine};
use yukines_tests::testrom_path;

fn assert_send<T: Send>() {}

#[test]
fn emulator_is_send() {
    // Guards the zero-`Rc`/zero-`RefCell` architecture: the whole machine must
    // be shareable across threads (the 658-case suite runs in parallel).
    assert_send::<Emulator>();
    assert_send::<yukines_core::bus::Bus>();
    assert_send::<yukines_core::MachineCore>();
    assert_send::<Cartridge>();
}

#[test]
fn palette_isolation_parallel() {
    // Two emulators, two different palettes, same ROM and frame count: the
    // rendered pixels must not leak between instances (no global mutable
    // process-global static palette, which this guards against).
    let rom = testrom_path("games/240pee.nes");

    let mut warm = Emulator::new();
    warm.load_rom(&rom.to_string_lossy()).unwrap();
    warm.bus_mut().ppu.palette = Palette::from_colors(yukines_core::ppu::palette::DEFAULT);

    let mut cool = Emulator::new();
    cool.load_rom(&rom.to_string_lossy()).unwrap();
    cool.bus_mut().ppu.palette = Palette::from_colors(yukines_core::ppu::palette::FBX_YUV);

    let a = std::thread::spawn(move || {
        for _ in 0..60 {
            warm.step_frame();
        }
        (warm.framebuffer()[0], warm.framebuffer().to_vec())
    });
    let b = std::thread::spawn(move || {
        for _ in 0..60 {
            cool.step_frame();
        }
        (cool.framebuffer()[0], cool.framebuffer().to_vec())
    });
    let (_, fb_a) = a.join().expect("thread A");
    let (_, fb_b) = b.join().expect("thread B");
    assert_ne!(fb_a, fb_b, "palettes leaked between instances");
}

struct Probe {
    exp: bool,
}

impl Mapper for Probe {
    fn has_exp_reads(&self) -> bool {
        self.exp
    }
    fn cpu_read(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }
    fn peek_cpu(&self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }
    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}
    fn ppu_read(&mut self, _cart: &CartData, _addr: u16, _ctx: &PpuBusCtx) -> u8 {
        0
    }
    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &PpuBusCtx) {}
}

#[test]
fn mapper_has_exp_reads_flag_reaches_the_bus() {
    // The mapper capability flag must
    // be honoured by the bus instead (P4 extends this to the real mapper set).
    let data = CartData {
        prg: vec![0u8; 32768],
        chr: vec![0u8; 8192],
        chr_is_ram: true,
        ..CartData::default()
    };
    let with = Cartridge::new(data.clone(), Box::new(Probe { exp: true }));
    let bus = yukines_core::bus::Bus::new(with, None, Machine::Ntsc);
    assert!(bus.mapper_has_exp_reads);

    let without = Cartridge::new(data, Box::new(Probe { exp: false }));
    let bus = yukines_core::bus::Bus::new(without, None, Machine::Ntsc);
    assert!(!bus.mapper_has_exp_reads);
}

#[test]
fn empty_secondary_oam_slots_do_not_render_sprites() {
    // Regression guard for the sprite fetch subtractor: the reference computes
    // `(uint)((byte)Scanline - y)`, i.e. int subtraction cast to unsigned, so a
    // slot still holding the 0xFF evaluation fill is far *below* the scanline
    // and must be treated as out of range. Wrapping the subtraction in u8
    // instead turns 3 - 0xFF into 4 and draws garbage sprite pixels in the
    // right-hand column (`ppu_read_buffer` results screen, x = 255).
    let rom = testrom_path("ppu_read_buffer/test_ppu_read_buffer.nes");
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).unwrap();
    for _ in 0..1200 {
        emu.step_frame();
    }
    let fb = emu.framebuffer();
    let colors = fb.iter().collect::<std::collections::HashSet<_>>().len();
    let non_black = fb.iter().filter(|c| (**c & 0x00FF_FFFF) != 0).count();
    assert_eq!(18, colors);
    // This frame renders 32365 non-black pixels; the
    // wrapping-subtraction bug produced 32370 (five sprite pixels in column 255).
    assert_eq!(32365, non_black);
    // The five pixels the wrapping bug used to colour (column 255, rows 3 and
    // 5..9) show this ROM's black backdrop instead.
    for y in [3usize, 5, 7, 9] {
        assert_eq!(0, fb[y * 256 + 255] & 0x00FF_FFFF, "row {y} drew a sprite");
    }
}

#[test]
fn mmc5_peek_paths_do_not_touch_machine_state() {
    // MMC5 exposes registers with read side effects ($5204 clears the pending
    // scanline IRQ) and a nametable fill mode that synthesises bytes. The
    // debugger-facing `peek_cpu`/`peek_nt` paths must stay pure: sweeping them
    // must leave the machine byte-identical and repeat themselves.
    let data = yukines_tests::synthetic_rom::build(yukines_tests::synthetic_rom::Spec {
        mapper: 5,
        prg_banks16k: 8,
        chr_banks8k: 4,
        ..Default::default()
    });
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&data, "mmc5.nes").unwrap();

    // Enter ExRAM fill mode so `peek_nt` has to synthesise tiles and attributes.
    {
        let bus = emu.bus_mut();
        bus.cpu_write(0x5104, 0x03, 0); // chr_mode: fill mode
        bus.cpu_write(0x5105, 0xFF, 0); // every nametable quadrant -> fill mode
        bus.cpu_write(0x5106, 0x5A, 0); // fill tile
        bus.cpu_write(0x5107, 0x02, 0); // fill attribute
        bus.cpu_write(0x5113, 0x00, 0); // WRAM page 0
        bus.cpu_write(0x5203, 0x10, 0); // IRQ scanline latch (no clock -> no pending flag)
    }

    let before = emu.save_state().expect("state");
    let irq_before = emu.bus().irq_line();

    let ctx_cpu = yukines_core::mappers::CpuBusCtx::default();
    let ctx_ppu = yukines_core::mappers::PpuBusCtx::default();
    let mut nt_bytes = Vec::new();
    {
        let cart = emu.cart_mut();
        for addr in 0x2000u16..=0x2FFF {
            let data = &cart.data;
            nt_bytes.push(cart.mapper.peek_nt(data, addr, &ctx_ppu));
        }
    }
    // Fill mode: tiles synthesise from $5106, attributes replicate $5107
    // (0x02 -> 0xAA across all four quadrants of the attribute byte).
    assert_eq!(0x5A, nt_bytes[0]);
    assert_eq!(0xAA, nt_bytes[0x3FF]);

    let mut cpu_bytes = Vec::new();
    {
        let cart = emu.cart_mut();
        for addr in (0x6000u16..=0xFFFF).step_by(0x11) {
            let data = &cart.data;
            cpu_bytes.push(cart.mapper.peek_cpu(data, addr, &ctx_cpu));
        }
        // A second sweep must agree (no hidden latch/counter).
        for (i, addr) in (0x6000u16..=0xFFFF).step_by(0x11).enumerate() {
            let data = &cart.data;
            assert_eq!(cpu_bytes[i], cart.mapper.peek_cpu(data, addr, &ctx_cpu));
        }
    }

    let after = emu.save_state().expect("state");
    assert_eq!(before, after, "peeking mutated the machine state");
    assert_eq!(irq_before, emu.bus().irq_line(), "peeking changed the IRQ line");
}
