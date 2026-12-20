//! Stage 3 peripheral protocols through the CPU bus and host session.

use std::fs;
use std::path::Path;
use yukines_bridge::{
    BatteryMode, BootConfig, ExpansionDevice, FrameInput, HostSession, Key, KeyboardState,
    LiveConfig, PortDevice,
};
use yukines_core::rom::ConsoleKind;
use yukines_core::Emulator;
use yukines_desktop::app_session::{battery_filename, AppSession};
use yukines_desktop::config::Config;
use yukines_desktop::input::InputRouter;
use yukines_desktop::native_ui::sdl_input::{winforms_key, GamepadState};
use yukines_desktop::ui::{barcode_dialog, menus};
use yukines_tests::synthetic_rom::{build, Spec};
use yukines_tests::TempDirGuard;

fn rom(id: u8) -> Vec<u8> {
    let mut data = build(Spec {
        nes2: true,
        ..Spec::default()
    });
    data[15] = id;
    data
}

fn emulator(id: u8) -> Emulator {
    let mut emu = Emulator::new();
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(&rom(id), "stage3.nes").unwrap();
    emu
}

fn restore(emu: &Emulator, id: u8) -> Emulator {
    let mut next = emulator(id);
    next.load_state(&emu.save_state().unwrap()).unwrap();
    next
}

fn write(emu: &mut Emulator, value: u8) {
    emu.bus_mut().cpu_write(0x4016, value, 0);
}

fn read(emu: &mut Emulator, addr: u16, mask: u8) -> u8 {
    emu.bus_mut().cpu_read(addr, 0) & mask
}

fn serial(emu: &mut Emulator, addr: u16, bit: u8, count: usize) -> u32 {
    (0..count).fold(0, |value, i| {
        value | (u32::from(read(emu, addr, 1 << bit) >> bit) << i)
    })
}

fn latch(emu: &mut Emulator, value: u8) {
    write(emu, value | 1);
    write(emu, value & !1);
}

fn clock(emu: &mut Emulator, cycles: u32) {
    for _ in 0..cycles {
        emu.bus_mut().tick_apu();
    }
}

fn keys(list: &[Key]) -> KeyboardState {
    let mut state = KeyboardState::default();
    for &key in list {
        state.set(key, true);
    }
    state
}

#[test]
fn header_and_manual_expansion_selection_cover_every_stage3_device() {
    use ExpansionDevice::*;
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    for device in [
        AsciiTurboFile,
        BattleBox,
        BarcodeBattler,
        KonamiHyperShot,
        JissenMahjong,
        PartyTap,
        ExcitingBoxing,
        Pachinko,
        HoriTrack,
        TopRider,
        PokkunMoguraa,
        FcnsController,
        CityPatrolmanLightgun,
    ] {
        host.set_boot_config(BootConfig::default());
        host.load_bytes(&rom(device as u8), "stage3.nes").unwrap();
        assert_eq!(host.expansion_device(), Some(device));
        assert_eq!(host.has_barcode_reader(), device == BarcodeBattler);
        assert_eq!(host.has_mouse(), device == HoriTrack);
        host.set_boot_config(BootConfig {
            expansion_device: None,
            ..BootConfig::default()
        });
        host.reconnect_devices();
        assert_eq!(host.expansion_device(), Option::None);
        let state = host.save_state().unwrap();
        host.set_boot_config(BootConfig {
            expansion_device: device,
            ..BootConfig::default()
        });
        host.load_bytes(&rom(0), "stage3.nes").unwrap();
        assert_eq!(host.expansion_device(), Some(device));
        host.load_bytes(&rom(device as u8), "stage3.nes").unwrap();
        host.load_state(&state).unwrap();
        assert_eq!(host.expansion_device(), Option::None);
        if matches!(device, AsciiTurboFile | BattleBox) {
            // Inactive storage is included so it remains available after hot-plug.
            assert!(host.has_peripheral_storage());
        }
    }
}

#[test]
fn konami_hyper_shot_reads_run_and_jump_with_independent_player_gates() {
    let mut emu = emulator(0x12);
    emu.set_buttons1(2);
    emu.set_buttons2(1);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x12);
    write(&mut emu, 4);
    emu = restore(&emu, 0x12);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x10);
    write(&mut emu, 2);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 2);
    write(&mut emu, 6);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0);
}

#[test]
fn jissen_mahjong_selects_tile_and_action_rows_and_shifts_d1() {
    let mut emu = emulator(0x15);
    emu.bus_mut().input.set_keyboard(keys(&[
        Key::A,
        Key::H,
        Key::M,
        Key::N,
        Key::Num3,
        Key::Enter,
    ]));
    for (row, expected) in [(0, 0), (2, 0x0c), (4, 0x81), (6, 0x48)] {
        latch(&mut emu, row);
        let low = serial(&mut emu, 0x4017, 1, 3);
        emu = restore(&emu, 0x15);
        assert_eq!(low | serial(&mut emu, 0x4017, 1, 5) << 3, expected);
        assert_eq!(read(&mut emu, 0x4017, 2), 0);
    }
}

#[test]
fn party_tap_reads_two_groups_and_repeats_its_signature() {
    let mut emu = emulator(0x16);
    emu.bus_mut()
        .input
        .set_keyboard(keys(&[Key::Num1, Key::Num3, Key::Num5]));
    write(&mut emu, 1);
    assert_eq!(read(&mut emu, 0x4017, 0x1c), 0x14);
    assert_eq!(read(&mut emu, 0x4017, 0x1c), 0x14);
    write(&mut emu, 0);
    assert_eq!(read(&mut emu, 0x4017, 0x1c), 0x14);
    emu = restore(&emu, 0x16);
    assert_eq!(read(&mut emu, 0x4017, 0x1c), 8);
    for _ in 0..16 {
        assert_eq!(read(&mut emu, 0x4017, 0x1c), 0x14);
    }
}

#[test]
fn exciting_boxing_reads_active_low_sensor_banks() {
    let mut emu = emulator(0x14);
    emu.bus_mut()
        .input
        .set_keyboard(keys(&[Key::Q, Key::Left, Key::S, Key::W]));
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x14);
    write(&mut emu, 2);
    emu = restore(&emu, 0x14);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x0a);
}

#[test]
fn pachinko_latches_a_pad_and_an_inverted_msb_first_spring_lever() {
    let mut emu = emulator(0x13);
    emu.set_buttons1(0x89);
    for _ in 0..20 {
        emu.bus_mut().input.set_mouse(0, 0, true, false);
    }
    latch(&mut emu, 0);
    assert_eq!(serial(&mut emu, 0x4016, 1, 8), 0x89);
    emu = restore(&emu, 0x13);
    assert_eq!(
        serial(&mut emu, 0x4016, 1, 8),
        u32::from(!20u8.reverse_bits())
    );
    assert_eq!(serial(&mut emu, 0x4016, 1, 4), 0xf);
    emu.bus_mut().input.set_mouse(0, 0, false, false);
    latch(&mut emu, 0);
    assert_eq!(
        serial(&mut emu, 0x4016, 1, 16),
        u32::from(!19u8.reverse_bits()) << 8 | 0x89
    );
}

#[test]
fn hori_track_latches_buttons_signed_deltas_and_signature() {
    let mut emu = emulator(0);
    emu.config.expansion_device = ExpansionDevice::HoriTrack;
    emu.reconnect_devices();
    emu.set_buttons1(0x18);
    emu.bus_mut().input.set_mouse(11, -11, true, true);
    latch(&mut emu, 0);
    assert_eq!(serial(&mut emu, 0x4016, 1, 8), 0x1b);
    emu = restore(&emu, 0);
    assert_eq!(serial(&mut emu, 0x4016, 1, 16), 0x091e);
    assert_eq!(serial(&mut emu, 0x4016, 1, 3), 7);
    latch(&mut emu, 0);
    assert_eq!(serial(&mut emu, 0x4016, 1, 24), 0x09d41b);
}

#[test]
fn top_rider_clocks_two_independent_eight_bit_reports() {
    let mut emu = emulator(0x1b);
    emu.set_buttons1(0x88);
    emu.bus_mut()
        .input
        .set_keyboard(keys(&[Key::C, Key::Down, Key::Up, Key::A]));
    write(&mut emu, 3);
    latch(&mut emu, 0);
    let mut reports = [0, 0];
    for i in 0..8 {
        let bits = read(&mut emu, 0x4017, 0x18);
        reports[0] |= (bits >> 3 & 1) << i;
        reports[1] |= (bits >> 4) << i;
        if i == 3 {
            emu = restore(&emu, 0x1b);
        }
    }
    assert_eq!(reports, [0x41, 0x6c]);
    assert_eq!(read(&mut emu, 0x4017, 0x18), 0);
}

#[test]
fn pokkun_moguraa_latches_three_active_low_rows_with_priority() {
    let mut emu = emulator(0x1a);
    emu.bus_mut()
        .input
        .set_keyboard(keys(&[Key::Num2, Key::E, Key::A, Key::F]));
    write(&mut emu, 6);
    emu = restore(&emu, 0x1a);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x0c);
    write(&mut emu, 4);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x0c);
    write(&mut emu, 5);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x16);
    write(&mut emu, 3);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x1a);
    write(&mut emu, 7);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x1e);
}

#[test]
fn fcns_reports_pad_keypad_and_ends_with_a_high_line() {
    let mut emu = emulator(0x3b);
    emu.set_buttons1(0x40);
    emu.bus_mut().input.set_keyboard(keys(&[
        Key::Num0,
        Key::Num9,
        Key::NumpadMultiply,
        Key::Dot,
        Key::Esc,
    ]));
    latch(&mut emu, 0);
    assert_eq!(serial(&mut emu, 0x4016, 1, 8), 0x40);
    emu = restore(&emu, 0x3b);
    assert_eq!(serial(&mut emu, 0x4016, 1, 16), 0x9601);
    assert_eq!(serial(&mut emu, 0x4016, 1, 5), 0x1f);
}

#[test]
fn snes_header_connects_both_ports_and_each_port_can_be_overridden() {
    let mut host = HostSession::new();
    host.load_bytes(&rom(0x2b), "stage3.nes").unwrap();
    assert_eq!(host.snes_ports(), [true; 2]);
    host.apply_input(&FrameInput {
        pad: [0x89, 0x42, 0, 0],
        snes_extra: [0x0a, 0x05],
        ..FrameInput::default()
    })
    .unwrap();
    let state = host.save_state().unwrap();
    let mut emu = emulator(0x2b);
    emu.config.port1_device = "SnesMouse".into();
    emu.reconnect_devices();
    assert!(emu.bus().input.has_mouse());
    emu.load_state(&state).unwrap();
    assert!(!emu.bus().input.has_mouse());
    write(&mut emu, 1);
    assert_eq!(read(&mut emu, 0x4016, 1), 1);
    assert_eq!(read(&mut emu, 0x4016, 1), 1);
    write(&mut emu, 0);
    assert_eq!(serial(&mut emu, 0x4016, 0, 8), 0x89);
    emu = restore(&emu, 0x2b);
    assert_eq!(serial(&mut emu, 0x4016, 0, 12), 0xf0a);
    assert_eq!(serial(&mut emu, 0x4017, 0, 18), 0x3_0542);

    host.set_boot_config(BootConfig {
        port1_device: PortDevice::NesController,
        ..BootConfig::default()
    });
    host.reconnect_devices();
    assert_eq!(host.snes_ports(), [false, true]);
    host.set_boot_config(BootConfig {
        port1_device: PortDevice::SnesController,
        ..BootConfig::default()
    });
    host.load_bytes(&rom(0), "stage3.nes").unwrap();
    assert_eq!(host.snes_ports(), [true, false]);
    host.set_boot_config(BootConfig {
        port2_device: PortDevice::SnesController,
        ..BootConfig::default()
    });
    host.reconnect_devices();
    assert_eq!(host.snes_ports(), [false, true]);
}

#[test]
fn barcode_battler_sends_timed_ascii_and_restores_mid_bit() {
    let mut host = HostSession::new();
    host.load_bytes(&rom(0x18), "stage3.nes").unwrap();
    assert!(!host.set_barcode("1234xyz8"));
    assert!(host.set_barcode("00123456"));
    let mut emu = emulator(0x18);
    emu.load_state(&host.save_state().unwrap()).unwrap();
    let frame = b"     00123456EPOCH\r\n";
    let boundary = |bit: u32| (bit * 3_579_545).div_ceil(2400);
    for bit in 0..200 {
        let expected = match bit % 10 {
            0 => 4,
            9 => 0,
            index => ((!frame[bit as usize / 10] >> (index - 1)) & 1) << 2,
        };
        assert_eq!(read(&mut emu, 0x4017, 4), expected, "bit {bit}");
        assert_eq!(read(&mut emu, 0x4016, 4), 0);
        let cycles = boundary(bit + 1) - boundary(bit);
        clock(&mut emu, cycles - 1);
        if bit == 104 {
            assert!(!emu.set_barcode("invalid"));
            emu = restore(&emu, 0x18);
        }
        assert_eq!(read(&mut emu, 0x4017, 4), expected);
        clock(&mut emu, 1);
    }
    assert_eq!(read(&mut emu, 0x4017, 4), 0);
    assert!(emu.set_barcode("0000000000000"));
    assert_eq!(read(&mut emu, 0x4017, 4), 4);
}

#[test]
fn city_patrolman_latches_interleaved_aim_and_two_buttons_on_out1() {
    let mut image = rom(0x2f);
    image[7] |= 3;
    image[13] = ConsoleKind::Vt02 as u8;
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&image, "patrol.nes").unwrap();
    clock(&mut emu, 8192);
    write(&mut emu, 0);
    emu.bus_mut().input.set_pointer(0, 0xa1, 8 + 0x56, true);
    emu.bus_mut().input.set_mouse(0, 0, false, true);
    clock(&mut emu, 8191);
    write(&mut emu, 2);
    assert_eq!(read(&mut emu, 0x4016, 3), 3); // Still the previous, off-screen sample.
    clock(&mut emu, 1);
    write(&mut emu, 2);
    let (mut x, mut y) = (0, 0);
    for i in 0..8 {
        let pair = read(&mut emu, 0x4016, 3);
        x |= (pair & 1) << i;
        y |= (pair >> 1) << i;
        if i == 3 {
            let mut next = Emulator::new();
            next.load_rom_from_bytes(&image, "patrol.nes").unwrap();
            next.load_state(&emu.save_state().unwrap()).unwrap();
            emu = next;
            write(&mut emu, 0);
            read(&mut emu, 0x4016, 3);
            write(&mut emu, 2);
        }
    }
    assert_eq!((x, y), (0xa1, 0x56));
    assert_eq!(read(&mut emu, 0x4016, 3), 3);
    assert_eq!(read(&mut emu, 0x4016, 3), 1);
    assert_eq!(read(&mut emu, 0x4016, 3), 0);
}

#[cfg(windows)]
#[test]
fn stage3_settings_options_are_localized_and_fit_at_high_dpi() {
    let _locale = super::LocaleGuard::acquire();
    use yukines_desktop::i18n;
    use yukines_desktop::native_ui::{dialog_layout::measure_spec, system::measure_text_width};
    use yukines_desktop::native_ui::DialogValue;
    use yukines_desktop::ui::layout_check::validate_spec;
    use yukines_desktop::ui::settings::{ids, SettingsState};

    const OPTIONS: &[(&str, ExpansionDevice)] = &[
        ("turbofile", ExpansionDevice::AsciiTurboFile),
        ("battle_box", ExpansionDevice::BattleBox),
        ("barcode_battler", ExpansionDevice::BarcodeBattler),
        ("konami_hyper_shot", ExpansionDevice::KonamiHyperShot),
        ("jissen_mahjong", ExpansionDevice::JissenMahjong),
        ("party_tap", ExpansionDevice::PartyTap),
        ("exciting_boxing", ExpansionDevice::ExcitingBoxing),
        ("pachinko", ExpansionDevice::Pachinko),
        ("hori_track", ExpansionDevice::HoriTrack),
        ("top_rider", ExpansionDevice::TopRider),
        ("pokkun_moguraa", ExpansionDevice::PokkunMoguraa),
        ("fcns", ExpansionDevice::FcnsController),
        ("city_patrolman", ExpansionDevice::CityPatrolmanLightgun),
    ];
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    i18n::set_locales_dir(Some(base.join("../yukines-desktop/Locales")));
    for language in ["en", "zh", "ja"] {
        i18n::set_language(language).unwrap();
        let mut settings = SettingsState::new(&Config::default(), false, None, base);
        settings.apply_value(ids::PORT1, DialogValue::Index(6));
        settings.apply_value(ids::PORT2, DialogValue::Index(7));
        for (index, &(_, device)) in OPTIONS.iter().enumerate() {
            settings.apply_value(ids::EXPANSION, DialogValue::Index(index + 9));
            settings.apply().unwrap();
            let boot = settings.config.boot(base);
            assert_eq!(boot.port1_device, PortDevice::SnesController);
            assert_eq!(boot.port2_device, PortDevice::NesController);
            assert_eq!(boot.expansion_device, device);
        }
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
            for (id, key) in OPTIONS
                .iter()
                .map(|&(key, _)| (ids::EXPANSION, format!("option.expansion.{key}")))
                .chain([
                    (ids::PORT1, "option.port.snes_controller".into()),
                    (ids::PORT2, "option.port.nes_controller".into()),
                ])
            {
                let control = measured
                    .iter()
                    .flat_map(|tab| &tab.controls)
                    .find(|control| control.id == id)
                    .unwrap();
                let text = i18n::t(&key);
                assert_ne!(text, key);
                let needed = measure_text_width(&text, dpi) + (24 * dpi / 96) as i32;
                assert!(
                    needed <= control.rect.w,
                    "{language} at {dpi} DPI clips '{text}'"
                );
            }
        }
    }
}

fn turbo_program(emu: &mut Emulator, byte: u8) {
    for i in 0..8 {
        let bit = byte >> i & 1;
        write(emu, 6 | bit);
        write(emu, 2 | bit);
    }
}

fn turbo_read(emu: &mut Emulator) -> u8 {
    (0..8).fold(0, |out, i| {
        let bit = read(emu, 0x4017, 4) >> 2;
        write(emu, 6 | bit);
        write(emu, 2 | bit);
        out | (bit << i)
    })
}

#[test]
fn turbo_file_clocks_bits_wraps_8_kib_and_flushes_on_unload() {
    let dir = TempDirGuard::new("stage3-turbofile");
    let path = dir.join("turbo.nes");
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom(0x21), path.to_str().unwrap())
        .unwrap();
    write(&mut emu, 0);
    turbo_program(&mut emu, 0xa6);
    for _ in 1..8191 {
        turbo_program(&mut emu, 0);
    }
    write(&mut emu, 7);
    let mut emu = restore(&emu, 0x21);
    write(&mut emu, 3); // Completes the write whose rising edge was in the state.
    for _ in 1..8 {
        write(&mut emu, 6);
        write(&mut emu, 2);
    }
    assert_eq!(turbo_read(&mut emu), 0xa6);

    let mut disk = Emulator::new();
    disk.load_rom_from_bytes(&rom(0x21), path.to_str().unwrap())
        .unwrap();
    disk.load_state(&emu.save_state().unwrap()).unwrap();
    disk.unload();
    let bytes = fs::read(path.with_extension("tf")).unwrap();
    assert_eq!(bytes.len(), 8192);
    assert_eq!((bytes[0], bytes[8191]), (0xa6, 1));
    disk.load_rom_from_bytes(&rom(0x21), path.to_str().unwrap())
        .unwrap();
    assert_eq!(turbo_read(&mut disk), 0xa6);
    assert!(!path.with_extension("sav").exists());
}

fn battle_send(emu: &mut Emulator, bits: u16, count: usize) {
    for i in 0..count {
        let bit = ((bits >> i) as u8 & 1) << 4;
        if read(emu, 0x4017, 0x10) != bit {
            assert_eq!(read(emu, 0x4017, 0x10), bit);
        }
        write(emu, 1);
        write(emu, 0);
    }
}

fn battle_command(emu: &mut Emulator, command: u16, address: u16) {
    battle_send(emu, address | ((command ^ 0x7f) << 8), 16);
}

fn battle_read(emu: &mut Emulator, address: u16) -> u16 {
    battle_command(emu, 1, address);
    (0..16).fold(0, |out, i| {
        let bit = u16::from(read(emu, 0x4017, 8) >> 3);
        write(emu, 1);
        write(emu, 0);
        out | (bit << i)
    })
}

fn switch_battle_chip(emu: &mut Emulator) {
    write(emu, 1);
    read(emu, 0x4017, 0x18);
    write(emu, 0);
}

#[test]
fn battle_box_programs_reads_and_erases_two_chips_and_restores_mid_word() {
    let mut emu = emulator(0x22);
    battle_command(&mut emu, 6, 32);
    battle_send(&mut emu, 0xf65a, 16);
    assert_eq!(battle_read(&mut emu, 32), 0);
    battle_command(&mut emu, 9, 0);
    battle_command(&mut emu, 6, 32);
    battle_send(&mut emu, 0x5a, 8);
    emu = restore(&emu, 0x22);
    battle_send(&mut emu, 0xf6, 8);
    assert_eq!(battle_read(&mut emu, 32), 0xf65a);
    switch_battle_chip(&mut emu);
    assert_eq!(battle_read(&mut emu, 32), 0);
    battle_command(&mut emu, 9, 0);
    battle_command(&mut emu, 6, 32);
    battle_send(&mut emu, 0xa537, 16);
    assert_eq!(battle_read(&mut emu, 32), 0xa537);
    battle_command(&mut emu, 11, 0);
    battle_command(&mut emu, 12, 0);
    assert_eq!(battle_read(&mut emu, 32), 0xa537);
    battle_command(&mut emu, 9, 0);
    battle_command(&mut emu, 12, 0);
    assert_eq!(battle_read(&mut emu, 32), 0);
    switch_battle_chip(&mut emu);
    assert_eq!(battle_read(&mut emu, 32), 0xf65a);
}

#[test]
fn desktop_auto_loads_and_flushes_both_storage_sidecars_without_cart_sram() {
    let dir = TempDirGuard::new("stage3-sidecars");
    let path = dir.join("no-cart-battery.nes");
    let saves = dir.join("Save");
    let image = rom(0x22);
    let sidecar = saves
        .join(battery_filename(&path, &image))
        .with_extension("battlebox.sav");
    fs::write(&path, image).unwrap();
    let mut app = AppSession::with_save_dir(saves);
    app.open(
        path.clone(),
        &BootConfig::default(),
        LiveConfig::default(),
        Default::default(),
        false,
    )
    .unwrap();
    assert!(!app.host.has_save_ram());
    assert!(app.host.has_peripheral_storage());
    let mut emu = emulator(0x22);
    battle_command(&mut emu, 9, 0);
    battle_command(&mut emu, 6, 0x7f);
    battle_send(&mut emu, 0xbeef, 16);
    app.host.load_state(&emu.save_state().unwrap()).unwrap();
    app.host.save_battery_disk().unwrap();
    let data = fs::read(&sidecar).unwrap();
    assert_eq!(data.len(), 512);
    assert_eq!(&data[254..256], &[0xef, 0xbe]);
    app.unload().unwrap();

    let mut open = BootConfig {
        expansion_device: ExpansionDevice::None,
        ..BootConfig::default()
    };
    app.open(
        path.clone(),
        &open,
        LiveConfig::default(),
        Default::default(),
        false,
    )
    .unwrap();
    assert!(!app.host.has_peripheral_storage());
    open.expansion_device = ExpansionDevice::BattleBox;
    app.host.set_boot_config(open.clone());
    app.host.reconnect_devices();
    emu.load_state(&app.host.save_state().unwrap()).unwrap();
    assert_eq!(battle_read(&mut emu, 0x7f), 0xbeef);
    battle_command(&mut emu, 9, 0);
    battle_command(&mut emu, 6, 0x7f);
    battle_send(&mut emu, 0xa156, 16);
    app.host.load_state(&emu.save_state().unwrap()).unwrap();
    app.state(None, 3, true).unwrap();
    assert_eq!(&fs::read(&sidecar).unwrap()[254..256], &[0x56, 0xa1]);
    assert!(app.media.slots_used()[3]);
    assert!(!path.with_extension("nes.slot3.state").exists());

    open.expansion_device = ExpansionDevice::AsciiTurboFile;
    app.host.set_boot_config(open);
    app.host.reconnect_devices();
    emu.load_state(&app.host.save_state().unwrap()).unwrap();
    turbo_program(&mut emu, 0x3a);
    app.host.load_state(&emu.save_state().unwrap()).unwrap();
    app.unload().unwrap();
    assert_eq!(fs::read(path.with_extension("tf")).unwrap()[0], 0x3a);
    assert!(!path.with_extension("battlebox.sav").exists());
    assert!(!path.with_extension("sav").exists());
}

#[test]
fn host_managed_storage_does_not_use_sidecars_and_retains_data_after_reconnect_and_reset() {
    let dir = TempDirGuard::new("stage3-host-managed");
    let path = dir.join("host-managed.nes");
    let mut existing = [0; 8192];
    existing[0] = 0x9a;
    fs::write(path.with_extension("tf"), existing).unwrap();
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    host.load_bytes(&rom(0x21), path.to_str().unwrap()).unwrap();
    let mut emu = emulator(0x21);
    emu.load_state(&host.save_state().unwrap()).unwrap();
    assert_eq!(turbo_read(&mut emu), 0);
    write(&mut emu, 0);
    turbo_program(&mut emu, 0x43);
    emu.config.expansion_device = ExpansionDevice::None;
    emu.reconnect_devices();
    emu.config.expansion_device = ExpansionDevice::Auto;
    emu.reset();
    assert_eq!(turbo_read(&mut emu), 0x43);
    host.load_state(&emu.save_state().unwrap()).unwrap();
    host.unload();
    assert_eq!(fs::read(path.with_extension("tf")).unwrap(), existing);
}

#[test]
fn desktop_input_and_barcode_dialog_reach_the_selected_hardware() {
    let _locale = super::LocaleGuard::acquire();
    let mut cfg = Config::default();
    cfg.set("Port2Device", "SnesController");
    cfg.set("ExpansionDevice", "PokkunMoguraa");
    let mut host = HostSession::new();
    host.set_boot_config(cfg.boot(Path::new(".")));
    host.load_bytes(&rom(0), "stage3.nes").unwrap();
    let mut router = InputRouter::default();
    router.set_peripherals(host.expansion_device(), host.snes_ports());
    for name in ["R", "NumPad0", "Decimal", "Subtract"] {
        router.key(winforms_key(name).unwrap(), 0, true);
    }
    let pad = GamepadState {
        id: 1,
        guid: String::new(),
        path: String::new(),
        nes_buttons: 1,
        sdl_buttons: 1 << 1 | 1 << 3 | 1 << 10,
        binding_inputs: 0,
        pressed_bindings: 0,
    };
    let (state, actions) = router.update(&cfg, [None, Some(&pad), None, None], true);
    assert!(!actions.contains(&"SoftReset"));
    host.apply_input(&state.frame(0)).unwrap();
    let mut emu = emulator(0);
    emu.load_state(&host.save_state().unwrap()).unwrap();
    write(&mut emu, 5);
    assert_eq!(read(&mut emu, 0x4017, 0x1e), 0x0e);
    latch(&mut emu, 0);
    assert_eq!(serial(&mut emu, 0x4017, 0, 16), 0x0f01);

    let mut dialog = barcode_dialog::BarcodeState::default();
    dialog.generate();
    let code = dialog.code().unwrap();
    for (mapper, id) in [(157, 0), (0, 0x18), (0, 0)] {
        let mut data = build(Spec {
            mapper,
            nes2: true,
            ..Spec::default()
        });
        data[15] = id;
        host.set_boot_config(BootConfig::default());
        host.load_bytes(&data, "stage3.nes").unwrap();
        let expected = id != 0 || mapper == 157;
        let snapshot = menus::MenuSnapshot {
            has_barcode_reader: host.has_barcode_reader(),
            ..Default::default()
        };
        let menu = menus::build_menu(&snapshot, false);
        assert!(menus::collect_items(&menu)
            .iter()
            .any(|(id, _, _, enabled)| { *id == menus::ids::BARCODE && *enabled == expected }));
        assert_eq!(host.set_barcode(code), expected);
    }
}
