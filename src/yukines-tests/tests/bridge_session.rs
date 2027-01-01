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
fn unchanged_battery_flush_keeps_the_file_and_repairs_external_changes() {
    use std::fs;
    use std::time::{Duration, SystemTime};

    let dir = TempDirGuard::new("unchanged-battery");
    let path = dir.join("battery.nes");
    let save = dir.join("battery.sav");
    let mut rom = nrom();
    rom[6] |= 2;
    let mut host = HostSession::new();
    host.load_bytes(&rom, &path.to_string_lossy()).unwrap();
    host.save_battery_disk().unwrap();
    let original = fs::read(&save).unwrap();
    let marker = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&save)
        .unwrap()
        .set_modified(marker)
        .unwrap();
    let modified = fs::metadata(&save).unwrap().modified().unwrap();
    host.save_battery_disk().unwrap();
    assert_eq!(fs::metadata(&save).unwrap().modified().unwrap(), modified);

    let mut corrupt = original.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&save, corrupt).unwrap();
    host.save_battery_disk().unwrap();
    assert_eq!(fs::read(&save).unwrap(), original);
    fs::remove_file(&save).unwrap();
    host.save_battery_disk().unwrap();
    assert_eq!(fs::read(&save).unwrap(), original);
    host.direct_save_ram_mut().unwrap()[0] ^= 1;
    host.save_battery_disk().unwrap();
    assert_ne!(fs::read(&save).unwrap(), original);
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
        let mut shared = vec![0xee; before.len()];
        let storage = shared.as_ptr();
        session.export_battery_bytes_into(&mut shared).unwrap();
        assert_eq!(shared.capacity(), before.len());
        assert_eq!(shared.as_ptr(), storage);
        assert!(shared == before);
        if let Some(ram) = session.direct_save_ram_mut() {
            ram[0] = 0x3c;
            let data = session.export_battery_bytes().unwrap();
            assert_ne!(data, before);
            session.reset().unwrap();
            assert_eq!(session.direct_save_ram().unwrap()[0], 0x3c);
        }
        session.import_battery_bytes(&before).unwrap();
        assert_eq!(session.export_battery_bytes().unwrap(), before);
        session.load_bytes(&nrom(), "nosave.nes").unwrap();
        session.export_battery_bytes_into(&mut shared).unwrap();
        assert!(shared.is_empty());
        assert_eq!(shared.as_ptr(), storage);
    }
}

fn nrom_program(code: &[u8]) -> Vec<u8> {
    let mut rom = nrom();
    rom[16..16 + code.len()].copy_from_slice(code);
    rom
}

#[test]
fn lag_counter_tracks_input_polls_and_survives_state_replay_and_run_ahead() {
    // JMP $8000 (never polls $4016/$4017) -> every completed frame is a lag frame.
    let idle = nrom_program(&[0x4C, 0x00, 0x80]);
    let mut session = HostSession::new();
    session.load_bytes(&idle, "idle.nes").unwrap();
    assert_eq!(session.lag_count(), 0);
    assert!(!session.last_frame_lagged());
    for i in 1..=5 {
        session.step_frame().unwrap();
        assert_eq!(session.frame_count(), i);
        assert_eq!(session.lag_count(), i as u64);
        assert!(session.last_frame_lagged());
    }

    // Run-ahead speculation must not mutate the live lag counter.
    let mut live = session.live_config().clone();
    live.run_ahead_frames = 2;
    session.set_live_config(live).unwrap();
    assert!(session.compute_run_ahead(true).unwrap());
    assert_eq!(session.lag_count(), 5);
    assert!(session.last_frame_lagged());

    // Save states and replays both preserve lag state across resets and loads.
    let saved_state = session.save_state().unwrap();
    let saved_replay = session.save_replay().unwrap();

    // Soft reset keeps cumulative lag; manual reset clears it; power cycle clears it.
    session.soft_reset().unwrap();
    assert_eq!(session.lag_count(), 5);
    session.reset_lag_count();
    assert_eq!(session.lag_count(), 0);
    session.step_frame().unwrap();
    assert_eq!(session.lag_count(), 1);

    session.load_state(&saved_state).unwrap();
    assert_eq!(session.lag_count(), 5);
    assert!(session.last_frame_lagged());

    session.reset().unwrap();
    assert_eq!(session.lag_count(), 0);
    assert!(!session.last_frame_lagged());

    session.load_replay(&saved_replay).unwrap();
    assert_eq!(session.lag_count(), 5);
    assert!(session.last_frame_lagged());

    // Legacy state buffers without a lag trailer still load cleanly and reset lag.
    let mut raw_state = Vec::new();
    session.save_state_into(&mut raw_state).unwrap();
    session.load_state(&raw_state).unwrap();
    assert_eq!(session.lag_count(), 0);
    assert!(!session.last_frame_lagged());

    // LDA $4016; JMP $8000 -> polls input every frame, zero lag frames.
    let polling = nrom_program(&[0xAD, 0x16, 0x40, 0x4C, 0x00, 0x80]);
    session.load_bytes(&polling, "polling.nes").unwrap();
    for i in 1..=5 {
        session.step_frame().unwrap();
        assert_eq!(session.frame_count(), i);
        assert_eq!(session.lag_count(), 0);
        assert!(!session.last_frame_lagged());
    }

    // LDA $4017; JMP $8000 -> polling port 2 alone also counts as an input poll.
    let poll_p2 = nrom_program(&[0xAD, 0x17, 0x40, 0x4C, 0x00, 0x80]);
    session.load_bytes(&poll_p2, "poll_p2.nes").unwrap();
    session.step_frame().unwrap();
    assert_eq!(session.lag_count(), 0);
    assert!(!session.last_frame_lagged());

    // STA $4016; JMP $8000 -> strobe writes without reads still count as lag.
    let write_only = nrom_program(&[0x8D, 0x16, 0x40, 0x4C, 0x00, 0x80]);
    session.load_bytes(&write_only, "write_only.nes").unwrap();
    session.step_frame().unwrap();
    assert_eq!(session.lag_count(), 1);
    assert!(session.last_frame_lagged());
}

#[test]
fn save_state_raw_wram_ending_with_lag_magic_loads_losslessly() {
    let mut rom = nrom_program(&[0x4C, 0x00, 0x80]);
    rom[6] |= 2; // Battery-backed WRAM so NROM serializes WRAM at the end of cartridge state.
    let mut emu = yukines_core::Emulator::new();
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(&rom, "decoy.nes").unwrap();

    // Fill the final 17 bytes of WRAM with a payload that mimics a lag trailer.
    let decoy = [
        b'L', b'A', b'G', b'C', 1, 0, 0, 0, 0, 0, 0, 0, 1, b'L', b'A', b'G', b'C',
    ];
    let wram_len = emu.cart().data.wram.len();
    assert!(wram_len >= decoy.len());
    emu.cart_mut().data.wram[wram_len - decoy.len()..].copy_from_slice(&decoy);

    let mut raw = Vec::new();
    emu.save_state_into(&mut raw).unwrap();
    emu.cart_mut().data.wram.fill(0);

    // Loading the raw save state must restore WRAM verbatim without stripping the decoy bytes.
    emu.load_state(&raw).unwrap();
    assert_eq!(
        &emu.cart().data.wram[wram_len - decoy.len()..],
        &decoy,
        "raw WRAM bytes matching LAGC must never be mistaken for a lag trailer"
    );
    assert_eq!(emu.lag_count(), 0);

    // Corrupt lag flags appended to a valid state must be rejected rather than silently ignored.
    let mut corrupt = raw.clone();
    corrupt.extend_from_slice(b"LAGC");
    corrupt.extend_from_slice(&7u64.to_le_bytes());
    corrupt.push(0x80); // invalid flags bit
    assert!(emu.load_state(&corrupt).is_err());

    // Replay checkpoints omit the lag block at default (0, false, false), include it when
    // non-default, and reject invalid flags.
    let mut replay_zero = Vec::new();
    emu.save_replay_into(&mut replay_zero).unwrap();
    assert_ne!(&replay_zero[replay_zero.len() - 17..replay_zero.len() - 13], b"LAGC");
    emu.step_frame();
    assert_eq!(emu.lag_count(), 1);
    let mut replay_lag = Vec::new();
    emu.save_replay_into(&mut replay_lag).unwrap();
    assert_eq!(&replay_lag[replay_lag.len() - 17..replay_lag.len() - 13], b"LAGC");

    let mut bad_replay = replay_lag.clone();
    let flags_pos = bad_replay.len() - 5; // 4-byte state_len + 1-byte flags
    bad_replay[flags_pos] = 0x80;
    assert!(emu.load_replay(&bad_replay).is_err());
}

#[test]
fn rejected_state_and_replay_preserve_machine_battery_and_lag() {
    let mut rom = nrom_program(&[0x4c, 0, 0x80]);
    rom[6] |= 2;
    let mut session = HostSession::new();
    session.set_battery_mode(BatteryMode::HostManaged);
    session.load_bytes(&rom, "rollback.nes").unwrap();
    session.direct_save_ram_mut().unwrap().fill(0x31);
    session.step_frame().unwrap();
    let mut state = session.save_state().unwrap();
    let mut replay = session.save_replay().unwrap();
    assert_eq!(&state[state.len() - 13..state.len() - 9], b"LAGC");
    *state.last_mut().unwrap() = 0x80;
    let flags = replay.len() - 5;
    replay[flags] = 0x80;

    session.step_frame().unwrap();
    session.direct_save_ram_mut().unwrap().fill(0xa7);
    session.system_ram_mut().unwrap()[42] = 0x53;
    let before = session.save_replay().unwrap();
    let battery = session.export_battery_bytes().unwrap();
    let live = session.save_state().unwrap();
    let pixels = session.frame_view().unwrap().pixels.to_vec();
    for (bytes, is_replay) in [
        (&state[..], false),
        (&state[..state.len() - 14], false),
        (&state[..state.len() - 10], false),
        (&state[..state.len() - 1], false),
        (&replay[..], true),
    ] {
        let result = if is_replay {
            session.load_replay(bytes)
        } else {
            session.load_state(bytes)
        };
        assert!(result.is_err());
        assert_eq!(session.lag_count(), 2);
        assert!(session.last_frame_lagged());
        assert!(session.direct_save_ram().unwrap().iter().all(|&b| b == 0xa7));
        assert_eq!(session.export_battery_bytes().unwrap(), battery);
        assert_eq!(session.save_state().unwrap(), live);
        assert_eq!(session.save_replay().unwrap(), before);
        assert_eq!(session.frame_view().unwrap().pixels, pixels);
    }
}

#[test]
fn dma_peek_and_step_cpu_follow_exact_lag_frame_rules() {
    let idle = nrom_program(&[0x4C, 0x00, 0x80]);
    let mut emu = yukines_core::Emulator::new();
    emu.load_rom_from_bytes(&idle, "idle.nes").unwrap();

    // Debugger peek and DMA bus fetch must not cancel lag.
    let _ = emu.bus().peek_cpu(0x4016, 0);
    let _ = emu.bus_mut().dma_fetch(0x4016, 0);
    assert_eq!(emu.lag_count(), 0);

    // Stepping instruction-by-instruction via MachineCore::step_cpu must settle
    // the lag counter at the exact PPU frame boundary.
    let start_frame = emu.frame_count();
    while emu.frame_count() == start_frame {
        emu.machine.as_mut().unwrap().step_cpu();
    }
    assert_eq!(emu.lag_count(), 1);
    assert!(emu.last_frame_lagged());
}
