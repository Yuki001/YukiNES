//! PC-95 keyboard computers and per-tile C/E BASIC character generators.
use yukines_core::{
    input::{ExpansionDevice, Key, KeyboardState},
    mappers::PpuBusCtx,
    Emulator,
};
use yukines_tests::synthetic_rom::{build, Spec};

fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(rom, "educational.nes").unwrap();
    e
}

fn image(mapper: u16, submapper: u8) -> Vec<u8> {
    let mut rom = build(Spec {
        mapper,
        submapper,
        prg_banks16k: match mapper {
            365 => 32,
            531 => 64,
            _ => 4,
        },
        chr_banks8k: if mapper == 560 { 16 } else { 0 },
        vertical: true,
        prg_ram_byte10: 7,
        ..Spec::default()
    });
    rom[15] = 1;
    rom
}

fn write(e: &mut Emulator, addr: u16, v: u8) {
    e.bus_mut().cpu_write(addr, v, 0);
}
fn read(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}
fn pattern(e: &mut Emulator, addr: u16) -> u8 {
    e.cart_mut().ppu_read(addr, &PpuBusCtx::default())
}
fn resume(e: &mut Emulator, rom: &[u8]) -> Emulator {
    let mut fresh = load(rom);
    fresh.load_state(&e.save_state().unwrap()).unwrap();
    fresh
}

#[test]
fn board_registers() {
    for name in ["m365_asder", "m531_littlecom", "m560_hongda", "m560_subor"] {
        yukines_tests::nes2_spec::assert_case_passes("extended/pc95_ce_basic.json", name);
    }
}

#[test]
fn keyboard_poll_requires_the_board_specific_matrix() {
    for (mapper, addr) in [(365, 0x4906), (531, 0x4906), (169, 0x4207)] {
        let mut e = load(&image(mapper, 0));
        for device in [ExpansionDevice::None, ExpansionDevice::FamilyBasicKeyboard, ExpansionDevice::Auto] {
            e.config.expansion_device = device;
            e.reconnect_devices();
            read(&mut e, addr);
            e.bus_mut().ppu.scanline = 239;
            e.bus_mut().ppu.dot = 340;
            e.bus_mut().tick_ppu();
            assert_eq!(e.last_frame_lagged(), device != ExpansionDevice::Auto, "{mapper} {device:?}");
        }
    }
}

#[test]
fn pc95_direct_keyboard_is_active_low_and_independent_of_strobe() {
    for (mapper, header) in [(365, 1), (531, 1), (531, 0x26)] {
        let mut rom = image(mapper, 0);
        rom[15] = header;
        let mut e = load(&rom);
        assert_eq!(
            e.bus().input.keyboard_device(),
            Some(ExpansionDevice::SuborKeyboard)
        );
        assert!(e
            .bus()
            .input
            .matches_expansion_config(header, ExpansionDevice::Auto));
        write(&mut e, 0x4904, 9);
        assert_eq!(read(&mut e, 0x4906), 0xff);
        let mut keys = KeyboardState::default();
        for k in [Key::A, Key::Num1, Key::F10] {
            keys.set(k, true);
        }
        e.bus_mut().input.set_keyboard(keys);
        assert_eq!(
            read(&mut e, 0x4906),
            if mapper == 365 { 0xef } else { 0xfd }
        );
        write(&mut e, 0x4904, 5);
        write(&mut e, 0x4016, 5);
        write(&mut e, 0x4905, 255);
        let mut e = resume(&mut e, &rom);
        assert_eq!(e.bus().peek(0x4906), 0x9f);
        assert_eq!(read(&mut e, 0x4906), 0x9f);
        write(&mut e, 0x4904, 255);
        let mut e = resume(&mut e, &rom);
        assert_eq!(read(&mut e, 0x4906), 0xff);
        e.config.expansion_device = ExpansionDevice::None;
        e.reconnect_devices();
        assert!(!e.bus().input.has_keyboard());
        write(&mut e, 0x4904, 5);
        assert_eq!(read(&mut e, 0x4906), 255);
    }
}

#[test]
fn asder_all_windows_and_chr_ram_survive_reset_and_state() {
    let rom = image(365, 0);
    let mut e = load(&rom);
    for i in 0..4 {
        write(&mut e, 0x9ff0 + i, 2 * i as u8);
    }
    for i in 0..8 {
        write(&mut e, 0xbff0 + i, 7 - i as u8);
        e.cart_mut()
            .ppu_write(i * 1024 + 20, 48 + i as u8, &PpuBusCtx::default());
    }
    e.soft_reset();
    let mut e = resume(&mut e, &rom);
    for i in 0..4 {
        assert_eq!(read(&mut e, 0x8000 + i * 8192), [0, 2, 4, 7][i as usize]);
    }
    for i in 0..8 {
        assert_eq!(pattern(&mut e, i * 1024 + 20), 48 + i as u8);
    }
}

#[test]
fn littlecom_outer_banks_chr_ram_and_a12_irq_resume() {
    let rom = image(531, 0);
    let mut e = load(&rom);
    let ctx = PpuBusCtx::default();
    for (addr, v) in [
        (0x4c00, 32),
        (0x4c01, 64),
        (0x8000, 2),
        (0x8001, 7),
        (0xc000, 1),
        (0xc001, 0),
        (0xe001, 0),
    ] {
        write(&mut e, addr, v);
    }
    assert_eq!(read(&mut e, 0x4c03), 0);
    e.cart_mut().ppu_write(0x1000, 0x87, &ctx);
    e.cart_mut().ppu_clock(0x1000, &ctx);
    assert!(!e.cart().mapper.irq_line());
    let mut e = resume(&mut e, &rom);
    assert_eq!(read(&mut e, 0x8000), 32);
    assert_eq!(read(&mut e, 0xa000), 65);
    write(&mut e, 0x8000, 0x82);
    assert_eq!(pattern(&mut e, 0), 0x87);
    for _ in 0..16 {
        e.cart_mut().ppu_clock(0, &ctx);
    }
    e.cart_mut().ppu_clock(0x1000, &ctx);
    assert!(e.cart().mapper.irq_line());
    write(&mut e, 0xe000, 0);
    assert!(!e.cart().mapper.irq_line());
}

#[test]
fn ce_basic_tile_latch_ignores_attribute_and_debug_reads() {
    for sub in [0, 1] {
        let mut rom = image(560, sub);
        let font = &mut rom[16 + 65536..];
        // Tile $23, row 5, high six bits $21.
        font[0x1091d] = 0x75;
        font[0x123d] = 0x94;
        font[0x235] = 0x78;
        font[0x23d] = 0x3b;
        font[0x11d] = 0x5c;
        font[0x1011d] = 0x83;
        let mut e = load(&rom);
        let ctx = PpuBusCtx::default();
        e.poke_nametable(0x2002, 0x23);
        e.poke_nametable(0x2402, 0xa1);
        assert_eq!(e.cart_mut().read_nt(0x2002, &ctx), 0x23);
        e.cart_mut().read_nt(0x23c0, &ctx);
        e.peek_nametable(0x2003);
        let mut e = resume(&mut e, &rom);
        assert_eq!(e.peek_nametable(0x2802), 0x23);
        assert_eq!(e.peek_nametable(0x2402), 0xa1);
        assert_eq!(pattern(&mut e, 0x1235), if sub == 0 { 0x75 } else { 0x94 });
        assert_eq!(pattern(&mut e, 0x023d), if sub == 0 { 0x75 } else { 0 });
        e.poke_nametable(0x2c02, 0x61);
        e.cart_mut().read_nt(0x2002, &ctx);
        assert_eq!(pattern(&mut e, 0x0235), if sub == 0 { 0x75 } else { 0 });
        assert_eq!(pattern(&mut e, 0x023d), if sub == 0 { 0x75 } else { 0x94 });
        write(&mut e, 0xf123, 0);
        let mut e = resume(&mut e, &rom);
        assert_eq!(read(&mut e, 0x8000), 0);
        assert_eq!(pattern(&mut e, 0x235), if sub == 0 { 0x5c } else { 0x78 });
        assert_eq!(pattern(&mut e, 0x23d), if sub == 0 { 0x83 } else { 0x3b });
        e.soft_reset();
        assert_eq!(read(&mut e, 0x8000), 4);
    }
}

/// Use the original headers, including the ordinary pad IDs of both PC-95 dumps.
#[test]
#[ignore = "set TEST_MAPPER_SET to the local ROM set containing 365, 531 and 560"]
fn pc95_and_ce_basic_menu_keyboard_and_application_frames() {
    use yukines_core::rom::patcher::crc32;
    let root = std::path::PathBuf::from(std::env::var_os("TEST_MAPPER_SET").unwrap());
    for (mapper, payload, menu, app) in [
        (365, 0xb865_3298, 0x93fa_5d2e, 0x1ba9_bfc6),
        (531, 0xed48_85e0, 0x5ac8_ee1f, 0x304c_7de9),
        (560, 0xa66f_2708, 0x7981_d576, 0x7ed0_b005),
    ] {
        let rom = std::fs::read_dir(root.join(mapper.to_string()))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("nes"))
            })
            .map(|path| std::fs::read(path).unwrap())
            .find(|bytes| bytes.len() >= 16 && crc32(&[&bytes[16..]]) == payload)
            .unwrap_or_else(|| panic!("Missing ROM {payload:08X}"));
        let mut e = load(&rom);
        assert_eq!(e.cart().data.mapper_number, mapper);
        for frame in 1..=1100 {
            let mut keys = KeyboardState::default();
            match frame {
                410..=489 => keys.set(Key::Right, true),
                560..=573 => keys.set(Key::Up, true),
                640..=655 => keys.set(Key::Enter, true),
                730..=750 => keys.set(Key::Num1, true),
                830..=850 => keys.set(Key::D, true),
                960..=980 => keys.set(Key::Space, true),
                _ => {}
            }
            e.bus_mut().input.set_keyboard(keys);
            e.step_frame();
            if frame == 300 || frame == 1100 {
                let data: Vec<_> = e
                    .framebuffer()
                    .iter()
                    .flat_map(|p| p.to_le_bytes())
                    .collect();
                assert_eq!(
                    crc32(&[&data]),
                    if frame == 300 { menu } else { app },
                    "mapper {mapper} frame {frame}"
                );
            }
            if frame == 740 {
                e = resume(&mut e, &rom);
            }
        }
    }
}
