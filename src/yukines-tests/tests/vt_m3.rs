//! VT32 SoC and Mapper 296 tests with synthetic NES 2.0 images.

use yukines_core::bus::Bus;
use yukines_core::machine::{Machine, NTSC_CPU_RATE};
use yukines_core::mappers::PpuBusCtx;
use yukines_core::ppu::Mirroring;
use yukines_core::rom::{header_db, loader, ConsoleKind};
use yukines_core::savestate::StateWriter;
use yukines_core::vt::{palette::vt32_colors, VtChrAccess};
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn rom(program: &[u8], chr_banks8k: usize) -> Vec<u8> {
    let mut image = build(Spec {
        mapper: 296,
        prg_banks16k: 2,
        chr_banks8k,
        ..Spec::default()
    });
    image[7] |= 3;
    image[13] = ConsoleKind::Vt32 as u8;
    let last_bank = 16 + 0x6000;
    image[last_bank..last_bank + program.len()].copy_from_slice(program);
    image[last_bank + 0x1FFA..last_bank + 0x2000].copy_from_slice(&[0, 0xE0, 0, 0xE0, 0, 0xE0]);
    image
}

fn load(image: &[u8]) -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(image, "vt-m3.nes").unwrap();
    emu
}

fn write(bus: &mut Bus, addr: u16, value: u8) {
    bus.cpu_write(addr, value, 0);
}

fn read(bus: &mut Bus, addr: u16) -> u8 {
    bus.cpu_read(addr, 0)
}

fn tick_apu(bus: &mut Bus, cycles: usize) {
    for _ in 0..cycles {
        bus.tick_apu();
    }
}

fn tick_ppu(bus: &mut Bus, dots: usize) {
    for _ in 0..dots {
        bus.tick_ppu();
    }
}

fn vram_address(bus: &mut Bus, addr: u16) {
    let [hi, lo] = addr.to_be_bytes();
    write(bus, 0x2006, hi);
    write(bus, 0x2006, lo);
    bus.ppu.commit_pending_v();
}

fn vram_write(bus: &mut Bus, addr: u16, bytes: &[u8]) {
    vram_address(bus, addr);
    for &byte in bytes {
        write(bus, 0x2007, byte);
    }
}

fn color_write(bus: &mut Bus, index: u8, rgb444: usize) {
    vram_write(bus, 0x3F00 + u16::from(index), &[(rgb444 & 63) as u8]);
    vram_write(bus, 0x3F80 + u16::from(index), &[(rgb444 >> 6) as u8]);
}

fn reference_color(code: usize, correction: bool) -> u32 {
    let red = code % 16;
    let green = code / 16 % 16;
    let blue = code / 256;
    let red = if correction {
        (red * 15 / 13).min(15)
    } else {
        red
    };
    u32::from_be_bytes([255, (red * 17) as u8, (green * 17) as u8, (blue * 17) as u8])
}

#[test]
fn vt32_rgb444_hardware_palette_and_register_decode() {
    let mut emu = load(&rom(&[0x4C, 0, 0xE0], 0));
    let bus = emu.bus_mut();
    write(bus, 0x2010, 0x80);
    write(bus, 0x2050, 0x5A);
    write(bus, 0x2048, 0xA5);
    write(bus, 0x20FF, 0xC3);
    let regs = bus.vt_regs.as_ref().unwrap();
    assert_eq!(regs.reg2000[0x10], 0x80);
    assert_eq!(regs.reg2000[0x50], 0x5A);
    assert_eq!(regs.reg2000[8], 0);
    assert_eq!(regs.reg2000[0x48], 0xA5);
    assert_eq!(regs.reg2000[0xFF], 0xC3);

    for correction in [false, true] {
        bus.ppu.set_vt32_remove_blueish_cast(correction);
        let colors = vt32_colors(correction);
        for (code, color) in colors.into_iter().enumerate() {
            assert_eq!(
                color,
                reference_color(code, correction),
                "RGB444 {code:03X}"
            );
            color_write(bus, 1, code);
            vram_address(bus, 0x3F01);
            bus.ppu.scanline = 0;
            bus.ppu.dot = 1;
            bus.tick_ppu();
            assert_eq!(bus.ppu.framebuffer[0], color, "COLCOMP {code:03X}");
        }
    }
    assert_eq!(vt32_colors(false)[0xAB8], 0xFF88_BBAA);
    assert_eq!(vt32_colors(true)[0xAB8], 0xFF99_BBAA);
    assert_eq!(vt32_colors(true)[0xFFF], 0xFFFF_FFFF);

    color_write(bus, 0, 0xFA2);
    color_write(bus, 0x0C, 0x2AF);
    vram_address(bus, 0x3F0C);
    bus.ppu.dot = 1;
    bus.tick_ppu();
    assert_eq!(bus.ppu.framebuffer[0], reference_color(0xFA2, true));
    vram_address(bus, 0x3F1C);
    assert_eq!(read(bus, 0x2007) & 63, 0x2F);
    write(bus, 0x2010, 0);
    color_write(bus, 1, 0x12);
    vram_address(bus, 0x3F01);
    bus.ppu.dot = 1;
    bus.tick_ppu();
    assert_eq!(bus.ppu.framebuffer[0], bus.ppu.palette.lookup(0x12, 0));
}

fn tile(bus: &mut Bus, eva: usize, number: usize, texels: [u8; 8]) {
    let base = eva * 0x800 + number * 32;
    for plane in 0..4 {
        let row = texels
            .iter()
            .fold(0, |byte, color| (byte << 1) | ((color >> plane) & 1));
        bus.cart.data.chr[base + 8 * plane..base + 8 * (plane + 1)].fill(row);
    }
}

#[test]
fn vt32_four_bpp_colcomp_uses_three_bit_eva_for_bg_sprite_and_2007() {
    let mut emu = load(&rom(&[0x4C, 0, 0xE0], 8));
    let bus = emu.bus_mut();
    bus.cart.data.chr.fill(0);
    bus.ppu.oam.fill(0xFF);
    write(bus, 0x2010, 0x9E); // COLCOMP, 4bpp and extended EVA for BG and SPR
    write(bus, 0x2018, 0x0D); // BKPAGE=1 and CPU EVA=5
    bus.cart.data.chr[5 * 0x800] = 0xA5;
    vram_address(bus, 0);
    read(bus, 0x2007);
    tick_ppu(bus, 6);
    assert_eq!(read(bus, 0x2007), 0xA5);

    tile(bus, 7, 1, [0, 1, 2, 3, 4, 5, 6, 7]);
    tile(bus, 7, 2, [8, 9, 10, 11, 12, 13, 14, 15]);
    tile(bus, 6, 1, [0, 1, 2, 3, 4, 5, 6, 7]);
    tile(bus, 5, 1, [8, 9, 10, 11, 12, 13, 14, 15]);
    vram_write(bus, 0x2000, &[1, 2]);
    vram_write(bus, 0x23C0, &[3]);
    for color in 0..16u8 {
        let index = (color & 3) | ((color & 12) << 3);
        for base in [0, 0x10] {
            color_write(bus, index | base, 0xA50 + usize::from(color));
        }
    }
    write(bus, 0x2003, 0);
    for byte in [0, 1, 6 << 2, 32, 0, 1, 5 << 2, 40] {
        write(bus, 0x2004, byte);
    }
    write(bus, 0x2005, 0);
    write(bus, 0x2005, 0);
    vram_address(bus, 0);
    write(bus, 0x2003, 0);
    write(bus, 0x2001, 0x1E);
    bus.ppu.scanline = 0;
    bus.ppu.dot = 0;
    tick_ppu(bus, 341 + 58);
    for color in 0..16 {
        let expected = reference_color(0xA50 + color, true);
        assert_eq!(
            bus.ppu.framebuffer[256 + color],
            expected,
            "BG texel {color}"
        );
        assert_eq!(
            bus.ppu.framebuffer[288 + color],
            expected,
            "SPR texel {color}"
        );
    }
}

#[test]
fn vt32_encryption_commits_on_jumps_and_restores_a_pending_write() {
    const KEY: u8 = 0xA1;
    let mut code = [0xEA; 0x54];
    code[..10].copy_from_slice(&[0xA9, 5, 0x8D, 0x1E, 0x41, 0xA2, 0x39, 0x4C, 0x10, 0xE0]);
    code[0x10..0x23].copy_from_slice(&[
        0xA9 ^ KEY,
        0x53,
        0x85 ^ KEY,
        0x55,
        0xAD ^ KEY,
        0x10,
        0xE0,
        0x85 ^ KEY,
        0x56,
        0xA9 ^ KEY,
        0,
        0x8D ^ KEY,
        0x1E,
        0x41,
        0xA0 ^ KEY,
        0x72,
        0x6C ^ KEY,
        0x40,
        0xE0,
    ]);
    code[0x30..0x38].copy_from_slice(&[0xA9, 5, 0x8D, 0x1E, 0x41, 0x6C, 0x42, 0xE0]);
    code[0x40..0x44].copy_from_slice(&[0x30, 0xE0, 0x45, 0xE0]);
    code[0x45..0x4D].copy_from_slice(&[
        0xA9 ^ KEY,
        7,
        0x8D ^ KEY,
        0x1E,
        0x41,
        0x4C ^ KEY,
        0x50,
        0xE0,
    ]);
    code[0x50..].copy_from_slice(&[0xE8, 0x4C, 0x50, 0xE0]);
    let image = rom(&code, 0);
    let mut emu = load(&image);
    emu.step_cpu();
    emu.step_cpu(); // $411E=5, next opcode is still plaintext
    assert_eq!(emu.cpu().pc, 0xE005);
    let state = emu.save_state().unwrap();
    assert_eq!(&state[..12], b"YUKISTAT\x0E\0\0\0");
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    assert_eq!(restored.save_state().unwrap(), state);
    for instance in [&mut emu, &mut restored] {
        for pc in [
            0xE007, 0xE010, 0xE012, 0xE014, 0xE017, 0xE019, 0xE01B, 0xE01E, 0xE020, 0xE030, 0xE032,
            0xE035, 0xE045, 0xE047, 0xE04A, 0xE050, 0xE051,
        ] {
            instance.step_cpu();
            assert_eq!(instance.cpu().pc, pc);
        }
        assert_eq!(instance.cpu().x, 0x3A);
        assert_eq!(instance.cpu().y, 0x72);
        assert_eq!(instance.bus().ram[0x55], 0x53);
        assert_eq!(instance.bus().ram[0x56], 0xA9 ^ KEY);
    }
    for _ in 0..2 {
        emu.step_frame();
        restored.step_frame();
        assert_eq!(emu.framebuffer(), restored.framebuffer());
        assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    }

    for reset in [Emulator::soft_reset as fn(&mut Emulator), Emulator::reset] {
        let mut instance = load(&image);
        for _ in 0..4 {
            instance.step_cpu();
        }
        write(instance.bus_mut(), 0x411E, 5); // active and pending at reset
        reset(&mut instance);
        instance.step_cpu();
        assert_eq!(instance.cpu().a, 5);
        assert_eq!(instance.cpu().pc, 0xE002);
    }
}

fn read_alu(bus: &mut Bus, base: u16) -> (u32, u16) {
    let operand = std::array::from_fn(|i| read(bus, base + i as u16));
    let remainder = std::array::from_fn(|i| read(bus, base + 4 + i as u16));
    (u32::from_le_bytes(operand), u16::from_le_bytes(remainder))
}

#[test]
fn vt32_alu_reads_aliases_and_counts_busy_cycles_with_4k_ram() {
    let image = rom(&[0x4C, 0, 0xE0], 0);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    assert_eq!(bus.ram_len(), 4096);
    write(bus, 0x0000, 0x3C);
    write(bus, 0x0800, 0x5A);
    write(bus, 0x0FFF, 0xA5);
    assert_eq!(read(bus, 0x1000), 0x3C);
    assert_eq!(read(bus, 0x1800), 0x5A);
    assert_eq!(read(bus, 0x1FFF), 0xA5);
    bus.set_machine(Machine::Pal);
    assert_eq!(read(bus, 0x4119), 0);
    bus.set_machine(Machine::Ntsc);

    for (offset, byte) in [0xCD, 0xAB, 0xEF, 0x89, 0x47, 0x36].into_iter().enumerate() {
        write(bus, 0x4130 + offset as u16, byte);
    }
    let product = 0xABCD * 0x3647;
    assert_eq!(read_alu(bus, 0x4130), (product, 0x3647));
    assert_eq!(read_alu(bus, 0x4138), (product, 0x3647));
    assert_eq!(read(bus, 0x4136), 16);
    tick_apu(bus, 16);
    assert_eq!(read(bus, 0x4136), 0);

    write(bus, 0x4136, 0x71);
    write(bus, 0x4137, 1);
    let expected = (product / 0x171, (product % 0x171) as u16);
    assert_eq!(read_alu(bus, 0x4130), expected);
    assert_eq!(read_alu(bus, 0x4138), expected);
    assert_eq!(read(bus, 0x4136), 32);
    tick_apu(bus, 13);
    let state = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    for instance in [&mut emu, &mut restored] {
        let bus = instance.bus_mut();
        write(bus, 0x4136, 0);
        write(bus, 0x4137, 0);
        assert_eq!(read_alu(bus, 0x4138), expected);
        for busy in (0..=19).rev() {
            assert_eq!(read(bus, 0x4136), busy);
            bus.tick_apu();
        }
        assert_eq!(read(bus, 0x4136), 0);
    }
}

fn audio(emu: &mut Emulator) -> Vec<i16> {
    let apu = &mut emu.bus_mut().apu;
    let mut samples = vec![0; apu.available()];
    assert_eq!(apu.read_samples(&mut samples), samples.len());
    samples
}

fn apu_state(bus: &Bus) -> Vec<u8> {
    let mut state = StateWriter::with_capacity(256);
    bus.apu.save_state(&mut state);
    state.into_bytes()
}

#[test]
fn vt32_linear_pcm_mixes_both_channels_and_suppresses_dpcm_register_writes() {
    let mut emu = load(&rom(&[0x4C, 0, 0xE0], 0));
    let bus = emu.bus_mut();
    bus.apu.set_sample_rate(NTSC_CPU_RATE.ceil() as i32);
    bus.apu.set_vt32_pcm_low_pass(false);
    bus.cart.data.prg[..4].copy_from_slice(&[0x90, 0x70, 0xA0, 0xFF]);
    write(bus, 0x4032, 1);
    bus.tick_apu(); // initialize the host high-pass filter with silence
    write(bus, 0x4033, 0x98);
    assert_eq!(read(bus, 0x4014), 3);
    let before = apu_state(bus);
    write(bus, 0x4010, 0x8F);
    assert_eq!(apu_state(bus), before);
    tick_apu(bus, 4);
    assert_eq!(read(bus, 0x4014), 0);
    write(bus, 0x4010, 0x8F);
    assert_ne!(apu_state(bus), before);
    let samples = audio(&mut emu);
    assert_eq!(samples.len(), 5);
    assert_eq!(samples[0], 0);
    for (value, expected) in samples[1..].iter().zip([3072, -3073, 6144, -2]) {
        assert!(i32::abs(i32::from(*value) - expected) <= 3, "{samples:?}");
    }
}

#[test]
fn vt32_adpcm_decodes_high_nibble_first_and_wraps_prg_and_terminator() {
    let mut emu = load(&rom(&[0x4C, 0, 0xE0], 0));
    let bus = emu.bus_mut();
    bus.apu.set_sample_rate(NTSC_CPU_RATE.ceil() as i32);
    bus.apu.set_vt32_pcm_low_pass(false);
    bus.cart.data.prg[..4].copy_from_slice(&[0x71, 0x80, 0x00, 0xFF]);
    bus.tick_apu();
    write(bus, 0x4032, 1);
    write(bus, 0x4033, 0x50);
    tick_apu(bus, 5);
    assert_eq!(read(bus, 0x4014), 0);
    // $71,$80 decode to 11,15,14,15. The end marker contributes zero.
    let samples = audio(&mut emu);
    for (&value, expected) in samples.iter().zip([0, 66, 90, 84, 90, 0]) {
        assert!((value - expected).abs() <= 1, "{samples:?}");
    }
    assert_eq!(samples.len(), 6);

    let bus = emu.bus_mut();
    bus.cart.data.prg.resize(0x8040, 0);
    let prg_len = bus.cart.data.prg.len();
    // Set all three address fields and load a PCM sample past the chip boundary.
    write(bus, 0x4012, 0x01);
    write(bus, 0x4035, 0x82); // bit 7 is ignored
    write(bus, 0x4036, 0x01);
    let start = 0x20_8040 % prg_len;
    bus.cart.data.prg[start..start + 2].copy_from_slice(&[0x80, 0xFF]);
    write(bus, 0x4033, 0x90);
    bus.tick_apu();
    assert_eq!(read(bus, 0x4014), 1);
    bus.tick_apu();
    assert_eq!(read(bus, 0x4014), 0);

    write(bus, 0x4012, 0);
    write(bus, 0x4036, 0);
    bus.cart.data.prg[0x8000..].fill(0x11);
    bus.cart.data.prg[prg_len - 1] = 0;
    bus.cart.data.prg[0] = 0xFF;
    write(bus, 0x4033, 0x48);
    tick_apu(bus, 126);
    assert_eq!(read(bus, 0x4014), 2);
    bus.tick_apu();
    assert_eq!(read(bus, 0x4014), 0); // $00,$FF straddle the chip boundary

    bus.cart.data.prg[prg_len - 1] = 0x11;
    bus.cart.data.prg[0] = 0x00;
    bus.cart.data.prg[1] = 0xFF;
    write(bus, 0x4033, 0x48);
    tick_apu(bus, 128);
    assert_eq!(read(bus, 0x4014), 2);
    bus.tick_apu();
    assert_eq!(read(bus, 0x4014), 0); // the playback cursor itself wraps
}

#[test]
fn vt32_channel_stops_and_filtered_mixed_playback_restore_sample_for_sample() {
    let mut image = rom(&[0x4C, 0, 0xE0], 0);
    image[16..16 + 0x800].fill(0xB7);
    image[16 + 0x800..16 + 0xA00].fill(0x98);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    bus.apu.stereo = true;
    write(bus, 0x4032, 109);
    write(bus, 0x4033, 0x58);
    write(bus, 0x4033, 0x40);
    assert_eq!(read(bus, 0x4014), 3);
    write(bus, 0x4037, 0);
    assert_eq!(read(bus, 0x4014), 2);
    write(bus, 0x4038, 0);
    assert_eq!(read(bus, 0x4014), 0);
    write(bus, 0x4033, 0x98);
    write(bus, 0x4033, 0x88);
    assert_eq!(read(bus, 0x4014), 2);
    write(bus, 0x4033, 0);
    assert_eq!(read(bus, 0x4014), 0);

    write(bus, 0x4033, 0x50); // start ADPCM in the first engine
    write(bus, 0x4012, 0x20); // start linear PCM at $800 on the other engine
    write(bus, 0x4033, 0x98);
    assert_eq!(read(bus, 0x4014), 3);
    tick_apu(bus, 1123); // between nibbles, with filter history and a queued sample
    let state = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.bus_mut().apu.stereo = true;
    restored.load_state(&state).unwrap();
    assert_eq!(restored.save_state().unwrap(), state);
    let queued = audio(&mut emu);
    assert!(queued.iter().any(|&v| v != 0));
    assert_eq!(queued, audio(&mut restored));
    for _ in 0..3 {
        emu.step_frame();
        restored.step_frame();
        let continuous = audio(&mut emu);
        assert!(!continuous.is_empty());
        assert_eq!(continuous, audio(&mut restored));
        assert_eq!(emu.framebuffer(), restored.framebuffer());
        assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    }
    for instance in [&mut emu, &mut restored] {
        let bus = instance.bus_mut();
        write(bus, 0x4039, 0x10);
        assert_eq!(read(bus, 0x4014), 2);
        write(bus, 0x4039, 0x08);
        assert_eq!(read(bus, 0x4014), 0);
    }
}

fn mmc1_bit(bus: &mut Bus, addr: u16, bit: u8) {
    bus.tick_cart();
    bus.tick_cart();
    write(bus, addr, bit & 1);
}

fn mmc1_write(bus: &mut Bus, addr: u16, value: u8) {
    for bit in 0..5 {
        mmc1_bit(bus, addr, value >> bit);
    }
}

fn chr_read(bus: &mut Bus, addr: u16, access: VtChrAccess, high: bool) -> u8 {
    let ctx = PpuBusCtx {
        vt_access: access,
        vt_plane_hi: high,
        ..PpuBusCtx::default()
    };
    bus.cart
        .mapper
        .ppu_read_vt(&bus.cart.data, addr, &ctx, bus.vt_regs.as_deref().unwrap())
}

#[test]
fn mapper296_switches_all_modes_restores_mmc1_shift_and_maps_chr_ram() {
    let mut image = rom(&[0x4C, 0, 0xE0], 16);
    image[16 + 0x6000] = 3;
    let mut emu = load(&image);
    assert_eq!(read(emu.bus_mut(), 0x412D), 3);
    assert!(emu.set_dip_switch(0xA6));
    let bus = emu.bus_mut();
    assert_eq!(read(bus, 0x412D), 0xA6);
    write(bus, 0x8000, 6);
    write(bus, 0x8001, 2);
    assert_eq!(read(bus, 0x8000), 2);
    write(bus, 0x411D, 1);
    assert_eq!(bus.cart.data.mirroring, Mirroring::SingleLow);

    mmc1_write(bus, 0x8000, 0x1E);
    mmc1_write(bus, 0xA000, 3);
    mmc1_write(bus, 0xC000, 5);
    assert_eq!(bus.cart.data.mirroring, Mirroring::Vertical);
    let regs = bus.vt_regs.as_ref().unwrap();
    assert_eq!(&regs.reg2000[0x12..=0x17], &[20, 21, 22, 23, 12, 14]);
    mmc1_bit(bus, 0xE000, 1);
    write(bus, 0xE000, 1); // filtered consecutive write
    mmc1_bit(bus, 0xE000, 0);
    let state = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    assert_eq!(restored.save_state().unwrap(), state);
    for instance in [&mut emu, &mut restored] {
        let bus = instance.bus_mut();
        for _ in 0..3 {
            mmc1_bit(bus, 0xE000, 0);
        }
        assert_eq!(read(bus, 0x8000), 2);
        write(bus, 0x411D, 2);
        write(bus, 0x9000, 0);
        assert_eq!([read(bus, 0x8000), read(bus, 0xC000)], [0, 2]);
        write(bus, 0x9000, 1);
        assert_eq!(read(bus, 0x8000), 2);
        write(bus, 0x411D, 3);
        write(bus, 0xB000, 2);
        assert_eq!(
            &bus.vt_regs.as_ref().unwrap().reg2000[0x12..=0x17],
            &[20, 21, 22, 23, 16, 18]
        );
        assert_eq!(chr_read(bus, 0, VtChrAccess::Bg, false), 16);

        write(bus, 0x411D, 7);
        vram_write(bus, 0, &[0xDB]);
        tick_ppu(bus, 6);
        for access in [VtChrAccess::Cpu2007, VtChrAccess::Bg, VtChrAccess::Sprite] {
            assert_eq!(chr_read(bus, 0, access, false), 0xDB);
        }
        write(bus, 0x411D, 3);
        assert_eq!(chr_read(bus, 0, VtChrAccess::Sprite, false), 16);
        assert_eq!(read(bus, 0x412D), 0xA6);
        write(bus, 0x411D, 0);
        assert_eq!(read(bus, 0x8000), 2);
        write(bus, 0x8001, 0);
        assert_eq!(read(bus, 0x8000), 0);
    }
    assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    let state = emu.save_state().unwrap();
    let mut chr_restored = load(&image);
    chr_restored.load_state(&state).unwrap();
    write(chr_restored.bus_mut(), 0x411D, 7);
    assert_eq!(
        chr_read(chr_restored.bus_mut(), 0, VtChrAccess::Cpu2007, false),
        0xDB
    );
    write(chr_restored.bus_mut(), 0x411D, 3);
    assert_eq!(
        chr_read(chr_restored.bus_mut(), 0, VtChrAccess::Cpu2007, false),
        16
    );
}

#[test]
fn mapper296_outer_banks_and_large_rom_chr_bitswap() {
    let header = header_db::lookup_header(0xE300_CDAE).expect("NX-85");
    let mut image = vec![0; 16 + (256 << 20)];
    image[..16].copy_from_slice(&header);
    let path = "nx-85.nes";
    assert!(loader::parse_ines(&image[..image.len() - 1], path).is_err());
    for (index, value) in [(6, 0x90), (8, 0x11), (13, 8), (4, 29 << 2), (5, 1)] {
        image[index] = value;
        assert!(loader::parse_ines(&image, path).is_err(), "header byte {index}");
        image[index] = header[index];
    }

    // The paired inputs of $412C select the same byte offset on each bus.
    for (offset, marker) in [(1 << 25, 2), (1 << 26, 3), (3 << 25, 5), (1 << 27, 4)] {
        image[16 + offset] = marker;
    }
    image[16] = 0xD2;
    image[16 + 0x10] = 0xD2;
    let cart = loader::load_from_bytes_with_battery(&image, path, false).unwrap();
    drop(image);
    assert_eq!(cart.data.console_kind, ConsoleKind::Vt32);
    assert_eq!(cart.data.prg.len(), 256 << 20);
    let mut bus = Bus::new(cart, None, Machine::Ntsc);
    for (reg, mask, marker) in [
        (0x412C, 1, 2),
        (0x412C, 4, 3),
        (0x412E, 1, 4),
        (0x412C, 5, 5),
    ] {
        write(&mut bus, 0x412C, 0);
        write(&mut bus, 0x412E, 0);
        write(&mut bus, reg, mask);
        assert_eq!(read(&mut bus, 0x8000), marker);
    }
    for (reg, mask, marker) in [(0x412C, 2, 2), (0x412C, 8, 3), (0x412E, 1, 4)] {
        write(&mut bus, 0x412C, 0);
        write(&mut bus, 0x412E, 0);
        write(&mut bus, reg, mask);
        assert_eq!(chr_read(&mut bus, 0, VtChrAccess::Bg, false), marker);
    }
    write(&mut bus, 0x412E, 0);
    write(&mut bus, 0x411E, 0xC0);
    for access in [VtChrAccess::Cpu2007, VtChrAccess::Bg, VtChrAccess::Sprite] {
        assert_eq!(chr_read(&mut bus, 0, access, false), 0x2D);
    }
    write(&mut bus, 0x2010, 0x06);
    for access in [VtChrAccess::Bg, VtChrAccess::Sprite] {
        assert_eq!(chr_read(&mut bus, 0, access, true), 0xD2);
    }
    assert_eq!(read(&mut bus, 0x8000), 0xD2);
    write(&mut bus, 0x411E, 0);
    assert_eq!(chr_read(&mut bus, 0, VtChrAccess::Bg, false), 0xD2);
}

#[test]
fn mapper296_only_clocks_onebus_irq_in_mmc3_mode() {
    let mut emu = load(&rom(&[0x4C, 0, 0xE0], 0));
    let bus = emu.bus_mut();
    write(bus, 0x410B, 0x80);
    write(bus, 0x4101, 1);
    write(bus, 0x4104, 0);
    let ctx = PpuBusCtx {
        dot: 256,
        render_enabled: true,
        ..PpuBusCtx::default()
    };
    for mode in [1, 2, 3, 0] {
        write(bus, 0x411D, mode);
        for _ in 0..2 {
            bus.cart.mapper.ppu_clock_vt(
                &mut bus.cart.data,
                0,
                &ctx,
                bus.vt_regs.as_deref().unwrap(),
            );
        }
        assert_eq!(bus.cart.mapper.irq_line(), mode == 0);
    }
}

#[test]
fn vt32_uses_onebus_programmable_2007_dma() {
    let image = rom(&[0xA9, 2, 0x8D, 0x14, 0x40, 0xEA, 0x4C, 5, 0xE0], 0);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    bus.ram[0x0210..0x0214].copy_from_slice(&[0x12, 0x34, 0x16, 0x38]);
    write(bus, 0x4034, 0x15); // 4 bytes, middle offset $10, target $2007
    vram_address(bus, 0x3F21);
    for _ in 0..25 {
        emu.step_cpu();
    }
    let bus = emu.bus_mut();
    for (addr, expected) in [
        (0x3F21, 0x12),
        (0x3F22, 0x34),
        (0x3F23, 0x16),
        (0x3F24, 0x38),
    ] {
        tick_ppu(bus, 6);
        vram_address(bus, addr);
        assert_eq!(read(bus, 0x2007) & 63, expected);
    }
}
