//! Synthetic VT01/VT02 ROMs and bus-level hardware checks.

use yukines_core::bus::Bus;
use yukines_core::machine::Machine;
use yukines_core::rom::ConsoleKind;
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn rom(kind: ConsoleKind, spec: Spec) -> Vec<u8> {
    let mut image = build(spec);
    image[7] |= 3;
    image[13] = kind as u8;
    let prg_end = 16 + spec.prg_banks16k * 0x4000;
    image[prg_end - 4..prg_end - 2].copy_from_slice(&0x8000u16.to_le_bytes());
    image[16..19].copy_from_slice(&[0x4C, 0x00, 0x80]); // JMP $8000
    image
}

fn load(rom: &[u8]) -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(rom, "vt-m1.nes").unwrap();
    emu
}

fn vt02(mapper: u16, submapper: u8) -> Emulator {
    load(&rom(
        ConsoleKind::Vt02,
        Spec {
            mapper,
            submapper,
            prg_banks16k: 2,
            ..Spec::default()
        },
    ))
}

fn write(bus: &mut Bus, addr: u16, data: u8) {
    bus.cpu_write(addr, data, 0);
}

fn vram_address(bus: &mut Bus, addr: u16) {
    let [hi, lo] = addr.to_be_bytes();
    write(bus, 0x2006, hi);
    write(bus, 0x2006, lo);
    bus.ppu.commit_pending_v();
}

fn read_chr(bus: &mut Bus, addr: u16) -> u8 {
    for _ in 0..6 {
        bus.tick_ppu();
    }
    vram_address(bus, addr);
    bus.cpu_read(0x2007, 0);
    for _ in 0..6 {
        bus.tick_ppu();
    }
    bus.cpu_read(0x2007, 0)
}

fn audio(emu: &mut Emulator) -> Vec<i16> {
    let apu = &mut emu.bus_mut().apu;
    let mut samples = vec![0; apu.available()];
    assert_eq!(samples.len(), apu.read_samples(&mut samples));
    samples
}

#[test]
fn vt01_stn_uses_hardware_red_and_cyan_levels_for_pixels() {
    let mut emu = load(&rom(ConsoleKind::Vt01Stn, Spec::default()));
    let bus = emu.bus_mut();
    bus.ppu.set_palette(yukines_core::ppu::Palette::default());
    for (color, pixel) in [
        (0x00, 0xFF00_0000),
        (0x04, 0xFF00_7979),
        (0x10, 0xFF79_0000),
        (0x2B, 0xFFC1_C1C1),
        (0x3F, 0xFFFF_FFFF),
    ] {
        vram_address(bus, 0x3F00);
        write(bus, 0x2007, color);
        vram_address(bus, 0x2000);
        write(bus, 0x2001, 0xE0); // LCD colors ignore emphasis
        bus.ppu.dot = 1;
        bus.tick_ppu();
        assert_eq!(pixel, bus.ppu.framebuffer[0], "color {color:#04X}");
    }
}

#[test]
fn vt02_registers_drive_2bpp_chr_and_single_screen_mirroring() {
    let mut emu = vt02(256, 0);
    let bus = emu.bus_mut();
    assert_eq!(4, read_chr(bus, 0x1000));
    write(bus, 0x2052, 7);
    assert_eq!(7, read_chr(bus, 0x1000));
    write(bus, 0x2010, 0xFF);
    write(bus, 0x2018, 0x0F);
    assert_eq!(7, read_chr(bus, 0x1000));
    assert_eq!(0, bus.cpu_read(0x201F, 0));
    assert_eq!(7, bus.vt_regs.as_ref().unwrap().reg2000[0x12]);
    assert_eq!(0, bus.vt_regs.as_ref().unwrap().reg2000[0x52]);
    // Page 0 displays tile 1. Page 1 displays tile 0, which is blank.
    bus.cart.data.chr[0x10..0x18].fill(0xFF);
    vram_address(bus, 0x2000);
    for _ in 0..32 {
        write(bus, 0x2007, 1);
    }
    vram_address(bus, 0x3F00);
    write(bus, 0x2007, 0x0F);
    write(bus, 0x2007, 0x21);
    for (mode, color) in [(0, 0x0F), (2, 0x21)] {
        write(bus, 0x2001, 0);
        write(bus, 0x4106, mode);
        vram_address(bus, 0x2400);
        write(bus, 0x2001, 0x0A);
        bus.ppu.dot = 0;
        for _ in 0..40 {
            bus.tick_ppu();
        }
        assert_eq!(bus.ppu.palette.lookup(color, 0), bus.ppu.framebuffer[32]);
        assert_eq!(0, bus.peek_nametable(0x2400));
    }
}

#[test]
fn vt02_irq_can_use_dot_256_or_filtered_pa12() {
    for sync in [0x80, 0] {
        let mut emu = vt02(256, 0);
        let bus = emu.bus_mut();
        write(bus, 0x410B, sync);
        write(bus, 0x4101, 1);
        write(bus, 0x4102, 0);
        write(bus, 0x4104, 0);
        write(bus, 0x2000, 0x08); // Sprite fetch raises PA12 late in each line.
        write(bus, 0x2001, 0x18);
        let dot_before_clock = if sync != 0 { 255 } else { 260 };
        for dot in bus.ppu.dot..(341 + dot_before_clock) {
            if dot % 3 == 0 {
                bus.tick_cart();
            }
            bus.tick_ppu();
        }
        assert!(!bus.cart.irq_line());
        for _ in dot_before_clock..263 {
            bus.tick_ppu();
        }
        assert!(bus.cart.irq_line(), "selector {sync:#04X}");
        write(bus, 0x4103, 0);
        assert!(!bus.cart.irq_line());
    }
}

#[test]
fn vt02_background_pa12_clocks_once_per_line_across_dummy_fetches() {
    const SPLIT: i32 = 112;
    for phase in 0..3 {
        let mut emu = vt02(256, 0);
        let bus = emu.bus_mut();
        write(bus, 0x2000, 0x10); // Background at $1000, sprites at $0000.
        write(bus, 0x2001, 0x18);
        while bus.ppu.dot < 260 {
            bus.tick_ppu();
        }
        write(bus, 0x410B, 0);
        write(bus, 0x4101, SPLIT as u8);
        write(bus, 0x4102, 0);
        write(bus, 0x4104, 0);

        // First rising edge at dot 325 loads the counter. Each subsequent
        // line must decrement it at dot 325, never at the first visible tile.
        let advance = |bus: &mut Bus, end: i32| {
            for dot in bus.ppu.scanline * 341 + bus.ppu.dot..end {
                if dot % 3 == phase {
                    bus.tick_cart();
                }
                bus.tick_ppu();
            }
        };
        advance(bus, 55 * 341 + 339);
        let state = emu.save_state().unwrap();
        let mut restored = vt02(256, 0);
        restored.load_state(&state).unwrap();
        for bus in [emu.bus_mut(), restored.bus_mut()] {
            advance(bus, SPLIT * 341 + 324);
            assert!(!bus.cart.irq_line(), "early IRQ at phase {phase}");
            bus.tick_ppu();
            assert!(bus.cart.irq_line(), "missing IRQ at phase {phase}");
        }
    }
}

fn play_secondary(bus: &mut Bus) {
    write(bus, 0x4035, 15);
    for (addr, data) in [
        (0x4020, 0xBF),
        (0x4022, 0x44),
        (0x4023, 0x08),
        (0x4024, 0x7A),
        (0x4026, 0x79),
        (0x4027, 0x08),
        (0x4028, 0xBF),
        (0x402A, 0x31),
        (0x402B, 0x08),
        (0x402C, 0x33),
        (0x402E, 0x05),
        (0x402F, 0x08),
    ] {
        write(bus, addr, data);
    }
}

#[test]
fn vt02_second_apu_sets_status_and_auto_enables_on_channel_writes() {
    let mut emu = vt02(256, 0);
    let mut silent = vt02(256, 0);
    play_secondary(emu.bus_mut());
    play_secondary(silent.bus_mut());
    write(silent.bus_mut(), 0x4030, 0); // Disable the second APU without clearing length counters.
    assert_eq!(0x0F, emu.bus_mut().cpu_read(0x4035, 0));
    assert_eq!(0x0F, silent.bus_mut().cpu_read(0x4035, 0));
    assert_eq!(0, emu.bus_mut().cpu_read(0x4015, 0) & 15);
    for instance in [&mut emu, &mut silent] {
        instance.step_frame();
    }
    let active = audio(&mut emu);
    let muted = audio(&mut silent);
    assert_eq!(active.len(), muted.len());
    assert!(active.iter().zip(&muted).any(|(a, b)| a != b));
    write(emu.bus_mut(), 0x4035, 5);
    assert_eq!(5, emu.bus_mut().cpu_read(0x4035, 0));
}

#[test]
fn vt02_raw_pcm_uses_direct_dac_and_full_dma_base_address() {
    let mut emu = vt02(256, 0);
    emu.step_frame();
    audio(&mut emu);
    write(emu.bus_mut(), 0x4030, 0x1B);
    write(emu.bus_mut(), 0x4031, 0xF0);
    emu.step_frame();
    assert!(audio(&mut emu).iter().any(|&v| v > 1000));

    let mut samples = Vec::new();
    for byte in [0x24, 0xE9] {
        let mut emu = vt02(256, 0);
        let bus = emu.bus_mut();
        bus.ram[0x40] = byte;
        write(bus, 0x4030, 0x1B); // Byte PCM, second mixer, DPCM base $0000.
        write(bus, 0x4010, 0x4F);
        write(bus, 0x4012, 1);
        write(bus, 0x4013, 0);
        write(bus, 0x4015, 0x10);
        emu.step_frame();
        samples.push(audio(&mut emu));
    }
    assert_ne!(samples[0], samples[1]);
    assert!(samples[0].iter().any(|&v| v < -1000));
    assert!(samples[1].iter().any(|&v| v > 1000));
}

#[test]
fn vt02_dma_covers_every_length_for_oam_and_vram() {
    for target in 0..=1 {
        for shift in 0..=7 {
            let count = if shift == 0 { 256 } else { 1 << shift };
            let mut emu = vt02(256, 0);
            let bus = emu.bus_mut();
            for addr in 0..256 {
                bus.ram[0x300 | addr] = (addr as u8).wrapping_mul(17).wrapping_add(3);
            }
            bus.ppu.oam.fill(0xEE);
            vram_address(bus, 0x2000);
            write(bus, 0x4034, 0x90 | (shift << 1) | target);
            write(bus, 0x4014, 3);
            let start = emu.cpu().cycle;
            emu.step_cpu();
            while emu.cpu().oam_dma_active() {
                emu.step_cpu();
                assert!(emu.cpu().cycle - start <= 514);
            }
            assert!((count * 2 + 1..=count * 2 + 2).contains(&(emu.cpu().cycle - start)));
            let bus = emu.bus();
            for i in 0..count as usize {
                let expected = bus.ram[0x390 | i];
                let actual = if target == 0 {
                    bus.ppu.oam[i]
                } else {
                    bus.peek_nametable(0x2000 + i as u16)
                };
                assert_eq!(
                    expected, actual,
                    "target {target}, length {count}, byte {i}"
                );
            }
            if count < 256 {
                let i = count as usize;
                let (expected, actual) = if target == 0 {
                    (0xEE, bus.ppu.oam[i])
                } else {
                    (0, bus.peek_nametable(0x2000 + i as u16))
                };
                assert_eq!(expected, actual);
            }
        }
    }
}

#[test]
fn vt02_region_and_gpio_readback_follow_input_selects() {
    let mut emu = vt02(256, 0);
    let bus = emu.bus_mut();
    for (machine, expected) in [
        (Machine::Ntsc, 0),
        (Machine::Pal, 0x18),
        (Machine::Dendy, 0x18),
    ] {
        bus.set_machine(machine);
        assert_eq!(expected, bus.cpu_read(0x4119, 0));
        assert_eq!(expected, bus.dma_fetch(0x4119, 0));
    }
    bus.vt_regs.as_mut().unwrap().gpio_inputs = [1, 2, 3, 4];
    assert_eq!(0xFF, bus.cpu_read(0x410E, 0));
    assert_eq!(0xFF, bus.cpu_read(0x410F, 0));
    write(bus, 0x410E, 0xED);
    write(bus, 0x410F, 0xCB);
    write(bus, 0x410D, 0xA2);
    assert_eq!(0xF1, bus.cpu_read(0x410E, 0));
    assert_eq!(0x43, bus.cpu_read(0x410F, 0));
    write(bus, 0x410D, 0x0B);
    assert_eq!(0x2F, bus.cpu_read(0x410E, 0));
    assert_eq!(0xFF, bus.cpu_read(0x410F, 0));
}

#[test]
fn vt02_mapper_256_decodes_all_submapper_register_permutations() {
    let sequential = [0, 1, 2, 3, 4, 5];
    for sub in 0..16 {
        let mut emu = vt02(256, sub);
        let bus = emu.bus_mut();
        let ppu = match sub {
            1 | 5 => [1, 0, 5, 4, 3, 2],
            3 => [4, 5, 3, 2, 1, 0],
            4 => [2, 5, 0, 4, 3, 1],
            _ => sequential,
        };
        for offset in 0..6 {
            write(bus, 0x2012 + u16::from(offset), 0xA0 | offset);
        }
        assert_eq!(
            ppu.map(|v| 0xA0 | v),
            bus.vt_regs.as_ref().unwrap().reg2000[0x12..=0x17]
        );
        for offset in 0..4 {
            write(bus, 0x4107 + u16::from(offset), 0x90 | offset);
        }
        let cpu = if sub == 2 {
            [0x91, 0x90, 0x92, 0x93]
        } else {
            [0x90, 0x91, 0x92, 0x93]
        };
        assert_eq!(cpu, bus.vt_regs.as_ref().unwrap().reg4100[7..=0x0A]);
        for command in 0..8 {
            write(bus, 0x8000, command);
            let expected = match sub {
                1 if command < 6 => 5 - command,
                2 if command >= 6 => command ^ 1,
                _ => command,
            };
            assert_eq!(expected, bus.cpu_read(0x4105, 0), "submapper {sub}");
            write(bus, 0x8001, 0xDA);
            let regs = bus.vt_regs.as_ref().unwrap();
            match expected {
                0..=1 => assert_eq!(0xDA, regs.reg2000[0x16 + usize::from(expected)]),
                2..=5 => assert_eq!(0xDA, regs.reg2000[0x10 + usize::from(expected)]),
                _ => assert_eq!(0xDA, regs.reg4100[1 + usize::from(expected)]),
            }
        }
    }
}

#[test]
fn vt02_opcode_decryption_only_transforms_opcode_fetches() {
    for (sub, port, off, on, encoded_lda, sample, decoded) in [
        (12, 0x411C, 0, 0x40, 0x69, 0x42, 0x84),
        (13, 0x4169, 1, 0, 0xA9, 0x02, 0x10),
        (14, 0x411C, 0, 0x40, 0x69, 0x40, 0x80),
        (15, 0x4169, 1, 0, 0xC9, 0x20, 0x40),
    ] {
        let mut image = rom(
            ConsoleKind::Vt02,
            Spec {
                mapper: 256,
                submapper: sub,
                ..Spec::default()
            },
        );
        image[16..18].copy_from_slice(&[encoded_lda, 0xAB]);
        let mut emu = load(&image);
        assert_eq!(decoded, emu.bus_mut().decrypt_opcode(sample));
        assert_eq!(encoded_lda, emu.bus_mut().cpu_read(0x8000, 0));
        emu.step_cpu();
        assert_eq!(0xAB, emu.cpu().a);
        write(emu.bus_mut(), port, off);
        assert_eq!(sample, emu.bus_mut().decrypt_opcode(sample));
        write(emu.bus_mut(), port, on);
        assert_eq!(decoded, emu.bus_mut().decrypt_opcode(sample));
    }
}

#[test]
fn vt02_mapper_408_14_selects_the_same_outer_region_for_prg_and_chr() {
    const REGION: usize = 16 * 1024 * 1024;
    const WINDOW: usize = 512 * 1024;
    // Each region has a distinct reset vector and pattern byte in the
    // shared PRG/CHR image.
    let mut image = rom(
        ConsoleKind::Vt02,
        Spec {
            mapper: 408,
            submapper: 14,
            prg_banks16k: WINDOW / 0x4000,
            chr_banks8k: 0,
            ..Spec::default()
        },
    );
    image.resize(16 + 4 * REGION, 0);
    image[4] = 26 << 2; // NES 2.0 exponent encoding for 64 MiB.
    image[9] = 0x0F;
    for (index, region) in image[16..].chunks_mut(REGION).enumerate() {
        region[WINDOW - 4] = 0x40 + index as u8;
        region[WINDOW - 3] = 0x80;
        region[0x1000] = 0x50 + index as u8;
    }
    image[16 + 0x03B3_FFFC..16 + 0x03B3_FFFE].copy_from_slice(&0xC123u16.to_le_bytes());
    image[16 + 0x03B4_1000] = 0xA5;
    let mut emu = load(&image);
    drop(image);
    assert_eq!(emu.cpu().pc, 0x8040);
    let bus = emu.bus_mut();
    for (pins, region) in [(0, 0), (8, 1), (4, 2), (12, 3)] {
        write(bus, 0x4139, pins);
        assert_eq!(bus.cpu_read(0xFFFC, 0), 0x40 + region);
        assert_eq!(read_chr(bus, 0x1000), 0x50 + region);
    }
    // The menu selects the inner block before jumping through ($FFFC).
    write(bus, 0x2018, 0x50);
    write(bus, 0x201A, 1);
    write(bus, 0x410B, 1);
    write(bus, 0x410A, 0x83);
    write(bus, 0x4100, 0x55);
    write(bus, 0x4139, 0x0C);
    assert_eq!(bus.cpu_read(0xFFFC, 0), 0x23);
    assert_eq!(bus.cpu_read(0xFFFD, 0), 0xC1);
    assert_eq!(read_chr(bus, 0x1000), 0xA5);
    let state = emu.save_state().unwrap();
    emu.soft_reset();
    assert_eq!(emu.cpu().pc, 0x8040);
    assert_eq!(read_chr(emu.bus_mut(), 0x1000), 0x50);
    emu.load_state(&state).unwrap();
    let bus = emu.bus_mut();
    assert_eq!(bus.cpu_read(0xFFFC, 0), 0x23);
    assert_eq!(bus.cpu_read(0xFFFD, 0), 0xC1);
    assert_eq!(read_chr(bus, 0x1000), 0xA5);
}

#[test]
fn vt02_mapper_423_and_424_switch_outer_prg_and_chr_banks() {
    const OUTER: usize = 32 * 1024 * 1024;
    for (mapper, port) in [(423, 0x4150), (424, 0x411E)] {
        let mut image = rom(
            ConsoleKind::Vt02,
            Spec {
                mapper,
                chr_banks8k: 0,
                ..Spec::default()
            },
        );
        image.resize(16 + OUTER + 0x4000, 0);
        image[9] = 8; // 2049 16 KiB PRG banks.
        image[16] = 0x31;
        image[16 + OUTER] = 0xC8;
        let mut emu = load(&image);
        let bus = emu.bus_mut();
        assert_eq!(0x31, bus.cpu_read(0x8000, 0));
        assert_eq!(0x31, read_chr(bus, 0));
        write(bus, port, 1);
        assert_eq!(0xC8, bus.cpu_read(0x8000, 0));
        assert_eq!(0xC8, read_chr(bus, 0));
        let state = emu.save_state().unwrap();
        let mut restored = load(&image);
        restored.load_state(&state).unwrap();
        assert_eq!(0xC8, restored.bus_mut().cpu_read(0x8000, 0));
        assert_eq!(0xC8, read_chr(restored.bus_mut(), 0));
        restored.soft_reset();
        assert_eq!(0x31, restored.bus_mut().cpu_read(0x8000, 0));
    }
}

#[test]
fn vt02_v14_resumes_active_dma_and_audio_on_a_fresh_machine() {
    let image = rom(
        ConsoleKind::Vt02,
        Spec {
            mapper: 256,
            prg_banks16k: 2,
            ..Spec::default()
        },
    );
    let mut emu = load(&image);
    let bus = emu.bus_mut();
    bus.set_machine(Machine::Pal);
    play_secondary(bus);
    write(bus, 0x4030, 0x1B);
    write(bus, 0x4010, 0x4F);
    write(bus, 0x4012, 1);
    write(bus, 0x4013, 3);
    write(bus, 0x4015, 0x10);
    bus.ram[0x40..0x80].fill(0xC8);
    bus.ram[0x300..0x400].fill(0x26);
    bus.vt_regs.as_mut().unwrap().gpio_inputs = [1, 2, 3, 4];
    write(bus, 0x410D, 0xAA);
    for _ in 0..1500 {
        emu.step_cpu();
    }
    let bus = emu.bus_mut();
    vram_address(bus, 0x3F00);
    write(bus, 0x4034, 1);
    write(bus, 0x4014, 3);
    for _ in 0..23 {
        emu.step_cpu();
    }
    assert!(emu.cpu().oam_dma_active());
    let state = emu.save_state().unwrap();
    assert_eq!(14i32.to_le_bytes(), state[8..12]);

    let mut restored = load(&image);
    restored.bus_mut().set_machine(Machine::Pal);
    let mut host_buffer = state.clone();
    host_buffer.resize(host_buffer.len() + 4096, 0);
    restored.load_state(&host_buffer).unwrap();
    assert!(restored.cpu().oam_dma_active());
    assert_eq!(state, restored.save_state().unwrap());
    for _ in 0..700 {
        emu.step_cpu();
        restored.step_cpu();
        assert_eq!(emu.cpu().cycle, restored.cpu().cycle);
        assert_eq!(emu.bus().cpu_address_bus, restored.bus().cpu_address_bus);
        assert_eq!(emu.bus().open_bus, restored.bus().open_bus);
        assert_eq!(emu.bus().ppu.oam, restored.bus().ppu.oam);
    }
    let gpio = restored.bus_mut().cpu_read(0x410F, 0);
    assert_eq!(0x43, gpio);
    assert_eq!(gpio, emu.bus_mut().cpu_read(0x410F, 0));
    for _ in 0..3 {
        emu.step_frame();
        restored.step_frame();
        assert_eq!(emu.framebuffer(), restored.framebuffer());
        let expected = audio(&mut emu);
        assert!(expected.iter().any(|&sample| sample != 0));
        assert_eq!(expected, audio(&mut restored));
        assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    }
}
