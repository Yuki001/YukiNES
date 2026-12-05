//! Synthetic VT03/VT09 video and Mapper 407/419 board tests.

use yukines_core::audio::AudioChannel;
use yukines_core::bus::Bus;
use yukines_core::mappers::PpuBusCtx;
use yukines_core::rom::ConsoleKind::{self, Vt03, Vt09};
use yukines_core::vt::{
    palette::{vt03_colors, Vt03PaletteStyle},
    VtChrAccess,
};
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn rom(kind: ConsoleKind, mapper: u16, chr_banks8k: usize) -> Vec<u8> {
    let mut image = build(Spec {
        mapper,
        prg_banks16k: 32,
        chr_banks8k,
        prg_ram_byte10: 7,
        ..Spec::default()
    });
    image[7] |= 3;
    image[13] = kind as u8;
    let last_bank = 16 + 0x7E000;
    image[last_bank + 3..last_bank + 6].copy_from_slice(&[0x4C, 0x03, 0xE0]);
    image[last_bank + 0x1FFA..last_bank + 0x2000].copy_from_slice(&[3, 0xE0, 3, 0xE0, 3, 0xE0]);
    image
}

fn load(image: &[u8]) -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(image, "vt-m2.nes").unwrap();
    emu
}

fn write(bus: &mut Bus, addr: u16, data: u8) {
    bus.cpu_write(addr, data, 0);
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

fn write_vram(bus: &mut Bus, addr: u16, data: &[u8]) {
    vram_address(bus, addr);
    for &byte in data {
        write(bus, 0x2007, byte);
    }
}

fn read_vram(bus: &mut Bus, addr: u16) -> u8 {
    tick_ppu(bus, 6);
    vram_address(bus, addr);
    let value = bus.cpu_read(0x2007, 0);
    if addr >= 0x3F00 {
        return value & 0x3F;
    }
    tick_ppu(bus, 6);
    bus.cpu_read(0x2007, 0)
}

fn palette_index(color: u8) -> u8 {
    (color & 3) | ((color & 12) << 3)
}

fn load_palette(bus: &mut Bus, sprite: bool) {
    let base = if sprite { 0x3F10 } else { 0x3F00 };
    for color in 0..16 {
        write_vram(bus, base + u16::from(palette_index(color)), &[0x10 + color]);
    }
}

fn tile_row(bus: &mut Bus, eva: usize, tile: usize, colors: [u8; 8]) {
    let base = eva * 0x800 + tile * 32;
    for (plane, offset) in [0, 8, 16, 24].into_iter().enumerate() {
        let pattern = colors
            .iter()
            .fold(0, |byte, color| (byte << 1) | ((color >> plane) & 1));
        bus.cart.data.chr[base + offset..base + offset + 8].fill(pattern);
    }
}

fn sprite(bus: &mut Bus, number: u8, tile: u8, attr: u8, x: u8) {
    write(bus, 0x2003, number * 4);
    for byte in [0, tile, attr, x] {
        write(bus, 0x2004, byte);
    }
}

#[test]
fn vt03_colcomp_and_palette_ram() {
    let mut emu = load(&rom(Vt03, 256, 0));
    let bus = emu.bus_mut();

    // GFX.cpp original NTSC values: phase 0 forced white at $0D0,
    // a normal Y/C color ($584), and a luma/chroma wrap-around ($F02).
    let ntsc = vt03_colors(Vt03PaletteStyle::Ntsc, 0);
    for (code, expected) in [
        (0x0D0, 0xFFFF_FFFF),
        (0x584, 0xFFA6_2CA8),
        (0xF02, 0xFF5E_6441),
    ] {
        assert_eq!(expected, ntsc[code], "palette code {code:#05X}");
        write_vram(bus, 0x3F01, &[(code & 63) as u8]);
        write_vram(bus, 0x3F81, &[(code >> 6) as u8]);
        for mode in [0x80, 0] {
            write(bus, 0x2010, mode);
            vram_address(bus, 0x3F01);
            bus.ppu.dot = 1;
            bus.tick_ppu();
            let color = if mode == 0x80 {
                expected
            } else {
                bus.ppu.palette.lookup((code & 63) as u8, 0)
            };
            assert_eq!(color, bus.ppu.framebuffer[0]);
        }
    }
    assert_eq!(0xFFA5_3CC2, vt03_colors(Vt03PaletteStyle::Hardware, 0)[0x584]);
    assert_eq!(0xFF9B_2CC3, vt03_colors(Vt03PaletteStyle::EmuVt, 0)[0x584]);
    for (address, mirror) in [(0x3F00, 0x3F10), (0x3F04, 0x3F14), (0x3F88, 0x3F98)] {
        write_vram(bus, address, &[0x31]);
        assert_eq!(0x31, read_vram(bus, mirror));
        write_vram(bus, mirror, &[0x16]);
        assert_eq!(0x16, read_vram(bus, address));
    }
    write_vram(bus, 0x3F21, &[0x2C]);
    assert_eq!(0x2C, read_vram(bus, 0x3F21));
    assert_ne!(0x2C, read_vram(bus, 0x3F01));
}

#[test]
fn vt03_four_bpp_bg_and_sprite_with_independent_eva() {
    let mut emu = load(&rom(Vt03, 256, 8));
    let bus = emu.bus_mut();
    bus.cart.data.chr.fill(0);
    bus.ppu.oam.fill(0xFF);
    write(bus, 0x2010, 0x1E); // BK16EN, SP16EN, SPEXTEN, BKEXTEN
    write(bus, 0x2018, 0x0D); // BKPAGE=1, VRWB=5
    bus.cart.data.chr[5 * 0x800 + 1] = 0xA5;
    bus.cart.data.chr[7 * 0x800 + 1] = 0xB7;
    assert_eq!(0xA5, read_vram(bus, 1));
    write(bus, 0x2018, 0x0F);
    assert_eq!(0xB7, read_vram(bus, 1));
    write(bus, 0x2018, 0x0D);

    // Attribute 3 plus BKPAGE selects EVA 7 only for the background.
    tile_row(bus, 7, 1, [0, 1, 2, 3, 4, 5, 6, 7]);
    tile_row(bus, 7, 2, [8, 9, 10, 11, 12, 13, 14, 15]);
    // Different sprite EVAs pick different tiles within the same CHR bank.
    tile_row(bus, 6, 1, [0, 1, 2, 3, 4, 5, 6, 7]);
    tile_row(bus, 5, 1, [8, 9, 10, 11, 12, 13, 14, 15]);
    write_vram(bus, 0x2000, &[1, 2]);
    write_vram(bus, 0x23C0, &[3]);
    load_palette(bus, false);
    load_palette(bus, true);
    sprite(bus, 0, 1, 6 << 2, 32);
    sprite(bus, 1, 1, 5 << 2, 40);

    write(bus, 0x2005, 0);
    write(bus, 0x2005, 0);
    vram_address(bus, 0);
    write(bus, 0x2003, 0);
    write(bus, 0x2001, 0x1E);
    bus.ppu.scanline = 0;
    bus.ppu.dot = 0;
    tick_ppu(bus, 341 + 58);
    for i in 0..16 {
        let expected = bus.ppu.palette.lookup(0x10 + i, 0);
        assert_eq!(
            expected,
            bus.ppu.framebuffer[256 + usize::from(i)],
            "BG texel {i}"
        );
        assert_eq!(
            expected,
            bus.ppu.framebuffer[288 + usize::from(i)],
            "sprite texel {i}"
        );
    }
}

#[test]
fn vt03_wide_sprites_render_and_hit_on_the_second_half() {
    for (mode, attr, flipped, unlimited) in [
        (0x05, 0x00, false, false),
        (0x24, 0x10, false, false),
        (0x24, 0x50, true, false),
        (0x24, 0x50, true, true),
    ] {
        let mut emu = load(&rom(Vt03, 256, 8));
        let bus = emu.bus_mut();
        bus.ppu.unlimited_sprites = unlimited;
        bus.cart.data.chr.fill(0);
        bus.ppu.oam.fill(0xFF);
        write(bus, 0x2010, mode);
        // Background is 2bpp. Low/high 4bpp sprite planes make two 2bpp halves.
        bus.cart.data.chr[0x10..0x18].fill(0xFF);
        let raw = 2 * 32 + if flipped { 0 } else { 16 };
        bus.cart.data.chr[raw..raw + 8].fill(0xFF);
        write_vram(bus, 0x2000, &[1; 32]);
        write_vram(bus, 0x3F00, &[0x0F, 0x21]);
        write_vram(bus, 0x3F11, &[0x2A]);
        sprite(bus, 0, 2, attr, 32);
        vram_address(bus, 0);
        write(bus, 0x2003, 0);
        write(bus, 0x2001, 0x1E);
        bus.ppu.scanline = 0;
        bus.ppu.dot = 0;
        tick_ppu(bus, 341 + 41);
        assert_eq!(0, bus.cpu_read(0x2002, 0) & 0x40, "mode {mode:#04X}");
        tick_ppu(bus, 10);
        assert_eq!(0x40, bus.cpu_read(0x2002, 0) & 0x40, "mode {mode:#04X}");
        for (x, color) in [(32, 0x21), (39, 0x21), (40, 0x2A), (47, 0x2A), (48, 0x21)] {
            assert_eq!(
                bus.ppu.palette.lookup(color, 0),
                bus.ppu.framebuffer[256 + x],
                "mode {mode:#04X}, x={x}"
            );
        }
    }
}

#[test]
fn vt03_ntsc_palette_dma_shifts_and_wraps() {
    let image = rom(Vt03, 256, 0);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    vram_address(bus, 0x3FFF);
    write(bus, 0x0400, 0x21);
    write(bus, 0x0401, 0x32);
    write(bus, 0x4034, 3); // 2 bytes to $2007
    write(bus, 0x4014, 4);
    for _ in 0..16 {
        emu.step_cpu();
    }
    let bus = emu.bus_mut();
    assert_eq!(0x21, read_vram(bus, 0x3FFE));
    assert_eq!(0x32, read_vram(bus, 0x3FFF));
    assert_eq!(0, read_vram(bus, 0x3F00));
}

#[test]
fn vt09_has_four_kib_ram_and_selects_byte_interleaved_chr() {
    for kind in [Vt03, Vt09] {
        let mut emu = load(&rom(kind, 256, 8));
        let bus = emu.bus_mut();
        write(bus, 0x0102, 0x23);
        write(bus, 0x0902, 0x54);
        assert_eq!(0x54, bus.cpu_read(0x0902, 0));
        assert_eq!(
            if kind == Vt09 { 0x23 } else { 0x54 },
            bus.cpu_read(0x0102, 0)
        );
        assert_eq!(0x54, bus.dma_fetch(0x1902, 0));
        assert_eq!(if kind == Vt09 { 4096 } else { 2048 }, bus.ram_len());

        bus.cart.data.chr[1] = 0x19; // low plane in tile-interleaved mode
        bus.cart.data.chr[2] = 0x72; // low byte lane in 16-bit mode
        write(bus, 0x2010, 2);
        assert_eq!(0x19, read_vram(bus, 1));
        write(bus, 0x412B, 0x61);
        assert_eq!(if kind == Vt09 { 0x72 } else { 0x19 }, read_vram(bus, 1));
        // Explicit V16BEN applies on both consoles.
        write(bus, 0x2010, 0x42);
        assert_eq!(0x72, read_vram(bus, 1));
    }
}

#[test]
fn mapper407_shared_prg_chr_and_v14_continuation() {
    let image = rom(Vt03, 407, 0);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    assert_eq!(63, bus.cpu_read(0xE000, 0));
    write(bus, 0x410B, 0x4F); // full bank address, writable PRG, PQ2 selectable
    for (bank, value) in [(0x03, 3), (0x43, 0), (0x83, 0), (0xC3, 3)] {
        write(bus, 0x4107, bank);
        assert_eq!(value, bus.cpu_read(0x8000, 0));
    }
    for bank in 0x80..=0x87 {
        write(bus, 0x4107, bank);
        write(bus, 0x8000, bank);
        write(bus, 0x8010, bank ^ 0xFF);
        assert_eq!(bank, bus.cpu_read(0x8000, 0));
        assert_eq!(bank ^ 0xFF, bus.cpu_read(0x8010, 0));
    }
    write(bus, 0x4107, 0x80);
    write(bus, 0x2010, 2);
    write(bus, 0x2018, 0x20); // CHR split page $200 => raw $100000
    assert_eq!(0x80, read_vram(bus, 0));
    let high = PpuBusCtx {
        vt_access: VtChrAccess::Bg,
        vt_plane_hi: true,
        ..PpuBusCtx::default()
    };
    assert_eq!(
        0x7F,
        bus.cart
            .mapper
            .ppu_read_vt(&bus.cart.data, 0, &high, bus.vt_regs.as_ref().unwrap())
    );
    write(bus, 0x0000, 0x5D);
    assert_eq!(0x5D, bus.cpu_read(0x6000, 0));
    write(bus, 0x7FFF, 0x3C);
    assert_eq!(0x3C, bus.dma_fetch(0x6000, 0));
    let state = emu.save_state().unwrap();
    assert_eq!(14i32.to_le_bytes(), state[8..12]);
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    for run in [&mut emu, &mut restored] {
        let bus = run.bus_mut();
        assert_eq!(0x80, bus.cpu_read(0x8000, 0));
        assert_eq!(0x80, read_vram(bus, 0));
        assert_eq!(
            0x7F,
            bus.cart
                .mapper
                .ppu_read_vt(&bus.cart.data, 0, &high, bus.vt_regs.as_ref().unwrap())
        );
        run.step_frame();
    }
    assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());

    restored.soft_reset();
    write(restored.bus_mut(), 0x410B, 0x4F);
    write(restored.bus_mut(), 0x4107, 0x80);
    assert_eq!(0x80, restored.bus_mut().cpu_read(0x8000, 0));
    restored.reset();
    write(restored.bus_mut(), 0x410B, 0x4F);
    write(restored.bus_mut(), 0x4107, 0x80);
    assert_eq!(0, restored.bus_mut().cpu_read(0x8000, 0));

    let mut encrypted = image;
    encrypted[8] |= 0xC0;
    let mut emu = load(&encrypted);
    let bus = emu.bus_mut();
    assert_eq!(0x84, bus.decrypt_opcode(0x42));
    write(bus, 0x411C, 0);
    assert_eq!(0x42, bus.decrypt_opcode(0x42));
    write(bus, 0x411C, 0x40);
    assert_eq!(0x84, bus.decrypt_opcode(0x42));
}

#[test]
fn vt03_v14_resumes_in_the_middle_of_a_rendered_scanline() {
    let mut image = rom(Vt03, 256, 8);
    let chr = &mut image[16 + 0x80_000..];
    chr.fill(0);
    chr[0x30..0x38].fill(0xA5); // Background tile 1, high plane.
    chr[0x50..0x58].fill(0x3C); // Sprite tile 2, second half of a wide sprite.
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    bus.ppu.oam.fill(0xFF);
    write(bus, 0x2010, 0x87);
    write_vram(bus, 0x2000, &[1; 32]);
    write_vram(bus, 0x3F00, &[0]);
    write_vram(bus, 0x3F20, &[0x04]);
    write_vram(bus, 0x3FA0, &[0x16]);
    write_vram(bus, 0x3F11, &[0x10]);
    write_vram(bus, 0x3F91, &[3]);
    sprite(bus, 0, 2, 0, 32);
    write(bus, 0x2003, 0);
    vram_address(bus, 0);
    write(bus, 0x2001, 0x1E);
    bus.ppu.scanline = 0;
    bus.ppu.dot = 0;
    tick_ppu(bus, 341 + 45);
    let state = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    assert_eq!(state, restored.save_state().unwrap());
    for run in [&mut emu, &mut restored] {
        tick_ppu(run.bus_mut(), 220);
    }
    assert_eq!(emu.framebuffer(), restored.framebuffer());
    assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
}

fn send_adpcm_byte(bus: &mut Bus, value: u8) {
    write(bus, 0x410F, value >> 4);
    write(bus, 0x4016, 4);
    write(bus, 0x410F, value & 15);
    write(bus, 0x4016, 0);
}

fn audio(emu: &mut Emulator) -> Vec<i16> {
    let apu = &mut emu.bus_mut().apu;
    let mut samples = vec![0; apu.available()];
    assert_eq!(samples.len(), apu.read_samples(&mut samples));
    samples
}

#[test]
fn mapper419_adpcm_filter_mix_and_mid_packet_restore() {
    let image = rom(Vt03, 419, 0);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    assert_eq!(
        AudioChannel::TaikeeAdpcm,
        bus.cart.mapper.expansion_audio_channel()
    );
    assert_eq!(0x18, bus.cpu_read(0x4017, 0) & 0x18);
    write(bus, 0x410F, 5);
    write(bus, 0x4016, 4);
    assert_eq!(0x10, bus.cpu_read(0x4017, 0) & 0x18);
    write(bus, 0x4016, 0); // first byte of MCU reset
    send_adpcm_byte(bus, 0xAA);
    send_adpcm_byte(bus, 0x03);
    send_adpcm_byte(bus, 0);
    send_adpcm_byte(bus, 2); // period 512
    send_adpcm_byte(bus, 0x06);

    // 21 ascending ADPCM codes, then negative codes in following frames.
    let ascending = (0..21)
        .fold(0u64, |frame, i| frame | (3 << (i * 3)))
        .to_le_bytes();
    let descending = (0..21)
        .fold(0u64, |frame, i| frame | (7 << (i * 3)))
        .to_le_bytes();
    for byte in ascending.into_iter().chain(descending[..3].iter().copied()) {
        send_adpcm_byte(bus, byte);
    }
    let gains = [1.0; AudioChannel::COUNT];
    // The first decoded sample is +4 after 224 CPU clocks. The 20th-order
    // low-pass filter removes the instantaneous step, then reaches an audible level.
    for _ in 0..224 {
        bus.tick_cart();
    }
    assert_eq!(0.0, bus.cart.mix_expansion_audio(&gains));
    for _ in 0..800 {
        bus.tick_cart();
    }
    // Independent Butterworth.cpp recurrence at CPU clock 1024.
    assert_eq!(123.0 / 32768.0, bus.cart.mix_expansion_audio(&gains));
    let state = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    assert_eq!(state, restored.save_state().unwrap());

    for run in [&mut emu, &mut restored] {
        for byte in descending[3..].iter().copied().chain(descending.repeat(10)) {
            send_adpcm_byte(run.bus_mut(), byte);
        }
        assert_eq!(0x08, run.bus_mut().cpu_read(0x4017, 0) & 0x18);
        run.step_frame();
    }
    let output = audio(&mut emu);
    assert!(output.iter().any(|sample| *sample != 0));
    assert_eq!(output, audio(&mut restored));
    assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());

    restored.reset();
    let bus = restored.bus_mut();
    assert_eq!(0x18, bus.cpu_read(0x4017, 0) & 0x18);
    assert_eq!(0.0, bus.cart.mix_expansion_audio(&gains));
    send_adpcm_byte(bus, 0x04);
    for byte in ascending.repeat(12) {
        send_adpcm_byte(bus, byte);
    }
    for _ in 0..1024 {
        bus.tick_cart();
    }
    assert_eq!(0.0, bus.cart.mix_expansion_audio(&gains));
}

#[test]
#[ignore = "requires freem's colortest-vt03_onebus.nes (VT03_COLORTEST_ROM)"]
fn vt03_colortest_release_pixels() {
    let path = std::env::var_os("VT03_COLORTEST_ROM").expect("set VT03_COLORTEST_ROM");
    let mut emu = load(&std::fs::read(path).unwrap());
    for _ in 0..30 {
        emu.step_frame();
    }
    // Centers of the first swatches of four background and four sprite sets.
    // ROM labels/defaultpal_vt03.asm give the color codes; the RGB values
    // come from the hardware GFX.cpp NTSC palette generator.
    let frame = emu.framebuffer();
    for (x, y, rgb) in [
        (52, 140, 0xFFFFFF),
        (52, 156, 0x6C0000),
        (52, 172, 0x004F00),
        (52, 188, 0x0003BA),
        (188, 188, 0xFCFFFF),
        (204, 188, 0x200000),
        (220, 188, 0x000100),
        (236, 188, 0x00004D),
    ] {
        assert_eq!(0xFF000000 | rgb, frame[y * 256 + x], "swatch ({x}, {y})");
    }
}
