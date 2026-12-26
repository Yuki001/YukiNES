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

#[test]
fn extended_banking_and_alu() {
    assert_case_passes("extended/mapper_800.json", "m800_extended_banking");
}

#[test]
fn extended_nametables_and_irq() {
    assert_case_passes("extended/mapper_800.json", "m800_extended_nametables_irq");
}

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
        (800, 0, 32, 64),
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
        // Same headers as FlameCyclone. Follow the reset JSR and identify
        // the actual bank protocol instead of relying on their ROM sizes.
        if id == 800 {
            set_boot(&mut rom, &MXM_BANK);
        }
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

const MXM_BANK: [u8; 15] = [
    0xA9, 0, 0x8D, 0x11, 0x50, 0xA9, 1, 0x8D, 0x12, 0x50, 0xA9, 0xFC, 0x8D, 0x13, 0x50,
];

fn set_boot(rom: &mut [u8], code: &[u8]) {
    let end = 16 + usize::from(rom[4]) * 16384;
    rom[end - 4..end - 2].copy_from_slice(&0xE100u16.to_le_bytes());
    rom[end - 0x1F00..end - 0x1EF8].copy_from_slice(&[0x78, 0xA2, 0xFF, 0x9A, 0x20, 0, 0x81, 0]);
    rom[0x110..0x110 + code.len()].copy_from_slice(code);
}

fn extended_image() -> Vec<u8> {
    build(Spec {
        mapper: 800,
        prg_banks16k: 5,
        chr_banks8k: 3,
        ..Spec::default()
    })
}

fn from_image(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_patch = false;
    e.load_rom_from_bytes(rom, "800.nes").unwrap();
    e
}

#[test]
fn reset_flow_beats_conflicting_flags_and_ignores_embedded_data() {
    let mut rom = extended_image();
    rom[6] |= 10;
    rom[10] = 14;
    // No visible startup protocol, so reserve this configuration for MXM.
    assert!(from_image(&rom).cart().mapper.wants_audio_clock());
    set_boot(&mut rom, &[0x4C, 0x20, 0x81]);
    rom[0x113..0x122].copy_from_slice(&MXM_BANK);
    rom[0x130..0x136].copy_from_slice(&[0xA9, 3, 0x8D, 0x4F, 0x40, 0x60]);
    let mut e = from_image(&rom);
    assert!(e.cart().mapper.has_bus_engine());
    e.step_frame();
    assert_eq!(e.bus().peek(0x404F), 3);
    // A single byte in ExRAM does not configure a CPU bank.
    rom[6] &= !10;
    set_boot(&mut rom, &[0x8D, 0x11, 0x50, 0x60]);
    assert!(from_image(&rom).cart().mapper.has_bus_engine());
    let mut indexed = MXM_BANK;
    for i in [2, 7, 12] {
        indexed[i] = 0x9D;
    }
    set_boot(&mut rom, &indexed);
    assert!(from_image(&rom).cart().mapper.has_bus_engine());
    // Even a FlameCyclone port must not change the independent 801 decoder.
    rom[6] |= 0x10;
    set_boot(&mut rom, &[0x8D, 0x4F, 0x40, 0x60]);
    assert!(from_image(&rom).cart().mapper.wants_audio_clock());
    rom[6] &= !0x10;
    rom[8] |= 0x10;
    assert!(yukines_core::rom::loader::load_from_bytes(&rom, "").is_err());
}

#[test]
fn extended_dma_skips_io_and_bus_boundaries_without_shifting_bytes() {
    let mut e = from_image(&extended_image());
    e.set_buttons1(1);
    e.bus_mut().input.controller1.latch_shift();
    e.bus_mut().cpu_write(0x100, 0xAA, 0);
    transfer(&mut e, 0x4016, 0x100, 1, 0);
    assert_eq!(e.bus().peek(0x100), 0xAA);
    assert_eq!(e.bus().peek(0x4016) & 1, 1);
    transfer(&mut e, 0xB9, 0x4050, 49, 4);
    assert_eq!(e.bus().peek(0x4056), 4);
    assert_eq!(e.bus().peek(0x4058), 0);
    assert_eq!(e.bus().peek(0x4080), 0xB9);
    transfer(&mut e, 0x407E, 0x100, 3, 0);
    assert_eq!(e.bus().peek(0x100), 0xAA);
    assert_eq!(e.bus().peek(0x102), 0xB9);
    e.bus_mut().cpu_write(0x404D, 0x80, 0);
    transfer(&mut e, 0xC7, 0x3FFF, 2, 5);
    transfer(&mut e, 0x4000, 0x100, 1, 2);
    assert_eq!(e.bus().peek(0x100), 0xAA);
    transfer(&mut e, 0x102, 0x123, 1, 1);
    transfer(&mut e, 0x123, 0x456, 1, 3);
    transfer(&mut e, 0x456, 0x103, 1, 2);
    assert_eq!(e.bus().peek(0x103), 0xB9);
    assert_eq!(e.cart_mut().ppu_read(0, &Default::default()), 0);
    e.bus_mut().cpu_write(0, 0xAA, 0);
    transfer(&mut e, 0x19, 0xFFFF, 2, 4);
    assert_eq!(e.bus().peek(0), 0xAA);
}

#[test]
fn extended_irq_reloads_on_enable_and_keeps_fractional_pal_phase() {
    for (machine, periods) in [
        (yukines_core::Machine::Ntsc, 228),
        (yukines_core::Machine::Pal, 214),
        (yukines_core::Machine::Dendy, 228),
    ] {
        let image = extended_image();
        let mut e = from_image(&image);
        e.bus_mut().set_machine(machine);
        for (addr, v) in [(0x402C, 2), (0x402D, 1), (0x402F, 0)] {
            e.bus_mut().cpu_write(addr, v, 0);
        }
        for _ in 0..137 {
            e.bus_mut().tick_cart();
        }
        let mut other = from_image(&image);
        other.bus_mut().set_machine(machine);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for _ in 137..periods - 1 {
            other.bus_mut().tick_cart();
        }
        assert!(!other.cart().irq_line());
        other.bus_mut().tick_cart();
        assert!(other.cart().irq_line());
        other.bus_mut().cpu_write(0x402C, 0, 0);
        other.bus_mut().cpu_write(0x402F, 0, 0);
        let ctx = PpuBusCtx {
            scanline: 0,
            dot: 260,
            render_enabled: true,
            ..Default::default()
        };
        other.cart_mut().ppu_clock(0, &ctx);
        assert!(!other.cart().irq_line());
        other
            .cart_mut()
            .ppu_clock(0, &PpuBusCtx { scanline: 1, ..ctx });
        assert!(other.cart().irq_line());
    }
}

#[test]
fn extended_chr_only_ram_and_both_batteries_survive_reload() {
    let mut rom = build(Spec {
        mapper: 800,
        prg_banks16k: 5,
        chr_banks8k: 0,
        prg_ram_byte10: 0x70,
        battery: true,
        ..Spec::default()
    });
    rom[11] = 0x70;
    let mut e = from_image(&rom);
    e.bus_mut().cpu_write(0x6123, 0xFA, 0);
    e.cart_mut().ppu_write(0x123, 0xA7, &Default::default());
    let mut fresh = from_image(&rom);
    fresh
        .cart_mut()
        .load_battery_bytes(&e.cart().battery_bytes())
        .unwrap();
    fresh.cart_mut().power_on();
    assert_eq!(fresh.bus().peek(0x6123), 0xFA);
    assert_eq!(fresh.cart_mut().ppu_read(0x123, &Default::default()), 0xA7);
}
