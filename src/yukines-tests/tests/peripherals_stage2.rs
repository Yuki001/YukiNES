//! Exercises Stage 2 through the CPU registers and desktop/bridge input paths.

use std::path::PathBuf;
use yukines_bridge::{
    BootConfig, ExpansionDevice, FrameInput, HostSession, Key, KeyboardState, PortDevice,
    TapeFormat, TapeStatus,
};
use yukines_core::{input::TapeImage, Emulator};
use yukines_desktop::config::Config;
use yukines_desktop::input::InputRouter;
use yukines_desktop::native_ui::sdl_input::winforms_key;
use yukines_desktop::ui::menus;
use yukines_tests::synthetic_rom::{build, Spec};
use yukines_tests::testrom_path;

#[path = "peripherals_stage2/automatic.rs"]
mod automatic;

fn rom(device: u8) -> Vec<u8> {
    let mut bytes = build(Spec {
        nes2: true,
        ..Spec::default()
    });
    bytes[15] = device;
    bytes
}

fn emulator(device: u8) -> Emulator {
    let mut emu = Emulator::new();
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(&rom(device), "stage2.nes").unwrap();
    emu
}

fn restore(source: &Emulator, device: u8) -> Emulator {
    let mut restored = emulator(device);
    restored.load_state(&source.save_state().unwrap()).unwrap();
    restored
}

fn write(emu: &mut Emulator, value: u8) {
    emu.bus_mut().cpu_write(0x4016, value, 0);
}

fn read(emu: &mut Emulator, port: usize, mask: u8) -> u8 {
    emu.bus_mut().cpu_read(0x4016 + port as u16, 0) & mask
}

fn serial(emu: &mut Emulator, port: usize, bit: u8, count: usize) -> u32 {
    (0..count).fold(0, |report, _| {
        (report << 1) | u32::from(read(emu, port, 1 << bit) >> bit)
    })
}

fn keys(pressed: &[Key]) -> KeyboardState {
    let mut keys = KeyboardState::default();
    for &key in pressed {
        keys.set(key, true);
    }
    keys
}

#[test]
fn family_basic_scans_nine_rows_and_the_empty_wrap_row() {
    let mut emu = emulator(0x23);
    emu.bus_mut()
        .input
        .set_keyboard(keys(&[Key::F8, Key::Kana, Key::A, Key::Down]));
    write(&mut emu, 1);
    assert_eq!(read(&mut emu, 1, 0x1e), 0);
    write(&mut emu, 5);
    assert_eq!(read(&mut emu, 1, 0x1e), 0x1c);
    write(&mut emu, 6);
    assert_eq!(read(&mut emu, 1, 0x1e), 0x1c);
    emu = restore(&emu, 0x23);
    assert_eq!(read(&mut emu, 1, 0x1e), 0x1c);
    for row in 1..=10 {
        write(&mut emu, 4);
        let low = match row {
            6 => 0x0e,
            10 => 0x1c,
            _ => 0x1e,
        };
        assert_eq!(read(&mut emu, 1, 0x1e), low, "row {row}, first half");
        write(&mut emu, 6);
        let high = if row == 8 || row == 10 { 0x1c } else { 0x1e };
        assert_eq!(read(&mut emu, 1, 0x1e), high, "row {row}, second half");
    }
}

#[test]
fn subor_idle_keyboard_releases_plus_and_preserves_the_keypad_during_a_scan() {
    for device in [0x26, 0x27, 0x28, 0x36] {
        let mut emu = emulator(device);
        write(&mut emu, 5);
        for _ in 0..9 {
            write(&mut emu, 6);
            write(&mut emu, 4);
        }
        write(&mut emu, 6);
        assert_eq!(read(&mut emu, 1, 0x1e), 0x1e);
        emu.bus_mut()
            .input
            .set_keyboard(keys(&[Key::Numpad6, Key::F12]));
        assert_eq!(read(&mut emu, 1, 0x1e), 0x1c);
        emu = restore(&emu, device);
        emu.bus_mut().input.set_keyboard(keys(&[Key::Space]));
        assert_eq!(read(&mut emu, 1, 0x1e), 0x1e);
        emu.bus_mut().input.set_keyboard(keys(&[Key::Numpad6]));
        assert_eq!(read(&mut emu, 1, 0x1e), 0x1e);
        write(&mut emu, 5);
        for _ in 0..9 {
            write(&mut emu, 6);
            write(&mut emu, 4);
        }
        assert_eq!(read(&mut emu, 1, 0x1e), 0x1c);
    }
}

#[test]
fn subor_scans_extended_rows_on_all_four_header_variants() {
    for device in [0x26, 0x27, 0x28, 0x36] {
        let mut emu = emulator(device);
        assert_eq!(emu.bus().input.has_mouse(), device != 0x26);
        emu.bus_mut()
            .input
            .set_keyboard(keys(&[Key::Num4, Key::RightCtrl, Key::Numpad5]));
        write(&mut emu, 5);
        for row in 0..=13 {
            assert_eq!(
                read(&mut emu, 1, 0x1e),
                if row % 13 == 0 { 0x1c } else { 0x1e }
            );
            write(&mut emu, 6);
            if row == 9 {
                emu = restore(&emu, device);
            }
            let high = match row {
                5 => 0x0e,
                9 => 0x1c, // Extended keyboard present.
                11 => 0x1a,
                _ => 0x1e,
            };
            assert_eq!(
                read(&mut emu, 1, 0x1e),
                high,
                "header {device:#x}, row {row}"
            );
            write(&mut emu, 4);
        }
    }
}

#[test]
fn kingwon_keyboard_scans_active_low_and_restores_mid_row() {
    let mut e = emulator(0x3e);
    assert_eq!(e.bus().input.keyboard_device(), Some(ExpansionDevice::KingwonKeyboard));
    assert!(!e.bus().input.has_tape());
    assert_eq!(serial(&mut e, 1, 1, 8), 0xff);
    e.bus_mut().input.set_keyboard(keys(&[
        Key::Z, Key::Q, Key::C, Key::Num2, Key::NumpadPlus, Key::F1,
    ]));
    write(&mut e, 7);
    write(&mut e, 4);
    assert_eq!(read(&mut e, 0, 2), 0);
    assert_eq!(serial(&mut e, 1, 1, 3), 0b010); // Z, A, Q
    write(&mut e, 5);
    write(&mut e, 0); // D2 low leaves the row clock high.
    let mut restored = restore(&e, 0x3e);
    for m in [&mut e, &mut restored] {
        assert_eq!(serial(m, 1, 1, 5), 0x1f);
        write(m, 4);
        assert_eq!(serial(m, 1, 1, 8), 0x7e);
        for row in 2..=13 {
            write(m, 5);
            write(m, 4);
            let expected = match row {
                8 => 0xbf,
                9 => 0xfe,
                13 => 0x5f,
                _ => 0xff,
            };
            assert_eq!(serial(m, 1, 1, 8), expected, "row {row}");
        }
        write(m, 5);
        write(m, 4);
        write(m, 7);
        write(m, 4);
        assert_eq!(serial(m, 1, 1, 8), 0x5f);
        m.soft_reset();
        assert_eq!(m.bus().input.keyboard_device(), Some(ExpansionDevice::KingwonKeyboard));
        m.reset();
        assert_eq!(serial(m, 1, 1, 8), 0xff);
    }
    let mut other = emulator(0x01);
    assert_eq!(read(&mut other, 1, 2), 0);
}

#[test]
fn serial_keyboards_scan_their_own_addresses_rows_and_bit_order() {
    for (device, port, pressed, first_row, second_row, last_row, rows) in [
        (
            0x24,
            1,
            [Key::Esc, Key::F3, Key::NumLock],
            0x01,
            0x80,
            0x80,
            13,
        ),
        (
            0x25,
            0,
            [Key::Space, Key::RightShift, Key::Right],
            0x02,
            0x80,
            0x80,
            10,
        ),
        (
            0x35,
            1,
            [Key::C, Key::Num2, Key::LeftShift],
            0x08,
            0x81,
            0,
            11,
        ),
    ] {
        let mut emu = emulator(device);
        emu.bus_mut().input.set_keyboard(keys(&pressed));
        write(&mut emu, 3);
        write(&mut emu, 2);
        assert_eq!(read(&mut emu, 1 - port, 2), 0);
        assert_eq!(serial(&mut emu, port, 1, 8), first_row);
        write(&mut emu, 4);
        write(&mut emu, 0);
        let prefix = serial(&mut emu, port, 1, 3);
        emu = restore(&emu, device);
        assert_eq!((prefix << 5) | serial(&mut emu, port, 1, 5), second_row);
        for _ in 2..rows {
            write(&mut emu, 4);
            write(&mut emu, 0);
        }
        assert_eq!(serial(&mut emu, port, 1, 8), last_row);
        write(&mut emu, 4);
        write(&mut emu, 0);
        assert_eq!(serial(&mut emu, port, 1, 8), first_row);
    }
}

#[test]
fn expansion_override_is_independent_of_standard_port_mouse_selection() {
    let mut host = HostSession::new();
    host.set_boot_config(BootConfig {
        expansion_device: ExpansionDevice::None,
        ..BootConfig::default()
    });
    host.load_bytes(&rom(0x27), "stage2.nes").unwrap();
    assert!(!host.has_keyboard() && !host.has_tape() && host.has_mouse());
    host.set_boot_config(BootConfig {
        port1_device: PortDevice::SnesMouse,
        port2_device: PortDevice::SuborMouse24,
        expansion_device: ExpansionDevice::GoldenKeyboard,
        ..BootConfig::default()
    });
    host.reconnect_devices();
    assert!(host.has_keyboard() && host.has_tape() && host.has_mouse());
    host.apply_input(&FrameInput {
        keyboard: keys(&[Key::C]),
        mouse_dx: -8,
        mouse_dy: 7,
        mouse_left: true,
        mouse_right: true,
        ..FrameInput::default()
    })
    .unwrap();

    let mut emu = emulator(0x27);
    emu.load_state(&host.save_state().unwrap()).unwrap();
    write(&mut emu, 4);
    write(&mut emu, 0);
    assert_eq!(read(&mut emu, 1, 2), 2);
    write(&mut emu, 1);
    write(&mut emu, 0);
    assert_eq!(serial(&mut emu, 0, 0, 32), 0x00c10788);
    assert_eq!(serial(&mut emu, 1, 0, 24), 0xe60807);
}

#[test]
fn subor_8_bit_reports_keep_continuation_bytes_and_small_motion() {
    let mut emu = emulator(0x27);
    emu.bus_mut().input.set_mouse(-19, 21, true, false);
    write(&mut emu, 1);
    write(&mut emu, 0);
    assert_eq!(serial(&mut emu, 1, 0, 8), 0xb5);
    emu = restore(&emu, 0x27);
    emu.bus_mut().input.set_mouse(-1, 1, false, true);
    for expected in [0x0e, 0x17, 0x74, 0x40] {
        write(&mut emu, 1);
        write(&mut emu, 0);
        assert_eq!(serial(&mut emu, 1, 0, 8), expected);
    }
}

#[test]
fn subor_24_bit_latches_on_exact_write_and_reads_both_port_assignments() {
    for (device, port) in [(0x28, 0), (0x36, 1)] {
        let mut emu = emulator(device);
        emu.bus_mut().input.set_mouse(200, -3, false, true);
        write(&mut emu, 5);
        assert_eq!(serial(&mut emu, port, 0, 24), 0);
        write(&mut emu, 1);
        let high = serial(&mut emu, port, 0, 8);
        emu = restore(&emu, device);
        assert_eq!((high << 16) | serial(&mut emu, port, 0, 16), 0x697f03);
        assert_eq!(serial(&mut emu, port, 0, 3), 0);
        write(&mut emu, 1);
        assert_eq!(serial(&mut emu, port, 0, 24), 0x614900);
    }
}

#[test]
fn snes_mouse_clocks_32_bits_and_cycles_all_sensitivity_levels() {
    let mut emu = emulator(0x29);
    for (i, (level, x, y)) in [(0, 4, 5), (1, 8, 10), (2, 12, 20), (0, 4, 5)]
        .into_iter()
        .enumerate()
    {
        emu.bus_mut().input.set_mouse(4, -5, true, false);
        write(&mut emu, 1);
        if i != 0 {
            read(&mut emu, 0, 1);
        }
        write(&mut emu, 0);
        let first = serial(&mut emu, 0, 0, 11);
        emu = restore(&emu, 0x29);
        let report = (first << 21) | serial(&mut emu, 0, 0, 21);
        let expected = ((0x41 | (level << 4)) << 16) | ((0x80 | y) << 8) | x;
        assert_eq!(report, expected);
        assert_eq!(serial(&mut emu, 0, 0, 3), 7);
    }
}

fn clock(emu: &mut Emulator, cycles: u32) {
    for _ in 0..cycles {
        emu.bus_mut().tick_apu();
    }
}

fn sample_boundary(index: u32) -> u32 {
    (index * 3_579_545).div_ceil(488_120)
}

fn recorded_pattern(device: u8, high: u8, low: u8, format: TapeFormat) -> Vec<u8> {
    let mut emu = emulator(device);
    emu.record_tape().unwrap();
    for sample in 0..8 {
        write(&mut emu, if 0x6d >> sample & 1 != 0 { high } else { low });
        clock(
            &mut emu,
            sample_boundary(sample + 1) - sample_boundary(sample),
        );
        if sample == 3 {
            emu = restore(&emu, device);
            assert_eq!(emu.tape_status(), TapeStatus::Recording);
        }
    }
    emu.stop_tape().unwrap().encode(format)
}

#[test]
fn tape_round_trips_through_tap_and_pcm_with_cycle_accurate_cursor() {
    for format in [TapeFormat::Tap, TapeFormat::Wav] {
        let data = recorded_pattern(0x20, 5, 4, format);
        if format == TapeFormat::Tap {
            assert_eq!(data, [0x6d]); // Mesen-compatible, least significant bit first.
        } else {
            assert_eq!(&data[..4], b"RIFF");
            assert_eq!(&data[44..], &[224, 32, 224, 224, 32, 224, 224, 32]);
        }
        let mut emu = emulator(0x20);
        emu.play_tape(TapeImage::decode(format, &data).unwrap())
            .unwrap();
        write(&mut emu, 0);
        assert_eq!(read(&mut emu, 0, 2), 0);
        write(&mut emu, 4);
        for sample in 0..8 {
            assert_eq!(read(&mut emu, 0, 2), ((0x6d >> sample) & 1) << 1);
            clock(&mut emu, 2);
            if sample == 4 {
                emu = restore(&emu, 0x20);
            }
            assert_eq!(read(&mut emu, 0, 2), ((0x6d >> sample) & 1) << 1);
            clock(
                &mut emu,
                sample_boundary(sample + 1) - sample_boundary(sample) - 2,
            );
        }
        assert_eq!(emu.tape_status(), TapeStatus::Stopped);
        assert_eq!(read(&mut emu, 0, 2), 0);
    }
}

#[test]
fn tape_interfaces_coexist_with_keyboards_and_double_arkanoid() {
    for device in [0x11, 0x20, 0x23, 0x24, 0x25, 0x26, 0x35] {
        let mut emu = emulator(device);
        assert!(emu.has_tape(), "header {device:#x}");
        let image = TapeImage::decode(TapeFormat::Tap, &[1]).unwrap();
        emu.play_tape(image).unwrap();
        write(&mut emu, 4);
        let expected = match device {
            0x25 => 4,
            0x26 => 6,
            _ => 2,
        };
        assert_eq!(read(&mut emu, 0, 6), expected, "header {device:#x}");
        clock(&mut emu, sample_boundary(1));
        assert_eq!(read(&mut emu, 0, 6), 0);
    }
}

#[test]
fn sharp_c1_uses_inverted_4017_d2_and_records_4016_d2() {
    let data = recorded_pattern(0x30, 4, 0, TapeFormat::Tap);
    assert_eq!(data, [0x6d]);
    let mut emu = emulator(0x30);
    assert_eq!(read(&mut emu, 1, 4), 4);
    emu.play_tape(TapeImage::decode(TapeFormat::Tap, &data).unwrap())
        .unwrap();
    assert_eq!(read(&mut emu, 0, 6), 0);
    assert_eq!(read(&mut emu, 1, 4), 0);
    clock(&mut emu, sample_boundary(1));
    assert_eq!(read(&mut emu, 1, 4), 4);
    emu.stop_tape();
    assert_eq!(emu.tape_status(), TapeStatus::Stopped);
}

#[test]
fn wav_accepts_stereo_16_bit_and_rejects_truncated_chunks() {
    let mut pcm = b"RIFF\x2c\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
    pcm.extend_from_slice(&44_100u32.to_le_bytes());
    pcm.extend_from_slice(&176_400u32.to_le_bytes());
    pcm.extend_from_slice(&[4, 0, 16, 0]);
    pcm.extend_from_slice(b"data\x08\0\0\0");
    for sample in [10_000i16, 20_000, -20_000, -10_000] {
        pcm.extend_from_slice(&sample.to_le_bytes());
    }
    let decoded = TapeImage::decode(TapeFormat::Wav, &pcm)
        .unwrap()
        .encode(TapeFormat::Wav);
    assert_eq!(&decoded[44..], &[224, 32]);
    pcm.pop();
    assert!(TapeImage::decode(TapeFormat::Wav, &pcm).is_err());
}

#[test]
fn bridge_exposes_tape_transport() {
    let mut host = HostSession::new();
    assert!(host.record_tape().is_err());
    host.load_bytes(&rom(0x20), "stage2.nes").unwrap();
    host.record_tape().unwrap();
    assert_eq!(host.tape_status(), TapeStatus::Recording);
    host.step_frame().unwrap();
    let bytes = host.recorded_tape(TapeFormat::Tap).unwrap();
    assert!(!bytes.is_empty());
    host.stop_tape();
    assert!(host.recorded_tape(TapeFormat::Tap).is_none());
    host.play_tape(TapeFormat::Tap, &bytes).unwrap();
    assert_eq!(host.tape_status(), TapeStatus::Playing);
    assert!(host.play_tape(TapeFormat::Wav, b"invalid").is_err());
    assert_eq!(host.tape_status(), TapeStatus::Playing);
}

#[test]
fn stage1_inp1_and_all_legacy_versions_remain_loadable() {
    let mut stage1 = emulator(0x11);
    stage1.bus_mut().input.set_pointer(1, 255, 0, true);
    write(&mut stage1, 1);
    write(&mut stage1, 0);
    read(&mut stage1, 1, 0x1e);
    let state = stage1.save_state().unwrap();
    assert!(state.windows(4).any(|tag| tag == b"INP1"));
    let stage2 = state.windows(4).rposition(|tag| tag == b"INP2").unwrap();
    let mut loaded = emulator(0x11);
    loaded.load_state(&state[..stage2]).unwrap();
    assert_eq!(
        (0..9)
            .map(|_| read(&mut loaded, 1, 0x1e))
            .collect::<Vec<_>>(),
        (0..9)
            .map(|_| read(&mut stage1, 1, 0x1e))
            .collect::<Vec<_>>(),
    );

    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut legacy = Emulator::new();
    legacy.config.auto_save_battery = false;
    legacy
        .load_rom(&testrom_path("instr_test/01-basics.nes").to_string_lossy())
        .unwrap();
    for version in 5..=13 {
        let path = fixtures.join(format!("nrom-instr-basics.v{version}.state"));
        legacy.config.expansion_device = ExpansionDevice::FamilyBasicKeyboard;
        legacy.reconnect_devices();
        legacy
            .play_tape(TapeImage::decode(TapeFormat::Tap, &[0xff]).unwrap())
            .unwrap();
        legacy.load_state(&std::fs::read(path).unwrap()).unwrap();
        assert!(legacy.bus().input.has_keyboard());
        assert_eq!(legacy.tape_status(), TapeStatus::Stopped);
    }
}

#[test]
fn desktop_keyboard_mode_routes_keys_and_reserves_scroll_lock() {
    let cfg = Config::default();
    let mut router = InputRouter::default();
    let key = |name| winforms_key(name).unwrap();
    router.set_keyboard_connected(true);
    assert!(router.keyboard_passthrough());
    for name in ["P", "X", "F8", "KanaMode", "NumPad8"] {
        router.key(key(name), 0, true);
    }
    let (state, actions) = router.update(&cfg, [None; 4], true);
    let frame = state.frame(0);
    assert!(actions.is_empty());
    assert_eq!(frame.pad, [0; 4]);
    for key in [Key::P, Key::X, Key::F8, Key::Kana, Key::Numpad8] {
        assert!(frame.keyboard.contains(key));
    }
    let (unfocused, actions) = router.update(&cfg, [None; 4], false);
    assert!(actions.is_empty());
    assert_eq!(unfocused.keyboard, KeyboardState::default());

    router.key(key("Scroll"), 0, true);
    router.key(key("Scroll"), 0, false);
    assert!(!router.keyboard_passthrough());
    router.key(key("P"), 0, true);
    router.key(key("X"), 0, true);
    let (state, actions) = router.update(&cfg, [None; 4], true);
    assert!(actions.contains(&"Pause"));
    assert_eq!(state.frame(0).pad[0] & 1, 1);
    assert_eq!(state.keyboard, KeyboardState::default());

    router.set_keyboard_connected(false);
    router.set_keyboard_connected(true);
    assert!(router.keyboard_passthrough());
    router.move_mouse(-8, 12);
    router.move_mouse(5, 2);
    router.mouse_buttons = (true, true);
    router.pointer = Some((55, 88));
    let (state, _) = router.update(&cfg, [None; 4], true);
    let frame = state.frame(0);
    assert_eq!((frame.mouse_dx, frame.mouse_dy), (-3, 14));
    assert!(frame.mouse_left && frame.mouse_right);
    assert_eq!((frame.pointer_x, frame.pointer_y), (55, 88));
    let (state, _) = router.update(&cfg, [None; 4], true);
    assert_eq!((state.mouse_dx, state.mouse_dy), (0, 0));
}

#[test]
fn desktop_tape_menu_tracks_capability_and_transport() {
    let _locale = super::LocaleGuard::acquire();
    for (available, status) in [
        (false, TapeStatus::Stopped),
        (true, TapeStatus::Stopped),
        (true, TapeStatus::Playing),
        (true, TapeStatus::Recording),
    ] {
        let snapshot = menus::MenuSnapshot {
            has_data_recorder: available,
            tape_status: status,
            ..menus::MenuSnapshot::default()
        };
        let spec = menus::build_menu(&snapshot, false);
        let emulation = spec
            .items
            .iter()
            .find_map(|item| match item {
                menus::MenuItemSpec::Submenu {
                    id: menus::ids::EMU_ROOT,
                    items,
                    ..
                } => Some(items),
                _ => None,
            })
            .unwrap();
        assert!(emulation
            .iter()
            .any(|item| matches!(item, menus::MenuItemSpec::Submenu {
            id: menus::ids::DATA_RECORDER, enabled, .. } if *enabled == available)));
        let commands = menus::collect_items(&spec);
        for (id, expected) in [
            (menus::ids::PLAY_TAPE, available),
            (menus::ids::RECORD_TAPE, available),
            (menus::ids::STOP_TAPE, status != TapeStatus::Stopped),
        ] {
            assert!(commands
                .iter()
                .any(|(cmd, _, _, enabled)| *cmd == id && *enabled == expected));
        }
    }
}

#[cfg(windows)]
#[test]
fn desktop_peripheral_controls_fit_and_apply_in_all_locales() {
    let _locale = super::LocaleGuard::acquire();
    use std::path::Path;
    use yukines_desktop::i18n;
    use yukines_desktop::native_ui::{dialog_layout::measure_spec, system::measure_text_width};
    use yukines_desktop::native_ui::DialogValue;
    use yukines_desktop::ui::{
        layout_check::validate_spec,
        settings::{ids, SettingsState},
    };

    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    i18n::set_locales_dir(Some(base.join("../yukines-desktop/Locales")));
    for language in ["en", "zh", "ja"] {
        i18n::set_language(language).unwrap();
        let mut settings = SettingsState::new(&Config::default(), false, None, base);
        use yukines_desktop::ui::settings::AttachedDevices;
        let mut session = yukines_desktop::app_session::AppSession::new();
        session.host.load_bytes(&rom(0x46), "devices.nes").unwrap();
        session.refresh();
        settings.attached = AttachedDevices::active(&session.media, true);
        assert_eq!(settings.attached.values(), [
            i18n::t("common.none"),
            i18n::t("settings.input.bbk_ps2"),
            i18n::t("settings.input.bbk_keyboard"),
            i18n::t("settings.input.passthrough"),
        ]);
        assert_eq!(AttachedDevices::active(&session.media, false).values()[3],
            i18n::t("settings.input.shortcuts"));
        assert!(!settings.is_dirty());
        settings.apply_value(ids::EXPANSION, DialogValue::Index(7));
        settings.apply_value(ids::PORT1, DialogValue::Index(4));
        settings.apply_value(ids::PORT2, DialogValue::Index(5));
        settings.apply().unwrap();
        let boot = settings.config.boot(base);
        assert_eq!(boot.expansion_device, ExpansionDevice::SharpC1Cassette);
        assert_eq!(boot.port1_device, PortDevice::SuborMouse24);
        assert_eq!(boot.port2_device, PortDevice::SnesMouse);
        let spec = settings.spec();
        for dpi in [96, 192] {
            for result in validate_spec(&spec, dpi) {
                assert!(
                    result.ok(),
                    "{language} at {dpi} DPI: {:?}",
                    result.problems
                );
            }
            let measured = measure_spec(&spec, dpi);
            for (id, labels) in [
                (
                    ids::ATTACHED_BASE + 1,
                    &["settings.input.bbk_ps2", "settings.input.subor_ps2", "option.port.yuxing_mouse"][..],
                ),
                (
                    ids::ATTACHED_BASE + 2,
                    &["settings.input.bbk_keyboard", "settings.input.um_keyboard", "option.expansion.yuxing"][..],
                ),
                (
                    ids::ATTACHED_BASE + 3,
                    &["settings.input.passthrough", "settings.input.shortcuts"][..],
                ),
                (
                    ids::PORT1,
                    &[
                        "option.port.subor_mouse",
                        "option.port.subor_mouse24",
                        "option.port.snes_mouse",
                    ][..],
                ),
                (
                    ids::PORT2,
                    &[
                        "option.port.subor_mouse",
                        "option.port.subor_mouse24",
                        "option.port.snes_mouse",
                    ][..],
                ),
                (
                    ids::EXPANSION,
                    &[
                        "option.expansion.auto",
                        "option.expansion.none",
                        "option.expansion.family_basic",
                        "option.expansion.subor",
                        "option.expansion.pec586",
                        "option.expansion.bit79",
                        "option.expansion.golden",
                        "option.expansion.sharp_c1",
                        "option.expansion.recorder",
                    ][..],
                ),
            ] {
                let control = measured
                    .iter()
                    .flat_map(|tab| &tab.controls)
                    .find(|control| control.id == id)
                    .unwrap();
                for label in labels {
                    let text = i18n::t(label);
                    assert_ne!(text.as_str(), *label, "missing translation for {language}");
                    let needed = measure_text_width(&text, dpi) + (24 * dpi / 96) as i32;
                    assert!(
                        needed <= control.rect.w,
                        "{language} at {dpi} DPI clips '{text}'"
                    );
                }
            }
        }
    }
}
