//! VT369 SoC and OneBus boards with executable NES 2.0 fixtures.

use yukines_core::bus::Bus;
use yukines_core::machine::{Machine, NTSC_CPU_RATE};
use yukines_core::vt::palette::vt369_colors;
use yukines_core::{Emulator, Vt369SoundMode};
use yukines_tests::synthetic_rom::{build, Spec};

const LOOP: &[u8] = &[0x4C, 0, 0xE0];

fn rom(mapper: u16, submapper: u8, program: &[u8], misc: &[u8]) -> Vec<u8> {
    let mut image = build(Spec {
        mapper,
        submapper,
        prg_banks16k: 4,
        chr_banks8k: 0,
        battery: mapper == 427 && submapper == 0,
        prg_ram_byte10: if mapper == 427 && submapper == 0 {
            0x30
        } else {
            0
        },
        ..Spec::default()
    });
    image[7] |= 3;
    image[13] = 0x0A;
    image[14] = u8::from(!misc.is_empty());
    let last = 16 + 0xE000;
    image[last..last + program.len()].copy_from_slice(program);
    image[last + 0x1FFA..last + 0x2000].copy_from_slice(&[0, 0xE0, 0, 0xE0, 0, 0xE0]);
    image.extend_from_slice(misc);
    image
}

fn load(image: &[u8]) -> Emulator {
    let mut emu = Emulator::new();
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(image, "vt-m4.nes").unwrap();
    emu
}

fn write(bus: &mut Bus, addr: u16, value: u8) {
    bus.cpu_write(addr, value, 0);
}

fn read(bus: &mut Bus, addr: u16) -> u8 {
    bus.cpu_read(addr, 0)
}

fn write_bytes(bus: &mut Bus, addr: u16, bytes: &[u8]) {
    for (i, &byte) in bytes.iter().enumerate() {
        write(bus, addr + i as u16, byte);
    }
}

fn ppu_address(bus: &mut Bus, address: u16) {
    read(bus, 0x2002);
    let [high, low] = address.to_be_bytes();
    write(bus, 0x2006, high);
    write(bus, 0x2006, low);
    bus.ppu.commit_pending_v();
}

fn audio(emu: &mut Emulator) -> Vec<i16> {
    let apu = &mut emu.bus_mut().apu;
    let mut samples = vec![0; apu.available()];
    assert_eq!(apu.read_samples(&mut samples), samples.len());
    samples
}

#[test]
fn firmware_prefix_and_serial_only_external_bios() {
    let mut misc = vec![0; 4096 + 256];
    misc[0] = 0xA9;
    misc[4095] = 0x60;
    let mut bios = [0xBA; 4096];
    bios[16..24].copy_from_slice(&[0xA9, 0x57, 0x8D, 0x20, 0x18, 0x4C, 0x15, 0x40]);
    let mut embedded = load(&rom(426, 0, LOOP, &misc));
    embedded.set_vt369_bios(Some(&bios)).unwrap();
    assert_eq!(read(embedded.bus_mut(), 0x1000), 0xA9);
    assert_eq!(embedded.bus_mut().dma_fetch(0x1FFF, 0), 0x60);

    let mut fallback = load(&rom(426, 0, LOOP, &[0x12; 256]));
    assert!(fallback.bus().cart.data.needs_vt369_external_bios());
    fallback.set_vt369_bios(Some(&bios)).unwrap();
    assert!(fallback.set_vt369_bios(Some(&bios[..4095])).is_err());
    write(fallback.bus_mut(), 0x1000, 0x10);
    assert_eq!(read(fallback.bus_mut(), 0x1000), 0xBA);
    fallback.reset();
    assert_eq!(read(fallback.bus_mut(), 0x1FFF), 0xBA);
    write_bytes(fallback.bus_mut(), 0x4FFC, &[0x10, 0x40]);
    write(fallback.bus_mut(), 0x4162, 0x0D);
    fallback.step_cpu();
    assert_eq!(read(fallback.bus_mut(), 0x4820), 0x57);
    fallback.set_vt369_sound_mode(Vt369SoundMode::Hle);
    fallback.set_vt369_bios(None).unwrap();
    write(fallback.bus_mut(), 0x0000, 0x71);
    assert_eq!(read(fallback.bus_mut(), 0x1000), 0x71);
}

#[test]
fn direct_cpu_windows_and_main_alu() {
    let mut emu = load(&rom(425, 0, LOOP, &[]));
    let bus = emu.bus_mut();
    for (addr, value) in [
        (0x0000, 1),
        (0x0800, 2),
        (0x0FFF, 3),
        (0x4800, 4),
        (0x4FFF, 5),
    ] {
        write(bus, addr, value);
        assert_eq!(read(bus, addr), value);
    }
    assert_eq!(read(bus, 0), 1);
    for addr in [0x3000, 0x33FF, 0x3FFF] {
        write(bus, addr, 0x37);
        assert_eq!(read(bus, addr), 0x37);
        assert_eq!(bus.peek_nametable(addr & !0x1000), 0x37);
    }
    write(bus, 0x509A, 0x99);
    write(bus, 0x5C9A, 0xAB);
    ppu_address(bus, 0x3F9A);
    assert_eq!(read(bus, 0x2007), 0xAB);
    write(bus, 0x201E, 1);
    write(bus, 0x5C9A, 0x42);
    write(bus, 0x5F9A, 0x73);
    ppu_address(bus, 0x3C9A);
    assert_eq!(read(bus, 0x2007), 0x42);
    ppu_address(bus, 0x3F9A);
    assert_eq!(read(bus, 0x2007), 0x73);
    write(bus, 0x2007, 0x38);
    ppu_address(bus, 0x3F9B);
    assert_eq!(read(bus, 0x2007), 0x38);

    write(bus, 0x4112, 3);
    write(bus, 0x411C, 0x40);
    assert_eq!(read(bus, 0x6000), 3);
    write(bus, 0x4160, 2);
    write(bus, 0x4161, 0xF0);
    assert_eq!(read(bus, 0x6000), 5);
    assert_eq!(bus.dma_fetch(0x8000, 0), 2);
    write(bus, 0x6000, 0x99);
    assert_eq!(read(bus, 0x6000), 5);

    write_bytes(bus, 0x4130, &[0x34, 0x12, 0, 0, 0x10, 0]);
    assert_eq!(read(bus, 0x4136), 16);
    let product = std::array::from_fn(|i| read(bus, 0x4138 + i as u16));
    assert_eq!(u32::from_le_bytes(product), 0x12340);
    write_bytes(bus, 0x4136, &[3, 0]);
    assert_eq!(read(bus, 0x4136), 32);
    let quotient = std::array::from_fn(|i| read(bus, 0x4130 + i as u16));
    assert_eq!(u32::from_le_bytes(quotient), 0x12340 / 3);
    assert_eq!(read(bus, 0x413C), (0x12340u32 % 3) as u8);
}

#[test]
fn prg_ram_and_mapper_425_outer_bank() {
    let mut image = rom(425, 0, LOOP, &[]);
    image[10] = 7;
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    write(bus, 0x6ABC, 0x45);
    assert_eq!(read(bus, 0x6ABC), 0x45);
    write(bus, 0x411C, 0x40);
    assert_ne!(read(bus, 0x6ABC), 0x45);
    write(bus, 0x411C, 0);
    assert_eq!(read(bus, 0x6ABC), 0x45);

    // Rebuild the board for a 64 MiB OneBus chip, with distinct 32 MiB halves.
    let mut data = yukines_core::rom::CartData {
        prg: vec![0; 64 << 20],
        mapper_number: 425,
        console_kind: yukines_core::rom::ConsoleKind::Vt369,
        ..Default::default()
    };
    data.prg[32 << 20] = 0xCC;
    let mapper = yukines_core::mappers::registry::create_mapper(&mut data).unwrap();
    let mut bus = Bus::new(
        yukines_core::Cartridge::new(data, mapper),
        None,
        Machine::Ntsc,
    );
    assert_eq!(read(&mut bus, 0x8000), 0);
    write(&mut bus, 0x41E6, 1);
    assert_eq!(read(&mut bus, 0x8000), 0xCC);
    let ctx = yukines_core::mappers::PpuBusCtx::default();
    assert_eq!(bus.cart.ppu_read(0, &ctx), 0xCC);
}

#[test]
fn clock_modes_preserve_ppu_apu_and_audio_phase() {
    let image = rom(425, 0, LOOP, &[]);
    const PAIRS: [(bool, bool, usize); 4] = [
        (false, false, 1),
        (true, false, 3),
        (false, true, 2),
        (true, true, 6),
    ];
    let mut audio_counts = Vec::new();
    for (fast, half, divider) in PAIRS {
        let mut emu = load(&image);
        let bus = emu.bus_mut();
        let before = bus.ppu.dot;
        write(bus, 0x411C, if fast { 0x80 } else { 0 });
        write(bus, 0x411F, u8::from(half));
        for _ in 0..10 * divider {
            emu.step_cpu();
        }
        assert_eq!(emu.bus().ppu.dot - before, 90);
        emu.step_frame();
        audio(&mut emu);
        emu.step_frame();
        let actual = audio(&mut emu).len();
        let samples_per_frame =
            341.0 * 262.0 / 3.0 * f64::from(emu.bus().apu.sample_rate()) / NTSC_CPU_RATE;
        assert!((actual as f64 - samples_per_frame).abs() <= 1.0);
        audio_counts.push(actual);
    }
    assert!(audio_counts.iter().max().unwrap() - audio_counts.iter().min().unwrap() <= 1);

    let mut emu = load(&image);
    let before = emu.bus().ppu.dot;
    for (fast, half, _) in PAIRS.into_iter().rev() {
        write(emu.bus_mut(), 0x411C, if fast { 0x80 } else { 0 });
        write(emu.bus_mut(), 0x411F, u8::from(half));
        emu.step_cpu();
    }
    assert_eq!(emu.bus().ppu.dot - before, 18);
}

#[test]
fn clock_switching_preserves_psg_pitch_and_sample_positions() {
    let image = rom(425, 0, LOOP, &[]);
    let setup = |emu: &mut Emulator| {
        let bus = emu.bus_mut();
        write(bus, 0x4015, 1);
        write_bytes(bus, 0x4000, &[0xBF, 0, 0xFD, 0x09]);
    };
    let mut standard = load(&image);
    let mut switched = load(&image);
    setup(&mut standard);
    setup(&mut switched);
    for (fast, half, divider) in [
        (true, true, 6),
        (false, true, 2),
        (true, false, 3),
        (false, false, 1),
    ] {
        write(switched.bus_mut(), 0x411C, if fast { 0x80 } else { 0 });
        write(switched.bus_mut(), 0x411F, u8::from(half));
        for _ in 0..600 {
            standard.step_cpu();
        }
        for _ in 0..600 * divider {
            switched.step_cpu();
        }
        let expected = audio(&mut standard);
        assert!(expected.iter().any(|&sample| sample != 0));
        assert_eq!(audio(&mut switched), expected);
    }
}

#[test]
fn fast_dma_from_both_pad_ports_preserves_lag() {
    let mut emu = load(&rom(425, 0, LOOP, &[]));
    let bus = emu.bus_mut();
    write(bus, 0x201D, 1);
    write(bus, 0x201E, 1);
    write(bus, 0x411C, 0x80);
    write(bus, 0x4024, 0x16);
    write(bus, 0x4034, 2);
    write(bus, 0x4014, 0x40);
    let dot = emu.bus().ppu.dot;
    emu.step_cpu();
    emu.step_cpu();
    assert_eq!(emu.bus().ppu.dot, dot);
    emu.step_frame();
    assert_eq!(emu.lag_count(), 1);
}

#[test]
fn fast_dma_latched_vram_target_and_expanded_oam() {
    let image = rom(425, 0, LOOP, &[]);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    write(bus, 0x201D, 1);
    write(bus, 0x201E, 1);
    write(bus, 0x411C, 0x80);
    write_bytes(bus, 0x02FD, &[1, 2, 3, 4, 5, 6, 7, 8]);
    ppu_address(bus, 0x3CF0);
    write(bus, 0x4024, 0xFD);
    write(bus, 0x4034, 5);
    write(bus, 0x4014, 2);
    write(bus, 0x4014, 3);
    let dot = emu.bus().ppu.dot;
    emu.step_cpu();
    assert_eq!(emu.bus().ppu.dot, dot);
    let snapshot = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.load_state(&snapshot).unwrap();
    for _ in 0..7 {
        restored.step_cpu();
        emu.step_cpu();
    }
    assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    assert_eq!(emu.bus().ppu.dot, dot);
    let bus = emu.bus_mut();
    ppu_address(bus, 0x3CF0);
    assert_eq!(
        (0..4).map(|_| read(bus, 0x2007)).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );

    write(bus, 0x2003, 0xFF);
    write(bus, 0x2008, 1);
    write(bus, 0x2007, 0);
    write(bus, 0x4034, 4);
    write(bus, 0x4014, 2);
    for _ in 0..4 {
        emu.step_cpu();
    }
    let bus = emu.bus_mut();
    assert_eq!(read(bus, 0x2008), 0);
    write(bus, 0x2003, 0);
    assert_eq!(read(bus, 0x2004), 2);
    write(bus, 0x2008, 1);
    write(bus, 0x2003, 0xFF);
    assert_eq!(read(bus, 0x2004), 1);
}

#[test]
fn rgb555_native_hires_even_odd_and_compatibility_frame() {
    for (code, &color) in vt369_colors().iter().enumerate() {
        let r = (((code >> 10) & 31) * 255 / 31) as u8;
        let g = (((code >> 5) & 31) * 255 / 31) as u8;
        let b = ((code & 31) * 255 / 31) as u8;
        assert_eq!(color, u32::from_be_bytes([255, r, g, b]));
    }
    let image = rom(425, 0, LOOP, &[]);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    write(bus, 0x4160, 1);
    // Bank 1 contains a tile whose odd/even rows and columns are distinct.
    for (i, byte) in bus.cart.data.prg[8192..8192 + 256].iter_mut().enumerate() {
        *byte = ((i % 2) + ((i / 16) % 2) * 2 + 1) as u8;
    }
    // Program fixed-bank loop and reset vectors into the relative bank.
    bus.cart.data.prg[0..3].copy_from_slice(LOOP);
    let mut cpu = emu.machine.take().unwrap();
    cpu.cpu.pc = 0xE000;
    write(&mut cpu.bus, 0x201E, 1);
    write(&mut cpu.bus, 0x201C, 0x0E);
    for (index, color) in [0, 0x7C00u16, 0x03E0, 0x001F, 0x7FFF]
        .into_iter()
        .enumerate()
    {
        write_bytes(
            &mut cpu.bus,
            0x5000 + (index * 2) as u16,
            &color.to_le_bytes(),
        );
    }
    write(&mut cpu.bus, 0x2001, 0x0A);
    emu.machine = Some(cpu);
    assert_eq!(emu.framebuffer_size(), (256, 240));
    emu.step_frame();
    emu.step_frame();
    let frame = emu.frame_view();
    assert_eq!(
        (frame.width, frame.height, frame.pitch_pixels),
        (512, 480, 512)
    );
    assert_eq!(frame.pixels.len(), 512 * 480);
    assert_eq!(&frame.pixels[..2], &[0xFFFF0000, 0xFF00FF00]);
    assert_eq!(&frame.pixels[512..514], &[0xFF0000FF, 0xFFFFFFFF]);
    for y in 0..240 {
        for x in 0..256 {
            assert_eq!(
                emu.framebuffer()[y * 256 + x],
                frame.pixels[y * 1024 + x * 2]
            );
        }
    }
    write(emu.bus_mut(), 0x201C, 0x0A);
    emu.step_frame();
    let frame = emu.frame_view();
    assert_eq!(emu.framebuffer_size(), (256, 240));
    assert_eq!(frame.pixels[0], 0xFFFF0000);
}

fn upload(emu: &mut Emulator, program: &[u8], irq: u16) {
    let bus = emu.bus_mut();
    write_bytes(bus, 0x4C00, program);
    write_bytes(bus, 0x4FF8, &irq.to_le_bytes());
    write_bytes(bus, 0x4FFC, &[0, 0x1C]);
    write(bus, 0x4162, 0x0D);
}

#[test]
fn sound_cpu_opcodes_timer_packet_alu_and_dac() {
    let mut image = rom(425, 0, LOOP, &[]);
    image[16..19].copy_from_slice(LOOP);
    image[16 + 0x2002] = 0xA7;
    image[16 + 0x2011] = 0xBF;
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    write(bus, 0x4160, 1);
    write_bytes(bus, 0x4800, &[0, 1, 8, 0, 0, 0]); // 14 × 8 = 112
    write_bytes(bus, 0x4810, &[1, 0, 2, 0, 0xFF, 0xFF, 5, 0]); // 1+2-1+5
    let program = [
        0xA2, 1, 0x18, 0x62, 0x10, 0x18, // ADX -> X=2
        0xC2, 0xA2, 0, 0x3C, 0x8E, 0x20, 0x18, // PHX/PLX
        0xA0, 1, 0xD2, 0xA0, 0, 0x34, 0x8C, 0x21, 0x18, // PHY/PLY
        0xA9, 0x1A, 0x5A, 0xA9, 0xAA, 0x7A, 0x8D, 0x22, 0x18, // TAD/TDA
        0xA9, 0, 0x5A, 0xA9, 1, 0x85, 0x10, 0xA9, 0, 0x85, 0x11, 0xA7, 0x10, 0x8D, 0x23,
        0x18, // LDAXD
        0xBF, 0x0F, 0, 0x8D, 0x24, 0x18, // LDAD
        0xA9, 0x18, 0x8D, 0x05, 0x22, 0xA9, 0x10, 0x8D, 0x06, 0x22, 0xAD, 0x11, 0x22, 0x8D, 0x25,
        0x18, 0xA9, 0x18, 0x8D, 0x00, 0x24, 0xA9, 0, 0x8D, 0x01, 0x24, 0xAD, 0x03, 0x24, 0x8D,
        0x26, 0x18, 0xA9, 0x80, 0x8D, 0x00, 0x21, 0xA9, 0xFF, 0x8D, 0x01, 0x21, 0xA9, 3, 0x8D,
        0x02, 0x21, 0x58, 0xD0, 0xFE,
    ];
    upload(&mut emu, &program, 0x1D00);
    write_bytes(
        emu.bus_mut(),
        0x4D00,
        &[
            0xEE, 0x27, 0x18, 0xAD, 0x27, 0x18, 0x8D, 0x00, 0x28, 0x8D, 0x03, 0x21, 0x40,
        ],
    );
    for _ in 0..150 {
        emu.step_cpu();
    }
    for (offset, expected) in [2, 1, 0x1A, 0xA7, 0xBF, 7, 112].into_iter().enumerate() {
        assert_eq!(read(emu.bus_mut(), 0x4820 + offset as u16), expected);
    }
    assert!(read(emu.bus_mut(), 0x4827) > 1);
    assert!(audio(&mut emu).iter().any(|&sample| sample != 0));
    write(emu.bus_mut(), 0x411C, 0x80);
    write(emu.bus_mut(), 0x411F, 1);
    emu.step_cpu();
    let state = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    assert_eq!(restored.save_state().unwrap(), state);
    for _ in 0..2 {
        emu.step_frame();
        restored.step_frame();
        assert_eq!(emu.frame_view().pixels, restored.frame_view().pixels);
        assert_eq!(audio(&mut emu), audio(&mut restored));
        assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    }
}

fn hle_fixture(emu: &mut Emulator, three: bool) {
    emu.set_vt369_sound_mode(Vt369SoundMode::Hle);
    let bus = emu.bus_mut();
    if three {
        write_bytes(bus, 0x4FF8, &[0x93, 2]);
        write_bytes(bus, 0x4FA0, &[0xE0, 0xFF, 2]);
        // Packed LSB-first 3-bit codes, with the packet-valid top bit clear.
        write_bytes(
            bus,
            0x4800,
            &[0xDB, 0xB6, 0x6D, 0xDB, 0xB6, 0x6D, 0xDB, 0x36],
        );
        write(bus, 0x4162, 0x0D);
    } else {
        write_bytes(bus, 0x4FF8, &[3, 2]);
        write(bus, 0x483B, 0xD0);
        write(bus, 0x483F, 0xFF);
        write_bytes(bus, 0x4830, &[0, 0x20, 0]);
        write_bytes(bus, 0x4802, &[100, 0, 0, 48]);
        write(bus, 0x484D, 1);
        bus.cart.data.prg[0x2000..0x2019].fill(0x77);
        bus.cart.data.prg[0x2019] = 0xFF;
        write(bus, 0x4162, 0x0D);
    }
}

#[test]
fn distinct_three_and_four_channel_firmware_protocols() {
    for three in [true, false] {
        let mut emu = load(&rom(426, 0, LOOP, &[]));
        hle_fixture(&mut emu, three);
        emu.step_cpu();
        if three {
            write(emu.bus_mut(), 0x4FA2, 1);
        }
        for _ in 0..250 {
            emu.step_cpu();
        }
        assert_eq!(read(emu.bus_mut(), 0x4FF5), 1);
        assert!(audio(&mut emu).iter().any(|&sample| sample != 0));
        if three {
            assert_ne!(read(emu.bus_mut(), 0x4980), 0);
        } else {
            assert_ne!(read(emu.bus_mut(), 0x48F6), 0);
        }
    }
}

fn serial_command(bus: &mut Bus) {
    write(bus, 0x4152, 0x10);
    write(bus, 0x4150, 0x38);
    for bit in (0..8).rev() {
        let pins = ((0x30 >> bit) & 1) << 5;
        write(bus, 0x4152, pins);
        write(bus, 0x4152, pins | 8);
    }
    write(bus, 0x4150, 0x18);
}

fn serial_bit(bus: &mut Bus) -> u8 {
    write(bus, 0x4152, 0);
    write(bus, 0x4152, 8);
    (read(bus, 0x4153) >> 5) & 1
}

#[test]
fn serial_rom_and_mid_transaction_v14_with_audio_and_nmi() {
    let mut image = rom(426, 0, LOOP, &[0xA6; 256]);
    image[16 + 0xFFFA] = 0x80;
    image[16 + 0xE080..16 + 0xE083].copy_from_slice(&[0xE6, 0x64, 0x40]);
    let mut original = load(&image);
    hle_fixture(&mut original, true);
    original.step_cpu();
    let bus = original.bus_mut();
    write(bus, 0x4FA2, 1);
    write(bus, 0x2000, 0x80);
    write(bus, 0x201E, 1);
    write(bus, 0x201C, 0x0E);
    bus.ppu.scanline = 241;
    bus.ppu.dot = 0;
    serial_command(bus);
    assert_eq!(serial_bit(bus), 1);
    for _ in 0..150 {
        original.step_cpu();
    }
    original.bus_mut().ppu.nmi_asserted = true;
    let state = original.save_state().unwrap();
    assert_eq!(&state[8..12], &14i32.to_le_bytes());
    assert!(state.windows(4).any(|marker| marker == b"VTM4"));
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    assert_eq!(state, restored.save_state().unwrap());
    let bits = [0, 1, 0, 0, 1, 1, 0, 1];
    for expected in bits {
        assert_eq!(serial_bit(original.bus_mut()), expected);
        assert_eq!(serial_bit(restored.bus_mut()), expected);
    }
    for _ in 0..3 {
        original.step_frame();
        restored.step_frame();
        assert_eq!(original.frame_view().pixels, restored.frame_view().pixels);
        assert_eq!(audio(&mut original), audio(&mut restored));
        assert_eq!(
            original.machine.as_ref().unwrap().cpu.pc,
            restored.machine.as_ref().unwrap().cpu.pc
        );
    }
    assert!(original.bus().ram[0x64] > 0);
}

fn wire(bus: &mut Bus, clock: bool, data: bool) {
    write(bus, 0x4152, (u8::from(clock) << 2) | (u8::from(data) << 3));
}

fn i2c_start(bus: &mut Bus) {
    wire(bus, false, true);
    wire(bus, true, true);
    wire(bus, true, false);
}

fn i2c_tx(bus: &mut Bus, value: u8) {
    for bit in (0..8).rev() {
        let data = value & (1 << bit) != 0;
        wire(bus, false, data);
        wire(bus, true, data);
    }
    wire(bus, false, true);
    write(bus, 0x4150, 4);
    wire(bus, true, true);
    assert_eq!(read(bus, 0x4153) & 8, 0, "24C04 ACK for {value:#04X}");
    wire(bus, false, true);
    write(bus, 0x4150, 12);
}

fn i2c_read(bus: &mut Bus, address: u16) -> u8 {
    let device = 0xA0 | ((address >> 7) as u8 & 2);
    i2c_start(bus);
    i2c_tx(bus, device);
    i2c_tx(bus, address as u8);
    i2c_start(bus);
    i2c_tx(bus, device | 1);
    write(bus, 0x4150, 4);
    let mut byte = 0;
    for _ in 0..8 {
        wire(bus, true, true);
        byte = (byte << 1) | ((read(bus, 0x4153) >> 3) & 1);
        wire(bus, false, true);
    }
    wire(bus, true, true);
    wire(bus, false, true);
    write(bus, 0x4150, 12);
    byte
}

#[test]
fn mapper_427_eeprom_high_address_transaction_and_sav_reload() {
    let image = rom(427, 0, LOOP, &[]);
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    write(bus, 0x4150, 12);
    i2c_start(bus);
    i2c_tx(bus, 0xA2);
    i2c_tx(bus, 0xE6);
    let state = emu.save_state().unwrap();
    let mut restored = load(&image);
    restored.load_state(&state).unwrap();
    for emu in [&mut emu, &mut restored] {
        let bus = emu.bus_mut();
        i2c_tx(bus, 0x5B);
        wire(bus, false, false);
        wire(bus, true, false);
        wire(bus, true, true);
        assert_eq!(i2c_read(bus, 0x1E6), 0x5B);
        assert_eq!(i2c_read(bus, 0x0E6), 0);
    }
    assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    let name = format!("yukines-vt-m4-eeprom-{}.nes", std::process::id());
    emu.bus_mut().cart.data.rom_path = std::env::temp_dir()
        .join(name)
        .to_string_lossy()
        .into_owned();
    let sav = emu.bus().cart.save_battery().unwrap();
    let mut from_battery = load(&image);
    let loaded = from_battery.bus_mut().cart.load_battery(&sav);
    std::fs::remove_file(sav).unwrap();
    loaded.unwrap();
    write(from_battery.bus_mut(), 0x4150, 12);
    assert_eq!(i2c_read(from_battery.bus_mut(), 0x1E6), 0x5B);
}

#[test]
fn mapper_427_inverter_both_gpio_wirings() {
    for (submapper, port, clock, data) in [(0, 0x4148, 32, 16), (1, 0x4150, 1, 2)] {
        let mut emu = load(&rom(427, submapper, LOOP, &[]));
        let bus = emu.bus_mut();
        write(bus, port, clock | data);
        write(bus, port + 2, clock | data);
        write(bus, port + 2, clock); // START
        for bit in [0x80u8, 0x36].into_iter().flat_map(|byte| {
            (0..8)
                .rev()
                .map(move |bit| byte & (1 << bit) != 0)
                .chain([true])
        }) {
            let data = if bit { data } else { 0 };
            write(bus, port + 2, data);
            write(bus, port + 2, data | clock);
        }
        write(bus, port + 2, clock);
        write(bus, port + 2, clock | data); // STOP
        write(bus, port, clock);
        let mut result = 0u8;
        for _ in 0..8 {
            write(bus, port + 2, 0);
            write(bus, port + 2, clock);
            result = result << 1 | u8::from(read(bus, port + 3) & data != 0);
        }
        assert_eq!(result, 0xAC);
    }
}

#[test]
fn hires_oam_load_is_independent_and_uses_sprite_relative_base() {
    let mut emu = load(&rom(425, 0, LOOP, &[]));
    let bus = emu.bus_mut();
    write(bus, 0x4160, 1);
    bus.cart.data.prg[0..3].copy_from_slice(LOOP);
    write(bus, 0x201E, 1);
    write(bus, 0x201C, 0x0E);
    write(bus, 0x2022, 1);
    write(bus, 0x201D, 1);
    write_bytes(bus, 0x0200, &[2, 0, 0, 0x80, 0, 0, 0, 16]);
    bus.cart.data.prg[0x4000..0x4008].fill(1);
    bus.cart.data.prg[0x4008..0x4010].fill(2);
    write_bytes(bus, 0x5202, &0x7C00u16.to_le_bytes());
    write_bytes(bus, 0x5204, &0x03E0u16.to_le_bytes());
    write(bus, 0x4201, 2);
    write(bus, 0x0200, 0xFF);
    write(bus, 0x2003, 0);
    write(bus, 0x2008, 0);
    write(bus, 0x2004, 0xEE);
    write(bus, 0x2001, 0x14);
    emu.step_frame();
    emu.step_frame();
    let frame = emu.frame_view();
    assert_eq!(frame.pixels[1024 + 32], 0xFFFF0000);
    assert_eq!(frame.pixels[1536 + 32], 0xFF00FF00);
    assert_eq!(frame.pixels[1024 + 40], 0xFF000000);
}

#[test]
fn expanded_oam_renders_a_sixteen_pixel_sprite() {
    let mut emu = load(&rom(425, 0, LOOP, &[]));
    let bus = emu.bus_mut();
    write(bus, 0x201E, 1);
    write(bus, 0x201D, 3);
    write(bus, 0x2022, 1);
    bus.cart.data.prg[0x2000..0x2008].fill(0x21);
    write(bus, 0x2008, 1);
    write(bus, 0x2003, 0);
    for byte in [20, 0, 0, 10] {
        write(bus, 0x2004, byte);
    }
    write_bytes(bus, 0x5202, &0x7C00u16.to_le_bytes());
    write_bytes(bus, 0x5204, &0x03E0u16.to_le_bytes());
    write(bus, 0x2001, 0x14);
    emu.step_frame();
    emu.step_frame();
    let row = &emu.frame_view().pixels[21 * 256..22 * 256];
    assert_eq!(row[9], 0xFF000000);
    for pair in row[10..26].chunks_exact(2) {
        assert_eq!(pair, [0xFFFF0000, 0xFF00FF00]);
    }
    assert_eq!(row[26], 0xFF000000);
}

#[test]
fn vt369_compatibility_dma_and_dpcm_inhibit() {
    let mut emu = load(&rom(425, 0, LOOP, &[]));
    let bus = emu.bus_mut();
    write(bus, 0x201E, 1);
    write(bus, 0x201D, 1);
    write(bus, 0x4010, 0x8F);
    write(bus, 0x4013, 1);
    write(bus, 0x4015, 0x10);
    assert_eq!(read(bus, 0x4015) & 0x90, 0);
    write_bytes(bus, 0x039F, &[0xB1, 0xB2]);
    write(bus, 0x4024, 0x9F);
    write(bus, 0x4034, 2);
    write(bus, 0x4014, 3);
    for _ in 0..10 {
        emu.step_cpu();
    }
    let bus = emu.bus_mut();
    write(bus, 0x2003, 0);
    // The slow DMA uses the 6502 bus's page/offset OR addressing.
    assert_eq!(read(bus, 0x2004), 0xB1);
    write(bus, 0x2003, 1);
    assert_eq!(read(bus, 0x2004), 0xB1);
    write(bus, 0x201E, 0);
    write(bus, 0x4010, 0x8F);
    write(bus, 0x4015, 0x10);
    for _ in 0..4 {
        emu.step_cpu();
    }
    assert_ne!(read(emu.bus_mut(), 0x4015) & 0x10, 0);
}

#[test]
fn vt369_8bpp_nonzero_tile_row_stride_and_bank_depth_shift() {
    let mut emu = load(&rom(425, 0, LOOP, &[]));
    let bus = emu.bus_mut();
    // Mode $201E = 1 (bgData from $2020/$2021), $201C = 0x0A (8bpp, ignore attr, non-HiRes).
    write(bus, 0x201E, 1);
    write(bus, 0x201C, 0x0A);
    write(bus, 0x2020, 1); // bgData = 0x2000
    write(bus, 0x2021, 0);
    // Tile 1 occupies 64 bytes at 0x2000 + 64, 8 bytes per row.
    for row in 0..8usize {
        let color = (row + 1) as u8;
        bus.cart.data.prg[0x2000 + 64 + row * 8..0x2000 + 64 + (row + 1) * 8].fill(color);
        let rgb555 = ((row as u16 + 1) << 10) | ((row as u16 + 1) << 5) | (row as u16 + 1);
        write_bytes(bus, 0x5000 + (row as u16 + 1) * 2, &rgb555.to_le_bytes());
    }
    write(bus, 0x3000, 1); // nametable (0, 0) -> tile 1
    write(bus, 0x2001, 0x0A);
    emu.step_frame();
    emu.step_frame();
    let frame = emu.frame_view();
    for row in 0..8usize {
        let rgb555 = ((row as u16 + 1) << 10) | ((row as u16 + 1) << 5) | (row as u16 + 1);
        let expected = vt369_colors()[usize::from(rgb555)];
        for x in 0..8usize {
            assert_eq!(
                frame.pixels[row * 256 + x],
                expected,
                "8bpp tile 1 row {row} col {x}"
            );
        }
    }

    // Mode $201E = 2 (legacy bank register $2016 shifted by (10 + depth) = 12 in 8bpp).
    let bus = emu.bus_mut();
    write(bus, 0x201E, 2);
    write(bus, 0x2016, 2); // base = 2 << (10 + 2) = 0x2000
    emu.step_frame();
    let frame = emu.frame_view();
    for row in 0..8usize {
        let rgb555 = ((row as u16 + 1) << 10) | ((row as u16 + 1) << 5) | (row as u16 + 1);
        let expected = vt369_colors()[usize::from(rgb555)];
        assert_eq!(frame.pixels[row * 256], expected, "bank shift row {row}");
    }
}

#[test]
fn bk16en_clocks_scanline_irq_without_tsynen() {
    let mut emu = load(&rom(425, 0, LOOP, &[]));
    let bus = emu.bus_mut();
    // TSYNEN ($410B bit 7) = 0, BK16EN ($2010 bit 1) = 1.
    write(bus, 0x410B, 0x00);
    write(bus, 0x2010, 0x02);
    write(bus, 0x4101, 2); // reload = 2
    write(bus, 0x4102, 0); // clear counter
    write(bus, 0x4104, 0); // enable IRQ
    write(bus, 0x2001, 0x08); // rendering enabled, BG at $0000 (PA12 stays 0)
    assert!(!bus.cart.irq_line());
    emu.step_frame();
    assert!(emu.bus_mut().cart.irq_line());
}

#[test]
fn vt369_submapper_13_opcode_decryption_and_4169_toggle() {
    // Submapper 13 swaps opcode bits 1 and 4 when enabled, and $4169 bit 0 disables it.
    let scramble13 = |op: u8| {
        let swap = ((op >> 1) ^ (op >> 4)) & 1;
        op ^ (swap * 0x12)
    };
    let program = [
        scramble13(0xA9), // LDA #$01
        0x01,
        scramble13(0x8D), // STA $4169 (bit 0 = 1 -> disable decryption)
        0x69,
        0x41,
        0xA9, // Plain LDA #$5A (now unencrypted)
        0x5A,
        0x85, // Plain STA $00
        0x00,
        0x4C, // JMP $E009
        0x09,
        0xE0,
    ];
    let mut emu = load(&rom(256, 13, &program, &[]));
    for _ in 0..5 {
        emu.step_cpu();
    }
    assert_eq!(emu.bus_mut().ram[0], 0x5A);
}
