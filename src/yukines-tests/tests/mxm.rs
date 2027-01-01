//! MXM bus contracts, including destructive registers and state replay.
use yukines_core::{
    mappers::{CpuBusCtx, PpuBusCtx},
    rom::{loader, Cartridge},
    Emulator,
};
use yukines_tests::synthetic_rom::{build, Spec};

fn image(mapper: u16) -> Vec<u8> {
    let mut rom = build(Spec {
        mapper,
        submapper: u8::from(mapper == 220),
        prg_banks16k: if mapper == 128 { 128 } else { 4 },
        chr_banks8k: if mapper == 128 { 32 } else { 3 },
        prg_ram_byte10: if mapper >= 800 { 14 } else { 0 },
        ..Spec::default()
    });
    rom[6] |= 8;
    rom
}
fn cart(mapper: u16) -> Cartridge {
    loader::load_from_bytes(&image(mapper), "").unwrap()
}
fn write(c: &mut Cartridge, ports: &[(u16, u8)]) {
    for &(addr, v) in ports {
        c.cpu_write_exp(addr, v, &CpuBusCtx::default());
    }
}

#[test]
fn mini_palette_and_row_latches() {
    let mut rom = build(Spec {
        mapper: 220,
        submapper: 1,
        prg_banks16k: 2,
        chr_banks8k: 3,
        ..Spec::default()
    });
    let mut c = loader::load_from_bytes(&rom, "").unwrap();
    let cpu = CpuBusCtx::default();
    let ppu = PpuBusCtx::default();
    assert_eq!(c.cpu_read_wram(0x6011, &cpu), 0x1c);
    c.cpu_write_wram(0x6002, 0, &cpu);
    assert_eq!(c.cpu_read_wram(0x6011, &cpu), 0x11);
    c.data.chr[0x4007] = 0x92;
    c.mapper.begin_nt_read(&c.data, 0x2007);
    assert_eq!(c.read_nt(0x3c0, &ppu), 0xaa);
    assert_eq!(c.ppu_read(0x1000, &ppu), 8);
    c.cpu_write_wram(0x6000, 1, &cpu);
    assert_eq!(c.peek_nt(0x3c0, &ppu), 0x55);
    c.mapper.on_ppu_reg_write(0x2005, 0);
    assert_eq!(c.peek_nt(0x3c0, &ppu), 0);
    for _ in 0..170 {
        c.ppu_read(0, &ppu);
    }
    assert_eq!(c.peek_nt(0x3c0, &ppu), 0x55);
    rom[8] = 0;
    assert!(loader::load_from_bytes(&rom, "").is_err());
}

#[test]
fn cpu_windows_graphics_latch_and_copy() {
    let cpu = CpuBusCtx::default();
    for id in [800, 801] {
        let mut c = cart(id);
        assert_eq!(c.cpu_read(0xe000, &cpu), 7);
        let (select, low) = if id == 800 {
            (0x5011, 0x5013)
        } else {
            (0x5022, 0x5010)
        };
        write(&mut c, &[(select, 3), (low, 5), (0x5017, 6), (0x5014, 1)]);
        assert_eq!(c.cpu_read(0xc000, &cpu), 6);
        write(&mut c, &[(select, 3), (low, 4), (0x5014, 0)]);
        assert_eq!(c.cpu_read(0xc000, &cpu), 4);
        write(
            &mut c,
            &[(select, 0x81), (low, 2), (select, 0x80), (low, 2)],
        );
        c.cpu_write(0x8003, 0x75, &cpu);
        assert_eq!(c.cpu_read_wram(0x6003, &cpu), 0x75);
        write(
            &mut c,
            &[(0x50c1, 2), (0x50c3, 1), (0x50c5, 2), (0x50c7, 1)],
        );
        assert_eq!(c.cpu_read_wram(0x6000, &cpu), 8);
    }
    let mut c = cart(800);
    write(&mut c, &[(0x5011, 0x41), (0x5013, 1)]);
    assert_eq!(c.mapper.peek_cpu(&c.data, 0x8000, &cpu), 0);
    assert_eq!(c.cpu_read_exp(0x50b0, &cpu), 0);
    assert_eq!(c.cpu_read(0x8000, &cpu), 0);
    assert_eq!(c.cpu_read_exp(0x50b0, &cpu), 8);
}

#[test]
fn descriptor_remap_metatile_and_irq() {
    let mut c = cart(800);
    let p = PpuBusCtx::default();
    let cpu = CpuBusCtx::default();
    write(
        &mut c,
        &[
            (0x5050, 128),
            (0x5051, 128),
            (0x5053, 1),
            (0x5040, 0x81),
            (0x5041, 0xc0),
            (0x5043, 4),
            (0x50e0, 1),
            (0x50e1, 11),
        ],
    );
    c.data.wram[1024 + 32] = 4;
    c.data.wram[4 * 2048 + 64 + 1] = 6;
    c.data.wram[7 * 2048 + 64] = 0xc0;
    c.data.wram[6 * 4096 + 67] = 0x51;
    assert_eq!(c.read_nt(0, &p), 4);
    assert_eq!(c.read_nt(0x3c0, &p), 255);
    assert_eq!(c.ppu_read(64, &p), 0x51);
    write(&mut c, &[(0x50d0, 1), (0x50d6, 2)]);
    c.data.wram[0xb8000 + 11 * 64] = 0xc0;
    c.data.wram[0xc0005] = 1;
    c.data.wram[0xb0000] = 8;
    c.data.wram[0x80004..0x80006].copy_from_slice(&[0x21, 0x43]);
    assert_eq!(c.read_nt(0, &p), 0);
    assert_eq!(c.read_nt(0x3c0, &p), 0xaa);
    assert_eq!(c.ppu_read(0, &p), 0x21);
    assert_eq!(c.ppu_read(8, &p), 0x43);
    write(&mut c, &[(0x5030, 1), (0x5031, 1)]);
    for tile in [0, 1] {
        for _ in 0..3 {
            c.read_nt(tile, &p);
        }
    }
    assert!(c.irq_line());
    c.mapper.cpu_tick(&mut c.data, &cpu);
    assert_eq!(c.mapper.peek_cpu_exp(&c.data, 0x5033, &cpu), 3);
    assert!(c.irq_line());
    assert_eq!(c.cpu_read_exp(0x5033, &cpu), 3);
    assert!(!c.irq_line());
}

fn send(c: &mut Cartridge, op: u8, args: &[u8]) {
    for v in [0x2b, 0xd4, op, !op]
        .into_iter()
        .chain(args.iter().copied())
    {
        c.cpu_write_exp(0x40f0, v, &CpuBusCtx::default());
    }
}

#[test]
fn video_layout_does_not_claim_qtai_and_stream_is_bounded() {
    let mut q = image(128);
    q[6] &= !8;
    assert!(!loader::load_from_bytes(&q, "")
        .unwrap()
        .mapper
        .has_exp_reads());
    let mut c = cart(128);
    let cpu = CpuBusCtx::default();
    assert_eq!(c.cpu_read_exp(0x5000, &cpu), 0x8c);
    send(&mut c, 0xc9, &[1, 0, 0]);
    send(&mut c, 0x10, &[]);
    assert_eq!(c.cpu_read_exp(0x40f0, &cpu), 0xa5);
    assert_eq!(c.cpu_read_exp(0x40f0, &cpu), 1);
    c.data.misc_rom = vec![0x37; 0x4000];
    send(&mut c, 0xc9, &[1, 3, 0, 1, 2, 3]);
    write(&mut c, &[(0x5097, 1), (0x5093, 0x11)]);
    send(&mut c, 0xca, &8192u32.to_le_bytes());
    assert_eq!(c.data.wram[123], 0x37);
    send(&mut c, 0xca, &8192u32.to_le_bytes());
    assert_eq!(c.data.wram[8192], 0);
    write(&mut c, &[(0x5093, 0x11)]);
    send(&mut c, 0xca, &8192u32.to_le_bytes());
    write(&mut c, &[(0x5098, 0), (0x50b0, 32)]);
    for _ in 0..32 {
        c.mapper.cpu_tick(&mut c.data, &cpu);
    }
    assert!(c.irq_line());
    assert_eq!(c.cpu_read_exp(0x50b9, &cpu), 0x37);
    assert_eq!(c.cpu_read_exp(0x5099, &cpu), 0x37);
}

#[test]
fn sidecar_follows_image_and_replays_across_a_block_boundary() {
    let dir = std::env::temp_dir().join(format!("mxm-stream-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let rom = dir.join("custom.name.nes");
    let bin = rom.with_extension("bin");
    std::fs::write(&rom, image(128)).unwrap();
    let mut data = vec![0x12; 0x4000];
    data[8192..].fill(0x34);
    std::fs::write(&bin, data).unwrap();
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.load_rom(rom.to_str().unwrap()).unwrap();
    // Even an unrelated selector must use only the host-selected stream.
    send(e.cart_mut(), 0xc9, &[1, 3, 0, b'x', b'y', b'z']);
    write(e.cart_mut(), &[(0x5097, 1), (0x5093, 0x11)]);
    send(e.cart_mut(), 0xca, &8192u32.to_le_bytes());
    assert_eq!(e.cart().data.wram[0], 0x12);
    write(e.cart_mut(), &[(0x5093, 0x11)]);
    send(e.cart_mut(), 0xca, &[0, 0x20]);
    let state = e.save_state().unwrap();
    for _ in 0..2 {
        write(e.cart_mut(), &[(0x40f0, 0), (0x40f0, 0)]);
        assert_eq!(e.cart().data.wram[8192], 0x34);
        e.load_state(&state).unwrap();
        assert_eq!(e.cart().data.wram[8192], 0);
    }
    drop(e);
    std::fs::remove_file(bin).unwrap();
    std::fs::remove_file(rom).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn pcm_directory_kernel_and_loop() {
    let mut c = cart(800);
    c.data.prg[0x100] = 64;
    write(&mut c, &[(0x5121, 127)]);
    for word in [0x100u32, 1, 1, 0] {
        for byte in word.to_le_bytes() {
            write(&mut c, &[(0x5123, byte)]);
        }
    }
    write(&mut c, &[(0x4201, 16), (0x4202, 0xc0)]);
    for _ in 0..200 {
        c.mapper.cpu_tick(&mut c.data, &CpuBusCtx::default());
    }
    assert!(c.mapper.expansion_audio_level(&c.data) > 0.2);
}

#[test]
#[ignore = "set MXM_ROMS to a path list of original demo images"]
fn external_demos() {
    let paths = std::env::var_os("MXM_ROMS").expect("MXM_ROMS");
    for path in std::env::split_paths(&paths) {
        let mut e = Emulator::new();
        e.config.auto_save_battery = false;
        e.config.load_battery_from_disk = false;
        e.load_rom(path.to_str().unwrap()).unwrap();
        let id = e.cart().data.mapper_number;
        let frames = if id == 220 { 180 } else { 660 };
        let mut peak = 0.0f32;
        for f in 0..frames {
            e.set_buttons1(match (id, f) {
                (801, 120..=121) => 3,
                (801, 300..=301) | (800, 180..=181) => 8,
                _ => 0,
            });
            e.step_frame();
            if f > 100 {
                peak = peak.max(e.cart().mapper.expansion_audio_level(&e.cart().data).abs());
            }
        }
        let colors = e
            .framebuffer()
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        let lit = e
            .framebuffer()
            .iter()
            .filter(|&&v| v & 0xffffff != 0)
            .count();
        eprintln!("{id} {frames} frames, {colors} colors, {lit} lit, expansion peak {peak}");
        assert!(colors >= if id == 128 { 2 } else { 9 });
        assert!(
            lit > match id {
                801 => 50000,
                220 => 40000,
                128 => 20000,
                _ => 10000,
            }
        );
        if matches!(id, 800 | 801) {
            assert!(peak > 0.01);
        }
        let state = e.save_state().unwrap();
        let play = |e: &mut Emulator, buttons| {
            e.set_buttons1(buttons);
            for _ in 0..30 {
                e.step_frame();
            }
            e.framebuffer().to_vec()
        };
        let expected = play(&mut e, 128);
        let after = e.save_state().unwrap();
        e.load_state(&state).unwrap();
        assert!(expected == play(&mut e, 128));
        assert!(after == e.save_state().unwrap());
        if matches!(id, 800 | 801) {
            e.load_state(&state).unwrap();
            assert!(expected != play(&mut e, 0));
        }
    }
}
