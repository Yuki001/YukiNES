//! Optional checks against externally supplied firmware and floppy images.
//! Only the emulator's normal inputs and removable media drive these workflows.
use super::{load, restore, Emulator, Key, KeyboardState};
use std::{fs, path::PathBuf};
use yukines_core::rom::patcher::crc32;

const V83: u32 = 0xa70fd0f3;
const V90: u32 = 0x6085fee8;
const V92: [u32; 2] = [0x2a1e4d89, 0x5c6ce13e];

fn sample(crc: u32, size: usize) -> Vec<u8> {
    let mut dirs = vec![PathBuf::from(
        std::env::var_os("YUXING_ROM_DIR").expect("set YUXING_ROM_DIR"),
    )];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() {
                let len = entry.metadata().unwrap().len() as usize;
                if len != size && len != size + 16 {
                    continue;
                }
                let bytes = fs::read(entry.path()).unwrap();
                if len != size && !bytes.starts_with(b"NES\x1a") {
                    continue;
                }
                let payload = &bytes[len - size..];
                if crc32(&[payload]) == crc {
                    return payload.to_vec();
                }
            }
        }
    }
    panic!("Missing Yuxing image with payload CRC32 {crc:08X}");
}

fn frames(e: &mut Emulator, n: usize, key: Option<Key>, dx: i32, dy: i32, click: bool) {
    let mut keys = KeyboardState::default();
    if let Some(key) = key {
        keys.set(key, true);
    }
    for f in 0..n {
        let input = &mut e.bus_mut().input;
        input.set_keyboard(keys);
        let (x, y) = if f == 0 { (dx, dy) } else { (0, 0) };
        input.set_mouse(x, y, click, false);
        e.step_frame();
    }
}

fn wait(e: &mut Emulator, n: usize) {
    frames(e, n, None, 0, 0, false);
}

fn mount(e: &mut Emulator, disk: &[u8], protected: bool) {
    let drive = e.cart_mut().mapper.floppy_mut().unwrap();
    drive.mount(disk, protected).unwrap();
}

fn press(e: &mut Emulator, key: Key, down: usize, up: usize) {
    frames(e, down, Some(key), 0, 0, false);
    wait(e, up);
}

fn screen(e: &Emulator, expected: u32) {
    let rgba: Vec<_> = e
        .framebuffer()
        .iter()
        .flat_map(|p| p.to_le_bytes())
        .collect();
    assert_eq!(
        crc32(&[&rgba]),
        expected,
        "ROM {:08X}, frame {}",
        e.cart().data.rom_crc32,
        e.frame_count()
    );
}

fn menu(rom: &[u8]) -> Emulator {
    let mut e = load(rom);
    wait(&mut e, 360);
    let d = e.cart().data.rom_crc32 == V83;
    screen(&e, if d { 0xa74aa0f5 } else { 0x9a890030 });
    press(&mut e, Key::Enter, 4, 70);
    screen(&e, if d { 0xb5b92cf8 } else { 0xcca7387f });
    e
}

#[test]
#[ignore = "set YUXING_ROM_DIR to the D V8.3, 98 V9.0 and both F V9.2 dumps"]
fn boot_to_menu_and_word_processor() {
    use yukines_bridge::FrameInput;
    use yukines_desktop::{app_session::AppSession, config::Config};
    let dir = yukines_tests::TempDirGuard::new("yuxing-boot");
    let config = Config::default();
    for (crc, expected) in [
        (V83, 0x1878001e),
        (V90, 0x1878001e),
        (V92[0], 0x6c5d1814),
        (V92[1], 0x6c5d1814),
    ] {
        let rom = sample(crc, 1024 * 1024);
        let mut e = menu(&rom);
        assert_eq!(e.cart().data.rom_crc32, crc);
        // Use a raw dump, the desktop's normal auto-detection and a menu
        // state from a different instance. Return to the core for reset.
        let path = dir.join("ROM.BIN");
        fs::write(&path, &rom).unwrap();
        let mut app = AppSession::with_save_dir(dir.path().to_owned());
        app.open_configured(path, &config.boot(dir.path()), &config, false)
            .unwrap();
        assert_eq!(app.host.cart_info().unwrap().mapper_number, 169);
        assert_eq!(app.media.has_mouse, crc != V83);
        assert!(app.host.has_keyboard());
        let drive = app.media.floppy.unwrap();
        assert_eq!(drive.unit, yukines_bridge::DriveUnit::A);
        assert!(!drive.inserted && !drive.has_disk);
        app.host.load_state(&e.save_state().unwrap()).unwrap();
        for frame in 0..103 {
            let mut input = FrameInput::default();
            input.keyboard.set(Key::Enter, frame < 4);
            app.host.apply_input(&input).unwrap();
            app.host.step_frame().unwrap();
        }
        e.load_state(&app.host.save_state().unwrap()).unwrap();
        // The framebuffer is a presentation buffer outside the save state.
        wait(&mut e, 1);
        screen(&e, expected);
        e.soft_reset();
        wait(&mut e, 120);
        screen(
            &e,
            if V92.contains(&crc) {
                0xcca7387f
            } else {
                0x24d7346a
            },
        );
    }
}

#[test]
#[ignore = "set YUXING_ROM_DIR to the D V8.3, 98 V9.0 and both F V9.2 dumps"]
fn firmware_diagnostics_check_memory_and_drive_interface() {
    let disk = blank_disk();
    for crc in [V83, V90, V92[0], V92[1]] {
        let mut e = menu(&sample(crc, 1024 * 1024));
        if crc == V83 {
            for _ in 0..4 {
                press(&mut e, Key::Down, 5, 16);
            }
            press(&mut e, Key::Right, 5, 16);
            press(&mut e, Key::Enter, 4, 140);
            screen(&e, 0x385bb189);
        } else {
            frames(&mut e, 12, None, 64, 20, false);
            frames(&mut e, 5, None, 0, 0, true);
            wait(&mut e, 140);
            screen(&e, 0x3aee0fb5);
        }
        mount(&mut e, &disk, true);
        if crc == V83 {
            press(&mut e, Key::Num1, 5, 690);
            screen(&e, 0xb4c3876c);
        } else {
            press(&mut e, Key::Num1, 5, 2340);
            screen(&e, 0xce9eb8dd);
        }
        assert!(!e.cart().mapper.floppy().unwrap().dirty());
    }
}

#[test]
#[ignore = "set YUXING_ROM_DIR to the 98 V9.0 dump"]
fn mouse_opens_disk_manager_and_draws_in_paint() {
    let rom = sample(V90, 1024 * 1024);
    let mut e = menu(&rom);
    let mut paint = restore(&mut e, &rom);
    frames(&mut e, 12, None, 64, -95, false);
    screen(&e, 0xd577136d);
    frames(&mut e, 5, None, 0, 0, true);
    wait(&mut e, 100);
    screen(&e, 0x2b4f778f);

    press(&mut paint, Key::Down, 5, 16);
    press(&mut paint, Key::Enter, 4, 100);
    frames(&mut paint, 20, None, 0, 0, true);
    wait(&mut paint, 60);
    frames(&mut paint, 9, None, -53, -68, false);
    frames(&mut paint, 5, None, 0, 0, true);
    wait(&mut paint, 160);
    screen(&paint, 0x1d70b2d8);
    frames(&mut paint, 10, None, -34, -30, false);
    screen(&paint, 0xd1e72219);
    frames(&mut paint, 5, None, 0, 0, true);
    wait(&mut paint, 100);
    screen(&paint, 0xcfddda4f);
}

fn blank_disk() -> Vec<u8> {
    let mut bytes = vec![0; 1440 * 1024];
    bytes[..11].copy_from_slice(b"\xeb\x3c\x90MSDOS5.0");
    // 512-byte sectors, 1 sector per cluster, 2 FATs, 224 root entries,
    // 2880 sectors, 9 sectors per FAT, 18 sectors per track, 2 heads.
    bytes[11..28].copy_from_slice(&[0, 2, 1, 1, 0, 2, 224, 0, 64, 11, 240, 9, 0, 18, 0, 2, 0]);
    bytes[38] = 0x29;
    bytes[43..62].copy_from_slice(b"NO NAME    FAT12   ");
    bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
    for pos in [512, 5120] {
        bytes[pos..pos + 3].copy_from_slice(&[0xf0, 0xff, 0xff]);
    }
    bytes
}

fn filename(e: &mut Emulator) {
    use Key::*;
    for key in [Y, U, K, I] {
        press(e, key, 5, 8);
    }
}

fn write_document(crc: u32) {
    use Key::*;
    let wps97 = V92.contains(&crc);
    let rom = sample(crc, 1024 * 1024);
    let mut e = menu(&rom);
    let blank = blank_disk();
    mount(&mut e, &blank, false);
    press(&mut e, Enter, 4, 100);
    let mut reader = restore(&mut e, &rom);
    press(&mut e, Enter, 4, 40);
    if !wps97 {
        press(&mut e, Num1, 5, 120);
    }
    filename(&mut e);
    press(&mut e, Enter, 5, if wps97 { 300 } else { 100 });
    press(&mut e, A, 5, 10);
    press(&mut e, B, 5, 10);
    screen(
        &e,
        match crc {
            V83 => 0x8a3c9ba1,
            V90 => 0x2cb01bfa,
            _ => 0x7a406bbd,
        },
    );
    press(&mut e, Backspace, 5, 15);
    screen(&e, if wps97 { 0x9e823fab } else { 0x71c401c4 });
    press(&mut e, C, 5, 10);
    if wps97 {
        screen(&e, 0x59a4ec22);
        press(&mut e, Esc, 5, 50);
        press(&mut e, Enter, 5, 500);
        screen(&e, 0x3eba70e0);
    } else {
        screen(&e, 0xa5f2e8b9);
        press(&mut e, Esc, 5, 40);
        press(&mut e, Enter, 5, 320);
        filename(&mut e);
        press(&mut e, Enter, 5, 380);
    }
    let drive = e.cart().mapper.floppy().unwrap();
    assert!(drive.dirty());
    let disk = drive.image();
    assert_eq!(&disk[..512], &blank[..512]);
    assert_eq!(&disk[512..517], &[0xf0, 0xff, 0xff, 0xff, 0x0f]);
    assert_eq!(&disk[512..5120], &disk[5120..9728]);
    let entry = &disk[19 * 512..][..32];
    if wps97 {
        assert_eq!(&entry[..11], b"YUKI       ");
        assert_eq!(&entry[26..], &[2, 0, 2, 0, 0, 0]);
        assert_eq!(&disk[33 * 512..][..2], b"ac");
    } else {
        assert_eq!(&entry[..11], b"YUKI    WPY");
        assert_eq!(&entry[26..], &[2, 0, 63, 0, 0, 0]);
        assert_eq!(&disk[33 * 512..][..5], b"\x02ac\r\0");
    }

    mount(&mut reader, disk, true);
    press(&mut reader, Enter, 4, 40);
    if wps97 {
        filename(&mut reader);
        press(&mut reader, Enter, 5, 420);
        screen(&reader, 0x4c3ba6d7);
    } else {
        press(&mut reader, Num2, 5, 482);
        screen(&reader, 0xb1e27466);
        press(&mut reader, Enter, 5, 430);
        screen(&reader, 0x5307bd75);
    }
    assert!(!reader.cart().mapper.floppy().unwrap().dirty());
}

#[test]
#[ignore = "set YUXING_ROM_DIR to the D V8.3 and 98 V9.0 dumps, FAT12 disk generated in memory"]
fn wps_edit_backspace_save_and_reopen_on_a_fresh_drive() {
    for crc in [V83, V90] {
        write_document(crc);
    }
}

#[test]
#[ignore = "set YUXING_ROM_DIR to both F V9.2 dumps, FAT12 disk generated in memory"]
fn wps97_edit_backspace_save_and_reopen_on_a_fresh_drive() {
    for crc in V92 {
        write_document(crc);
    }
}

#[test]
#[ignore = "set YUXING_ROM_DIR to the D V8.3 dump and Yuxing Debug disk"]
fn keyboard_quick_launch_from_floppy() {
    let mut e = menu(&sample(V83, 1024 * 1024));
    let disk = sample(0x9a49e0bd, 1440 * 1024);
    mount(&mut e, &disk, true);
    for _ in 0..5 {
        press(&mut e, Key::Down, 5, 16);
    }
    press(&mut e, Key::Right, 5, 16);
    screen(&e, 0xeb38845d);
    press(&mut e, Key::Enter, 4, 1000);
    screen(&e, 0x697189ba);
}

#[test]
#[ignore = "set YUXING_ROM_DIR to the 98 V9.0 dump and the typing tutor, Debug, WPS 97 and disk explorer images"]
fn quick_launch_from_floppy() {
    let rom = sample(V90, 1024 * 1024);
    let mut start = menu(&rom);
    for (crc, motion, hold, run, frame) in [
        (0x31ff3673, 12, 5, 630, 0xd7ee1406),
        (0x9a49e0bd, 17, 6, 925, 0x3f7545b2),
        (0x5e330047, 12, 5, 980, 0x6a6739ad),
        (0xdc685909, 12, 5, 980, 0x97b3c28d),
    ] {
        let mut e = restore(&mut start, &rom);
        let disk = sample(crc, 1440 * 1024);
        mount(&mut e, &disk, true);
        frames(&mut e, motion, None, 70, 60, false);
        frames(&mut e, hold, None, 0, 0, true);
        wait(&mut e, run);
        screen(&e, frame);
    }
}
