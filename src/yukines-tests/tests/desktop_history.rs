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
