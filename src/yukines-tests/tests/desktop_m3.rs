//! M3 headless tests: menu state, skin override precedence + limits, OSD layout and the NSF
//! player-screen hit test through the unified `VideoLayout` inverse transform.

use std::path::PathBuf;
use yukines_desktop::config::Config;
use yukines_desktop::nsf_screen::{self, NsfAction, NsfScreenState};
use yukines_desktop::osd::{self, OsdState};
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_desktop::skin::manager;
use yukines_desktop::ui::menus::{self, ids, MenuItemSpec, MenuSnapshot};
use yukines_desktop::video_layout::VideoLayout;

fn skins_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../yukines-desktop/Skins")
}

#[test]
fn osd_upload_rows_reproduce_every_change_and_erasure() {
    use yukines_desktop::native_ui::text_layer::{FillRect, LayerRenderer};

    let (w, h) = (13, 8);
    let stride = w as usize * 4;
    let mut renderer = LayerRenderer::default();
    let mut old = renderer.render(w, h, &[], &[], &[]).unwrap();
    let mut texture = old.pixels().to_vec();
    let mut visible = 0;
    for mask in 0..=255u8 {
        visible ^= mask;
        let fills: Vec<_> = (0..h)
            .filter(|&y| visible & (1 << y) != 0)
            .map(|y| FillRect {
                x: if y % 2 == 0 { 0 } else { w - 1 },
                y,
                w: 1,
                h: 1,
                color: [0, 0, 0, 255],
            })
            .collect();
        let next = renderer.render(w, h, &fills, &[], &[]).unwrap();
        let rows = next.changed_rows(&old);
        let expected = if mask == 0 {
            0..0
        } else {
            mask.trailing_zeros()..h as u32 - mask.leading_zeros()
        };
        assert_eq!(rows, expected);
        for span in next.changed_bands(&old) {
            let bytes = span.start as usize * stride..span.end as usize * stride;
            texture[bytes.clone()].copy_from_slice(&next.pixels()[bytes]);
        }
        assert_eq!(texture, next.pixels());
        old = next;
    }

    // Rotating the layer can change the row stride without changing the byte count.
    let resized = renderer.render(h, w, &[], &[], &[]).unwrap();
    assert_eq!(resized.changed_rows(&old), 0..w as u32);
    assert_eq!(resized.changed_bands(&old), [0..w as u32, 0..0]);

    let empty = renderer.render(w, h, &[], &[], &[]).unwrap();
    let marks = [0, h - 1].map(|y| FillRect {
        x: 2,
        y,
        w: 1,
        h: 1,
        color: [255; 4],
    });
    let both = renderer.render(w, h, &marks, &[], &[]).unwrap();
    assert_eq!(both.changed_bands(&empty), [0..1, 7..8]);
    assert_eq!(empty.changed_bands(&both), [0..1, 7..8]);
    let center = FillRect { y: 3, ..marks[0] };
    let middle = renderer.render(w, h, &[center], &[], &[]).unwrap();
    // Replacing the old center pixel must not leave it in a skipped band.
    assert_eq!(both.changed_bands(&middle), [0..8, 0..0]);
}

#[test]
fn osd_separates_distant_text_updates_and_erases_every_glyph_pixel() {
    use yukines_desktop::native_ui::text_layer::{LayerRenderer, TextFace, TextRun};

    let (w, h) = (160, 160);
    let mut renderer = LayerRenderer::default();
    let empty = renderer.render(w, h, &[], &[], &[]).unwrap();
    let runs = [(2, "RTA"), (h - 20, "计時器 0:01")].map(|(y, text)| TextRun {
        x: 2,
        y,
        height: 14,
        face: TextFace::Mono,
        bold: true,
        color: [128, 224, 255, 200],
        outline: Some([0, 0, 0, 220]),
        text: text.into(),
    });
    let hud = renderer.render(w, h, &[], &[], &runs).unwrap();
    for (old, next) in [(&empty, &hud), (&hud, &empty)] {
        let [top, bottom] = next.changed_bands(old);
        assert!(!top.is_empty() && !bottom.is_empty());
        assert!(top.end <= h as u32 / 4 && bottom.start >= h as u32 * 3 / 4);
        let mut texture = old.pixels().to_vec();
        let stride = w as usize * 4;
        for band in [top, bottom] {
            let bytes = band.start as usize * stride..band.end as usize * stride;
            texture[bytes.clone()].copy_from_slice(&next.pixels()[bytes]);
        }
        assert!(texture == next.pixels());
    }
}

#[test]
fn osd_bottom_right_rta_and_localized_timers_fit_native_text() {
    use yukines_desktop::native_ui::text_layer::{render_layer, TextFace, TextRun};
    let (w, h) = (1280, 720);
    for label in [
        "CRC32 01234567",
        "Running 00:00:12.345",
        "计时中 RTA 00:00:12.345",
        "カウントダウン 00:00:12.345",
    ] {
        let mut state = OsdState {
            enabled: true,
            rta: true,
            rta_position: 3,
            ..Default::default()
        };
        if label.starts_with("CRC32") {
            state.rta_info.lines.push(label.into());
        } else {
            state.timer = Some(osd::TimerHud {
                rows: vec![(label.into(), [255; 4])],
                position: 8,
                scale_percent: 300,
                ..Default::default()
            });
        }
        let layout = osd::layout_pixels(&state, w, h);
        let row = &layout.text[0];
        // Render past the viewport edge so clipped digits and descenders are visible.
        let run = TextRun {
            x: 0,
            y: 0,
            height: row.height,
            face: TextFace::Mono,
            bold: row.bold,
            color: row.rgba,
            outline: Some([0, 0, 0, 220]),
            text: row.text.clone(),
        };
        let stride = w - row.x + 128;
        let image = render_layer(stride, h - row.y + 32, &[], &[], &[run]).unwrap();
        for (index, pixel) in image.chunks_exact(4).enumerate().filter(|(_, p)| p[3] != 0) {
            let (x, y) = (row.x + index as i32 % stride, row.y + index as i32 / stride);
            assert!(x < w && y < h, "{label} clipped at {x},{y}: {pixel:?}");
        }
    }
}

#[test]
fn osd_reused_text_mask_matches_fresh_layers_including_edges_and_resize() {
    use yukines_desktop::native_ui::text_layer::{
        render_layer, LayerRenderer, StrokeLine, TextFace, TextRun,
    };

    let mut renderer = LayerRenderer::default();
    let mut previous = renderer.render(1, 1, &[], &[], &[]).unwrap();
    for (w, h) in [(160, 120), (120, 160), (160, 120)] {
        for (x, y, text) in [(2, 4, "823456"), (-3, -2, "9"), (2, h - 7, "计時器"), (6, 6, "")] {
            let runs = [TextRun {
                x,
                y,
                height: 16,
                face: TextFace::Message,
                bold: true,
                color: [255, 220, 10, 193],
                outline: Some([0, 0, 0, 220]),
                text: text.into(),
            }];
            let lines = [StrokeLine {
                x1: w - 1,
                y1: y,
                x2: w - 3,
                y2: y + 2,
                color: [255; 4],
            }];
            let fresh = render_layer(w, h, &[], &lines, &runs).unwrap();
            let next = renderer.render(w, h, &[], &lines, &runs).unwrap();
            assert!(next.pixels() == fresh);
            let rows = next.changed_rows(&previous);
            let mut texture = previous.pixels().to_vec();
            texture.resize(fresh.len(), 0);
            let stride = w as usize * 4;
            let span = rows.start as usize * stride..rows.end as usize * stride;
            texture[span.clone()].copy_from_slice(&next.pixels()[span]);
            assert!(texture == fresh);
            previous = next;
        }
    }
}

#[test]
fn osd_clips_fills_before_blending_premultiplied_pixels() {
    use yukines_desktop::native_ui::text_layer::{render_layer, FillRect};
    let red = FillRect {
        x: -4,
        y: 0,
        w: 2,
        h: 2,
        color: [255, 0, 0, 255],
    };
    let fills = [
        red,
        FillRect { x: 0, y: -4, ..red },
        FillRect { x: i32::MAX, ..red },
        FillRect {
            x: -1,
            y: -1,
            color: [0, 255, 0, 128],
            ..red
        },
    ];
    let image = render_layer(2, 2, &fills, &[], &[]).unwrap();
    assert_eq!(image[..4], [0, 128, 0, 128]);
    assert_eq!(image[4..], [0; 12]);
}

#[test]
fn osd_text_outline_draws_black_halo_without_a_background_rect() {
    use yukines_desktop::native_ui::text_layer::{render_layer, TextFace, TextRun};
    let run = TextRun {
        x: 4,
        y: 4,
        height: 12,
        face: TextFace::Mono,
        bold: false,
        color: [255, 255, 255, 255],
        outline: Some([0, 0, 0, 220]),
        text: "8".into(),
    };
    let outlined = render_layer(32, 24, &[], &[], &[run.clone()]).unwrap();
    let plain = render_layer(
        32,
        24,
        &[],
        &[],
        &[TextRun {
            outline: None,
            ..run.clone()
        }],
    )
    .unwrap();
    let (mut halo, mut core) = (0, 0);
    for (o, p) in outlined.chunks_exact(4).zip(plain.chunks_exact(4)) {
        if o[3] > 0 && o[0] == 0 && o[1] == 0 && o[2] == 0 && p[3] == 0 {
            halo += 1;
        }
        if p[0] > 200 && o[0] > 200 {
            core += 1;
        }
    }
    assert!(core > 0, "glyph core missing");
    assert!(halo > 0, "black outline halo missing");

    // Multiple OSD rows must render against the full canvas height, not just
    // the first glyph cell (regression for a clipped DrawTextW rect).
    let lower = TextRun {
        x: 4,
        y: 40,
        height: 12,
        outline: Some([0, 0, 0, 220]),
        text: "Frame: 12345".into(),
        ..run
    };
    let multi = render_layer(160, 120, &[], &[], &[run, lower]).unwrap();
    let lower_pixels = multi[40 * 160 * 4..]
        .chunks_exact(4)
        .filter(|p| p[3] > 0)
        .count();
    assert!(lower_pixels > 0, "lower OSD text row was clipped");
}

fn find_submenu(spec: &MenuSpecRef, id: u16) -> Option<&Vec<MenuItemSpec>> {
    for item in spec {
        if let MenuItemSpec::Submenu {
            id: item_id, items, ..
        } = item
        {
            if *item_id == id {
                return Some(items);
            }
            if let Some(found) = find_submenu(items, id) {
                return Some(found);
            }
        }
    }
    None
}

type MenuSpecRef = Vec<MenuItemSpec>;

#[test]
fn fullscreen_popup_disables_only_the_extra_skin_controls() {
    for (fullscreen, skin) in [(true, None), (true, Some("test")), (false, Some("test"))] {
        let snapshot = MenuSnapshot {
            fullscreen,
            active_skin: skin.map(String::from),
            ..MenuSnapshot::default()
        };
        let popup = menus::build_menu(&snapshot, true);
        let enabled = |command| {
            popup.items.iter().find_map(|item| match item {
                MenuItemSpec::Action { id, enabled, .. }
                | MenuItemSpec::Submenu { id, enabled, .. }
                    if *id == command =>
                {
                    Some(*enabled)
                }
                _ => None,
            })
        };
        for id in [
            ids::SKIN_RETURN_NORMAL,
            ids::SKIN_OPACITY,
            ids::VIEWPORT_OPACITY,
            ids::SKIN_SIZE,
            ids::SKIN_DEFAULTS,
        ] {
            assert_eq!(enabled(id), Some(!fullscreen), "skin control {id}");
        }
        for id in [
            ids::FILE_ROOT,
            ids::VIEW_ROOT,
            ids::SKIN_ROOT,
            ids::SKIN_EXIT,
        ] {
            assert_eq!(enabled(id), Some(true), "common command {id}");
        }
    }
}

#[test]
fn menu_has_seven_roots_and_all_required_commands() {
    let snapshot = MenuSnapshot::default();
    let spec = menus::build_menu(&snapshot, false);
    let root_ids: Vec<u16> = spec
        .items
        .iter()
        .filter_map(|item| match item {
            MenuItemSpec::Submenu { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(
        root_ids,
        vec![
            ids::FILE_ROOT,
            ids::EMU_ROOT,
            ids::VIEW_ROOT,
            ids::TOOLS_ROOT,
            ids::SETTINGS_ROOT,
            ids::SKIN_ROOT,
            ids::HELP_ROOT,
        ],
        "expected File/Emulation/View/Tools/Settings/Skin/Help"
    );
    assert!(
        menus::menu_depth(&spec) >= 3,
        "menu hierarchy must reach sub-submenu depth"
    );

    // Language is the first item under Settings.
    let settings = find_submenu(&spec.items, ids::SETTINGS_ROOT).expect("settings submenu");
    assert!(matches!(
        settings.first(),
        Some(MenuItemSpec::Submenu {
            id: ids::LANGUAGE,
            ..
        })
    ));

    // Hardware & peripheral submenus stay fixed in Emulation and disable instead of hiding.
    let emu = find_submenu(&spec.items, ids::EMU_ROOT).expect("emulation submenu");
    for hardware_submenu in [
        ids::FDS,
        ids::YUXING_DRIVE,
        ids::SB_DRIVE,
        ids::STUDYBOX,
        ids::VS_SYSTEM,
        ids::DATA_RECORDER,
    ] {
        assert!(
            emu.iter().any(|item| matches!(
                item,
                MenuItemSpec::Submenu {
                    id,
                    enabled: false,
                    ..
                } if *id == hardware_submenu
            )),
            "submenu {hardware_submenu} must stay present and disabled when inactive"
        );
    }

    // Skin popup filters scale entries to the active skin's [min, max] range.
    let skin_snap = MenuSnapshot {
        active_skin: Some("test-skin".into()),
        active_skin_scale: 1.0,
        skin_scale_min: 0.65,
        skin_scale_max: 1.25,
        ..MenuSnapshot::default()
    };
    let popup = menus::build_menu(&skin_snap, true);
    let sizes = find_submenu(&popup.items, ids::SKIN_SIZE).expect("skin size submenu");
    let labels: Vec<&str> = sizes
        .iter()
        .filter_map(|item| match item {
            MenuItemSpec::Radio { text, enabled, .. } => {
                assert!(*enabled);
                Some(text.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec!["65%", "80%", "100%", "125%"]);

    let collected = menus::collect_items(&spec);
    for required in [
        ids::OPEN,
        ids::RECENT_ITEM,
        ids::RECENT_CLEAR,
        ids::APPLY_PATCH,
        ids::PAUSE,
        ids::FRAME_ADVANCE,
        ids::FAST_FORWARD,
        ids::SLOW_MOTION,
        ids::SOFT_RESET,
        ids::HARD_RESET,
        ids::TURN_OFF,
        ids::FDS_NEXT_SIDE,
        ids::FDS_EJECT,
        ids::YUXING_OPEN,
        ids::YUXING_TOGGLE,
        ids::YUXING_SAVE,
        ids::YUXING_PROTECT,
        ids::SB_OPEN,
        ids::SB_TOGGLE,
        ids::SB_SAVE,
        ids::SB_PROTECT,
        ids::TAPE_INSERT,
        ids::TAPE_EJECT,
        ids::SAVE_STATE,
        ids::LOAD_STATE,
        ids::SLOT_ITEM,
        ids::SAVE_STATE_AS,
        ids::LOAD_STATE_FROM,
        ids::SCREENSHOT,
        ids::SCREENSHOT_1X,
        ids::RECORD_AVI,
        ids::RECORD_WAV,
        ids::CHEATS,
        ids::NSF_LIST,
        ids::HEADER_EDITOR,
        ids::PER_GAME_SAVE,
        ids::PER_GAME_CLEAR,
        ids::SCALE_ITEM,
        ids::FULLSCREEN,
        ids::COMPOSITE_ITEM,
        ids::ASPECT_ITEM,
        ids::PALETTE_ITEM,
        ids::SHADER_ITEM,
        ids::SHOW_FPS,
        ids::SHOW_INPUT,
        ids::SHOW_FRAME_COUNTER,
        ids::SHOW_LAG_COUNTER,
        ids::SHOW_MOVIE_STATUS,
        ids::RESET_LAG_COUNTER,
        ids::SETTINGS_GENERAL,
        ids::SETTINGS_VIDEO,
        ids::SETTINGS_AUDIO,
        ids::SETTINGS_INPUT,
        ids::SETTINGS_SHORTCUTS,
        ids::SHOW_LOG,
        ids::SKIN_NONE,
        ids::SKIN_CUSTOM,
        ids::PERIPHERAL_GUIDE,
        ids::ABOUT,
    ] {
        assert!(
            collected.iter().any(|(id, ..)| *id == required),
            "menu is missing command id {required}"
        );
    }
    // Keyboard shortcut display strings are present on the high-frequency commands.
    let shortcut = |id: u16| {
        collected
            .iter()
            .find(|(found, ..)| *found == id)
            .map(|(_, text, ..)| text.clone())
            .unwrap_or_default()
    };
    assert!(shortcut(ids::SAVE_STATE).contains("F5"));
    assert!(shortcut(ids::LOAD_STATE).contains("F8"));
    assert!(shortcut(ids::SCREENSHOT).contains("F9"));
    assert!(shortcut(ids::FULLSCREEN).contains("Alt+Enter"));
    assert!(shortcut(ids::SETTINGS_GENERAL).contains("F12"));
}

#[test]
fn palette_menu_groups_presets_and_refreshes_one_selection() {
    use yukines_bridge::tools::PALETTE_PRESETS;

    for popup in [false, true] {
        for selected in [
            "Default",
            "Arcade RGB PPU",
            "Green",
            "Pally 2C07 (PAL)",
            "2C05-99",
            "From File",
        ] {
            let snapshot = MenuSnapshot {
                palette: selected.to_string(),
                ..MenuSnapshot::default()
            };
            let spec = menus::build_menu(&snapshot, popup);
            let parent = find_submenu(&spec.items, ids::PALETTE).unwrap();
            let states = menus::menu_item_state(&snapshot);
            for (slot, group, indices) in [
                (0, ids::PALETTE_64, 0..8),
                (1, ids::PALETTE_512, 10..19),
                (2, ids::PALETTE_SPECIAL, 8..10),
            ] {
                let MenuItemSpec::Submenu { id, items, .. } = &parent[slot] else {
                    panic!("missing palette group {group}");
                };
                assert_eq!(*id, group);
                let separators: Vec<_> = items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| matches!(item, MenuItemSpec::Separator).then_some(i))
                    .collect();
                let expected: &[usize] = if group == ids::PALETTE_512 {
                    &[1, 6, 9]
                } else {
                    &[]
                };
                assert_eq!(separators, expected);
                assert_eq!(items.len(), indices.len() + separators.len());
                let radios = items
                    .iter()
                    .filter(|item| !matches!(item, MenuItemSpec::Separator));
                for (item, index) in radios.zip(indices) {
                    let MenuItemSpec::Radio {
                        id, text, checked, ..
                    } = item
                    else {
                        panic!("expected palette radio item");
                    };
                    let name = PALETTE_PRESETS[index].name;
                    assert_eq!(*id, ids::PALETTE_ITEM + index as u16);
                    assert_eq!(*text, menus::palette_display_label(name));
                    assert_eq!(*checked, name == selected);
                    assert_eq!(states[id].1, Some(*checked));
                }
            }
        }
    }
}

#[test]
fn always_on_top_matches_view_menu_refresh_and_skin_popup() {
    let label = yukines_desktop::i18n::t("menu.options.always_on_top");
    for enabled in [false, true] {
        let snapshot = MenuSnapshot {
            always_on_top: enabled,
            ..MenuSnapshot::default()
        };
        assert_eq!(
            menus::menu_item_state(&snapshot)[&ids::ALWAYS_ON_TOP],
            (label.clone(), Some(enabled), true)
        );
        for popup in [false, true] {
            let spec = menus::build_menu(&snapshot, popup);
            let view = find_submenu(&spec.items, ids::VIEW_ROOT).unwrap();
            assert!(view.windows(2).any(|pair| matches!(
                pair,
                [
                    MenuItemSpec::Action { id: ids::FULLSCREEN, .. },
                    MenuItemSpec::Check { id: ids::ALWAYS_ON_TOP, text, checked, enabled: true },
                ] if *checked == enabled && *text == label
            )));
        }
    }
}

#[test]
fn tools_menu_groups_rta_settings_and_refreshes_both_toggles_independently() {
    use yukines_desktop::i18n::t;
    use MenuItemSpec::{Action, Check, Separator};

    for (rta_mode, timer) in [(false, false), (true, false), (false, true), (true, true)] {
        let snapshot = MenuSnapshot {
            rta_mode,
            rta_timer_enabled: timer,
            ..MenuSnapshot::default()
        };
        let states = menus::menu_item_state(&snapshot);
        for (id, key, checked) in [
            (ids::RTA_MODE, "menu.tools.rta_mode", Some(rta_mode)),
            (ids::RTA_TIMER, "menu.tools.timer", Some(timer)),
            (ids::SETTINGS_RTA, "menu.tools.rta_settings", None),
            (ids::SETTINGS_TIMER, "menu.tools.timer_settings", None),
        ] {
            assert_eq!(states[&id], (t(key), checked, true));
        }
        for popup in [false, true] {
            let spec = menus::build_menu(&snapshot, popup);
            let tools = find_submenu(&spec.items, ids::TOOLS_ROOT).unwrap();
            assert!(tools.windows(6).any(|group| matches!(
                group,
                [
                    Separator,
                    Check { id: ids::RTA_MODE, checked: mode, enabled: true, .. },
                    Check { id: ids::RTA_TIMER, checked: clock, enabled: true, .. },
                    Action { id: ids::SETTINGS_RTA, enabled: true, .. },
                    Action { id: ids::SETTINGS_TIMER, enabled: true, .. },
                    Separator,
                ] if (*mode, *clock) == (rta_mode, timer)
            )));
        }
    }
}

#[test]
fn floppy_menus_follow_machine_changes_and_ejected_disks() {
    use yukines_bridge::DriveUnit::{A, B};
    use yukines_desktop::app_session::AppSession;
    use yukines_desktop::i18n::t;
    use yukines_tests::synthetic_rom::{build, Spec};

    let mut app = AppSession::new();
    for (mapper, device, active) in [(169, 0x43, Some(A)), (602, 0x41, Some(B)), (0, 0, None)] {
        let mut rom = build(Spec {
            mapper,
            prg_banks16k: if mapper == 0 { 2 } else { 32 },
            chr_banks8k: 0,
            nes2: true,
            ..Spec::default()
        });
        rom[15] = device;
        app.host.load_bytes(&rom, "drive-test.nes").unwrap();
        for (has_disk, inserted) in [(false, false), (true, true), (true, false)] {
            if has_disk && active.is_none() {
                break;
            }
            if inserted {
                app.host.mount_floppy(&vec![0; 720 * 1024], true).unwrap();
            } else if has_disk {
                app.host.insert_floppy(false).unwrap();
            }
            app.refresh();
            assert_eq!(app.media.floppy.map(|d| d.unit), active);
            let snapshot = MenuSnapshot {
                has_media: true,
                floppy: app.media.floppy,
                ..MenuSnapshot::default()
            };
            for skin in [false, true] {
                let menu = menus::build_menu(&snapshot, skin);
                let emu = find_submenu(&menu.items, ids::EMU_ROOT).unwrap();
                let commands = menus::collect_items(&menu);
                for (unit, root, open, toggle, protect, save) in [
                    (
                        A,
                        ids::YUXING_DRIVE,
                        ids::YUXING_OPEN,
                        ids::YUXING_TOGGLE,
                        ids::YUXING_PROTECT,
                        ids::YUXING_SAVE,
                    ),
                    (
                        B,
                        ids::SB_DRIVE,
                        ids::SB_OPEN,
                        ids::SB_TOGGLE,
                        ids::SB_PROTECT,
                        ids::SB_SAVE,
                    ),
                ] {
                    let connected = active == Some(unit);
                    let loaded = connected && has_disk;
                    assert!(emu.iter().any(|item| matches!(
                        item, MenuItemSpec::Submenu { id, enabled, .. }
                            if *id == root && *enabled == connected
                    )));
                    for id in [open, toggle, protect, save] {
                        let enabled = if id == open { connected } else { loaded };
                        let mut entries = commands.iter().filter(|entry| entry.0 == id);
                        let (_, label, checked, actual) = entries.next().expect("floppy command");
                        assert!(entries.next().is_none(), "duplicate command {id}");
                        assert_eq!(*actual, enabled, "command {id} on mapper {mapper}");
                        assert_eq!(menus::floppy_command_enabled(id, snapshot.floppy), enabled);
                        assert_eq!(*checked, id == protect && loaded);
                        if id == toggle {
                            let key = if loaded && inserted {
                                "menu.emu.sb_eject"
                            } else {
                                "menu.emu.sb_insert"
                            };
                            assert_eq!(*label, t(key));
                        }
                    }
                }
            }
        }
    }
    app.unload().unwrap();
    assert!(app.media.floppy.is_none());
}

#[test]
fn emulation_menu_refresh_tracks_loaded_media() {
    for has_media in [false, true] {
        let snapshot = MenuSnapshot {
            has_media,
            ..MenuSnapshot::default()
        };
        let states = menus::menu_item_state(&snapshot);
        for id in [
            ids::FRAME_ADVANCE,
            ids::SOFT_RESET,
            ids::HARD_RESET,
            ids::TURN_OFF,
            ids::DIP_SWITCHES,
            ids::SAVE_STATE,
            ids::LOAD_STATE,
            ids::SAVE_STATE_AS,
            ids::LOAD_STATE_FROM,
            ids::SCREENSHOT,
            ids::SCREENSHOT_1X,
            ids::CHEATS,
        ] {
            let (_, _, enabled) = states.get(&id).expect("missing from menu refresh");
            assert_eq!(*enabled, has_media, "unexpected state for command {id}");
        }
    }
}

#[test]
fn fixed_par_disables_every_aspect_ratio_entry() {
    let locked = MenuSnapshot {
        aspect: 2,
        aspect_locked: true,
        ..MenuSnapshot::default()
    };
    let states = menus::menu_item_state(&locked);
    for value in 0..4u16 {
        let (text, checked, enabled) = states
            .get(&(ids::ASPECT_ITEM + value))
            .expect("aspect item");
        assert!(
            !enabled,
            "aspect item {text} must be disabled by a fixed PAR"
        );
        assert_eq!(
            *checked,
            Some(value == 2),
            "fixed PAR selects its own index"
        );
    }
    let editable = menus::menu_item_state(&MenuSnapshot::default());
    assert!(editable.get(&ids::ASPECT_ITEM).expect("aspect item").2);

    let spec = menus::build_menu(&locked, false);
    let collected = menus::collect_items(&spec);
    let aspect: Vec<_> = collected
        .iter()
        .filter(|(id, ..)| (ids::ASPECT_ITEM..=ids::ASPECT_ITEM_END).contains(id))
        .collect();
    assert_eq!(aspect.len(), 4);
    assert!(aspect.iter().all(|(.., enabled)| !enabled));
}

#[test]
fn dynamic_submenus_reflect_session_state() {
    let snapshot = MenuSnapshot {
        recent: vec!["C:/roms/One.nes".into(), "C:/roms/Two.nes".into()],
        slot: 3,
        slots_used: [true; 10],
        has_media: true,
        is_nsf: true,
        paused: true,
        recording_avi: true,
        ..MenuSnapshot::default()
    };
    let spec = menus::build_menu(&snapshot, false).items;
    let recent = find_submenu(&spec, ids::RECENT).expect("recent submenu");
    let labels: Vec<String> = recent
        .iter()
        .filter_map(|item| match item {
            MenuItemSpec::Action { text, enabled, .. } => Some(format!("{text}:{enabled}")),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"One.nes:true".to_string()));
    assert!(labels.contains(&"Two.nes:true".to_string()));
    assert!(labels.contains(&"(empty):false".to_string()));
    assert!(labels.iter().any(|label| label.starts_with("Clear List")));

    let slots = find_submenu(&spec, ids::SLOT).expect("slot submenu");
    let slot_labels: Vec<&String> = slots
        .iter()
        .filter_map(|item| match item {
            MenuItemSpec::Radio { text, checked, .. } => {
                assert!(!text.contains("(empty)"));
                checked.then_some(text)
            }
            _ => None,
        })
        .collect();
    assert_eq!(slot_labels.len(), 1);
    assert!(slot_labels[0].starts_with("Slot 4"));

    let states = menus::menu_item_state(&snapshot);
    assert_eq!(states[&ids::PAUSE].1, Some(true));
    assert!(states[&ids::RECORD_AVI].0.contains("Stop AVI"));
    assert!(states[&ids::NSF_LIST].2);
    assert!(!states[&ids::HEADER_EDITOR].2);
    assert!(
        menus::menu_item_state(&MenuSnapshot::default())[&ids::NSF_LIST]
            .2
            .eq(&false)
    );
}

#[test]
fn skin_override_precedence_is_isolated_from_globals() {
    let mut cfg = Config::default();
    cfg.set("AspectRatio", 1);
    cfg.set("SkinOpacity", 0.8);
    cfg.set("Scale", 3);
    manager::set_skin_override(&mut cfg, "famicom-girl", "Scale", 1.25);
    manager::set_skin_override(&mut cfg, "famicom-girl", "SkinOpacity", 0.6);
    manager::set_skin_override(&mut cfg, "famicom-girl", "Opacity", 0.5);

    let active = manager::resolve(&cfg, None, Some(("famicom-girl", Some(2))));
    assert_eq!(active.number("Scale", 0.0), 1.25);
    assert_eq!(active.number("SkinOpacity", 0.0), 0.6);
    assert_eq!(active.number("Opacity", 1.0), 0.5);
    // Fixed skin PAR wins over the per-skin override and over the global default.
    assert_eq!(active.int("AspectRatio", 0), 2);

    let bare = manager::resolve(&cfg, None, None);
    assert_eq!(bare.number("Scale", 0.0), 3.0);
    assert_eq!(bare.number("SkinOpacity", 0.0), 0.8);
    assert_eq!(bare.int("AspectRatio", 0), 1);

    let other = manager::resolve(&cfg, None, Some(("snow-girl", None)));
    assert!(other.value("Scale").is_null());
    assert_eq!(other.number("SkinOpacity", 0.0), 0.8);

    let mut cleared = cfg.clone();
    manager::clear_skin_overrides(&mut cleared, "famicom-girl");
    let restored = manager::resolve(&cleared, None, Some(("famicom-girl", Some(2))));
    assert!(restored.value("Scale").is_null());
    assert_eq!(restored.number("SkinOpacity", 0.0), 0.8);
    assert_eq!(cleared.number("Scale", 0.0), 3.0);

    assert!(manager::aspect_editable(None));
    assert!(!manager::aspect_editable(Some(2)));
    assert_eq!(manager::effective_aspect(&cfg, Some(2)), 2);
    assert_eq!(manager::effective_aspect(&cfg, None), 1);
}

#[test]
fn builtin_skins_load_and_validate_against_the_v1_schema() {
    let dir = skins_dir();
    for folder in ["famicom-girl", "snow-girl"] {
        let skin = LoadedSkin::load(&dir.join(folder).join("skin.json")).expect(folder);
        assert!(skin.definition.id.ends_with(folder));
        assert_eq!(skin.definition.schema_version, 1);
        assert_eq!(skin.definition.scale.default, 1.0, "{folder}");
        assert_eq!(skin.definition.default_shader.as_deref(), Some("crt"), "{folder}");
        assert_eq!(skin.definition.aspect_ratio, Some(2), "{folder}");
        assert_eq!(skin.width as i32, skin.definition.design_size.width);
        assert_eq!(skin.height as i32, skin.definition.design_size.height);
        assert!(skin.width <= 4096 && skin.height <= 4096);
        assert!(!skin.definition.drag_regions.is_empty());
        assert_eq!(skin.rgba.len(), (skin.width * skin.height * 4) as usize);
        // Viewport must be fully transparent in the artwork (the game is drawn into that hole).
        let vp = &skin.definition.viewport;
        let mut transparent = 0;
        let mut total = 0;
        for y in (vp.y + 4..vp.y + vp.height - 4).step_by(7) {
            for x in (vp.x + 4..vp.x + vp.width - 4).step_by(7) {
                let index = ((y as u32 * skin.width + x as u32) * 4 + 3) as usize;
                total += 1;
                if skin.rgba[index] == 0 {
                    transparent += 1;
                }
            }
        }
        assert!(
            transparent * 10 > total * 9,
            "{folder}: viewport opening should be transparent ({transparent}/{total})"
        );
    }
    let discovered = manager::discover(&dir);
    assert!(discovered
        .iter()
        .any(|s| s.id.ends_with("famicom-girl") && s.path.ends_with("skin.json")));
    assert!(discovered.iter().any(|s| s.id.ends_with("snow-girl")));
}

#[test]
fn canvas_limit_guard_rejects_oversized_targets_with_a_clear_error() {
    let ok = manager::canvas_plan(2048, 1536, 856, 642, 0.5, 96, 4096).expect("fits");
    assert_eq!(ok.artwork_w, 1024);
    assert_eq!(ok.viewport_h, 321);

    let too_big = manager::canvas_plan(4096, 4096, 856, 642, 1.0, 96, 2048);
    let error = too_big.expect_err("must reject 4096px canvas against a 2048px limit");
    assert!(error.contains("exceeds the GPU texture limit"), "{error}");
    assert!(error.contains("normal window"), "{error}");

    let dpi = manager::canvas_plan(1024, 1024, 512, 512, 1.0, 192, 4096).expect("2x dpi fits");
    assert_eq!(dpi.artwork_w, 2048);

    assert!(manager::canvas_plan(5000, 100, 10, 10, 1.0, 96, 4096).is_err());
    assert!(manager::canvas_plan(1, 1, 1, 1, 1.0, 96, 0).is_ok());
}

#[test]
fn osd_layout_stacks_rows_and_respects_toggles() {
    let state = OsdState {
        enabled: true,
        show_fps: true,
        fps: 60.1,
        show_input: true,
        pads: [0x53, 0x8c, 0, 0],
        turbo: [(true, false), (false, true), (false, false), (false, false)],
        ..Default::default()
    };
    let layout = osd::layout(&state);
    assert_eq!(layout.text.len(), 1);
    assert!(layout.text[0].text.contains("60.1"));
    assert_eq!(layout.text[0].y, 4);
    // 1 FPS background fill + 2 graphical NES controller widgets.
    assert!(layout.fills.len() > 20);
    // Gamepad widgets sit cleanly at the bottom-left without overlapping the top FPS row.
    let pad_fills = &layout.fills[1..];
    assert!(pad_fills
        .iter()
        .all(|fill| fill.y >= layout.fills[0].y + layout.fills[0].h));
    // Pressed buttons render pure white; Turbo B (when B is not held) renders amber.
    assert!(pad_fills
        .iter()
        .any(|fill| fill.rgba == [255, 255, 255, 255]));
    assert!(pad_fills
        .iter()
        .any(|fill| fill.rgba == [255, 210, 64, 255]));

    // Input-only mode produces graphical pad fills with zero text runs.
    let input_only = osd::layout(&OsdState {
        enabled: true,
        show_input: true,
        pads: [0x01, 0, 0, 0],
        ..Default::default()
    });
    assert!(input_only.text.is_empty());
    assert!(!input_only.fills.is_empty());

    // Four-player mode draws all four controller widgets without clipping or overlap.
    let four_p = OsdState {
        enabled: true,
        show_fps: true,
        fps: 60.0,
        show_frame_counter: true,
        frame_count: 321,
        show_lag_counter: true,
        lag_count: 14,
        last_frame_lagged: true,
        show_movie_status: true,
        movie_status: osd::MovieOsdStatus::None,
        movie_read_only: true,
        show_input: true,
        input_players: 4,
        pads: [0x01, 0x02, 0x10, 0x80],
        turbo: [(false, false); 4],
        ..Default::default()
    };
    let tas_layout = osd::layout(&four_p);
    assert_eq!(tas_layout.text.len(), 4);
    assert_eq!(tas_layout.text[1].text, "Frame: 321");
    assert_eq!(tas_layout.text[2].text, "Lag: 14 *");
    assert_eq!(tas_layout.text[2].rgba, [255, 96, 96, 255]);
    assert_eq!(tas_layout.text[3].text, "No Movie");

    let rec = osd::layout(&OsdState {
        movie_status: osd::MovieOsdStatus::Recording { frame: 45 },
        movie_read_only: false,
        last_frame_lagged: false,
        ..four_p.clone()
    });
    assert_eq!(rec.text[1].text, "Frame: 45");
    assert_eq!(rec.text[2].text, "Lag: 14");
    assert_ne!(rec.text[2].rgba, [255, 96, 96, 255]);
    assert_eq!(rec.text[3].text, "REC 45 R+W");

    let play = osd::layout(&OsdState {
        movie_status: osd::MovieOsdStatus::Playing {
            frame: 45,
            total: 120,
        },
        movie_read_only: true,
        ..four_p.clone()
    });
    assert_eq!(play.text[1].text, "Frame: 45/120");
    assert_eq!(play.text[3].text, "PLAY 45/120 R-O");

    // HUD player count can be set to 1, 2, 3 or 4 controllers without clipping.
    for players in 1..=4u8 {
        let hud = OsdState {
            input_players: players,
            show_movie_status: false,
            show_lag_counter: false,
            show_frame_counter: false,
            ..four_p.clone()
        };
        let fitted = osd::layout(&hud);
        assert!(!fitted.fills.is_empty(), "players={players}");
        for fill in &fitted.fills {
            assert!(fill.x >= 0 && fill.x + fill.w <= 256, "players={players}: {fill:?}");
            assert!(fill.y >= 0 && fill.y + fill.h <= 240, "players={players}: {fill:?}");
        }
    }

    // Simultaneous normal A + Turbo A shows both white button face and amber turbo indicator bar.
    let both_turbo = osd::layout(&OsdState {
        enabled: true,
        show_input: true,
        pads: [0x01, 0, 0, 0],
        turbo: [
            (true, false),
            (false, false),
            (false, false),
            (false, false),
        ],
        ..Default::default()
    });
    assert!(both_turbo
        .fills
        .iter()
        .any(|fill| fill.rgba == [255, 255, 255, 255]));
    assert!(both_turbo
        .fills
        .iter()
        .any(|fill| fill.rgba == [255, 210, 64, 255]));

    // Both 2-player and 4-player layouts fit completely inside every viewport size,
    // including tiny viewports where widgets fall back to 2x2 or omit cleanly without overlap.
    for sample in [&state, &four_p] {
        for (w, h) in [
            (32, 24),
            (80, 60),
            (128, 96),
            (256, 40),
            (256, 198),
            (320, 240),
            (512, 480),
            (720, 548),
            (1280, 960),
        ] {
            let fitted = osd::layout_pixels(sample, w, h);
            let text_count = fitted.text.len();
            let text_bottom = fitted.fills[..text_count]
                .iter()
                .map(|fill| fill.y + fill.h)
                .max()
                .unwrap_or(0);
            for pair in fitted.fills[..text_count].windows(2) {
                assert!(pair[0].y + pair[0].h <= pair[1].y);
            }
            for fill in &fitted.fills {
                assert!(
                    fill.x >= 0 && fill.x + fill.w <= w,
                    "OSD fill overflows horizontally at {w}x{h}: {fill:?}"
                );
                assert!(
                    fill.y >= 0 && fill.y + fill.h <= h,
                    "OSD fill overflows vertically at {w}x{h}: {fill:?}"
                );
            }
            for pad_fill in &fitted.fills[text_count..] {
                assert!(
                    pad_fill.y >= text_bottom,
                    "Gamepad widget overlaps top text rows at {w}x{h}"
                );
            }
        }
    }
    // 128x96 with 4P + 4 text rows must still render the 4P widgets in a 2x2 grid below the text.
    let compact_4p = osd::layout_pixels(&four_p, 128, 96);
    assert!(compact_4p.fills.len() > compact_4p.text.len());

    let off = osd::layout(&OsdState {
        enabled: true,
        ..Default::default()
    });
    assert!(off.is_empty());
    let disabled = osd::layout(&OsdState {
        show_fps: true,
        ..Default::default()
    });
    assert!(disabled.is_empty(), "OSD requires a loaded media session");
}

#[test]
fn osd_preserves_the_viewport_aspect_ratio_above_the_text_layer_limit() {
    assert_eq!(osd::raster_size((3840, 2160)), (3840, 2160));
    assert_eq!(osd::raster_size((5120, 1440)), (4096, 1152));
    assert_eq!(osd::raster_size((2880, 5120)), (2304, 4096));
    assert_eq!(osd::raster_size((0, 0)), (0, 0));
}

#[test]
fn osd_tips_replace_each_other_and_expire_without_emulation_frames() {
    use std::time::{Duration, Instant};
    let mut tips = osd::Tips::default();
    assert_eq!(tips.current(Instant::now()), None);
    tips.show("saved".into());
    let now = Instant::now();
    assert_eq!(tips.current(now + Duration::from_secs(1)), Some(("saved", false)));
    assert_eq!(tips.current(now + Duration::from_secs(2)), None);
    tips.show("loaded".into());
    tips.error("empty".into());
    let now = Instant::now();
    assert_eq!(tips.current(now + Duration::from_secs(2)), Some(("empty", true)));
    assert_eq!(tips.current(now + Duration::from_secs(3)), None);
    tips.show("slot".into());
    tips.clear();
    assert_eq!(tips.current(Instant::now()), None);
}

#[test]
fn osd_tip_needs_only_a_game_and_distinguishes_errors() {
    let game = OsdState {
        enabled: true,
        ..Default::default()
    };
    let tip = Some(("Saved to slot 3", false));
    assert!(osd::layout_with_tip(&OsdState::default(), 256, 240, tip).is_empty());
    assert!(osd::layout_with_tip(&game, 256, 240, None).is_empty());
    assert!(osd::layout_with_tip(&game, 256, 240, Some(("  ", true))).is_empty());
    for message in [
        "Saved to slot 3",
        "已读取槽位 3 的存档",
        "スロット3に保存しました",
    ] {
        let normal = osd::layout_with_tip(&game, 256, 240, Some((message, false)));
        let error = osd::layout_with_tip(&game, 256, 240, Some((message, true)));
        assert_eq!(normal.text.len(), 1);
        assert_eq!(normal.fills.len(), 1);
        let label = &normal.text[0];
        let bg = normal.fills[0];
        assert_eq!(label.text, message);
        assert!(!label.mono);
        assert!(bg.y > 120 && bg.y + bg.h < 240);
        assert_eq!(bg.x, 240 - bg.y - bg.h);
        assert_eq!(label.height, 10);
        assert!(bg.x < label.x && bg.y < label.y);
        assert!(label.y + label.height < bg.y + bg.h);
        assert_ne!(bg.rgba, error.fills[0].rgba);
        assert_ne!(label.rgba, error.text[0].rgba);
    }
}

#[test]
fn osd_tip_fits_between_counters_and_pads_and_shortens_long_messages() {
    let hud = OsdState {
        enabled: true,
        show_fps: true,
        show_frame_counter: true,
        show_lag_counter: true,
        show_movie_status: true,
        show_input: true,
        input_players: 4,
        ..Default::default()
    };
    let message = "スロット10のステートを読み込めませんでした\n请检查文件";
    for (w, h) in [(32, 24), (80, 60), (128, 96), (256, 240), (769, 720)] {
        let layout = osd::layout_with_tip(&hud, w, h, Some((message, true)));
        let label = layout.text.last().unwrap();
        assert!(!label.text.contains('\n'));
        if w <= 128 {
            assert!(label.text.ends_with('…'));
        } else if w == 769 {
            assert_eq!(label.text, message.replace('\n', " "));
            assert_eq!(layout.text.len(), 5);
        }
        let index = layout.text.len() - 1;
        let bg = layout.fills[index];
        assert!(bg.x >= 0 && bg.x + bg.w <= w && bg.y >= 0 && bg.y + bg.h <= h);
        assert_eq!(bg.x, 4);
        // The tip floats just above the pads without displacing the counters.
        let pads = &layout.fills[index + 1..];
        if w >= 128 {
            assert!(!pads.is_empty(), "missing controller HUD at {w}x{h}");
            assert_eq!(Some(bg.x), pads.iter().map(|r| r.x).min());
            assert_eq!(Some(bg.y + bg.h + 4), pads.iter().map(|r| r.y).min());
        }
        assert!(pads.iter().all(|r| r.y >= bg.y + bg.h));
    }
}

#[test]
fn nsf_screen_layout_and_hit_test_match_the_reference_geometry() {
    let state = NsfScreenState {
        title: "Example".into(),
        artist: "Artist".into(),
        copyright: "1991".into(),
        song: 3,
        total_songs: 12,
        elapsed_secs: 125.0,
        paused: false,
        shuffle: false,
        repeat: false,
        expansion_flags: 0,
    };
    let layout = nsf_screen::layout(&state);
    assert!(layout.fills.iter().any(|f| f.x == 16 && f.y == 194));
    assert!(layout.text.iter().any(|t| t.text == "03 / 12"));
    // Text and controls must leave the GPU spectrum visible.
    let (gx, gy, gw, gh) = nsf_screen::graph_rect();
    for fill in &layout.fills {
        let overlaps_graph =
            fill.x < gx + gw && fill.x + fill.w > gx && fill.y < gy + gh && fill.y + fill.h > gy;
        assert!(
            !overlaps_graph,
            "overlay fill {fill:?} covers the GPU spectrum graph"
        );
        assert!(
            !(fill.w >= 256 && fill.h >= 240),
            "overlay must not paint an opaque full-screen background"
        );
    }
    let bars = nsf_screen::bars();
    assert!(bars.max_height >= 72);
    assert!(layout.text.iter().all(|run| {
        run.y + run.height <= bars.y_base - bars.max_height || run.y >= bars.y_base
    }));
    assert!(bars.y_base > gy && bars.y_base < gy + gh);
    assert!(bars.x0 >= gx && bars.x0 + bars.pitch * bars.count <= gx + gw);
    assert!(layout.text.iter().any(|t| t.text == "02:05"));
    assert_eq!(layout.bars.count, nsf_screen::bar_count());

    assert_eq!(nsf_screen::hit_test(30, 200, 12), NsfAction::Shuffle);
    assert_eq!(nsf_screen::hit_test(62, 200, 12), NsfAction::Repeat);
    assert_eq!(nsf_screen::hit_test(100, 200, 12), NsfAction::Previous);
    assert_eq!(nsf_screen::hit_test(144, 200, 12), NsfAction::PlayPause);
    assert_eq!(nsf_screen::hit_test(188, 200, 12), NsfAction::Next);
    assert_eq!(nsf_screen::hit_test(226, 200, 12), NsfAction::TrackList);
    assert_eq!(nsf_screen::hit_test(45, 200, 12), NsfAction::None);
    assert_eq!(nsf_screen::hit_test(5, 5, 12), NsfAction::None);
    assert_eq!(nsf_screen::hit_test(16, 183, 1), NsfAction::SelectTrack(1));
    assert_eq!(
        nsf_screen::hit_test(239, 183, 12),
        NsfAction::SelectTrack(12)
    );
    assert_eq!(
        nsf_screen::hit_test(239, 183, 0),
        NsfAction::None,
        "no tracks means no track-bar selection"
    );
}

#[test]
fn nsf_player_uses_english_while_retaining_the_original_track_metadata() {
    use yukines_desktop::app_session::MediaStatus;
    let mut media = MediaStatus::default();
    media.song = Some((3, 12));
    media.nsf_title = "星空列车".into();
    media.nsf_artist = "作者 / Sonic Probe".into();
    media.nsf_copyright = "游戏原声 · 1993".into();
    let mut panel = media.nsf_frame(&[0.0; nsf_screen::SPECTRUM_BAR_COUNT]).unwrap().panel;
    let layout = panel.layout();
    for label in ["Track 3", "Sonic Probe", "1993", "Click the bar to select a track"] {
        assert!(layout.text.iter().any(|run| run.text == label), "{label}");
    }
    assert!(layout.text.iter().all(|run| run.text.is_ascii() && run.bold));
    assert_eq!(panel.state.title, "星空列车");
    assert_eq!(panel.state.artist, "作者 / Sonic Probe");
    assert_eq!(panel.state.mode_hint(30, 200).as_deref(), Some("Shuffle off"));
    panel.state.repeat = true;
    assert_eq!(panel.state.mode_hint(62, 200).as_deref(), Some("Repeat on"));
    panel.state.artist = "未知".into();
    panel.state.paused = true;
    panel.tip = Some(("已暂停".into(), false));
    assert!(panel.layout().text.iter().any(|run| run.text == "Unknown artist"));
    assert_eq!(panel.layout().text.last().unwrap().text, "Paused");
    panel.tip = Some(("失败".into(), true));
    assert_eq!(panel.layout().text.last().unwrap().text, "Action failed");
}

#[test]
fn nsf_meters_pack_five_rows_per_column_for_every_expansion_mask() {
    use yukines_desktop::app_session::MediaStatus;
    use nsf_screen::{MeterLayout, CHANNELS, GRAPH};

    let mut media = MediaStatus::default();
    media.song = Some((1, 3));
    media.nsf_title = "夜空列车と長い曲名 · A long track title".into();
    media.nsf_artist = "An artist name spanning the full header".into();
    media.nsf_copyright = "很长的版权信息和专辑标题 2026".into();
    for flags in 0u8..64 {
        media.nsf_expansion_flags = flags;
        let meters = MeterLayout::new(flags);
        let frame = media.nsf_frame(&[0.0; nsf_screen::SPECTRUM_BAR_COUNT]).unwrap();
        let layout = frame.panel.layout();
        let mut slot = 0;
        for (i, (name, _)) in CHANNELS.iter().enumerate() {
            let label = layout.text.iter().find(|run| run.text == *name);
            if i >= 5 && flags & (1 << (i - 5)) == 0 {
                assert!(label.is_none());
                continue;
            }
            let label = label.unwrap();
            assert_eq!((label.x, label.y), meters.origin(slot));
            assert_eq!(label.y, MeterLayout::TOP + slot % 5 * MeterLayout::HEIGHT);
            assert!(label.y + label.height <= GRAPH.1 && label.x >= nsf_screen::TRACK_BAR.0);
            if slot >= 5 {
                assert!(label.x + meters.width < meters.origin(slot - 5).0);
            }
            for run in layout.text.iter().filter(|t| t.x < label.x && t.y < label.y + label.height
                && t.y + t.height > label.y) {
                let width: i32 = run.text.chars().map(|c| {
                    if c.is_ascii() { (run.height * 3 + 2) / 5 } else { run.height }
                }).sum();
                assert!(run.x + width <= label.x, "{flags:#04x} {:?} overlaps {name}", run.text);
            }
            slot += 1;
        }
        assert_eq!(slot, 5 + flags.count_ones() as i32);
        assert_eq!(layout.bars.max_height, nsf_screen::bars().max_height);
    }
}

#[test]
fn nsf_progress_uses_subsecond_audio_time_without_rerasterizing_the_clock() {
    use yukines_desktop::app_session::MediaStatus;

    let mut media = MediaStatus::default();
    media.song = Some((2, 3));
    media.nsf_duration_ms = Some(600);
    media.nsf_fade_ms = 200;
    let snapshot = |media: &MediaStatus| media.nsf_frame(&[0.0; nsf_screen::SPECTRUM_BAR_COUNT]).unwrap();
    let first = snapshot(&media);
    assert_eq!(first.playback_fraction(), Some(0.0));
    media.nsf_elapsed_ms = 600;
    media.nsf_channel_levels[0] = 13;
    let fading = snapshot(&media);
    assert_eq!(fading.playback_fraction(), Some(0.75));
    assert_eq!(first.channel_levels[0], 0);
    assert_eq!(fading.channel_levels[0], 13);
    assert_eq!(first.panel, fading.panel);
    media.nsf_elapsed_ms = 900;
    assert_eq!(snapshot(&media).playback_fraction(), Some(1.0));
    media.nsf_duration_ms = None;
    assert_eq!(snapshot(&media).playback_fraction(), None);
}

#[test]
fn nsf_raster_scale_tracks_the_visible_area_without_changing_pointer_coordinates() {
    for rotation in 0..4 {
        for (width, height, expected) in [
            (256, 240, 1),
            (512, 480, 2),
            (600, 560, 3),
            (1920, 1080, 5),
            (3840, 2160, 6),
        ] {
            let (w, h) = if rotation & 1 == 0 { (width, height) } else { (height, width) };
            let layout = VideoLayout::compute(w, h, 256, 240, 1.0, rotation, true, false);
            assert_eq!(nsf_screen::display_scale(&layout), expected);
            assert_eq!((layout.source_w, layout.source_h), (256, 240));
        }
    }
    let cropped = VideoLayout::compute(717, 672, 239, 224, 1.0, 0, false, false);
    assert_eq!(nsf_screen::display_scale(&cropped), 3);
}

#[test]
fn nsf_transport_hit_test_survives_rotation_and_flip_inverse_transform() {
    // Brute-force the inverse mapping so the test fails if rotation/flip handling drifts.
    for rotation in 0..4u32 {
        for flip in [false, true] {
            let layout = VideoLayout::compute(256, 240, 256, 240, 1.0, rotation, flip, false);
            let (x, y, w, h) = nsf_screen::PREVIOUS;
            let target = ((x + w / 2) as u16, (y + h / 2) as u16);
            let mut mapped = None;
            'search: for cy in 0..240 {
                for cx in 0..256 {
                    if layout.client_to_nes(cx, cy) == Some(target) {
                        mapped = Some((cx, cy));
                        break 'search;
                    }
                }
            }
            let (cx, cy) = mapped.expect("inverse transform must cover every source pixel");
            let back = layout.client_to_nes(cx, cy).expect("mapping");
            assert_eq!(
                nsf_screen::hit_test(i32::from(back.0), i32::from(back.1), 12),
                NsfAction::Previous,
                "rotation {rotation} flip {flip}"
            );
            // Outside the image (letterbox area) nothing maps.
            let stretched = VideoLayout::compute(320, 260, 256, 240, 1.0, rotation, flip, false);
            assert!(stretched.client_to_nes(0, 0).is_none());
        }
    }
}

#[test]
fn nsf_spectrum_analyzer_matches_reference_fft_bands_and_scale() {
    let mut analyzer = nsf_screen::NsfSpectrumAnalyzer::new();
    let sample_rate = 48_000u32;
    let frame_len = 800usize; // ~60 fps
    let mut phase = 0.0f64;
    let freq = 1000.0f64; // sits at the boundary of band 3/4 (column ~112)
    let mut buf = vec![0i16; frame_len];

    // Push enough frames to fill the 8192-sample window and trigger analysis.
    for _ in 0..14 {
        for sample in &mut buf {
            *sample = ((phase * std::f64::consts::TAU).sin() * 4000.0) as i16;
            phase += freq / f64::from(sample_rate);
        }
        analyzer.push(&buf, sample_rate, 1);
    }

    let levels = analyzer.levels();
    assert_eq!(levels.len(), 224);
    let (peak_idx, peak_val) = levels
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("non-empty spectrum");
    // 1000 Hz sits right at the edge between range 3 (700..1000 Hz, cols 84..112)
    // and range 4 (1000..2000 Hz, cols 112..140).
    assert!(
        (108..=115).contains(&peak_idx),
        "expected 1000 Hz peak near column 112, got {peak_idx} (level {peak_val})"
    );
    // Log2 compressed height for a 4000-amplitude sine must be clearly visible (> 50% height).
    assert!(
        peak_val > 0.5,
        "expected visible log-compressed bar height (> 0.5), got {peak_val}"
    );
    // Distant frequency bands should stay near zero.
    assert!(
        levels[10] < 0.05 && levels[200] < 0.05,
        "unexpected leakage: low={}, high={}",
        levels[10],
        levels[200]
    );

    analyzer.reset();
    assert!(analyzer.levels().iter().all(|&v| v == 0.0));
}

#[test]
fn osd_controller_hud_draws_a_detailed_nes_pad_silhouette() {
    let layout = osd::layout(&OsdState {
        enabled: true,
        show_input: true,
        input_players: 2,
        pads: [0x10 | 0x01 | 0x04, 0, 0, 0],
        ..Default::default()
    });
    assert!(layout.text.is_empty());
    let x0 = 4;
    let y0 = 240 - 4 - osd::PAD_LOGICAL_H;
    let x1 = x0 + osd::PAD_LOGICAL_W;
    let y1 = y0 + osd::PAD_LOGICAL_H;
    // Two pads are drawn by default; every HUD fill stays inside that strip.
    let x2 = x0 + 2 * (osd::PAD_LOGICAL_W + 2);
    assert!(layout
        .fills
        .iter()
        .all(|f| f.x >= x0 && f.y >= y0 && f.x + f.w <= x2 && f.y + f.h <= y1));
    // Rounded shell corners leave the extreme corner pixels transparent.
    let covers = |px: i32, py: i32| {
        layout
            .fills
            .iter()
            .any(|f| px >= f.x && px < f.x + f.w && py >= f.y && py < f.y + f.h)
    };
    assert!(!covers(x0, y0) && !covers(x1 - 1, y0));
    assert!(!covers(x0, y1 - 1) && !covers(x1 - 1, y1 - 1));
    // Detailed widget: border/bevel, D-pad arms + pivot, 2 pill keys, player badge,
    // 2 round face buttons with legends and 2 turbo indicator slots.
    assert!(layout.fills.len() >= 80);
    // Pressed Up, A and SELECT render white; idle buttons stay dark.
    assert!(layout.fills.iter().any(|f| f.rgba == [255, 255, 255, 255]));
    assert!(layout.fills.iter().any(|f| f.rgba == [26, 26, 32, 255]));
    // A turbo hold shows the amber marker even when the normal button is released.
    let turbo = osd::layout(&OsdState {
        enabled: true,
        show_input: true,
        input_players: 2,
        turbo: [(true, false), (false, true), (false, false), (false, false)],
        ..Default::default()
    });
    // Each held Turbo button contributes its amber face (7 rows) plus one 3x1 marker.
    assert_eq!(
        turbo
            .fills
            .iter()
            .filter(|f| f.rgba == [255, 210, 64, 255])
            .count(),
        16
    );
}
