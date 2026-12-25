//! FlameCyclone banking, nametables, arithmetic and interrupts.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m800_flame_banking() {
    assert_case_passes("extended/mapper_800.json", "m800_flame_banking");
}

#[test]
fn m800_flame_ram() {
    assert_case_passes("extended/mapper_800.json", "m800_flame_ram");
}

#[test]
fn m800_flame_nametables() {
    assert_case_passes("extended/mapper_800.json", "m800_flame_nametables");
}

#[test]
fn m800_flame_math_irq() {
    assert_case_passes("extended/mapper_800.json", "m800_flame_math_irq");
}

use yukines_core::{mappers::PpuBusCtx, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn multicart() -> Emulator {
    let mut rom = build(Spec {
        mapper: 800,
        prg_banks16k: 32,
        chr_banks8k: 64,
        prg_ram_byte10: 8,
        ..Spec::default()
    });
    rom[11] = 9;
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(&rom, "multicart.nes").unwrap();
    e
}

fn transfer(e: &mut Emulator, source: u16, dest: u16, length: u16, mode: u8) {
    for (i, byte) in [source, dest, length]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .enumerate()
    {
        e.bus_mut().cpu_write(0x4050 + i as u16, byte, 0);
    }
    e.bus_mut().cpu_write(0x4056, mode, 0);
}

#[test]
fn cpu_dma_shifts_both_pads_without_polling_them_for_lag() {
    let mut e = multicart();
    e.set_buttons1(1);
    e.bus_mut().input.controller1.latch_shift();
    e.bus_mut().input.controller2.latch_shift();
    transfer(&mut e, 0x4016, 0x100, 2, 0);
    assert_eq!(e.bus().peek(0x100) & 1, 1);
    assert_eq!(e.bus().peek(0x101) & 1, 0);
    e.bus_mut().ppu.scanline = 239;
    e.bus_mut().ppu.dot = 340;
    e.bus_mut().tick_ppu();
    assert_eq!(e.lag_count(), 1);
}

#[test]
fn dma_uses_live_cpu_and_ppu_windows_and_latches_the_parameters() {
    let mut e = multicart();
    e.bus_mut().cpu_write(0x404D, 0x80, 0);
    e.bus_mut().cpu_write(0x404F, 3, 0);
    e.bus_mut().cpu_write(0x404E, 6, 0);
    // CPU -> CPU crosses the end of one ExRAM window.
    for i in 0..4 {
        e.bus_mut().cpu_write(0x100 + i, 0x40 + i as u8, 0);
    }
    transfer(&mut e, 0x100, 0x4FFE, 4, 0);
    // CPU -> PPU spans CHR RAM and a nametable backed by CPU $5000.
    transfer(&mut e, 0x4FFE, 0x1FFE, 4, 1);
    assert_eq!(e.cart_mut().ppu_read(0x1FFF, &Default::default()), 0x41);
    assert_eq!(e.bus().peek_nametable(0x2000), 0x42);
    transfer(&mut e, 0x1FFE, 0x2BFE, 4, 3);
    transfer(&mut e, 0x2BFE, 0x300, 4, 2);
    for i in 0..4 {
        assert_eq!(e.bus().peek(0x300 + i), 0x40 + i as u8);
    }
    assert_eq!(e.bus().peek(0x5C01), 0x43);
    // PPU addresses wrap at $4000. A fill uses only the source low byte.
    transfer(&mut e, 0x35A2, 0x3FFF, 3, 5);
    assert_eq!(e.bus().peek(0x5FFF), 0xA2);
    assert_eq!(e.cart_mut().ppu_read(1, &Default::default()), 0xA2);
    transfer(&mut e, 0xBE77, 0x7FE, 4, 4);
    assert_eq!(e.bus().peek(0), 0x77);
    assert_eq!(e.bus().peek(1), 0x77);
    // A transfer can write its own trigger and count, but runs only once.
    transfer(&mut e, 4, 0x4050, 8, 4);
    assert_eq!(e.bus().peek(0x4057), 4);
    transfer(&mut e, 0, 1, 0, 4);
    transfer(&mut e, 0, 1, 1, 6);
    assert_eq!(e.bus().peek(1), 0x77);
    transfer(&mut e, 0x88, 1, 1, 4);
    assert_eq!(e.bus().peek(1), 0x88);
}

#[test]
fn all_six_windows_and_fractional_irq_phase_survive_a_fresh_load() {
    let mut e = multicart();
    let windows = [0x4080, 0x4100, 0x4200, 0x4400, 0x4800, 0x5000];
    for (i, &window) in windows.iter().enumerate() {
        e.bus_mut().cpu_write(window, 10 + i as u8, 0);
        e.bus_mut().cpu_write(0x4058 + i as u16, 255, 0);
        e.bus_mut().cpu_write(window, 20 + i as u8, 0);
        e.bus_mut()
            .cpu_write(window + (128 << i) - 1, 30 + i as u8, 0);
    }
    for (a, v) in [
        (0x404F, 3),
        (0x404E, 5),
        (0x4031, 128),
        (0x402C, 3),
        (0x402D, 2),
        (0x402F, 0),
    ] {
        e.bus_mut().cpu_write(a, v, 0);
    }
    e.cart_mut().ppu_write(0x123, 0x5E, &Default::default());
    for _ in 0..47 {
        e.bus_mut().tick_cart();
    }
    let mut restored = multicart();
    restored.load_state(&e.save_state().unwrap()).unwrap();
    assert_eq!(restored.bus().peek_nametable(0x2FFF), 35);
    assert_eq!(
        restored.cart_mut().ppu_read(0x123, &Default::default()),
        0x5E
    );
    for (i, &window) in windows.iter().enumerate() {
        assert_eq!(restored.bus().peek(window), 20 + i as u8);
        assert_eq!(restored.bus().peek(window + (128 << i) - 1), 30 + i as u8);
        restored.bus_mut().cpu_write(0x4058 + i as u16, 0, 0);
        assert_eq!(restored.bus().peek(window), 10 + i as u8);
    }
    for _ in 47..113 {
        restored.bus_mut().tick_cart();
    }
    assert!(!restored.cart().irq_line());
    restored.bus_mut().tick_cart();
    assert!(restored.cart().irq_line());
    e.load_state(&restored.save_state().unwrap()).unwrap();
    assert!(e.cart().irq_line());
    e.bus_mut().cpu_write(0x402e, 0, 0);
    assert!(!e.cart().irq_line());
}

#[test]
fn raster_modes_gate_on_rendering_and_use_distinct_dots() {
    let mut e = multicart();
    let clock = |e: &mut Emulator, scanline, dot, render_enabled| {
        let ctx = PpuBusCtx {
            scanline,
            dot,
            render_enabled,
            ..Default::default()
        };
        e.cart_mut().ppu_clock(0, &ctx);
    };
    e.bus_mut().cpu_write(0x402D, 2, 0);
    e.bus_mut().cpu_write(0x402F, 0, 0);
    clock(&mut e, -1, 260, true);
    clock(&mut e, 0, 260, false);
    clock(&mut e, 1, 259, true);
    clock(&mut e, 1, 260, true);
    assert!(!e.cart().irq_line());
    clock(&mut e, 2, 260, true);
    assert!(e.cart().irq_line());
    e.bus_mut().cpu_write(0x402C, 1, 0);
    e.bus_mut().cpu_write(0x402F, 0, 0);
    clock(&mut e, 1, 256, true);
    clock(&mut e, 2, 255, true);
    assert!(!e.cart().irq_line());
    clock(&mut e, 2, 256, true);
    assert!(e.cart().irq_line());
    clock(&mut e, 240, 0, true);
    assert!(!e.cart().irq_line());
    assert_eq!(e.bus().peek(0x402D), 0);
    clock(&mut e, 0, 256, true);
    assert!(!e.cart().irq_line());
    e.bus_mut().cpu_write(0x402F, 0, 0);
    clock(&mut e, 0, 256, false);
    clock(&mut e, 0, 256, true);
    assert!(!e.cart().irq_line());
}

#[test]
fn four_screen_battery_and_other_rom_sizes_keep_the_mxm_ports() {
    for (id, flags, prg, chr) in [
        (800, 8, 32, 64),
        (800, 1, 32, 64),
        (800, 2, 32, 64),
        (800, 0, 31, 64),
        (800, 0, 32, 63),
        (801, 0, 32, 64),
    ] {
        let mut rom = build(Spec {
            mapper: id,
            prg_banks16k: prg,
            chr_banks8k: chr,
            ..Spec::default()
        });
        rom[6] |= flags;
        let mut cart = yukines_core::rom::loader::load_from_bytes(&rom, "").unwrap();
        cart.power_on();
        assert!(cart.mapper.wants_audio_clock());
        assert!(!cart.mapper.has_bus_engine());
        let (select, low) = if id == 800 {
            (0x5011, 0x5013)
        } else {
            (0x5022, 0x5010)
        };
        for (a, v) in [(select, 3), (low, 5), (0x5014, 0)] {
            cart.cpu_write_exp(a, v, &Default::default());
        }
        assert_eq!(cart.cpu_read(0xc000, &Default::default()), 5);
    }
}
