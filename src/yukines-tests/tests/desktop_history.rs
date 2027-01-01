use yukines_bridge::{BatteryMode, FrameInput, HostSession, KeyboardState, PointerInput};
use yukines_desktop::{
    config::Config,
    history::History,
    movie::{Movie, Sample},
    ui::{
        history_dialog as viewer,
        settings::{self, SettingsState},
    },
};
use yukines_tests::testrom_path;

fn machine(name: &str) -> HostSession {
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    host.load_file(&testrom_path(name).to_string_lossy())
        .unwrap();
    host
}

fn step(h: &mut HostSession, f: FrameInput) {
    h.apply_input(&f).unwrap();
    h.step_frame().unwrap();
    h.read_audio_stereo_frames().unwrap();
}

fn append(h: &mut HostSession, history: &mut History, i: usize) {
    let f = FrameInput {
        pad: [i as u8, (i * 5) as u8, 0, 0],
        ..Default::default()
    };
    history.before_frame(h).unwrap();
    step(h, f);
    history.after_frame(f, h.target_fps());
}

#[test]
fn seek_branch_and_clip_match_real_frames_across_checkpoints() {
    let mut h = machine("games/ny2011.nes");
    let mut history = History::default();
    let mut states = Vec::new();
    for i in 1..=641 {
        append(&mut h, &mut history, i);
        if [1, 6, 7, 596, 600, 601, 602, 603, 627, 641].contains(&i) {
            states.push((
                i,
                h.save_state().unwrap(),
                h.framebuffer().unwrap().to_vec(),
            ));
        }
    }
    let live = h.save_state().unwrap();
    for (at, expected, pixels) in &states {
        history
            .inspect(&mut h, *at, |host| {
                assert!(host.framebuffer().unwrap() == pixels, "pixels {at}");
                assert!(host.save_state().unwrap() == *expected, "state {at}");
                Ok(())
            })
            .unwrap();
        assert!(h.save_state().unwrap() == live);
        assert!(h.framebuffer().unwrap() == states[9].2);
        assert_eq!(history.len(), 641);
    }
    assert!(history.clip(&mut h, 0, 642).is_err());
    assert!(history.clip(&mut h, 10, 10).is_err());
    let clip = history.clip(&mut h, 595, 627).unwrap();
    assert_eq!(clip.frames.len(), 32);
    assert!(h.save_state().unwrap() == live);
    let bytes = clip.encode().unwrap();
    let mut player = machine("games/ny2011.nes");
    let loaded = Movie::decode(&player, &bytes).unwrap();
    loaded.start(&mut player).unwrap();
    for i in 0..loaded.frames.len() {
        let sample = loaded.frames.at(i).unwrap();
        assert_eq!(sample.input.pad[0], (596 + i) as u8);
        step(&mut player, sample.input);
    }
    assert!(player.save_state().unwrap() == states[8].1);
    assert_eq!(player.framebuffer().unwrap(), states[8].2);
    history.takeover(&mut h, 596).unwrap();
    assert!(h.save_state().unwrap() == states[3].1);
    assert_eq!(history.len(), 596);
    for i in 597..=641 {
        append(&mut h, &mut history, i);
    }
    assert!(h.save_state().unwrap() == live);
    history.takeover(&mut h, 601).unwrap();
    for i in 0..20 {
        append(&mut h, &mut history, i);
    }
    assert_eq!(history.len(), 621);
    let branch = history.clip(&mut h, 600, 621).unwrap();
    assert_eq!(branch.frames.at(0).unwrap().input.pad[0], 601u16 as u8);
    assert_eq!(branch.frames.at(1).unwrap().input.pad[0], 0);
}

#[test]
fn history_keeps_compressed_inputs_when_only_one_full_checkpoint_fits() {
    use yukines_tests::synthetic_rom::{build, Spec};

    let mut rom = build(Spec {
        chr_banks8k: 0,
        ..Default::default()
    });
    rom[11] = 12; // 256 KiB of mostly unchanged CHR RAM.
    rom[16..19].copy_from_slice(&[0x4c, 0x00, 0x80]);
    rom[16 + 0x3ffc..16 + 0x3ffe].copy_from_slice(&0x8000u16.to_le_bytes());
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    host.load_bytes(&rom, "large-ram.nes").unwrap();
    let checkpoint = host.save_replay().unwrap().len();
    assert!(checkpoint > 256 * 1024);
    let limit = checkpoint + checkpoint / 2;
    let mut history = History::new(30, limit);
    let mut expected = Vec::new();
    for i in 1..=72 {
        append(&mut host, &mut history, i);
        assert!(history.bytes() <= limit);
        if i == 37 {
            expected = host.save_replay().unwrap();
        }
    }
    assert_eq!(history.len(), 72);
    let inputs = history.clip(&mut host, 0, 72).unwrap().frames;
    assert_eq!(inputs.at(0).unwrap().input.pad[0], 1);
    assert_eq!(inputs.at(71).unwrap().input.pad[0], 72);
    history.takeover(&mut host, 37).unwrap();
    assert!(host.save_replay().unwrap() == expected);
    for i in 38..=72 {
        append(&mut host, &mut history, i);
        assert!(history.bytes() <= limit);
    }
    assert_eq!(history.len(), 72);
}

#[test]
fn history_retries_an_oversized_checkpoint_as_soon_as_flash_shrinks() {
    use yukines_core::{rom::SAV_MAGIC, savestate::StateWriter};
    use yukines_tests::synthetic_rom::{build, Spec};

    let mut rom = build(Spec {
        mapper: 342,
        prg_banks16k: 2,
        chr_banks8k: 0,
        battery: true,
        prg_ram_byte10: 0x90,
        ..Default::default()
    });
    rom[16..19].copy_from_slice(&[0x4c, 0x00, 0x80]);
    rom[16 + 32768 - 4..16 + 32768 - 2].copy_from_slice(&[0, 128]);
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    host.load_bytes(&rom, "flash.nes").unwrap();
    let small = host.export_battery_bytes().unwrap();
    let limit = host.save_replay().unwrap().len() + 64 * 1024;
    let mut history = History::new(30, limit);

    let mut full = StateWriter::new();
    full.write_u32(SAV_MAGIC);
    full.write_i32(3);
    full.write_sized_bytes(&[]);
    full.write_sized_bytes(&[]);
    full.write_sized_bytes(&vec![0; 1 + 128 * 1024]);
    host.import_battery_bytes(full.as_bytes()).unwrap();
    assert!(host.save_replay().unwrap().len() > limit);
    for i in 0..3 {
        history.before_frame(&host).unwrap();
        assert_eq!(history.bytes(), 0);
        let input = FrameInput::default();
        step(&mut host, input);
        history.after_frame(input, host.target_fps());
        assert_eq!(history.len(), 0, "oversized checkpoint {i}");
    }

    host.import_battery_bytes(&small).unwrap();
    append(&mut host, &mut history, 4);
    let expected = host.save_replay().unwrap();
    append(&mut host, &mut history, 5);
    assert_eq!(history.len(), 2);
    history.takeover(&mut host, 1).unwrap();
    assert!(host.save_replay().unwrap() == expected);
}

#[test]
fn budget_duration_and_disable_apply_to_one_history() {
    let mut h = machine("AccuracyCoin.nes");
    let mut history = History::new(1, 1 << 20);
    for i in 0..90 {
        append(&mut h, &mut history, i);
    }
    assert_eq!(history.len(), 60);
    let clip = history.clip(&mut h, 0, 60).unwrap();
    assert_eq!(clip.frames.at(0).unwrap().input.pad[0], 30);
    history.takeover(&mut h, 1).unwrap();
    assert_eq!(h.frame_count(), 31);
    let mut cfg = Config::default();
    cfg.set("HistorySeconds", 0);
    history.configure(&cfg, h.target_fps());
    append(&mut h, &mut history, 1);
    assert_eq!((history.len(), history.bytes()), (0, 0));
    let mut tiny = History::new(300, 100);
    append(&mut h, &mut tiny, 0);
    assert!(tiny.bytes() <= 100 && tiny.is_empty());
}

#[test]
fn movie_round_trip_keeps_peripheral_inputs_and_rejects_wrong_rom() {
    let h = machine("games/ny2011.nes");
    let mut m = Movie::new(&h, false).unwrap();
    let f = FrameInput {
        pad: [1, 2, 3, 4],
        snes_extra: [6, 12],
        mic_active: true,
        keyboard: KeyboardState::from_bits(u128::MAX - 53),
        mouse_dx: -8,
        mouse_dy: 999,
        mouse_left: true,
        mouse_right: false,
        pointer_x: 88,
        pointer_y: -1,
        pointer_trigger: true,
        pointer2: PointerInput {
            x: 231,
            y: 75,
            trigger: true,
        },
        family_trainer_bits: 0x4567,
    };
    m.frames.push(Sample {
        input: f,
        command: 0,
    });
    m.frames.push(Sample::default());
    m.frames.truncate(1);
    let mut bytes = m.encode().unwrap();
    let copy = Movie::decode(&h, &bytes).unwrap();
    assert_eq!(copy.frames.len(), 1);
    assert_eq!(copy.frames.at(0).unwrap().input, f);
    assert!(Movie::decode(&machine("AccuracyCoin.nes"), &bytes).is_err());
    bytes[16] ^= 1;
    assert!(Movie::decode(&h, &bytes).is_err());
    assert!(Movie::decode(&h, &bytes[..14]).is_err());
}

#[test]
fn fm2_text_uses_rldutsba_order_and_reset_commands() {
    let mut host = machine("games/ny2011.nes");
    let bytes=b"version 3\r\npalFlag 0\r\nport0 1\r\nport1 1\r\n|0|R..U...A|.LD.TSB.||\r\n|1|........|........||\r\n|2|........|........||\r\n";
    let m = Movie::decode(&host, bytes).unwrap();
    assert_eq!(m.frames.at(0).unwrap().input.pad, [0x91, 0x6e, 0, 0]);
    let copy = Movie::decode(&host, &m.encode().unwrap()).unwrap();
    copy.start(&mut host).unwrap();
    for i in 0..3 {
        let s = copy.frames.at(i).unwrap();
        assert_eq!(s.command, i as u8);
        s.prepare(&mut host).unwrap();
        step(&mut host, s.input);
    }
    assert_eq!(host.frame_count(), 1);
    for bad in [
        "binary 1",
        "port1 2",
        "savestate base64:x",
        "palFlag 1",
        "fourscore 1",
        "FDS 1",
    ] {
        assert!(Movie::decode(
            &host,
            format!("version 3\n{bad}\n|0|........|........||\n").as_bytes()
        )
        .is_err());
    }
    for row in [
        "|4|........|........||",
        "|0|....|........||",
        "|0|........|........|extra|",
    ] {
        assert!(Movie::decode(&host, format!("version 3\n{row}").as_bytes()).is_err());
    }
}

#[test]
fn fm2_zip_round_trip_preserves_plain_movie_and_rom_identity() {
    use std::io::{Cursor, Read};
    let dir = yukines_tests::TempDirGuard::new("fm2_zip");
    let host = machine("games/ny2011.nes");
    let mut movie = Movie::new(&host, true).unwrap();
    for i in 0..240 {
        movie.frames.push(Sample {
            command: u8::from(i == 17),
            input: FrameInput {
                pad: [0x81, 0x42, 0, 0],
                ..Default::default()
            },
        });
    }
    let plain = dir.join("plain.fm2");
    movie.save(&plain).unwrap();
    let text = std::fs::read(&plain).unwrap();
    assert_eq!(text, movie.encode().unwrap());
    for file in ["录像.01.ZIP", "录像.01.fm2.zip"] {
        let path = dir.join(file);
        movie.save(&path).unwrap();
        assert!(!dir.join("录像.01.fm2").exists());
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() < text.len());
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 1);
        let mut entry = archive.by_index(0).unwrap();
        assert_eq!(entry.name(), "录像.01.fm2");
        assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
        let mut unpacked = Vec::new();
        entry.read_to_end(&mut unpacked).unwrap();
        assert_eq!(unpacked, text);
        let replay = Movie::read(&host, &path).unwrap();
        assert!(replay.is_fm2() && !replay.unverified());
        assert_eq!(replay.encode().unwrap(), text);
        assert!(Movie::read(&machine("AccuracyCoin.nes"), &path).is_err());
    }
}

#[test]
fn fm2_zip_edits_preserve_other_entries_and_the_movie_path() {
    use std::io::{Read, Write};
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

    let dir = yukines_tests::TempDirGuard::new("fm2_zip_edit");
    let host = machine("games/ny2011.nes");
    let path = dir.join("session.zip");
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut archive = ZipWriter::new(std::fs::File::create(&path).unwrap());
    archive.set_comment("session notes").unwrap();
    archive.start_file("README.txt", options).unwrap();
    archive.write_all(b"keep this file").unwrap();
    archive.start_file("tas/run.FM2", options).unwrap();
    archive
        .write_all(b"version 3\n|0|R..U...A|.LD.TSB.||\n")
        .unwrap();
    archive.start_file("tas/data.bin", options).unwrap();
    archive.write_all(&[0, 255, 2]).unwrap();
    archive.finish().unwrap();

    let mut movie = Movie::read(&host, &path).unwrap();
    movie.frames.push(Sample::default());
    movie.save(&path).unwrap();
    let mut updated = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(updated.len(), 3);
    assert_eq!(updated.comment(), b"session notes");
    for (name, expected) in [
        ("README.txt", &b"keep this file"[..]),
        ("tas/data.bin", &[0, 255, 2]),
    ] {
        let mut entry = updated.by_name(name).unwrap();
        assert_eq!(entry.compression(), CompressionMethod::Stored);
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, expected);
    }
    assert!(updated.by_name("tas/run.FM2").is_ok());
    assert_eq!(Movie::read(&host, &path).unwrap().frames.len(), 2);
}

#[test]
fn fm2_zip_save_refuses_ambiguous_archive_without_replacing_it() {
    use std::io::{Cursor, Write};

    let dir = yukines_tests::TempDirGuard::new("fm2_zip_ambiguous");
    let host = machine("games/ny2011.nes");
    let path = dir.join("session.fm2");
    let mut movie = Movie::new(&host, true).unwrap();
    movie.frames.push(Sample::default());
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["first.fm2", "second.FM2"] {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(&movie.encode().unwrap()).unwrap();
    }
    let original = archive.finish().unwrap().into_inner();
    std::fs::write(&path, &original).unwrap();
    movie.frames.push(Sample::default());
    assert_eq!(
        movie.save(&path),
        Err(yukines_desktop::i18n::t("movie.zip_count"))
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn fm2_zip_checks_entry_count_integrity_and_size_before_playback() {
    use std::io::{Cursor, Write};
    use yukines_desktop::i18n::t;
    let host = machine("games/ny2011.nes");
    let text = b"version 3\n|0|R..U...A|.LD.TSB.||\n";
    let zip = |names: &[&str], data: &[u8]| {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for &name in names {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    };
    let external = zip(&["README.txt", "tas/run.FM2"], text);
    let movie = Movie::decode(&host, &external).unwrap();
    assert!(movie.unverified());
    assert_eq!(movie.frames.at(0).unwrap().input.pad, [0x91, 0x6e, 0, 0]);
    for names in [&["rom.nes"][..], &["a.fm2", "b.FM2"]] {
        assert_eq!(
            Movie::decode(&host, &zip(names, text)).err(),
            Some(t("movie.zip_count"))
        );
    }
    assert!(Movie::decode(&host, &zip(&["nested.fm2"], &external)).is_err());
    let mut duplicate = zip(&["a.fm2", "b.fm2"], text);
    for i in 0..=duplicate.len() - 5 {
        if &duplicate[i..i + 5] == b"b.fm2" {
            duplicate[i] = b'a';
        }
    }
    assert_eq!(
        Movie::decode(&host, &duplicate).err(),
        Some(t("movie.zip_count"))
    );
    let valid = zip(&["tas.fm2"], text);
    let central = valid.windows(4).position(|b| b == b"PK\x01\x02").unwrap();
    for (field, value) in [(16, 0u32), (24, 3), (24, u32::MAX - 1)] {
        // Tamper with the central directory CRC or declared uncompressed length.
        let mut corrupt = valid.clone();
        let offset = central + field;
        corrupt[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(Movie::decode(&host, &corrupt).is_err());
    }
}

#[test]
fn fm2_zip_command_follows_fm2_recording_availability() {
    use yukines_desktop::ui::menus::{ids, menu_item_state, MenuSnapshot};
    let mut snapshot = MenuSnapshot::default();
    let check = |snapshot: &MenuSnapshot, expected| {
        let items = menu_item_state(snapshot);
        // The single Record dialog owns FM2 now; only the ZIP FM2 entry stays in Tools.
        assert_eq!(items[&ids::MOVIE_FM2_ZIP].2, expected);
    };
    check(&snapshot, false);
    snapshot.has_media = true;
    check(&snapshot, true);
    snapshot.movie_active = true;
    check(&snapshot, false);
    snapshot.movie_active = false;
    snapshot.is_fds = true;
    check(&snapshot, false);
}

#[test]
fn composite_history_renders_the_destination_and_preserves_live_output() {
    let mut h = machine("games/ny2011.nes");
    h.set_live_config(yukines_bridge::LiveConfig {
        composite_mode: yukines_bridge::CompositeVideoMode::NtscComposite,
        composite_merge_fields: true,
        ..Default::default()
    })
    .unwrap();
    let mut history = History::default();
    for i in 0..120 {
        append(&mut h, &mut history, i);
    }
    let expected = h.frame_view().unwrap().pixels.to_vec();
    assert!(expected.len() > 256 * 240);
    let phases = h.composite_phases();
    let state = h.save_replay().unwrap();
    for i in 120..129 {
        append(&mut h, &mut history, i);
    }
    let live = h.frame_view().unwrap().pixels.to_vec();
    history
        .inspect(&mut h, 120, |host| {
            assert!(host.frame_view().unwrap().pixels == expected);
            assert_eq!(host.composite_phases(), phases);
            Ok(())
        })
        .unwrap();
    assert!(h.frame_view().unwrap().pixels == live);
    history.takeover(&mut h, 120).unwrap();
    assert!(h.frame_view().unwrap().pixels == expected);
    assert!(h.save_replay().unwrap() == state);
}

#[test]
fn preview_batches_stop_at_checkpoints_and_restore_the_live_output() {
    use yukines_desktop::video_frame::RgbaFrame;

    for composite in [false, true] {
        let mut h = machine("games/ny2011.nes");
        if composite {
            h.set_live_config(yukines_bridge::LiveConfig {
                composite_mode: yukines_bridge::CompositeVideoMode::NtscComposite,
                composite_merge_fields: true,
                ..Default::default()
            })
            .unwrap();
        }
        let mut history = History::default();
        let mut expected = Vec::new();
        for i in 0..21 {
            if i == 8 {
                h.reset_lag_count();
                history.split_next_frame();
            }
            append(&mut h, &mut history, i);
            expected.push(RgbaFrame::from(h.frame_view().unwrap()));
        }
        let live = h.save_replay().unwrap();
        let live_pixels = h.frame_view().unwrap().pixels.to_vec();
        let size = history.bytes();
        for (at, limit, count) in [
            (1, 10, 6), (3, 2, 2), (6, 6, 1), (7, 6, 2), (8, 6, 1),
            (9, 6, 6), (15, 6, 6), (19, 6, 2), (21, 6, 1),
        ] {
            let frames = history.preview_frames(&mut h, at, limit).unwrap();
            assert_eq!(frames.len(), count);
            for (frame, reference) in frames.iter().zip(&expected[at - 1..]) {
                assert_eq!(frame.size, reference.size);
                assert!(frame.pixels == reference.pixels, "preview at {at}");
            }
            assert!(h.save_replay().unwrap() == live);
            assert!(h.frame_view().unwrap().pixels == live_pixels);
            assert_eq!((history.len(), history.bytes()), (21, size));
        }
        assert!(history.preview_frames(&mut h, 0, 1).is_err());
        assert!(history.preview_frames(&mut h, 1, 0).is_err());
        assert!(history.preview_frames(&mut h, 22, 1).is_err());
        assert!(h.save_replay().unwrap() == live);
        assert!(h.frame_view().unwrap().pixels == live_pixels);
    }
}

#[test]
fn viewer_keeps_its_frame_clock_across_late_polls_without_skipping_after_a_stall() {
    use std::time::{Duration, Instant};

    for (fps, expected) in [(60.0988, 300), (50.007, 250)] {
        let mut v = viewer::Viewer::new(1000, fps, 0);
        assert_eq!(v.playback_delay(Instant::now()), None);
        v.button(viewer::PLAY);
        let start = Instant::now() + Duration::from_secs(1);
        assert!(v.tick_at(start));
        assert_eq!(v.position(), 2);
        let mut advanced = 0;
        for poll in 1..=2500 {
            let now = start + Duration::from_millis(poll * 2);
            if v.tick_at(now) {
                advanced += 1;
                assert_eq!(v.position(), 2 + advanced);
                assert!(!v.tick_at(now));
            }
        }
        assert_eq!(advanced, expected);

        let resume = start + Duration::from_secs(8);
        assert_eq!(v.playback_delay(resume), Some(Duration::ZERO));
        assert!(v.tick_at(resume));
        assert_eq!(v.position(), 3 + expected);
        let period = Duration::from_secs_f64(1.0 / fps);
        assert_eq!(v.playback_delay(resume), Some(period));
        assert_eq!(v.playback_delay(resume + period), Some(Duration::ZERO));
        assert!(!v.tick_at(resume + period - Duration::from_nanos(1)));
        assert!(v.tick_at(resume + period));
        assert_eq!(v.position(), 4 + expected);
        v.button(viewer::PLAY);
        assert_eq!(v.playback_delay(resume + period), None);
        assert!(!v.tick_at(resume + period * 2));
    }
}

#[test]
fn playing_viewer_drops_queued_images_on_pause_seek_or_error() {
    use std::sync::mpsc;
    use yukines_desktop::video_frame::RgbaFrame;

    let mut requested = Vec::new();
    let mut render = |viewer: &mut viewer::Viewer, generation: u8| {
        viewer.preview_frame(|at, count| {
            requested.push((at, count));
            let (tx, rx) = mpsc::sync_channel(1);
            let frames = (at..(at + count).min(15))
                .map(|i| RgbaFrame {
                    size: (1, 1),
                    pixels: [i as u8, generation, 0, 255].into(),
                })
                .collect();
            tx.send(Ok(frames)).unwrap();
            Ok(rx)
        })
    };
    let mut v = viewer::Viewer::new(14, 60.0, 0);
    v.button(viewer::PLAY);
    let start = std::time::Instant::now();
    for i in 1..=9 {
        if i > 1 {
            assert!(v.tick_at(start + std::time::Duration::from_millis(17 * i)));
        }
        assert_eq!(v.position(), i as usize);
        let image = render(&mut v, 1).unwrap();
        assert_eq!(image.pixels[..2], [i as u8, 1]);
    }
    v.button(viewer::PLAY);
    assert!(!v.playing);
    assert_eq!(render(&mut v, 2).unwrap().pixels[..2], [9, 2]);
    v.button(viewer::PLAY);
    assert_eq!(render(&mut v, 3).unwrap().pixels[..2], [9, 3]);
    v.seek(10);
    assert_eq!(render(&mut v, 4).unwrap().pixels[..2], [10, 4]);
    v.seek(12);
    assert!(v.preview_frame(|_, _| Ok(mpsc::channel().1)).is_err());
    assert_eq!(render(&mut v, 5).unwrap().pixels[..2], [12, 5]);
    assert_eq!(requested[..4], [(1, 2), (3, 6), (9, 6), (9, 1)]);
}

#[test]
fn history_can_rewind_past_thirty_seconds_and_evict_by_bytes() {
    let mut h = machine("AccuracyCoin.nes");
    let mut history = History::default();
    let mut limited = History::new(300, 100_000);
    for i in 0..1860 {
        limited.before_frame(&h).unwrap();
        append(&mut h, &mut history, i);
        let input = FrameInput {
            pad: [i as u8, (i * 5) as u8, 0, 0],
            ..Default::default()
        };
        limited.after_frame(input, h.target_fps());
        assert!(limited.bytes() <= 100_000);
    }
    assert!(limited.len() > 1 && limited.len() < history.len());
    let first = 1860 - limited.len();
    let tail = limited.clip(&mut h, 0, 2).unwrap();
    assert_eq!(tail.frames.at(0).unwrap().input.pad[0], first as u8);
    history.takeover(&mut h, 17).unwrap();
    assert_eq!(h.frame_count(), 17);
    assert_eq!(history.len(), 17);
}

#[test]
fn replay_preserves_pal_timing_and_random_power_cycle() {
    let mut h = HostSession::new();
    h.set_battery_mode(BatteryMode::HostManaged);
    h.set_boot_config(yukines_bridge::BootConfig {
        region_mode: 2,
        initial_ram_mode: 2,
        power_up_alignment: 1,
        ..Default::default()
    });
    h.load_file(&testrom_path("games/ny2011.nes").to_string_lossy())
        .unwrap();
    assert_eq!(h.machine(), Some(yukines_bridge::Machine::Pal));
    assert!(Movie::new(&h, true).is_err());
    let mut m = Movie::new(&h, false).unwrap();
    for i in 0..21 {
        let sample = Sample {
            command: if i == 9 { 2 } else { 0 },
            ..Default::default()
        };
        sample.prepare(&mut h).unwrap();
        step(&mut h, sample.input);
        m.frames.push(sample);
    }
    let expected = h.save_replay().unwrap();
    let movie = Movie::decode(&h, &m.encode().unwrap()).unwrap();
    movie.start(&mut h).unwrap();
    for i in 0..movie.frames.len() {
        let sample = movie.frames.at(i).unwrap();
        sample.prepare(&mut h).unwrap();
        step(&mut h, sample.input);
    }
    assert!(h.save_replay().unwrap() == expected);
}

#[test]
fn timeline_selection_and_settings_are_frame_exact() {
    let mut v = viewer::Viewer::new(108178, 60.0988, 0);
    v.seek(70000);
    v.button(viewer::IN);
    v.button(viewer::NEXT);
    v.button(viewer::OUT);
    assert_eq!((v.first, v.last), (70000, 70001));
    v.seek(5);
    v.button(viewer::OUT);
    assert_eq!((v.first, v.last), (5, 5));
    let mut state = SettingsState::new_with_devices(
        &Config::default(),
        false,
        None,
        std::env::temp_dir(),
        vec![],
    );
    assert_eq!(state.model.index_at(settings::ids::HISTORY_SECONDS, 0), 4);
    assert_eq!(state.model.index_at(settings::ids::HISTORY_LIMIT, 0), 2);
    state.model.set_index(settings::ids::HISTORY_SECONDS, 7);
    state.model.set_index(settings::ids::HISTORY_LIMIT, 3);
    state.apply().unwrap();
    assert_eq!(state.config.int("HistorySeconds", 0), 1800);
    assert_eq!(state.config.int("HistoryMemoryMiB", 0), 32);
}

#[test]
fn fm2_rfc4648_checksum_encoding_is_canonical() {
    use yukines_desktop::movie::{checksum, parse_checksum};
    for (raw, encoded) in [
        ([0; 16], "base64:AAAAAAAAAAAAAAAAAAAAAA=="),
        ([255; 16], "base64://///////////////////w=="),
        (*b"foobarfoobarfoob", "base64:Zm9vYmFyZm9vYmFyZm9vYg=="),
        ([0xfb; 16], "base64:+/v7+/v7+/v7+/v7+/v7+w=="),
    ] {
        assert_eq!(checksum(raw), encoded);
        assert_eq!(parse_checksum(encoded), Some(raw));
    }
}

#[test]
fn fm2_verifies_both_headers_before_power_on() {
    use yukines_desktop::i18n::t;
    let mut host = machine("games/ny2011.nes");
    step(&mut host, FrameInput::default());
    let live = host.save_replay().unwrap();
    let mut movie = Movie::new(&host, true).unwrap();
    movie.frames.push(Sample::default());
    let text = String::from_utf8(movie.encode().unwrap()).unwrap();
    let crc = format!(
        "comment YukiNES CRC32 {:08X}",
        host.cart_info().unwrap().rom_crc32
    );
    let md5 = text
        .lines()
        .find(|s| s.starts_with("romChecksum base64:"))
        .unwrap();
    assert!(text.contains(&format!("romFilename ny2011\n{md5}\n{crc}\n")));
    let make =
        |headers: &str| format!("version 3\nromFilename\n{headers}\n|0|........|........||\n");
    assert!(!Movie::decode(&host, text.as_bytes()).unwrap().unverified());
    for header in [md5, &crc, &format!("{md5}\n{md5}")] {
        let verified = Movie::decode(&host, make(header).as_bytes()).unwrap();
        assert!(!verified.unverified());
        assert_eq!(verified.warning(), None);
    }
    let unchecked = Movie::decode(&host, make("").as_bytes()).unwrap();
    assert!(unchecked.unverified());
    assert_eq!(unchecked.warning(), Some(t("movie.unverified")));
    let wrong = "romChecksum base64:AAAAAAAAAAAAAAAAAAAAAA==";
    let bad_crc = "comment YukiNES CRC32 00000000";
    for header in [
        wrong,
        bad_crc,
        &format!("{md5}\n{bad_crc}"),
        &format!("{md5}\n{wrong}"),
        &format!("{crc}\n{wrong}"),
    ] {
        let result = Movie::decode(&host, make(header).as_bytes()).and_then(|m| m.start(&mut host));
        assert_eq!(result, Err(t("movie.mismatch")));
    }
    for value in [
        "",
        "hex:AAAAAAAAAAAAAAAAAAAAAA==",
        "base64:AAA=",
        "base64:!AAAAAAAAAAAAAAAAAAAAA==",
        "base64:AAAAAAAAAAAAAAAAAAAAAA=",
        "base64:AAAAAAAAAAAAAAAAAAAAAA=A",
        "base64:AAAAAAAAAAAAAAAAAAAAAB==",
        "base64:AAAAAAAAAAAAAAAAAAAA-A==",
        "base64:AAAAAAAAAAAAAAAAAAAAAA===",
    ] {
        let header = format!("{crc}\nromChecksum {value}");
        let result = Movie::decode(&host, make(header.trim_end()).as_bytes())
            .and_then(|m| m.start(&mut host));
        assert_eq!(result, Err(t("movie.checksum_invalid")));
    }
    assert!(host.save_replay().unwrap() == live);
}

#[test]
fn fm2_unif_without_standard_identity_and_changed_host() {
    use yukines_desktop::i18n::t;
    let mut unif = vec![0; 32];
    unif[..4].copy_from_slice(b"UNIF");
    unif.extend(b"MAPR\x09\x00\x00\x00NES-MMC3 ");
    for id in [b"PRG0", b"PRG1"] {
        unif.extend(id);
        unif.extend(16384u32.to_le_bytes());
        unif.extend([0; 16384]);
    }
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    host.load_bytes(&unif, "game.unf").unwrap();
    assert_eq!(Movie::new(&host, true).err(), Some(t("movie.unsupported")));
    let external =
        b"version 3\nromChecksum base64:AAAAAAAAAAAAAAAAAAAAAA==\n|0|........|........||\n";
    assert_eq!(
        Movie::decode(&host, external).err(),
        Some(t("movie.mismatch"))
    );
    let m = Movie::new(&machine("games/ny2011.nes"), true).unwrap();
    let mut other = machine("AccuracyCoin.nes");
    step(&mut other, FrameInput::default());
    let before = other.save_replay().unwrap();
    assert_eq!(m.start(&mut other), Err(t("movie.mismatch")));
    assert!(other.save_replay().unwrap() == before);
}


#[test]
fn movie_save_ram_recording_round_trips_and_restores_sram() {
    use yukines_desktop::movie::MovieSource;

    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    let mut rom = vec![0u8; 16 + 16384];
    rom[..16].copy_from_slice(b"NES\x1a\x01\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00");
    host.load_bytes(&rom, "sram.nes").unwrap();
    assert!(host.has_save_ram());
    let mut sram = host.export_battery_bytes().unwrap();
    assert!(!sram.is_empty());
    // Keep the NSV1 header (magic, block count, sized-bytes length) intact.
    for (index, byte) in sram.iter_mut().skip(12).enumerate() {
        *byte = (index as u8).wrapping_mul(37).wrapping_add(11);
    }
    host.import_battery_bytes(&sram).unwrap();
    let mut blank = sram.clone();
    for byte in blank.iter_mut().skip(12) {
        *byte = 0;
    }

    // FM2 Save RAM recording writes a `saveram` field and restores it on play.
    let mut fm2 = Movie::create_recording(&mut host, true, MovieSource::SaveRam).unwrap();
    assert_eq!(fm2.source, MovieSource::SaveRam);
    fm2.frames.push(Sample::default());
    let text = String::from_utf8(fm2.encode().unwrap()).unwrap();
    assert!(text.contains("\nsaveram "), "{text}");
    assert!(!text.contains("\nsavestate "));
    host.import_battery_bytes(&blank).unwrap();
    let decoded = Movie::decode(&host, text.as_bytes()).unwrap();
    assert_eq!(decoded.source, MovieSource::SaveRam);
    assert_eq!(decoded.frames.len(), 1);
    decoded.start(&mut host).unwrap();
    assert_eq!(host.export_battery_bytes().unwrap(), sram);

    // YMV Save RAM recording resets the machine with SRAM still present.
    host.import_battery_bytes(&sram).unwrap();
    let mut ymv = Movie::create_recording(&mut host, false, MovieSource::SaveRam).unwrap();
    assert_eq!(ymv.source, MovieSource::SaveRam);
    ymv.frames.push(Sample::default());
    let bytes = ymv.encode().unwrap();
    host.import_battery_bytes(&blank).unwrap();
    let decoded = Movie::decode(&host, &bytes).unwrap();
    decoded.start(&mut host).unwrap();
    assert_eq!(host.export_battery_bytes().unwrap(), sram);

    // FM2 savestate recordings carry the starting state and report it.
    host.import_battery_bytes(&sram).unwrap();
    let mut state_movie =
        Movie::create_recording(&mut host, true, MovieSource::Savestate).unwrap();
    assert_eq!(state_movie.source, MovieSource::Savestate);
    state_movie.frames.push(Sample::default());
    let text = String::from_utf8(state_movie.encode().unwrap()).unwrap();
    assert!(text.contains("\nsavestate "), "{text}");
    let decoded = Movie::decode(&host, text.as_bytes()).unwrap();
    assert_eq!(decoded.source, MovieSource::Savestate);
}
