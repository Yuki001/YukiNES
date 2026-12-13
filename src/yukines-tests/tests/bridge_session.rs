use std::io::Write;

use yukines_bridge::{BatteryMode, BootConfig, HostSession, MediaKind};
use yukines_core::ppu::Palette;
use yukines_core::rom::fds::{BIOS_SIZE, SIDE_SIZE};
use yukines_tests::synthetic_rom::{build, Spec};
use yukines_tests::TempDirGuard;

fn nrom() -> Vec<u8> {
    let mut rom = build(Spec {
        prg_banks16k: 2,
        nes2: false,
        ..Default::default()
    });
    let reset = 16 + 32768 - 4;
    rom[reset] = 0x00;
    rom[reset + 1] = 0x80;
    rom
}

fn fds_image() -> Vec<u8> {
    let mut data = vec![0u8; SIDE_SIZE + 16];
    data[0..4].copy_from_slice(b"FDS\x1a");
    data[4] = 1;
    data[16] = 1;
    data[17..31].copy_from_slice(b"*NINTENDO-HVC*");
    data[16 + 56] = 2;
    data[16 + 57] = 1;
    data[16 + 58] = 3;
    data[16 + 71] = 4;
    data[16 + 74] = 4;
    data
}

#[test]
fn lifecycle_unload_and_not_loaded_errors() {
    let mut session = HostSession::new();
    assert!(session.step_frame().is_err());
    session.load_bytes(&nrom(), "memory.nes").unwrap();
    assert!(session.is_loaded());
    session.soft_reset().unwrap();
    session.reset().unwrap();
    session.unload();
    assert!(!session.is_loaded());
    assert_eq!(MediaKind::None, session.media_kind());
    assert!(session.save_state().is_err());
}

#[test]
fn palette_and_live_config_survive_load_reset_and_state() {
    let mut session = HostSession::new();
    let colors = [0x0011_2233; 64];
    session.set_palette(Palette::from_colors(colors));
    session.load_bytes(&nrom(), "memory.nes").unwrap();
    for _ in 0..2 {
        session.step_frame().unwrap();
    }
    assert!(session
        .framebuffer()
        .unwrap()
        .iter()
        .all(|pixel| *pixel == 0xFF11_2233));

    session.reset().unwrap();
    for _ in 0..2 {
        session.step_frame().unwrap();
    }
    assert!(session
        .framebuffer()
        .unwrap()
        .iter()
        .all(|pixel| *pixel == 0xFF11_2233));

    let state = session.save_state().unwrap();
    session.load_state(&state).unwrap();
    for _ in 0..2 {
        session.step_frame().unwrap();
    }
    assert!(session
        .framebuffer()
        .unwrap()
        .iter()
        .all(|pixel| *pixel == 0xFF11_2233));

    session.load_bytes(&nrom(), "other.nes").unwrap();
    for _ in 0..2 {
        session.step_frame().unwrap();
    }
    assert!(session
        .framebuffer()
        .unwrap()
        .iter()
        .all(|pixel| *pixel == 0xFF11_2233));
}

#[test]
fn memory_load_dispatches_nes_zip_and_nsf() {
    let rom = nrom();
    let mut session = HostSession::new();
    session.load_bytes(&rom, "memory.nes").unwrap();
    assert_eq!(MediaKind::Cartridge, session.media_kind());

    let cursor = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(cursor);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("game.nes", options).unwrap();
    zip.write_all(&rom).unwrap();
    let zipped = zip.finish().unwrap().into_inner();
    session.load_bytes(&zipped, "memory.zip").unwrap();
    assert_eq!(MediaKind::Cartridge, session.media_kind());

    let mut nsf = vec![0u8; 0x80];
    nsf[0..5].copy_from_slice(b"NESM\x1a");
    nsf[5] = 1;
    nsf[6] = 1;
    nsf[7] = 1;
    nsf[8] = 0x00;
    nsf[9] = 0x80;
    nsf[10] = 0x00;
    nsf[11] = 0x80;
    nsf[12] = 0x03;
    nsf[13] = 0x80;
    session.load_bytes(&nsf, "music.nsf").unwrap();
    assert_eq!(MediaKind::Nsf, session.media_kind());
    assert_eq!(1, session.nsf_info().unwrap().total_songs);
}

#[test]
fn memory_load_dispatches_fds_with_system_bios() {
    let dir = TempDirGuard::new("bridge_fds");
    std::fs::write(dir.join("disksys.rom"), vec![0u8; BIOS_SIZE]).unwrap();
    let mut session = HostSession::new();
    let mut boot = BootConfig::default();
    boot.bios.system_dir = dir.path().to_string_lossy().into_owned();
    session.set_boot_config(boot);
    session.load_bytes(&fds_image(), "disk.fds").unwrap();
    assert_eq!(MediaKind::Fds, session.media_kind());
    let status = session.fds_status().unwrap();
    assert_eq!(1, status.side_count);
    assert!(!status.write_protected);
}

#[test]
fn host_managed_battery_never_reads_or_writes_sav() {
    let dir = TempDirGuard::new("bridge_battery");
    let path = dir.join("battery.nes");
    let save = dir.join("battery.sav");
    let rom = build(Spec {
        prg_banks16k: 2,
        battery: true,
        nes2: false,
        ..Default::default()
    });
    std::fs::write(&path, rom).unwrap();
    std::fs::write(&save, vec![0xA5; 0x2000]).unwrap();

    let mut session = HostSession::new();
    session.set_battery_mode(BatteryMode::HostManaged);
    session.load_file(&path.to_string_lossy()).unwrap();
    assert!(session
        .direct_save_ram()
        .unwrap()
        .iter()
        .all(|byte| *byte == 0));
    session.direct_save_ram_mut().unwrap()[0] = 0x5A;
    let exported = session.export_battery_bytes().unwrap();
    assert!(!exported.is_empty());
    session.reset().unwrap();
    session.unload();
    assert_eq!(vec![0xA5; 0x2000], std::fs::read(save).unwrap());
}

#[test]
fn mono_audio_expands_to_interleaved_stereo() {
    let mut session = HostSession::new();
    session.load_bytes(&nrom(), "memory.nes").unwrap();
    session.step_frame().unwrap();
    let samples = session.read_audio_stereo_frames().unwrap();
    assert!(!samples.is_empty());
    assert_eq!(0, samples.len() % 2);
    assert!(samples.chunks_exact(2).all(|frame| frame[0] == frame[1]));
}

#[test]
fn direct_battery_only_exposes_stable_live_nonvolatile_work_ram() {
    for (mapper, sub, ram, chr, direct) in [
        (1, 0, 0x77, 7, Some(8192)),
        (4, 1, 0x40, 7, None),
        (5, 0, 0x77, 7, None),
        (30, 0, 0, 9, None),
        (168, 0, 0, 0x99, None),
        (176, 1, 0x70, 7, None),
        (513, 0, 0, 0x90, None),
        (595, 0, 0, 7, None),
        (682, 0, 0x90, 7, None),
    ] {
        let mut rom = build(Spec {
            mapper,
            submapper: sub,
            prg_banks16k: 32,
            chr_banks8k: 0,
            battery: true,
            prg_ram_byte10: ram,
            ..Spec::default()
        });
        rom[11] = chr;
        let mut session = HostSession::new();
        session.set_battery_mode(BatteryMode::HostManaged);
        session.load_bytes(&rom, "mixed.nes").unwrap();
        assert!(session.has_save_ram());
        assert_eq!(
            session.has_direct_save_ram(),
            direct.is_some(),
            "mapper {mapper}"
        );
        assert_eq!(session.direct_save_ram().map(<[u8]>::len), direct);
        assert_eq!(session.direct_save_ram_mut().map(|v| v.len()), direct);
        let before = session.export_battery_bytes().unwrap();
        assert!(!before.is_empty());
        if let Some(ram) = session.direct_save_ram_mut() {
            ram[0] = 0x3c;
            let data = session.export_battery_bytes().unwrap();
            assert_ne!(data, before);
            session.reset().unwrap();
            assert_eq!(session.direct_save_ram().unwrap()[0], 0x3c);
        }
        session.import_battery_bytes(&before).unwrap();
        assert_eq!(session.export_battery_bytes().unwrap(), before);
    }
}
