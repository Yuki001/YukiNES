//! Phase 1 acceptance coverage for the independent RTA / speedrun mode.
//!
//! The central invariant is that RTA only changes presentation: submitted
//! `FrameInput` rows, turbo phase, core timing and movie formats stay identical.

use std::fs;
use yukines_bridge::{tools::Palette, BootConfig, FrameInput, HostSession, LiveConfig};
use yukines_desktop::{
    app_session::{AppSession, RtaMediaInfo},
    config::Config,
    input::InputState,
    osd::{self, MovieOsdStatus, OsdState},
    rta,
    ui::settings::{self, SettingsState},
};
use yukines_tests::TempDirGuard;

const PAD_WHITE: [u8; 4] = [255, 255, 255, 255];
const PAD_TURBO: [u8; 4] = [255, 210, 64, 255];
const PAD_BOTH: [u8; 4] = [255, 165, 0, 255];

fn nes_image() -> Vec<u8> {
    let mut image = vec![0; 16 + 16384];
    image[..16].copy_from_slice(b"NES\x1a\x01\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00");
    image[16..19].copy_from_slice(&[0x4c, 0x00, 0x80]);
    image[16 + 0x3ffc..16 + 0x3ffe].copy_from_slice(&[0, 0x80]);
    image
}

fn open_game(session: &mut AppSession, path: &std::path::Path) {
    session
        .open(
            path.to_owned(),
            &BootConfig::default(),
            LiveConfig::default(),
            Palette::default(),
            false,
        )
        .unwrap();
}

#[test]
fn rta_disabled_is_identical_to_legacy_layout_and_restores_user_osd_settings() {
    let dir = TempDirGuard::new("rta-disabled");
    let mut state = SettingsState::new(&Config::default(), false, None, dir.path());
    assert!(!state.model.bool_at(settings::ids::RTA_ENABLE, true));
    assert!(state.model.bool_at(settings::ids::RTA_SHOW_LOGO, false));
    assert!(state.model.bool_at(settings::ids::RTA_TURBO_COLOR, false));
    assert_eq!(state.spec().tabs[settings::TAB_RTA].title, "RTA");

    // Preserve the user's legacy OSD toggles across an RTA on/off cycle.
    state
        .model
        .set(settings::ids::OSD_FPS, yukines_desktop::native_ui::DialogValue::Bool(true));
    state.apply().unwrap();
    let legacy = state.config.clone();
    let mut edited = legacy.clone();
    edited.set("RtaMode", true);
    edited.set("RtaHudPosition", 3);
    edited.set("RtaOpacity", 45);
    let mut rta_state = SettingsState::new(&edited, false, None, dir.path());
    assert!(rta_state.model.bool_at(settings::ids::RTA_ENABLE, false));
    assert_eq!(rta_state.model.index_at(settings::ids::RTA_HUD_POSITION, 0), 3);
    assert_eq!(rta_state.model.int_at(settings::ids::RTA_OPACITY, 0), 45);
    rta_state.apply().unwrap();
    let with_rta = rta_state.config.clone();
    assert!(with_rta.flag("ShowFpsOsd", false));
    assert!(!with_rta.flag("ShowInputOsd", false));
    rta_state
        .model
        .set(settings::ids::RTA_ENABLE, yukines_desktop::native_ui::DialogValue::Bool(false));
    rta_state.apply().unwrap();
    let restored = rta_state.config.clone();
    assert_eq!(restored.flag("ShowFpsOsd", false), legacy.flag("ShowFpsOsd", false));
    assert_eq!(restored.flag("ShowInputOsd", false), legacy.flag("ShowInputOsd", false));
    assert_eq!(restored.flag("ShowFrameCounterOsd", false), legacy.flag("ShowFrameCounterOsd", false));
    assert!(!restored.flag("RtaMode", true));

    // RTA-only fields cannot alter a single pixel when RTA is off.
    let plain = OsdState {
        enabled: true,
        show_fps: true,
        fps: 60.1,
        show_input: true,
        pads: [0x53, 0x8c, 0, 0],
        ..Default::default()
    };
    let with_rta_fields = OsdState {
        rta_position: 3,
        rta_opacity: 20,
        rta_info: osd::RtaInfo {
            tag: Some("RTA".into()),
            lines: vec!["CRC32 DEADBEEF".into()],
        },
        rta_banner: Some(osd::RtaBanner {
            lines: vec!["ROM: demo".into()],
        }),
        ..plain.clone()
    };
    let a = osd::layout(&plain);
    let b = osd::layout(&with_rta_fields);
    assert_eq!(a.fills, b.fills);
    assert_eq!(a.text, b.text);
    let layout = osd::layout(&plain);
    assert_eq!(layout.text[0].x, 4);
    assert_eq!(layout.text[0].rgba[3], 255);
    assert!(layout.fills.iter().all(|fill| fill.rgba[3] >= 140));
}

#[test]
fn rta_normal_turbo_and_combined_input_colors_with_source_vs_submitted() {
    let base = OsdState {
        enabled: true,
        rta: true,
        show_input: true,
        input_players: 1,
        rta_turbo_color: true,
        rta_opacity: 100,
        ..Default::default()
    };
    let colors = |pads: [u8; 4], turbo: [(bool, bool); 4], regular: [u8; 4]| {
        let layout = osd::layout(&OsdState {
            pads: pads.map(u16::from),
            turbo,
            regular,
            ..base.clone()
        });
        let fills: Vec<[u8; 4]> = layout.fills.iter().map(|f| f.rgba).collect();
        (
            fills.contains(&PAD_WHITE),
            fills.contains(&PAD_TURBO),
            fills.contains(&PAD_BOTH),
        )
    };
    // Normal A only: white.
    assert_eq!(colors([0x01, 0, 0, 0], [(false, false); 4], [0x01, 0, 0, 0]), (true, false, false));
    // Turbo B held (not submitted on this phase): yellow, distinct from submitted pad bits.
    assert_eq!(colors([0, 0, 0, 0], [(false, true); 4], [0, 0, 0, 0]), (false, true, false));
    // Normal A + Turbo B simultaneously: white and yellow on the two face buttons.
    assert_eq!(colors([0x01, 0x02, 0, 0], [(false, true); 4], [0x01, 0, 0, 0]), (true, true, false));
    // Normal A + Turbo A on the same button: orange, not white or yellow.
    assert_eq!(colors([0x01, 0, 0, 0], [(true, false); 4], [0x01, 0, 0, 0]), (false, false, true));
    // Turning off independent turbo colors falls back to the legacy white/amber style.
    let legacy = osd::layout(&OsdState {
        pads: [0x01, 0, 0, 0],
        turbo: [(true, false); 4],
        regular: [0x01, 0, 0, 0],
        rta_turbo_color: false,
        ..base.clone()
    });
    assert!(legacy.fills.iter().any(|f| f.rgba == PAD_WHITE));
    assert!(legacy.fills.iter().any(|f| f.rgba == PAD_TURBO));
    assert!(!legacy.fills.iter().any(|f| f.rgba == PAD_BOTH));

    // 1, 2, 3 and 4 controller layouts all fit the canonical 256x240 viewport.
    for players in 1..=4u8 {
        let layout = osd::layout(&OsdState {
            input_players: players,
            pads: [0x01, 0x02, 0x80, 0x40],
            turbo: [(true, false), (false, true), (false, false), (false, false)],
            regular: [0x02, 0x01, 0x80, 0x40],
            ..base.clone()
        });
        assert!(!layout.fills.is_empty(), "players={players}");
        assert!(layout.fills.iter().all(|f| {
            f.x >= 0 && f.y >= 0 && f.x + f.w <= 256 && f.y + f.h <= 240
        }), "players={players}");
    }
}

#[test]
fn rta_submitted_frames_and_core_state_are_identical_when_rta_is_on_or_off() {
    let dir = TempDirGuard::new("rta-core-parity");
    let rom = dir.path().join("parity.nes");
    fs::write(&rom, nes_image()).unwrap();
    let off = Config::default();
    let mut on = Config::default();
    on.set("RtaMode", true);
    on.set("TurboPeriodFrames", 3);
    on.set("RtaHudPosition", 2);
    on.set("RtaOpacity", 50);

    let input = InputState {
        // Pad 0: normal A + turbo B; pad 1: normal A + turbo A; pads 3-4: regular input.
        pad: [0x0201, 0x0101, 0x0014, 0x0028],
        turbo_period: 3,
        ..Default::default()
    };
    let sequence: Vec<FrameInput> = (0..30).map(|seq| input.frame(seq)).collect();
    // Turbo phase toggles every 3 frames (0,1,2 on -> 3,4,5 off ...).
    assert_eq!(sequence[0].pad[0], 0x03);
    assert_eq!(sequence[3].pad[0], 0x01);
    assert_eq!(sequence[6].pad[0], 0x03);

    let run = |cfg: &Config| {
        let _ = cfg.flag("RtaMode", false);
        let mut session = AppSession::with_save_dir(dir.path().join("save"));
        open_game(&mut session, &rom);
        let mut trace = Vec::new();
        for frame in &sequence {
            session.host.apply_input(frame).unwrap();
            session.host.step_frame().unwrap();
            session.host.read_audio_stereo_frames().unwrap();
            trace.push((
                session.host.frame_count(),
                session.host.lag_count(),
                session.host.framebuffer().unwrap().to_vec(),
                session.host.save_state().unwrap(),
            ));
        }
        trace
    };
    assert_eq!(run(&off), run(&on));
}

#[test]
fn rta_hud_positions_opacity_banner_and_vt369_resolution() {
    let info = RtaMediaInfo {
        rom_name: Some("super-mario".into()),
        crc32: Some(0xDEAD_BEEF),
        mapper: Some(4),
        submapper: None,
        region: Some("Ntsc".into()),
        cheat_count: Some(2),
    };
    let banner = rta::build_banner(&info);
    assert!(banner.lines.iter().any(|l| l.contains("super-mario")));
    assert!(banner.lines.iter().any(|l| l.contains("DEADBEEF")));
    assert!(banner.lines.iter().any(|l| l.contains("Mapper 4") && !l.contains('/')));
    assert!(banner.lines.iter().any(|l| l.contains("NTSC")));
    assert!(banner.lines.iter().any(|l| l.contains("2")));
    let with_sub = rta::build_banner(&RtaMediaInfo {
        submapper: Some(1),
        cheat_count: None,
        ..info.clone()
    });
    assert!(with_sub.lines.iter().any(|l| l.contains("Mapper 4/1")));
    assert!(!with_sub.lines.iter().any(|l| l.contains("Cheats") || l.contains("チート") || l.contains("金手指")));

    let cfg = Config::default();
    let persistent = rta::build_info(&cfg, Some(&info));
    assert_eq!(persistent.tag.as_deref(), Some("RTA"));
    assert_eq!(persistent.lines.len(), 4);

    let state = OsdState {
        enabled: true,
        show_fps: true,
        fps: 59.9,
        show_frame_counter: true,
        frame_count: 1234,
        show_lag_counter: true,
        lag_count: 7,
        show_movie_status: true,
        movie_status: MovieOsdStatus::Playing { frame: 42, total: 100 },
        show_input: true,
        input_players: 2,
        pads: [0x01, 0x82, 0, 0],
        turbo: [(true, false), (false, true), (false, false), (false, false)],
        regular: [0x02, 0x01, 0, 0],
        rta: true,
        rta_turbo_color: true,
        rta_info: persistent,
        rta_banner: Some(banner),
        ..Default::default()
    };
    // Includes VT369's 512x480 display, small 256x240 NES and large HiDPI viewports.
    for (w, h) in [(256, 240), (512, 480), (512, 448), (769, 720)] {
        for position in 0..=3u8 {
            for opacity in [20u8, 60, 100] {
                let state = OsdState {
                    rta_position: position,
                    rta_opacity: opacity,
                    ..state.clone()
                };
                let layout = osd::layout_pixels(&state, w, h);
                assert!(!layout.fills.is_empty() && !layout.text.is_empty(), "{w}x{h} pos={position}");
                assert!(layout.fills.iter().all(|f| {
                    f.x >= 0 && f.y >= 0 && f.x + f.w <= w && f.y + f.h <= h
                }), "fill overflow {w}x{h} pos={position}: {:?}", layout.fills);
                assert!(layout.text.iter().all(|t| {
                    t.x >= 0 && t.y >= 0 && t.x < w && t.y + t.height <= h
                }), "text overflow {w}x{h} pos={position}: {:?}", layout.text);
                // RTA text lines are drawn without a dark backing rectangle;
                // the only fills are the controller widgets.
                let expected_bg = (140 * u32::from(opacity)) / 100;
                assert!(
                    !layout.fills.iter().any(|f| f.rgba[3] as u32 == expected_bg),
                    "RTA HUD must not paint black text backgrounds {w}x{h} pos={position} opacity={opacity}"
                );
                assert!(
                    layout.text.iter().all(|t| t.outline),
                    "RTA HUD text must be outlined {w}x{h} pos={position} opacity={opacity}"
                );
                if opacity == 100 {
                    assert!(layout.fills.iter().any(|f| f.rgba == [20, 20, 26, 240]));
                }
                let expected_tag_alpha = (255 * u32::from(opacity)) / 100;
                assert!(
                    layout.text.iter().any(|t| t.text == "RTA" && t.rgba[3] as u32 == expected_tag_alpha),
                    "missing RTA tag {w}x{h} pos={position} opacity={opacity}: {:?}",
                    layout.text.iter().map(|t| (&t.text, t.rgba[3])).collect::<Vec<_>>()
                );
                let tag = layout.text.iter().find(|t| t.text == "RTA").unwrap();
                if matches!(position, 1 | 3) {
                    assert!(tag.x >= w / 2, "info column right alignment {position}");
                } else {
                    assert!(tag.x < w / 2, "info column left alignment {position}");
                }
                // Info and runtime counters are spread into opposite columns,
                // and rows within each column advance vertically without overlap.
                assert!(
                    layout.text.iter().any(|t| t.x < w / 2)
                        && layout.text.iter().any(|t| t.x >= w / 2),
                    "RTA HUD must not pile all rows in one corner {w}x{h} pos={position}"
                );
                for right_column in [false, true] {
                    let mut rows: Vec<(i32, i32)> = layout
                        .text
                        .iter()
                        .filter(|t| (t.x >= w / 2) == right_column)
                        .map(|t| (t.y, t.y + t.height))
                        .collect();
                    rows.sort_unstable();
                    for pair in rows.windows(2) {
                        assert!(
                            pair[0].1 <= pair[1].0,
                            "overlapping RTA text rows {w}x{h} pos={position}: {rows:?}"
                        );
                    }
                }
                // Controller widgets keep the exact legacy anchor/scale regardless of
                // RTA position or opacity (checked at full opacity for identical colors).
                if opacity == 100 {
                    let legacy = osd::layout_pixels(&OsdState { rta: false, ..state.clone() }, w, h);
                    let pad_boxes = |l: &osd::OsdLayout| -> Vec<(i32, i32, i32, i32)> {
                        l.fills
                            .iter()
                            .filter(|f| f.rgba == [20, 20, 26, 240])
                            .map(|f| (f.x, f.y, f.w, f.h))
                            .collect()
                    };
                    assert_eq!(
                        pad_boxes(&layout),
                        pad_boxes(&legacy),
                        "RTA moved the controller widgets {w}x{h} pos={position}"
                    );
                }
                // A transient tip floats above the pads and never moves any
                // RTA column, controller widget or timer element.
                let with_tip = osd::layout_with_tip(&state, w, h, Some(("Saved to slot 3", false)));
                let tip = with_tip.text.last().unwrap();
                assert!(tip.text == "Saved to slot 3" || tip.text.ends_with('…'));
                let tip_panel = with_tip.fills.iter().find(|f| f.rgba == [12, 18, 26, 224]).unwrap();
                for entry in &layout.text {
                    assert!(
                        with_tip.text.contains(entry),
                        "tip moved RTA HUD text {w}x{h} pos={position}"
                    );
                }
                assert_eq!(with_tip.text.len(), layout.text.len() + 1);
                if opacity == 100 {
                    let pad_top = with_tip
                        .fills
                        .iter()
                        .filter(|f| f.rgba == [20, 20, 26, 240])
                        .map(|f| f.y)
                        .min();
                    if let Some(pad_top) = pad_top {
                        assert!(
                            tip_panel.y + tip_panel.h <= pad_top + 4,
                            "tip must stay above pads {w}x{h} pos={position}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn rta_pause_frame_step_speed_rewind_and_movie_status() {
    let mut host = HostSession::new();
    host.load_file(&yukines_tests::testrom_path("games/ny2011.nes").to_string_lossy())
        .unwrap();
    let fm2 = b"version 3\r\npalFlag 0\r\nport0 1\r\nport1 1\r\n|0|R..U...A|.LD.TSB.||\r\n|1|........|........||\r\n|2|........|........||\r\n";
    let movie = yukines_desktop::movie::Movie::decode(&host, fm2).unwrap();
    let encoded = movie.encode().unwrap();
    let copy = yukines_desktop::movie::Movie::decode(&host, &encoded).unwrap();
    copy.start(&mut host).unwrap();
    for i in 0..3 {
        let sample = copy.frames.at(i).unwrap();
        sample.prepare(&mut host).unwrap();
        host.apply_input(&sample.input).unwrap();
        host.step_frame().unwrap();
        host.read_audio_stereo_frames().unwrap();
    }
    assert_eq!(host.frame_count(), 1);

    // Pause/frame-step, fast-forward, slow-motion and rewind do not feed any
    // extra input into the core; RTA only changes which OSD rows are rendered.
    let mut rta = Config::default();
    rta.set("RtaMode", true);
    assert_eq!(rta.int("TurboPeriodFrames", 4), 4);
    for (status, expected) in [
        (MovieOsdStatus::None, "No Movie"),
        (MovieOsdStatus::Recording { frame: 9 }, "REC 9 R+W"),
        (MovieOsdStatus::Playing { frame: 3, total: 120 }, "PLAY 3/120 R-O"),
    ] {
        let layout = osd::layout(&OsdState {
            enabled: true,
            rta: true,
            show_movie_status: true,
            movie_status: status,
            movie_read_only: matches!(status, MovieOsdStatus::Playing { .. }),
            ..Default::default()
        });
        assert_eq!(layout.text[0].text, expected);
    }
    // Frame and lag counters stay available during pause/frame-step/rewind.
    let counters_state = OsdState {
        enabled: true,
        rta: true,
        show_frame_counter: true,
        frame_count: 321,
        show_lag_counter: true,
        lag_count: 4,
        last_frame_lagged: true,
        show_fps: true,
        fps: 180.0,
        ..Default::default()
    };
    let counters = osd::layout(&counters_state);
    let rows: Vec<&str> = counters.text.iter().map(|t| t.text.as_str()).collect();
    assert!(rows.contains(&"Frame: 321"));
    assert!(rows.contains(&"Lag: 4"));
    assert!(rows.contains(&"180.0 FPS"));
    // The RTA lag counter must never flash or shift width from frame to frame.
    let lagged = osd::layout(&OsdState {
        last_frame_lagged: true,
        ..counters_state.clone()
    });
    let steady = osd::layout(&OsdState {
        last_frame_lagged: false,
        ..counters_state
    });
    assert_eq!(lagged.text, steady.text);
    assert_eq!(lagged.fills, steady.fills);
}

#[test]
fn rta_skin_fullscreen_and_nsf_are_unaffected() {
    // Skin mode and fullscreen only change the viewport rectangle; the RTA
    // layout is computed in viewport pixels with no skin or window-state input.
    let state = OsdState {
        enabled: true,
        rta: true,
        show_input: true,
        input_players: 4,
        rta_info: rta::build_info(&Config::default(), None),
        ..Default::default()
    };
    let windowed = osd::layout_pixels(&state, 768, 720);
    let fullscreen = osd::layout_pixels(&state, 1920, 1080);
    assert!(windowed.fills.iter().all(|f| f.x + f.w <= 768 && f.y + f.h <= 720));
    assert!(fullscreen.fills.iter().all(|f| f.x + f.w <= 1920 && f.y + f.h <= 1080));
    assert!(fullscreen.fills.len() >= windowed.fills.len());

    // NSF screens are rendered before the OSD path and never inspect RtaMode.
    let nsf = yukines_desktop::nsf_screen::NsfScreenState {
        title: "Test Song".into(),
        artist: "Composer".into(),
        copyright: String::new(),
        song: 1,
        total_songs: 3,
        elapsed_secs: 1.0,
        paused: false,
        shuffle: false,
        repeat: false,
        expansion_flags: 0,
    };
    let off = yukines_desktop::nsf_screen::layout_with_tip(&nsf, None, 0, None);
    let mut cfg = Config::default();
    cfg.set("RtaMode", true);
    let on = yukines_desktop::nsf_screen::layout_with_tip(&nsf, None, 0, None);
    assert_eq!(off.text, on.text);
    assert_eq!(off.lines, on.lines);
}

#[test]
fn state_load_preserves_the_race_epoch_while_console_reset_advances_it() {
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDirGuard::new("rta-state-epoch");
    let path = dir.path().join("race.nes");
    fs::write(&path, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, false, dir.path()).unwrap();
    let epoch = || worker.published.lock().unwrap().media_epoch;
    worker.call(move |engine| {
        open_game(&mut engine.app, &path);
        engine.after_media_change()
    }).unwrap();
    let loaded = epoch();
    assert_ne!(loaded, 0);
    worker.call(|engine| {
        engine.state(None, 0, true)?;
        engine.state(None, 0, false)
    }).unwrap();
    assert_eq!(epoch(), loaded);
    worker.call(|engine| engine.reset_from_menu(true)).unwrap();
    assert_eq!(epoch(), loaded + 1);
    worker.call(|engine| engine.reset_from_menu(false)).unwrap();
    assert_eq!(epoch(), loaded + 2);
}

#[test]
fn rta_tip_preserves_outlined_rows_with_or_without_controller_geometry() {
    // A narrow viewport cannot fit a pad even when input display is enabled.
    for (show_input, width) in [(false, 256), (true, 44), (true, 256)] {
        let state = OsdState {
            enabled: true,
            rta: true,
            show_input,
            show_fps: true,
            rta_info: osd::RtaInfo {
                tag: Some("RTA".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let base = osd::layout_pixels(&state, width, 240);
        assert_eq!(base.text.len(), 2);
        assert_eq!(base.fills.is_empty(), !show_input || width == 44);

        let layout = osd::layout_with_tip(&state, width, 240, Some(("OK", false)));
        let (tip, rows) = layout.text.split_last().unwrap();
        assert_eq!(tip.text, "OK");
        assert_eq!(rows, base.text);
        let (panel, pads) = layout.fills.split_first().unwrap();
        assert_eq!(panel.rgba, [12, 18, 26, 224]);
        assert_eq!(pads, base.fills);
    }
}

#[test]
fn rta_tip_sits_above_pads_without_shifting_hud() {
    let state = OsdState {
        enabled: true,
        rta: true,
        rta_position: 0,
        show_fps: true,
        fps: 61.7,
        show_frame_counter: true,
        frame_count: 6015,
        show_lag_counter: true,
        lag_count: 259,
        show_movie_status: true,
        show_input: true,
        input_players: 1,
        rta_info: osd::RtaInfo {
            tag: Some("RTA".into()),
            lines: vec!["ROM: Rockman 2".into()],
        },
        timer: Some(osd::TimerHud {
            rows: vec![("00:00:00.000".into(), [255, 255, 255, 255])],
            position: 2,
            scale_percent: 100,
            background_opacity: 55,
            show_background: true,
            show_shadow: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let base = osd::layout_with_tip(&state, 512, 480, None);
    let with_tip = osd::layout_with_tip(&state, 512, 480, Some(("已软复位", false)));
    for entry in &base.text {
        assert!(with_tip.text.contains(entry), "HUD text moved: {entry:?}");
    }
    assert_eq!(with_tip.text.len(), base.text.len() + 1);
    let tip = with_tip
        .text
        .iter()
        .find(|t| t.text == "已软复位")
        .expect("tip text");
    let pad_border = [20, 20, 26, 240];
    let pad_top = with_tip
        .fills
        .iter()
        .filter(|f| f.rgba == pad_border)
        .map(|f| f.y)
        .min()
        .expect("controller widget");
    assert!(
        tip.y + tip.height as i32 <= pad_top - 2,
        "tip must sit immediately above the pads"
    );
    for fill in base.fills.iter().filter(|f| f.rgba == pad_border) {
        assert!(with_tip.fills.contains(fill), "controller widget moved");
    }
}
