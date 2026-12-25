//! RC666 register decoding, raster timing and expansion peripherals.

use yukines_core::{mappers::PpuBusCtx, Emulator};
use yukines_tests::{
    nes2_spec::assert_case_passes,
    synthetic_rom::{build, Spec},
};

#[test]
fn m666_prg() {
    assert_case_passes("extended/mapper_666.json", "m666_prg");
}

#[test]
fn m666_chr() {
    assert_case_passes("extended/mapper_666.json", "m666_chr");
}

#[test]
fn m666_ram() {
    assert_case_passes("extended/mapper_666.json", "m666_ram");
}

#[test]
fn m666_fpga() {
    assert_case_passes("extended/mapper_666.json", "m666_fpga");
}

#[test]
fn m666_math() {
    assert_case_passes("extended/mapper_666.json", "m666_math");
}

#[test]
fn m666_audio() {
    assert_case_passes("extended/mapper_666.json", "m666_audio");
}

fn board() -> Emulator {
    let mut rom = build(Spec {
        mapper: 666,
        prg_banks16k: 3,
        chr_banks8k: 3,
        prg_ram_byte10: 8,
        ..Spec::default()
    });
    rom[11] = 8;
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(&rom, "rc666.nes").unwrap();
    e
}

fn write(e: &mut Emulator, regs: &[(u16, u8)]) {
    for &(addr, value) in regs {
        e.bus_mut().cpu_write(addr, value, 0);
    }
}

#[test]
fn irq_tracks_rendered_dots_and_real_status_or_vector_reads_acknowledge_it() {
    let mut e = board();
    write(&mut e, &[(0x4150, 7), (0x4153, 135), (0x4151, 0)]);
    e.bus_mut().ppu.scanline = 7;
    e.bus_mut().ppu.dot = 268;
    e.bus_mut().tick_ppu();
    assert!(!e.cart().irq_line());
    write(&mut e, &[(0x2001, 0x18)]);
    e.bus_mut().ppu.dot = 267;
    e.bus_mut().tick_ppu();
    assert!(!e.cart().irq_line());
    e.bus_mut().tick_ppu();
    assert!(e.cart().irq_line());
    assert_eq!(e.bus().peek(0x4150), 7);
    assert_eq!(e.bus().peek(0x4151), 0xC0);
    assert_eq!(e.bus().peek(0x4154), 0);
    write(&mut e, &[(0x4157, 0)]);
    assert_eq!(e.bus().peek(0x4157), 0x80);
    e.bus_mut().tick_cart();
    let state = e.save_state().unwrap();
    let mut restored = board();
    for addr in [0x4151, 0xFFFA, 0xFFFB] {
        restored.load_state(&state).unwrap();
        assert_eq!(restored.bus().peek(0x4154), 1);
        assert_eq!(restored.bus().peek(0x4157), 0);
        let expected = restored.bus().peek(addr);
        assert_eq!(restored.bus().peek(0x4161), 0x80);
        assert!(restored.cart().irq_line());
        assert_eq!(restored.bus_mut().cpu_read(addr, 1), expected);
        assert!(!restored.cart().irq_line());
        assert_eq!(restored.bus().peek(0x4161), 0);
    }
    write(&mut e, &[(0x4152, 0)]);
    assert!(!e.cart().irq_line());
    e.bus_mut().ppu.dot = 268;
    e.bus_mut().tick_ppu();
    assert!(!e.cart().irq_line());
}

#[test]
fn controller_polling_after_oam_dma_keeps_all_eight_bits_during_dmc_reloads() {
    let mut e = board();
    let setup = [
        0xa9, 0x00, 0x8d, 0x14, 0x40, // OAM DMA from page zero
        0x8d, 0x57, 0x41, // calibrate parity immediately after DMA
        0xa9, 0x4f, 0x8d, 0x10, 0x40, // looping DMC, fastest rate
        0xa9, 0x10, 0x8d, 0x13, 0x40, 0x8d, 0x15, 0x40, // length and enable
    ];
    #[rustfmt::skip]
    let poll = [
        0xa9, 0x01, 0x8d, 0x16, 0x40, 0x4a, 0x8d, 0x16, 0x40, // strobe
        0xa2, 0x08, 0xad, 0x57, 0x41, 0x30, 0x00, // LDX #8; LDA $4157; BMI +0
        // ROL absolute ends on GET so a reload deferred by its writes
        // still halts on PUT. Each iteration takes 20 cycles before DMA.
        0xad, 0x16, 0x40, 0x4a, 0x2e, 0x00, 0x00, // LDA $4016; LSR A; ROL $0000
        0x24, 0x01, 0xca, 0xd0, 0xf4, // BIT $01; DEX; BNE
        0x4c, setup.len() as u8, 0x80,
    ];
    let prg = &mut e.cart_mut().data.prg;
    prg[..setup.len()].copy_from_slice(&setup);
    prg[setup.len()..setup.len() + poll.len()].copy_from_slice(&poll);
    prg[0x7ffc..0x7ffe].copy_from_slice(&0x8000u16.to_le_bytes());
    e.reset();
    let start = 0x8000 + setup.len() as u16;
    for _ in 0..8 {
        e.step_cpu();
    }
    let mut delayed = 0;
    for buttons in 0..=u8::MAX {
        assert_eq!(e.cpu().pc, start);
        e.set_buttons1(buttons);
        for _ in 0..7 {
            e.step_cpu();
        }
        for bit in 0..8 {
            let before = e.cpu().cycle;
            e.step_cpu();
            delayed += usize::from(e.cpu().cycle - before > 4);
            assert!(
                e.bus().apu.put_cycle,
                "expected GET for {buttons:#04x} bit {bit}"
            );
            for _ in 0..5 {
                e.step_cpu();
            }
        }
        assert_eq!(e.bus().peek(0), buttons.reverse_bits());
        e.step_cpu();
    }
    assert!(delayed > 0, "DMC must actually interrupt the polling loop");
}

#[test]
fn staged_bank_and_read_cursors_resume_without_peek_side_effects() {
    let mut e = board();
    let ctx = yukines_core::mappers::CpuBusCtx {
        open_bus: 0x5A,
        ..Default::default()
    };
    // Probing the PRG port below its first window must leave the bus undriven.
    assert_eq!(e.cart().mapper.peek_cpu(&e.cart().data, 0x4026, &ctx), 0x5A);
    write(
        &mut e,
        &[
            (0x4100, 3),
            (0x4158, 1),
            (0x5000, 11),
            (0x5020, 22),
            (0x4111, 0xC0),
            (0x41B0, 0x80),
            (0x41B1, 33),
            (0x41B1, 44),
            (0x41B0, 0x80),
        ],
    );
    for (addr, value) in [(0x4112, 11), (0x41B1, 33), (0x416C, 0xE1)] {
        assert_eq!(e.bus().peek(addr), value);
        assert_eq!(e.bus_mut().cpu_read(addr, 0), value);
    }
    let mut restored = board();
    restored.load_state(&e.save_state().unwrap()).unwrap();
    for (addr, value) in [(0x4112, 22), (0x41B1, 44), (0x416C, 0xE4)] {
        assert_eq!(restored.bus().peek(addr), value);
        assert_eq!(restored.bus_mut().cpu_read(addr, 0), value);
    }
    assert_eq!(restored.bus().peek(0x416C), 0x55);
    assert_eq!(restored.bus().peek(0xE000), 3);
    write(&mut restored, &[(0x4159, 7)]);
    assert_eq!(restored.bus().peek(0xE000), 5); // 0x107 modulo six 8 KiB banks
}

#[test]
fn split_wraps_in_both_axes_and_prefetches_the_next_line() {
    let mut e = board();
    let chr = &mut e.cart_mut().data.chr;
    chr[0x13] = 0x80;
    chr[0x1B] = 4;
    chr[0x14] = 0x55;
    chr[0x1C] = 0x11;
    chr[0x1024] = 3;
    chr[0x102C] = 0x88;
    let mut ciram = [0; 2048];
    ciram[5] = 2;
    let tile = |e: &Emulator, scanline, dot| {
        let ctx = PpuBusCtx {
            scanline,
            dot,
            bg_fetch: true,
            render_enabled: true,
            ..Default::default()
        };
        let cart = e.cart();
        cart.mapper
            .background_tile(&cart.data, &ciram, 0x3005, 0, &ctx)
            .unwrap()
    };
    write(
        &mut e,
        &[
            (0x4120, 0x10),
            (0x4121, 0xC0),
            (0x4124, 1),
            (0x4125, 2),
            (0x412A, 0x20),
            (0x412F, 0xA0),
            (0x4170, 30),
            (0x4171, 2),
            (0x4172, 230),
            (0x4173, 4),
            (0x4176, 0x81),
        ],
    );
    // The split protects the fill tile from global flips and the plane XOR.
    assert_eq!(tile(&e, 3, 8), [0x80, 4, 2]);
    assert_eq!(tile(&e, 2, 328), [0x80, 4, 2]);
    // Row 4: reverse(0x11 ^ 0x55) = 0x22. Without XOR the high plane is 0x88.
    assert_eq!(tile(&e, 3, 16), [0xAA, 0x22, 2]);
    assert_eq!(tile(&e, 4, 8), [0xAA, 0x22, 2]);
    write(&mut e, &[(0x4122, 0x40)]);
    assert_eq!(tile(&e, 3, 8), [0xAA, 0x88, 2]);
    write(&mut e, &[(0x4176, 0xC1)]);
    assert_eq!(tile(&e, 3, 8), [0xAA, 0x22, 2]);

    // Fetch tile 2 from CIRAM. The matching FPGA byte selects palette 2,
    // both per-tile flips and CHR bank 1.
    write(
        &mut e,
        &[
            (0x4120, 0),
            (0x4121, 0x20),
            (0x4122, 0),
            (0x412A, 0x0B),
            (0x4176, 0),
            (0x5805, 0xB1),
        ],
    );
    assert_eq!(tile(&e, 3, 8), [0xC0, 0x11, 2]);
}

#[test]
fn fill_tile_and_attribute_reach_the_ppu_pixel_pipeline() {
    let mut e = board();
    e.cart_mut().data.chr[16..24].fill(0x80);
    write(&mut e, &[(0x4124, 1), (0x4125, 2), (0x412A, 0x20)]);
    let bus = e.bus_mut();
    bus.ppu.set_palette(yukines_core::ppu::Palette::default());
    for (addr, value) in [(0x3F00u16, 0x0F), (0x3F09, 0x21), (0, 0)] {
        let [hi, lo] = addr.to_be_bytes();
        bus.cpu_write(0x2006, hi, 0);
        bus.cpu_write(0x2006, lo, 0);
        bus.ppu.commit_pending_v();
        if addr != 0 {
            bus.cpu_write(0x2007, value, 0);
        }
    }
    bus.cpu_write(0x2001, 0x0A, 0);
    bus.ppu.dot = 0;
    for _ in 0..48 {
        bus.tick_ppu();
    }
    assert_eq!(bus.ppu.framebuffer[32], bus.ppu.palette.lookup(0x21, 0));
    assert_eq!(bus.ppu.framebuffer[33], bus.ppu.palette.lookup(0x0F, 0));
}

#[test]
fn background_high_plane_clocks_the_mmc2_latch_even_when_fill_is_active() {
    let mut e = board();
    write(&mut e, &[(0x4123, 0x80), (0x412A, 0x20)]);
    let bus = e.bus_mut();
    bus.cpu_write(0x2006, 0x20, 0);
    bus.cpu_write(0x2006, 0, 0);
    bus.ppu.commit_pending_v();
    // The third tile fetch reads $0FE8 at dot 24. Fill only replaces the
    // pixel data, so the regular pattern read still drives the address bus.
    for tile in [0, 0, 0xFE] {
        bus.cpu_write(0x2007, tile, 0);
    }
    bus.cpu_write(0x2006, 0x20, 0);
    bus.cpu_write(0x2006, 0, 0);
    bus.ppu.commit_pending_v();
    bus.cpu_write(0x2001, 0x0A, 0);
    bus.ppu.dot = 0;
    for _ in 0..23 {
        bus.tick_ppu();
    }
    assert_eq!(bus.peek(0x4123), 0x80);
    bus.tick_ppu();
    assert_eq!(bus.peek(0x4123), 0x81);
}

fn level(e: &Emulator) -> f32 {
    e.cart().mapper.expansion_audio_level(&e.cart().data)
}

#[test]
fn vrc6_aliases_follow_board_enable_and_gain_after_restore() {
    let mut e = board();
    write(&mut e, &[(0x9000, 0x8F), (0x9001, 8), (0x9002, 0x80)]);
    e.bus_mut().tick_cart();
    let idle = level(&e);
    write(&mut e, &[(0x41A9, 1), (0x41AA, 15)]);
    let pulse = level(&e);
    assert_ne!(idle, pulse);
    let mut restored = board();
    restored.load_state(&e.save_state().unwrap()).unwrap();
    assert_eq!(level(&restored), pulse);
    write(&mut restored, &[(0x41AA, 0)]);
    assert_eq!(level(&restored), idle);
    write(&mut restored, &[(0x41AA, 15), (0x41A0, 0x80)]);
    assert_eq!(level(&restored), idle);
}

#[test]
fn speech_pack_validates_bounds_and_resumes_between_nibbles() {
    let mut e = board();
    let data = &mut e.cart_mut().data;
    let pad = 0x100_0000 - 16 - data.prg.len() - data.chr_rom_size;
    data.misc_rom.resize(pad + 0x801, 0);
    let pack = &mut data.misc_rom[pad..];
    pack[..8].copy_from_slice(b"RC12IMA1");
    pack[8..16].copy_from_slice(&[0, 8, 0x20, 1, 0, 0, 0x66, 0x12]);
    pack[16..24].copy_from_slice(&[0, 8, 0x20, 2, 0, 0, 0x66, 0x12]);
    pack[0x800] = 0x7F;
    write(&mut e, &[(0x41FE, 2)]);
    assert_eq!(e.bus().peek(0x41FE), 0xD4);
    write(&mut e, &[(0x41FE, 1)]);
    assert_eq!(e.bus().peek(0x41FE), 0xD5);
    for _ in 0..149 {
        e.bus_mut().tick_cart();
    }
    let idle = level(&e);
    e.bus_mut().tick_cart();
    assert!(level(&e) > idle);
    let state = e.save_state().unwrap();
    for _ in 0..2 {
        for _ in 150..298 {
            e.bus_mut().tick_cart();
        }
        assert_eq!(e.bus().peek(0x41FE), 0xD5);
        e.bus_mut().tick_cart();
        assert_eq!(e.bus().peek(0x41FE), 0xD4);
        assert!(level(&e) < idle);
        e.load_state(&state).unwrap();
    }
}

#[test]
fn sequencer_delays_queued_writes_and_rejects_invalid_banks() {
    let mut e = board();
    let prg = &mut e.cart_mut().data.prg;
    prg.resize(0x7C_0000, 0);
    // Lane 0 sets the VRC6 gain. Lanes 1 and 2 only wait.
    let window = &mut prg[0x40_0000..];
    window[0x13..0x16].copy_from_slice(&[0x42, 0x42, 0x40]);
    window[0x40..0x43].copy_from_slice(&[0x84, 2, 0x40]);
    assert_eq!(e.bus().peek(0x4180), 0x5E);
    write(&mut e, &[(0x4180, 0x5E)]);
    assert_eq!(e.bus().peek(0x4181), 0x80);
    for _ in 0..3 {
        e.bus_mut().tick_cart();
    }
    assert_eq!(e.bus().peek(0x41AA), 15);
    let state = e.save_state().unwrap();
    e.bus_mut().tick_cart();
    assert_eq!(e.bus().peek(0x41AA), 2);
    e.load_state(&state).unwrap();
    assert_eq!(e.bus().peek(0x41AA), 15);
    for _ in 0..16 {
        e.bus_mut().tick_cart();
    }
    assert_eq!(e.bus().peek(0x41AA), 2);
    assert_eq!(e.bus().peek(0x4181), 0);
    write(&mut e, &[(0x4181, 0), (0x4118, 240), (0x4180, 0x5E)]);
    assert_eq!(e.bus().peek(0x4181), 0x40);
    write(&mut e, &[(0x4181, 0)]);
    assert_eq!(e.bus().peek(0x4181), 0);
}
