//! Board wiring, firmware boot, serial peripherals, speech and floppy I/O.
use yukines_core::{rom::ConsoleKind, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn image(mapper: u16, device: u8) -> Vec<u8> {
    let mut rom = build(Spec {
        mapper,
        prg_banks16k: 32,
        chr_banks8k: 0,
        nes2: true,
        ..Spec::default()
    });
    rom[15] = device;
    rom[16..19].copy_from_slice(&[0x4c, 0, 128]);
    rom[16 + 32762..16 + 32768].copy_from_slice(&[0, 128, 0, 128, 0, 128]);
    rom
}
fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(rom, "um.nes").unwrap();
    assert_eq!(e.cart().data.console_kind, ConsoleKind::Um6578);
    e
}
fn read(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}
fn write(e: &mut Emulator, addr: u16, v: u8) {
    e.bus_mut().cpu_write(addr, v, 0);
}
fn tick(e: &mut Emulator, n: usize) {
    for _ in 0..n {
        e.bus_mut().tick_cart();
    }
}
fn unlock(e: &mut Emulator) {
    write(e, 0x4031, 0x65);
    tick(e, 4);
    write(e, 0x4031, 0x76);
}
#[test]
fn board_wiring_and_dram() {
    for name in ["m600_abl", "m601_jungletac", "m602_sb2000"] {
        yukines_tests::nes2_spec::assert_case_passes("extended/um6578.json", name);
    }
    let mut e = load(&image(405, 1));
    write(&mut e, 0x4016, 0xfe);
    assert_eq!(read(&mut e, 0x4049), 0);
    write(&mut e, 0x4026, 0xff);
    e.set_buttons1(1);
    assert_eq!(read(&mut e, 0x4026), 0xff);
}

#[test]
fn cpu_cannot_reprogram_an_unfinished_transfer() {
    let mut rom = image(405, 1);
    // Two adjacent uploads without a polling loop, like the Bandai startup code.
    let mut program = Vec::new();
    let mut store = |reg, value| program.extend([0xa9, value, 0x8d, reg, 0x40]);
    for (source, dest) in [(0x81, 0x50), (0x82, 0x51)] {
        store(0x4b, source);
        store(0x4d, dest);
        store(0x4e, 255);
        store(0x48, 0xe0);
    }
    program.extend([0x4c, 40, 0x80]);
    rom[16..16 + program.len()].copy_from_slice(&program);
    rom[272..528].fill(0xab);
    rom[528..784].fill(0xcd);
    let mut e = load(&rom);
    for _ in 0..50 {
        e.step_cpu();
    }
    assert_eq!(e.cpu().pc, 0x8028);
    assert_ne!(read(&mut e, 0x4048) & 0x80, 0);
    let mut next = load(&rom);
    next.load_state(&e.save_state().unwrap()).unwrap();
    for _ in 0..520 {
        next.step_cpu();
    }
    for offset in 0..256 {
        assert_eq!(read(&mut next, 0x5000 + offset), 0xab);
        assert_eq!(read(&mut next, 0x5100 + offset), 0xcd);
    }
}

#[test]
fn high_prg_dma_resume_for_abl_and_jungletac() {
    for (mapper, reg, val) in [(600, 0x4016, 2), (601, 0x4026, 128)] {
        let mut rom = image(mapper, 1);
        rom.resize(16 + 0x200000, 0);
        rom[4] = 128;
        rom[16 + 0x100000] = 0x57;
        let mut e = load(&rom);
        write(&mut e, reg, val);
        write(&mut e, 0x404b, 128);
        write(&mut e, 0x404d, 0x50);
        write(&mut e, 0x4048, 0xa0);
        tick(&mut e, 1);
        let mut next = load(&rom);
        next.load_state(&e.save_state().unwrap()).unwrap();
        tick(&mut next, 1);
        assert_eq!(read(&mut next, 0x5000), 0x57);
        assert_eq!(read(&mut next, 0x8000), 0x57);
        assert_eq!(read(&mut next, 0x4048), 0x20);
    }
}

#[test]
fn sb2000_firmware_unlock_timeout_return_and_reset() {
    let raw = image(602, 0x41);
    let mut e = Emulator::new();
    e.load_rom_from_bytes(&raw[16..], "SB2000.BIN").unwrap();
    assert!(e.bus().input.has_mouse() && e.bus().input.has_keyboard());
    assert_eq!(e.cart().data.mapper_number, 602);
    assert_eq!(e.cart().data.chr.len(), 524288);
    write(&mut e, 0, 1);
    write(&mut e, 0x4031, 0x65);
    tick(&mut e, 10);
    write(&mut e, 0x4031, 0x76);
    assert_eq!(read(&mut e, 0x800), 1);
    write(&mut e, 0x4031, 0x65);
    let state = e.save_state().unwrap();
    tick(&mut e, 10);
    e.load_state(&state).unwrap();
    write(&mut e, 0x4031, 0x76);
    write(&mut e, 0x800, 2);
    assert_eq!(read(&mut e, 0), 1);
    write(&mut e, 0x4301, 0x55);
    assert_eq!(read(&mut e, 0x800), 1);
    unlock(&mut e);
    assert_eq!(read(&mut e, 0x800), 2);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x800), 1);
}

#[test]
fn sb2000_chr_bank_and_dram_dma() {
    let rom = image(602, 65);
    let mut e = load(&rom);
    let upload = |e: &mut Emulator, bank, v| {
        write(e, 0x4300, bank);
        write(e, 0x4040, 128);
        write(e, 0x8000, v);
        for (i, c) in [16, 0, 0x80, 0, 0x80, 0, 0].into_iter().enumerate() {
            write(e, 0x4049 + i as u16, c);
        }
        write(e, 0x4048, 0xc0);
        tick(e, 1);
    };
    let fetch = |e: &mut Emulator, bank| {
        write(e, 0x4300, bank);
        write(e, 0x2006, 0x80);
        write(e, 0x2006, 0);
        e.bus_mut().ppu.commit_pending_v();
        // The CPU cannot access PPUDATA twice within six PPU dots.
        for _ in 0..9 {
            e.bus_mut().tick_ppu();
        }
        read(e, 0x2007);
        for _ in 0..9 {
            e.bus_mut().tick_ppu();
        }
        read(e, 0x2007)
    };
    upload(&mut e, 0, 12);
    upload(&mut e, 15, 77);
    let mut next = load(&rom);
    next.load_state(&e.save_state().unwrap()).unwrap();
    assert_eq!(fetch(&mut next, 15), 77);
    assert_eq!(fetch(&mut next, 0), 12);
    assert_eq!(fetch(&mut next, 31), 77);
    assert_eq!(read(&mut next, 0x8000), 77);
}

fn mouse_byte(e: &mut Emulator, serial: bool) -> u8 {
    let bit = if serial { 64 } else { 32 };
    for _ in 0..70000 {
        tick(e, 1);
        if e.bus().peek(0x4033) & bit != 0 {
            assert!(e.bus().irq_line());
            let val = if serial {
                !read(e, 0x4024)
            } else {
                read(e, 0x4020)
            };
            write(e, 0x4032, 255);
            write(e, 0x4032, !bit);
            return val;
        }
    }
    panic!("mouse timeout")
}
#[test]
fn serial_mouse_pnp_and_signed_motion_survive_state() {
    let rom = image(602, 65);
    let mut e = load(&rom);
    write(&mut e, 0x4023, 0x82);
    assert_eq!(read(&mut e, 0x4023), 0x82);
    write(&mut e, 0x4032, 0xbf);
    write(&mut e, 0x4026, 0x82);
    assert_eq!(read(&mut e, 0x4026), 2);
    assert_eq!(mouse_byte(&mut e, true), 0x4d);
    tick(&mut e, 3900);
    let mut next = load(&rom);
    next.load_state(&e.save_state().unwrap()).unwrap();
    for m in [&mut e, &mut next] {
        assert_eq!(mouse_byte(m, true), 0x33);
        for _ in 0..27 {
            mouse_byte(m, true);
        }
        assert_eq!(mouse_byte(m, true), 9);
        m.bus_mut().input.set_mouse(-3, 7, true, false);
        for v in [0x63, 0x3d, 7, 0] {
            assert_eq!(mouse_byte(m, true), v);
        }
    }
}
#[test]
fn ps2_mouse_commands_remote_and_stream() {
    let rom = image(405, 66);
    let mut e = load(&rom);
    assert!(e.bus().input.has_mouse() && !e.bus().input.has_keyboard());
    write(&mut e, 0x4032, 0xdf);
    let send = |e: &mut Emulator, v| {
        write(e, 0x4021, v);
        write(e, 0x4022, 5);
        write(e, 0x4022, 0x85);
        tick(e, 1600);
        assert_eq!(read(e, 0x4033), 32);
        write(e, 0x4032, 255);
        write(e, 0x4032, 0xdf);
        write(e, 0x4022, 128);
        assert_eq!(mouse_byte(e, false), 0xfa);
    };
    send(&mut e, 255);
    for v in [170, 0] {
        assert_eq!(mouse_byte(&mut e, false), v);
    }
    send(&mut e, 0xf0);
    e.bus_mut().input.set_mouse(-9, 3, false, true);
    send(&mut e, 0xeb);
    for v in [0x3a, 247, 253] {
        assert_eq!(mouse_byte(&mut e, false), v);
    }
    send(&mut e, 0xea);
    send(&mut e, 0xf4);
    e.bus_mut().input.set_mouse(7, -8, true, false);
    let state = e.save_state().unwrap();
    let mut next = load(&rom);
    next.load_state(&state).unwrap();
    for v in [9, 7, 8] {
        assert_eq!(mouse_byte(&mut next, false), v);
    }
}

fn fdc(e: &mut Emulator, command: &[u8]) {
    for &v in command {
        assert_eq!(read(e, 0x4204) & 0xc0, 0x80);
        write(e, 0x4205, v);
        tick(e, 1);
    }
}
fn fifo(e: &mut Emulator) -> u8 {
    assert_eq!(read(e, 0x4204) & 0xc0, 0xc0);
    let v = read(e, 0x4205);
    tick(e, 1);
    v
}
#[test]
fn floppy_seek_sector_read_and_mid_transfer_resume() {
    let rom = image(602, 65);
    let mut e = load(&rom);
    let mut disk = vec![0; 720 * 1024];
    for i in 0..512 {
        disk[18 * 512 + i] = i as u8;
    }
    e.cart_mut()
        .mapper
        .floppy_mut()
        .unwrap()
        .mount(&disk, true)
        .unwrap();
    write(&mut e, 0x4032, 0xf7);
    fdc(&mut e, &[0x13, 0, 16, 0]);
    fdc(&mut e, &[0xf, 1, 1]);
    assert!(e.bus().irq_line());
    fdc(&mut e, &[8]);
    assert_eq!([fifo(&mut e), fifo(&mut e)], [0x21, 1]);
    fdc(&mut e, &[0x46, 1, 1, 0, 1, 2, 1, 27, 0xff]);
    assert_eq!(read(&mut e, 0x4033) & 8, 8);
    for i in 0..10 {
        assert_eq!(fifo(&mut e), i);
    }
    let mut next = load(&rom);
    next.load_state(&e.save_state().unwrap()).unwrap();
    for i in 10..512 {
        assert_eq!(next.bus().peek(0x4205), i as u8);
        assert_eq!(fifo(&mut next), i as u8);
    }
    for v in [0x41, 128, 0, 1, 0, 1, 2] {
        assert_eq!(fifo(&mut next), v);
    }
    assert_eq!(read(&mut next, 0x4204), 128);
    fdc(&mut next, &[5, 1, 1, 0, 1, 2, 1, 27, 0xff]);
    assert_eq!(fifo(&mut next), 0x41);
    assert_eq!(fifo(&mut next), 2);
}

#[test]
fn floppy_write_format_disk_change_and_bad_geometry() {
    let mut e = load(&image(602, 65));
    let drive = e.cart_mut().mapper.floppy_mut().unwrap();
    drive.mount(&vec![0; 1440 * 1024], false).unwrap();
    assert!(drive.mount(&[0; 8], false).is_err());
    assert_eq!(read(&mut e, 0x4207), 128);
    assert_eq!(read(&mut e, 0x4207), 0);
    fdc(&mut e, &[0x13, 0, 16, 0]);
    fdc(&mut e, &[5, 1, 0, 0, 1, 2, 1, 27, 0xff]);
    fdc(&mut e, &[0x69; 512]);
    for _ in 0..7 {
        fifo(&mut e);
    }
    fdc(&mut e, &[0x4d, 1, 2, 1, 27, 0xe5]);
    fdc(&mut e, &[0, 0, 2, 2]);
    assert_eq!(fifo(&mut e), 1);
    e.reset();
    let drive = e.cart().mapper.floppy().unwrap();
    assert!(drive.dirty());
    assert_eq!(&drive.image()[..512], &[0x69; 512]);
    assert_eq!(&drive.image()[512..1024], &[0xe5; 512]);
}

#[test]
fn sb2000_both_lpc_codecs_clock_audio_and_restore_filter() {
    let rom = image(602, 65);
    let level = |e: &Emulator| e.cart().mapper.expansion_audio_level(&e.cart().data);
    for (id, pitch_bits) in [(0x50u8, 7), (0xd0u8, 6)] {
        let mut e = load(&rom);
        assert_eq!(read(&mut e, 0x4302), 0);
        tick(&mut e, 37000);
        assert_eq!(read(&mut e, 0x4302), 0x80);
        let bits = format!("{id:08b}11011{}00001111", "0".repeat(pitch_bits));
        for byte in bits.as_bytes().chunks(8) {
            let value = byte
                .iter()
                .enumerate()
                .fold(0, |v, (i, b)| v | ((b - b'0') << i));
            write(&mut e, 0x4302, value);
        }
        tick(&mut e, 5000);
        assert_ne!(level(&e), 0.0);
        let mut next = load(&rom);
        next.load_state(&e.save_state().unwrap()).unwrap();
        for _ in 0..200 {
            tick(&mut e, 180);
            tick(&mut next, 180);
            assert_eq!(level(&e), level(&next));
        }
        assert_eq!(read(&mut next, 0x4302), 0x8f);
        write(&mut next, 0x4302, 0x0f);
        tick(&mut next, 5);
        assert_eq!(read(&mut next, 0x4302), 0x80);
    }
}

#[test]
fn database_preserves_extended_device_ids_and_desktop_drive_actions() {
    use yukines_desktop::ui::menus::{build_menu, collect_items, ids, MenuSnapshot};
    for (crc, device) in [
        (0xe07bd2c3, 65),
        (0x8d1678bc, 65),
        (0x465d5b5a, 66),
        (0x715d66ae, 66),
    ] {
        let header = yukines_core::rom::header_db::lookup_header(crc).unwrap();
        assert_eq!(header[15], device);
        let rom = yukines_core::rom::loader::parse_ines(&header, "db.nes").unwrap();
        assert_eq!(rom.input_device, device);
        assert_eq!(rom.mapper_number, if device == 65 { 602 } else { 405 });
    }
    let mut app = yukines_desktop::app_session::AppSession::new();
    app.host.load_bytes(&image(602, 0x41), "sb.nes").unwrap();
    for loaded in [false, true] {
        if loaded {
            app.host.mount_floppy(&vec![0; 720 * 1024], false).unwrap();
        }
        app.refresh();
        assert_eq!(app.media.floppy.unwrap().unit, yukines_bridge::DriveUnit::B);
        let snapshot = MenuSnapshot {
            has_media: true,
            floppy: app.media.floppy,
            ..Default::default()
        };
        let menu = build_menu(&snapshot, false);
        let entries = collect_items(&menu);
        for (id, enabled) in [
            (ids::YUXING_OPEN, false),
            (ids::SB_OPEN, true),
            (ids::SB_SAVE, loaded),
            (ids::SB_TOGGLE, loaded),
            (ids::SB_PROTECT, loaded),
        ] {
            assert!(entries.iter().any(|item| item.0 == id && item.3 == enabled));
        }
        // FDS remains a separate fixed submenu that stays disabled when running SB-2000.
        assert!(entries.iter().any(|item| item.0 == ids::FDS_EJECT && !item.3));
    }
}

/// Verify title and post-input frames without distributing commercial images.
/// The second pass uses the current NES 2.0 header on the same payload.
#[test]
#[ignore = "set UM6578_ROM_DIR to the directory containing the three legacy Mapper 405 dumps"]
fn legacy_and_current_headers_reach_the_same_games() {
    use yukines_core::rom::{header_db::lookup_header, patcher::crc32};
    let dir = std::env::var_os("UM6578_ROM_DIR").expect("set UM6578_ROM_DIR");
    let mut expected = std::collections::HashMap::from([
        // ABL Wik!d Joystick -> Space War
        (0xf16a_bf79, (0x4f72_8891, 0x711d_265e)),
        // Bandai Gamepad -> save file selection
        (0xe2fb_b532, (0x67d9_5baa, 0x86b5_d20b)),
        // dreamGEAR -> Move Fun
        (0x576d_6caf, (0x9513_39ab, 0xba3b_e1d6)),
    ]);
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("nes"))
        {
            continue;
        }
        let mut rom = std::fs::read(path).unwrap();
        if rom.len() < 16 {
            continue;
        }
        let id = crc32(&[&rom[16..]]);
        let Some((title, game)) = expected.remove(&id) else {
            continue;
        };
        for canonical in [false, true] {
            if canonical {
                rom[..16].copy_from_slice(&lookup_header(id).unwrap());
            }
            let mut e = load(&rom);
            for frame in 1..=1200 {
                e.set_buttons1(match frame {
                    301..=312 | 430..=438 => 1,
                    345..=354 | 500..=514 => 8,
                    380..=391 => 32,
                    _ => 0,
                });
                e.step_frame();
                if frame == 300 || frame == 1200 {
                    let data: Vec<_> = e
                        .framebuffer()
                        .iter()
                        .flat_map(|p| p.to_le_bytes())
                        .collect();
                    assert_eq!(
                        crc32(&[&data]),
                        if frame == 300 { title } else { game },
                        "ROM {id:08X}, frame {frame}, canonical={canonical}"
                    );
                }
                if frame == 510 {
                    let state = e.save_state().unwrap();
                    e = load(&rom);
                    e.load_state(&state).unwrap();
                }
            }
        }
    }
    assert!(
        expected.is_empty(),
        "missing payload CRCs: {:x?}",
        expected.keys()
    );
}
