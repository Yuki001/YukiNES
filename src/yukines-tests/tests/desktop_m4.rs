//! M4 headless acceptance tests: dialog view-models, dirty tracking /
//! `Apply -> edit -> Cancel` rollback, header write-back, `.cht` round-trip,
//! palette transforms and layout bounds at 100% / 150% / 200% DPI.

use std::path::{Path, PathBuf};
use yukines_bridge::tools::{palette_preset, Cheat, GameGenie, ProActionRocky};
use yukines_desktop::config::Config;
use yukines_desktop::ui::cheats_dialog::{
    self, edit_ids, load_cheat_file, save_cheat_file, CheatEditState, CheatFormat, CheatsState,
};
use yukines_desktop::ui::header_dialog::{self, HeaderState};
use yukines_desktop::ui::input_dialog::{self, InputState, PAD_BUTTONS};
use yukines_desktop::ui::layout_check::{validate_footer, validate_spec};
use yukines_desktop::ui::log_dialog::{log_ids, nsf_ids, LogState, NsfState};
use yukines_desktop::ui::palette_dialog::{self, render_probe_frame, PaletteState};
use yukines_desktop::ui::preview::{self, synthetic_ines};
use yukines_desktop::ui::settings::{self, SettingsState};
use yukines_desktop::ui::stereo_dialog::{self, StereoState, CHANNEL_BASE, CHANNEL_NAMES};
use yukines_desktop::native_ui::layout::{
    compute_layout, LayoutNode, RectI32,
};
use yukines_desktop::native_ui::sdl_input::{GamepadState, DEFAULT_GAMEPAD_BINDING};
use yukines_desktop::native_ui::{DialogModel, DialogValue};
use yukines_tests::TempDirGuard;

const DPIS: [u32; 3] = [96, 144, 192];

fn write_rom(dir: &Path) -> PathBuf {
    let path = dir.join("sample.nes");
    std::fs::write(&path, synthetic_ines()).expect("write rom");
    path
}

// ---------------------------------------------------------------------------
// Dialog model / dirty tracking
// ---------------------------------------------------------------------------

#[test]
fn dialog_model_dirty_tracking_apply_and_rollback() {
    let mut model = DialogModel::new();
    model.define_bool(10, false);
    model.define_int(11, 5);
    model.define_text(12, "A");
    assert!(!model.is_dirty());

    assert!(model.set_bool(10, true));
    assert!(model.is_dirty());
    assert_eq!(model.dirty_controls(), vec![10]);

    model.mark_applied();
    assert!(!model.is_dirty());

    assert!(model.set_text(12, "B"));
    model.rollback();
    assert_eq!(model.text_at(12), "A");
    assert_eq!(model.int_at(11, 0), 5);
    assert!(!model.is_dirty());
}

#[test]
fn dialog_model_key_capture_state() {
    let mut model = DialogModel::new();
    model.define_text(20, "X");
    model.begin_capture(20);
    assert_eq!(model.capturing(), Some(20));
    assert!(model.finish_capture("F7"));
    assert_eq!(model.text_at(20), "F7");
    assert!(!model.is_capturing());
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[test]
fn settings_has_eight_tabs_and_all_items() {
    let dir = TempDirGuard::new("m4-settings-spec");
    let state = SettingsState::new(&Config::default(), false, None, dir.path());
    let spec = state.spec();
    assert_eq!(spec.tabs.len(), 8);
    assert_eq!(
        spec.tabs.iter().map(|tab| tab.title.as_str()).collect::<Vec<_>>(),
        vec!["General", "Video", "Audio", "Input", "Shortcuts", "RTA", "Timer", "About"]
    );
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(
                tab.ok(),
                "settings tab {} at {dpi} dpi: {:?}",
                tab.tab,
                tab.problems
            );
        }
        assert!(validate_footer(&spec, dpi).is_empty());
    }
    let total: usize = yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, 96)
        .iter()
        .map(|tab| tab.controls.len())
        .sum();
    assert!(total >= 82, "settings should expose ~82 controls, found {total}");
    assert!(
        state.setting_count() >= 60,
        "settings should bind at least 60 values, found {}",
        state.setting_count()
    );
}

#[test]
fn settings_dirty_apply_edit_cancel() {
    let dir = TempDirGuard::new("m4-settings-rollback");
    let mut state = SettingsState::new(&Config::default(), false, None, dir.path());
    assert!(!state.model.is_dirty());

    assert!(!state.config.flag("PauseInBackground", false));
    state.apply_value(
        settings::ids::PAUSE_BACKGROUND,
        DialogValue::Bool(true),
    );
    assert!(state.model.is_dirty());

    state.apply().expect("apply settings");
    assert!(!state.model.is_dirty());
    assert!(state.config.flag("PauseInBackground", false));

    // Further edit + Cancel must return to the last applied snapshot.
    state.apply_value(settings::ids::PAUSE_BACKGROUND, DialogValue::Bool(false));
    state.apply_value(settings::ids::COMPOSITE_VIDEO, DialogValue::Index(2));
    assert!(state.model.is_dirty());
    state.cancel();
    assert!(!state.model.is_dirty());
    assert!(state.model.bool_at(settings::ids::PAUSE_BACKGROUND, false));
    assert_eq!(state.model.index_at(settings::ids::COMPOSITE_VIDEO, 0), 0);
    assert!(state.config.flag("PauseInBackground", false));
    assert_eq!(state.config.text("CompositeVideo", "Off"), "Off");
}

#[test]
fn settings_fixed_aspect_locked() {
    let dir = TempDirGuard::new("m4-settings-aspect");
    let mut state = SettingsState::new(&Config::default(), true, None, dir.path());
    state.apply_value(settings::ids::ASPECT, DialogValue::Index(2));
    state.apply().expect("apply");
    assert_eq!(state.config.int("AspectRatio", 0), 0);
    assert!(!state.aspect_locked || state.config.int("AspectRatio", 0) == 0);
}

// ---------------------------------------------------------------------------
// Input configuration
// ---------------------------------------------------------------------------

#[test]
fn input_dialog_tabs_capture_and_rollback() {
    let mut config = Config::default();
    config.set("ShortcutKeys", std::collections::BTreeMap::from([("Pause", "Ctrl+P"), ("Extra", "F1")]));
    config.set("SdlShortcutButtons", std::collections::BTreeMap::from([("Pause", 3)]));
    config.set("ShortcutJoyButtons", std::collections::BTreeMap::from([("Pause", 3)]));
    config.set("AllowOppositeDirections", true);
    config.set("TurboPeriodFrames", 8);
    let mut state = InputState::new(&config, "sample.nes");
    let spec = state.spec();
    assert_eq!(spec.tabs.len(), 3);
    assert_eq!(spec.tabs[0].title, "Controller 1");
    assert_eq!(spec.tabs[2].title, "Players 3 and 4");
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(tab.ok(), "input tab {} at {dpi}: {:?}", tab.tab, tab.problems);
        }
    }
    assert_eq!(state.model.len(), 8 * PAD_BUTTONS.len() + 5);

    // Key capture writes through the model and then into Pad1.
    let first = input_dialog::ids::PAD1_KEY_BASE;
    state.apply_value(first, DialogValue::Text("K".to_string()));
    state.apply().expect("apply input");
    assert_eq!(state.config.value("Pad1")["A"], "K");
    assert_eq!(state.config.text("Pad1", ""), "");

    // Apply -> edit -> Cancel.
    state.apply_value(first, DialogValue::Text("J".to_string()));
    assert!(state.model.is_dirty());
    state.cancel();
    assert_eq!(state.model.text_at(first), "K");

    // Conflict detection.
    state.apply_value(
        input_dialog::ids::PAD2_KEY_BASE,
        DialogValue::Text("K".to_string()),
    );
    let conflicts = state.conflicts();
    assert_eq!(conflicts.len(), 1, "expected one 1P/2P conflict: {conflicts:?}");
    assert!(state.conflict_summary().contains("K"));

    // Defaults / unset.
    state.reset_defaults();
    assert_eq!(state.pads[0].get(0), "X");
    state.unset_all();
    assert!(state.pads[0].get(0).is_empty());
    state.apply().expect("apply cleared game controls");
    for key in ["ShortcutKeys", "SdlShortcutButtons", "ShortcutJoyButtons",
                "AllowOppositeDirections", "TurboPeriodFrames"] {
        assert_eq!(state.config.value(key), config.value(key), "{key}");
    }
}

#[test]
fn gamepad_capture_persists_through_input_and_parent_settings() {
    let dir = TempDirGuard::new("m4-input-gamepad");
    let config = Config::default();
    let mut settings = SettingsState::new_with_devices(&config, false, None, dir.path(), Vec::new());
    settings.apply_value(settings::ids::PAUSE_BACKGROUND, DialogValue::Bool(true));
    settings.apply_value(settings::ids::SHORTCUT_KEY_BASE, DialogValue::Text("Ctrl+P".into()));
    settings.apply_value(settings::ids::SHORTCUT_JOY_BASE, DialogValue::Int(2));
    settings.apply_value(settings::ids::ALLOW_OPPOSITE, DialogValue::Bool(true));
    settings.apply_value(settings::ids::TURBO_PERIOD, DialogValue::Int(7));
    let mut input = InputState::new(&config, "sample.nes");
    let pad = GamepadState {
        id: 8,
        guid: "dualshock".into(),
        path: "usb-pad".into(),
        nes_buttons: 0x10,
        sdl_buttons: 0,
        binding_inputs: 1 << 32,
        pressed_bindings: 1 << 32,
    };
    let binding = input_dialog::gamepad_binding_id(0, 0);
    input.bind_gamepad(binding, &pad, std::slice::from_ref(&pad));
    assert!(input.is_dirty());
    input.apply().expect("apply gamepad binding");
    assert_eq!(input.config.value("SdlGamepadBindings")[0]["A"], 32);
    assert_eq!(input.config.value("SdlGamepads")[0]["Instance"], pad.id);
    assert!(input.config.flag("EnableJoystick", false));
    assert_eq!(input.config.value("Pad1")["A"], "X");

    input.apply_value(binding, DialogValue::Int(-1));
    input.cancel();
    assert!(!input.is_dirty());
    assert_eq!(input.model.int_at(binding, DEFAULT_GAMEPAD_BINDING), 32);

    settings.adopt_child_config(&input.config);
    settings.apply().expect("apply parent settings");
    assert!(settings.config.flag("EnableJoystick", false));
    assert!(settings.config.flag("PauseInBackground", false));
    assert_eq!(settings.config.value("ShortcutKeys")["Pause"], "Ctrl+P");
    assert_eq!(settings.config.shortcut_button("Pause"), Some(2));
    assert!(settings.config.flag("AllowOppositeDirections", false));
    assert_eq!(settings.config.int("TurboPeriodFrames", 0), 7);
    assert_eq!(settings.config.value("SdlGamepadBindings")[0]["A"], 32);
    assert_eq!(settings.config.value("SdlGamepads")[0]["Instance"], pad.id);

    let mut input = InputState::new(&settings.config, "sample.nes");
    assert_eq!(input.model.int_at(binding, DEFAULT_GAMEPAD_BINDING), 32);
    input.reset_defaults();
    input.apply().expect("restore standard gamepad mapping");
    assert!(input.config.value("SdlGamepadBindings")[0]["A"].is_null());
}

// ---------------------------------------------------------------------------
// Cheats
// ---------------------------------------------------------------------------

fn ram_cheat(address: u16, value: u8) -> Cheat {
    Cheat {
        enabled: true,
        description: "ram".to_string(),
        address,
        value,
        has_compare: false,
        compare: 0,
    }
}

#[test]
fn cheats_support_all_code_formats() {
    // Game Genie 6-letter.
    let six = GameGenie::decode("GOSSIP").expect("6-letter code should decode");
    let state = CheatEditState::new(None);
    let _ = state;
    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(0));
    edit.apply_value(edit_ids::CODE, DialogValue::Text("GOSSIP".into()));
    let decoded = edit.build().expect("legal 6-letter code");
    assert_eq!((decoded.address, decoded.value), (six.address, six.value));

    // Game Genie 8-letter (compare byte).
    let compare_code = GameGenie::encode(&Cheat {
        enabled: true,
        description: String::new(),
        address: 0x8456,
        value: 0x42,
        has_compare: true,
        compare: 0x12,
    });
    assert_eq!(compare_code.len(), 8, "8-letter code: {compare_code}");
    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(1));
    edit.apply_value(edit_ids::CODE, DialogValue::Text(compare_code.clone()));
    let decoded = edit.build().expect("legal 8-letter code");
    assert!(decoded.has_compare);
    assert_eq!(decoded.compare, 0x12);

    // Pro Action Rocky.
    let par_source = Cheat {
        enabled: true,
        description: String::new(),
        address: 0x8123,
        value: 0x45,
        has_compare: true,
        compare: 0x12,
    };
    let par_code = ProActionRocky::encode(&par_source);
    assert_eq!(par_code.len(), 8, "PAR code: {par_code}");
    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(2));
    edit.apply_value(edit_ids::CODE, DialogValue::Text(par_code.clone()));
    let decoded = edit.build().expect("legal PAR code");
    assert_eq!(decoded.address, 0x8123);

    // RAM patch.
    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(3));
    edit.apply_value(edit_ids::ADDRESS, DialogValue::Int(0x10));
    edit.apply_value(edit_ids::VALUE, DialogValue::Int(0x99));
    let ram = edit.build().expect("RAM cheat");
    assert_eq!((ram.address, ram.value), (0x10, 0x99));

    assert_eq!(CheatFormat::detect(&ram), CheatFormat::Ram);
    assert_eq!(CheatFormat::detect(&six), CheatFormat::GameGenie6);
}

#[test]
fn cheats_add_edit_toggle_delete_and_cht_roundtrip() {
    let dir = TempDirGuard::new("m4-cheats");
    let rom = write_rom(dir.path());
    let mut state = CheatsState::new(Some(&rom));
    assert!(state.cheats.is_empty());

    // Add via the nested editor model.
    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(0));
    edit.apply_value(edit_ids::CODE, DialogValue::Text("GOSSIP".into()));
    edit.apply_value(edit_ids::DESCRIPTION, DialogValue::Text("lives".into()));
    state.add(edit.build().unwrap());
    state.add(ram_cheat(0x0010, 0x99));
    assert_eq!(state.cheats.len(), 2);

    // Edit (replace) through the nested dialog.
    let mut edit = CheatEditState::new(state.cheats.first().map(|cheat| (0, cheat)));
    edit.apply_value(edit_ids::DESCRIPTION, DialogValue::Text("edited".into()));
    state.replace(0, edit.build().unwrap());
    assert_eq!(state.cheats[0].description, "edited");

    // Toggle + delete.
    state.toggle(1);
    assert!(!state.cheats[1].enabled);
    state.delete(1);
    assert_eq!(state.cheats.len(), 1);

    // `.cht` round-trip through the bridge helpers.
    let cht = cheats_dialog::cheat_path_for(Some(&rom)).expect("cht path");
    save_cheat_file(&cht, &state.cheats).expect("save cheats");
    let reloaded = load_cheat_file(&cht).expect("load cheats");
    assert_eq!(reloaded, state.cheats);

    let actions = state.save().expect("save through the dialog");
    assert!(actions
        .iter()
        .any(|action| matches!(action, yukines_desktop::ui::dialogs::SessionAction::SetCheats(_))));

    state.clear_all();
    assert!(state.cheats.is_empty());
}

#[test]
fn finder_three_scans_freeze_only_the_selected_cpu_byte() {
    use yukines_desktop::app_session::AppSession;
    use yukines_desktop::ui::cheat_finder::{self, Filter};
    let dir = TempDirGuard::new("m4-finder");
    let rom = dir.join("finder.nes");
    let mut bytes = synthetic_ines();
    // Continuously copy CPU $42 and WRAM $6042 to $20 and $21 respectively.
    let code = [
        0xa9, 9, 0x8d, 0x42, 0x60, 0xa5, 0x42, 0x85, 0x20, 0xad, 0x42, 0x60, 0x85, 0x21,
        0x4c, 0x05, 0x80,
    ];
    bytes[16..16 + code.len()].copy_from_slice(&code);
    bytes[16 + 0x3ffc..16 + 0x3ffe].copy_from_slice(&[0, 0x80]);
    std::fs::write(&rom, bytes).unwrap();
    let mut app = AppSession::with_save_dir(dir.path().to_owned());
    let open = |app: &mut AppSession| {
        app.open(rom.clone(), &Default::default(), Default::default(),
            palette_preset(0).unwrap(), false).unwrap();
    };
    open(&mut app);
    app.host.step_frame().unwrap();
    app.host.system_ram_mut().unwrap().fill(0);
    app.host.system_ram_mut().unwrap()[0x42..=0x44].fill(5);
    app.finder.scan(app.host.cheat_memory().unwrap(), false, Filter::Equal(5));
    assert_eq!(app.finder.results.len(), 3);
    app.host.system_ram_mut().unwrap()[0x42..=0x43].fill(4);
    app.finder.scan(app.host.cheat_memory().unwrap(), false, Filter::Decreased);
    assert_eq!(app.finder.results.len(), 2);
    app.host.system_ram_mut().unwrap()[0x43] = 3;
    app.finder.scan(app.host.cheat_memory().unwrap(), false, Filter::Unchanged);
    assert_eq!(app.finder.results.len(), 1);
    let mut dialog = CheatsState::new(Some(&rom));
    dialog.set_finder(app.finder.clone());
    assert!(dialog.apply().unwrap().is_empty());
    assert!(!dialog.path.as_ref().unwrap().exists());
    assert!(dialog.add_result(true));
    assert_eq!(dialog.cheats, [Cheat::new(0x42, 4)]);
    dialog.apply().unwrap();
    open(&mut app);
    assert_eq!(app.finder.scans, 0);
    app.host.system_ram_mut().unwrap()[0x42] = 1;
    app.host.step_frame().unwrap();
    assert_eq!(&app.host.system_ram().unwrap()[0x20..=0x21], &[4, 9]);
    assert_eq!(app.host.cheat_memory().unwrap()(0x42), 1);

    app.finder.scan(app.host.cheat_memory().unwrap(), true, Filter::Reset);
    assert_eq!(app.finder.results.len(), 0x2800);
    assert_eq!(app.finder.results[0x800].address, 0x6000);
    assert_eq!(app.finder.results.last().unwrap().address, 0x7fff);
    dialog.set_finder(app.finder.clone());
    dialog.model.set_index(cheat_finder::RESULTS, 0x842);
    assert!(dialog.add_result(false));
    assert!(!dialog.cheats[1].enabled);
    assert_eq!((dialog.cheats[1].address, dialog.cheats[1].value), (0x6042, 9));
    app.host.set_cheats(vec![Cheat::new(0x6042, 7)]);
    app.host.step_frame().unwrap();
    assert_eq!(&app.host.system_ram().unwrap()[0x20..=0x21], &[1, 7]);
    assert_eq!(app.host.cheat_memory().unwrap()(0x6042), 9);
}

#[test]
fn finder_filters_validate_input_and_preserve_empty_results() {
    use yukines_desktop::ui::cheat_finder::*;
    let mut state = CheatsState::new(None);
    assert!(state.filter(INCREASED).is_err());
    for invalid in ["", "-1", "256", "$100"] {
        state.model.set_text(VALUE, invalid.to_string());
        assert!(state.filter(EQUAL).is_err());
    }
    state.model.set_text(VALUE, "$ff".to_string());
    state.finder.scan(|a| if a == 2 { 1 } else { 255 }, false, state.filter(NOT_EQUAL).unwrap());
    assert_eq!(state.finder.items()[0].split('\t').nth(2), Some("—"));
    state.finder.scan(|_| 2, false, Filter::Increased);
    assert_eq!(state.finder.results.len(), 1);
    assert_eq!(state.finder.results[0].previous, 1);
    assert_eq!(state.finder.items()[0].split('\t').nth(2), Some("1  ($01)"));
    state.finder.scan(|_| 0, false, Filter::Unchanged);
    state.finder.scan(|_| 1, false, Filter::Equal(1));
    assert!(!state.add_result(true));
    state.finder.scan(|_| 0, false, Filter::Reset);
    assert_eq!(state.finder.results.len(), 2048);
}

#[test]
fn community_import_appends_and_invalid_files_leave_list_intact() {
    let dir = TempDirGuard::new("m4-community");
    let rom = write_rom(dir.path());
    let mut state = CheatsState::new(Some(&rom));
    state.add(ram_cheat(0x42, 1));
    let path = dir.join("import.cht");
    std::fs::write(&path, include_str!("../fixtures/cheats/retroarch.cht")).unwrap();
    state.import(&path).unwrap();
    assert_eq!(state.cheats.len(), 5);
    assert_eq!(state.selected(), Some(1));
    state.save().unwrap();
    assert_eq!(CheatsState::new(Some(&rom)).cheats, state.cheats);
    std::fs::write(&path, "cheat0_code = not-a-code").unwrap();
    assert!(state.import(&path).is_err());
    assert_eq!(state.cheats.len(), 5);
    assert!(!state.dirty);
}

#[test]
fn cheats_spec_is_consistent_across_dpis() {
    use yukines_desktop::native_ui::dialog_layout::{measure_spec_in_client, MeasuredTab};
    use yukines_desktop::ui::cheat_finder::RESULTS;

    let dir = TempDirGuard::new("m4-cheats-spec");
    let rom = write_rom(dir.path());
    let mut state = CheatsState::new(Some(&rom));
    state.add(ram_cheat(0x0010, 0x99));
    let spec = state.spec();
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(tab.ok(), "cheats at {dpi}: {:?}", tab.problems);
        }
        // A short work area should shrink both lists before scrolling the page.
        let scale = |dip: i32| dip * dpi as i32 / 96;
        let measure = |height| measure_spec_in_client(&spec, dpi, (scale(spec.width_dip), scale(height)));
        let compact = measure(500);
        for tab in &compact {
            assert_eq!(tab.content_h, tab.page_h, "{} needs page scrolling at {dpi}", tab.title);
        }
        let list_height = |tab: &MeasuredTab| {
            tab.controls.iter().find(|c| c.id == RESULTS).unwrap().rect.h
        };
        assert!(list_height(&compact[1]) < list_height(&measure(650)[1]));
        let tiny = measure(350);
        assert!(tiny[1].content_h > tiny[1].page_h);
        assert_eq!(list_height(&tiny[1]), scale(cheats_dialog::MIN_LIST_HEIGHT_DIP));
    }
}

// ---------------------------------------------------------------------------
// Palette editor
// ---------------------------------------------------------------------------

#[test]
fn palette_live_preview_apply_edit_cancel_restores_pixels() {
    let mut state = PaletteState::new(palette_preset(0).unwrap_or_default());
    let baseline = render_probe_frame(&state.working, 64, 64);

    let actions = state.apply_value(palette_dialog::ids::RED, DialogValue::Int(255));
    assert!(matches!(
        actions.first(),
        Some(yukines_desktop::ui::dialogs::SessionAction::SetPalette(_))
    ));
    let preview = render_probe_frame(&state.working, 64, 64);
    assert_ne!(baseline, preview, "live preview must change rendered pixels");

    state.apply().expect("apply palette");
    let applied = render_probe_frame(&state.working, 64, 64);
    assert_eq!(applied, preview);

    // Further edit changes the preview again...
    state.apply_value(palette_dialog::ids::GREEN, DialogValue::Int(7));
    let edited = render_probe_frame(&state.working, 64, 64);
    assert_ne!(applied, edited);

    // ...and Cancel restores both the palette data and the rendered pixels.
    let actions = state.cancel();
    assert!(matches!(
        actions.first(),
        Some(yukines_desktop::ui::dialogs::SessionAction::SetPalette(_))
    ));
    assert_eq!(render_probe_frame(&state.working, 64, 64), applied);
    assert_eq!(state.working, state.applied);
}

#[test]
fn palette_pal_roundtrip_and_transforms() {
    let dir = TempDirGuard::new("m4-palette");
    let mut state = PaletteState::new(palette_preset(0).unwrap_or_default());
    state.apply_value(palette_dialog::ids::GRID, DialogValue::Index(7));
    state.apply_value(palette_dialog::ids::BLUE, DialogValue::Int(0x40));
    let exported = dir.join("custom.pal");
    state.export(&exported).expect("export .pal");
    let bytes = std::fs::read(&exported).expect("read .pal");
    assert_eq!(bytes.len(), 192);

    let mut imported = PaletteState::new(palette_preset(3).unwrap_or_default());
    imported.import(&exported).expect("import .pal");
    assert_eq!(imported.colors(), state.colors());

    let expected_blue = (state.colors()[7] & 0xFF) as u8;
    assert_eq!(expected_blue, 0x40);

    let mono = PaletteState::new(palette_preset(0).unwrap_or_default());
    let mono_colors = mono.working.monochrome().colors().to_vec();
    for color in mono_colors {
        let r = (color >> 16) & 0xFF;
        let g = (color >> 8) & 0xFF;
        let b = color & 0xFF;
        assert_eq!(r, g);
        assert_eq!(g, b);
    }
    let green = mono.working.green().colors().to_vec();
    for color in green {
        assert_eq!(color & 0xFF0000, 0);
        assert_eq!(color & 0xFF, 0);
        assert!(color & 0xFF00 > 0 || color == 0);
    }
    assert_eq!(palette_dialog::hex_of(0x123456), "#123456");
    assert_eq!(palette_dialog::rgb_of(0x123456), (0x12, 0x34, 0x56));
}

#[test]
fn palette_spec_contains_grid_and_sliders() {
    let state = PaletteState::new(palette_preset(0).unwrap_or_default());
    let spec = state.spec();
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(tab.ok(), "palette at {dpi}: {:?}", tab.problems);
            let measured = &yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, dpi)[0];
            let ids: Vec<u16> = measured.controls.iter().map(|control| control.id).collect();
            assert!(ids.contains(&palette_dialog::ids::GRID));
            assert!(ids.contains(&palette_dialog::ids::RED));
        }
    }
}

// ---------------------------------------------------------------------------
// Stereo setup
// ---------------------------------------------------------------------------

#[test]
fn stereo_twelve_channels_apply_and_rollback() {
    let mut state = StereoState::new(&Config::default());
    assert_eq!(state.channel_count(), 12);
    assert_eq!(CHANNEL_NAMES.len(), 12);

    for channel in 0..12 {
        assert!(state.channel_enabled(channel));
        assert_eq!(state.channel_volume(channel), 100);
        let base = CHANNEL_BASE + channel as u16 * stereo_dialog::CHANNEL_STRIDE;
        state.apply_value(base + 1, DialogValue::Int(150));
        state.apply_value(base + 2, DialogValue::Int(25));
        state.apply_value(base, DialogValue::Bool(false));
    }
    state.apply_value(stereo_dialog::ids::DELAY, DialogValue::Int(20));
    state.apply().expect("apply stereo");

    let volumes: [i32; 12] = state.config.decode("ChannelVolumes");
    let pans: [i32; 12] = state.config.decode("ChannelPans");
    let enabled: [bool; 12] = state.config.decode("ChannelEnabled");
    assert_eq!(volumes, [150; 12]);
    assert_eq!(pans, [25; 12]);
    assert_eq!(enabled, [false; 12]);
    assert_eq!(state.config.int("StereoDelayMs", 0), 20);

    // Apply -> edit -> Cancel rolls back the model and keeps the applied config.
    let base = CHANNEL_BASE;
    state.apply_value(base + 1, DialogValue::Int(5));
    assert!(state.model.is_dirty());
    let actions = state.cancel();
    assert!(matches!(
        actions.first(),
        Some(yukines_desktop::ui::dialogs::SessionAction::ApplyLive)
    ));
    assert_eq!(state.channel_volume(0), 150);
    let volumes: [i32; 12] = state.config.decode("ChannelVolumes");
    assert_eq!(volumes, [150; 12]);

    state.reset();
    assert_eq!(state.channel_volume(0), 100);
}

#[test]
fn color_tuning_dialog_live_preview_apply_reset_and_rollback() {
    use yukines_desktop::ui::color_dialog::{ids as cids, ColorTuningState};
    use yukines_desktop::ui::dialogs::SessionAction;

    let mut state = ColorTuningState::new(&Config::default());
    let preview = state.apply_value(cids::BRIGHTNESS, DialogValue::Int(30));
    assert!(matches!(
        preview.as_slice(),
        [SessionAction::SetColorSettings(s)] if s.brightness == 30
    ));
    state.apply_value(cids::SATURATION, DialogValue::Int(-40));
    state.apply_value(cids::ARTIFACTS, DialogValue::Int(60));
    state.apply_value(cids::RESOLUTION, DialogValue::Int(-20));
    assert!(state.model.is_dirty());

    state.apply().expect("apply color tuning");
    assert!(!state.model.is_dirty());
    let live = state.config.live().color_settings;
    assert_eq!(live.brightness, 30);
    assert_eq!(live.saturation, -40);
    assert_eq!(live.artifacts, 60);
    assert_eq!(live.resolution, -20);

    // Edit after Apply -> failed persistence via stage_config() must NOT advance the
    // rollback baseline, so Cancel restores the previously committed values.
    state.apply_value(cids::HUE, DialogValue::Int(75));
    assert!(state.model.is_dirty());
    let staged = state.stage_config();
    assert_eq!(staged.live().color_settings.hue, 75);
    assert!(state.model.is_dirty(), "staging must not advance applied baseline");
    assert_eq!(state.config.live().color_settings.hue, 0);
    let cancelled = state.cancel();
    assert!(matches!(
        cancelled.as_slice(),
        [SessionAction::SetColorSettings(s)] if s.hue == 0 && s.brightness == 30
    ));
    assert_eq!(state.current_settings().hue, 0);
    assert_eq!(state.current_settings().brightness, 30);

    // Reset returns all 10 sliders to neutral 0.
    let reset = state.reset();
    assert!(matches!(
        reset.as_slice(),
        [SessionAction::SetColorSettings(s)] if s.is_composite_neutral()
    ));
    assert!(state.current_settings().is_composite_neutral());

    // Layout check at all DPIs.
    let spec = state.spec();
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(tab.ok(), "color tuning at {dpi}: {:?}", tab.problems);
        }
    }
}

#[test]
fn palette_editor_preserves_512_color_emphasis_banks_across_rgb_and_hex_edits() {
    let dir = TempDirGuard::new("pal512-editor");
    let src_path = dir.path().join("in512.pal");
    let dst_path = dir.path().join("out512.pal");
    let mut raw = vec![0u8; 1536];
    for i in 0..512usize {
        raw[i * 3] = ((i * 7 + 13) & 0xFF) as u8;
        raw[i * 3 + 1] = ((i * 11 + 29) & 0xFF) as u8;
        raw[i * 3 + 2] = ((i * 17 + 43) & 0xFF) as u8;
    }
    std::fs::write(&src_path, &raw).unwrap();

    let mut editor = PaletteState::new(yukines_bridge::tools::Palette::default());
    editor.import(&src_path).expect("import 1536-byte .pal");
    assert!(editor.working.has_full_emphasis());

    // Edit swatch 0x05 via RGB sliders.
    editor.apply_value(palette_dialog::ids::GRID, DialogValue::Index(0x05));
    editor.apply_value(palette_dialog::ids::RED, DialogValue::Int(0x11));
    editor.apply_value(palette_dialog::ids::GREEN, DialogValue::Int(0x22));
    editor.apply_value(palette_dialog::ids::BLUE, DialogValue::Int(0x33));
    assert!(editor.working.has_full_emphasis());

    // Edit swatch 0x0A via Hex text field.
    editor.apply_value(palette_dialog::ids::GRID, DialogValue::Index(0x0A));
    editor.apply_value(palette_dialog::ids::HEX, DialogValue::Text("#445566".to_string()));
    assert!(editor.working.has_full_emphasis());

    // Export must write 1536 bytes with only swatches 0x05 and 0x0A (bank 0) modified.
    editor.export(&dst_path).expect("export 1536-byte .pal");
    let exported = std::fs::read(&dst_path).unwrap();
    assert_eq!(exported.len(), 1536);
    let mut expected = raw;
    expected[0x05 * 3..0x05 * 3 + 3].copy_from_slice(&[0x11, 0x22, 0x33]);
    expected[0x0A * 3..0x0A * 3 + 3].copy_from_slice(&[0x44, 0x55, 0x66]);
    assert_eq!(exported, expected);
}

fn assert_epsm_aligned(
    tab: &yukines_desktop::native_ui::dialog_layout::MeasuredTab,
    study_box: (u16, u16),
    epsm: (u16, u16),
) {
    for (reference, id, kind) in [
        (study_box.0, epsm.0, "check"),
        (study_box.1, epsm.1, "trackbar"),
    ] {
        let find = |id| tab.controls.iter().find(|c| c.id == id && c.kind == kind).unwrap().rect;
        let above = find(reference);
        let row = find(id);
        assert_eq!((row.x, row.w, row.h), (above.x, above.w, above.h));
        assert!(row.y >= above.y + above.h);
    }
}

#[test]
fn stereo_spec_lists_all_channels() {
    let state = StereoState::new(&Config::default());
    let spec = state.spec();
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(tab.ok(), "stereo at {dpi}: {:?}", tab.problems);
            let measured = &yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, dpi)[0];
            let study = CHANNEL_BASE + 11 * stereo_dialog::CHANNEL_STRIDE;
            assert_epsm_aligned(
                measured,
                (study, study + 1),
                (stereo_dialog::ids::EPSM_ENABLE, stereo_dialog::ids::EPSM_VOLUME),
            );
            for channel in 0..12 {
                let base = CHANNEL_BASE + channel as u16 * stereo_dialog::CHANNEL_STRIDE;
                assert!(measured.controls.iter().any(|control| control.id == base));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Header editor
// ---------------------------------------------------------------------------

#[test]
fn header_zip_is_read_only() {
    let dir = TempDirGuard::new("m4-header-zip");
    let path = dir.join("archive.zip");
    std::fs::write(&path, synthetic_ines()).expect("write zip stand-in");
    let mut state = HeaderState::open(&path, synthetic_ines(), true).expect("open header");
    assert!(state.read_only);
    assert!(state.write_back().is_err());
    assert!(!state.backup().exists());
}

#[test]
fn header_first_write_creates_backup_then_preserves_it() {
    let dir = TempDirGuard::new("m4-header-backup");
    let rom = write_rom(dir.path());
    let original = std::fs::read(&rom).expect("read rom");
    let mut state = HeaderState::open(&rom, original.clone(), false).expect("open header");
    assert!(!state.read_only);

    state.apply_value(header_dialog::ids::MAPPER, DialogValue::Int(4));
    let actions = state.write_back().expect("write back header");
    assert!(actions
        .iter()
        .any(|action| matches!(action, yukines_desktop::ui::dialogs::SessionAction::ReloadMedia)));

    let backup = state.backup();
    assert!(backup.exists(), "first save must create <rom>.bak");
    assert_eq!(std::fs::read(&backup).unwrap(), original);

    let written = std::fs::read(&rom).expect("read updated rom");
    assert_eq!(&written[..4], b"NES\x1a");
    assert_eq!(written[6] >> 4, 4, "mapper low nibble must be 4");
    assert_eq!(written.len(), original.len());
    assert_eq!(&written[16..], &original[16..], "payload must be untouched");

    // Second save must not overwrite the backup.
    state.apply_value(header_dialog::ids::MAPPER, DialogValue::Int(9));
    state.write_back().expect("second write back");
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    let written = std::fs::read(&rom).expect("read rom again");
    assert_eq!(written[6] >> 4, 9);
}

#[test]
fn header_validation_rejects_impossible_sizes() {
    let dir = TempDirGuard::new("m4-header-validate");
    let rom = write_rom(dir.path());
    let bytes = synthetic_ines();
    let mut state = HeaderState::open(&rom, bytes, false).expect("open header");
    state.apply_value(header_dialog::ids::PRG, DialogValue::Int(200));
    assert!(state.header().is_err(), "huge PRG must fail validation");
}

#[test]
fn header_spec_is_consistent_across_dpis() {
    let dir = TempDirGuard::new("m4-header-spec");
    let rom = write_rom(dir.path());
    let state = HeaderState::open(&rom, synthetic_ines(), true).expect("open header");
    let spec = state.spec();
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(tab.ok(), "header at {dpi}: {:?}", tab.problems);
        }
    }
}

// ---------------------------------------------------------------------------
// Log + NSF track list
// ---------------------------------------------------------------------------

#[test]
fn log_appends_and_clears() {
    let mut state = LogState::new(64);
    state.append("first");
    state.append("second");
    assert_eq!(state.text(), "first\r\nsecond");
    assert_eq!(state.model.text_at(log_ids::TEXT), state.text());
    state.clear();
    assert!(state.text().is_empty());

    let mut small = LogState::new(32);
    for index in 0..100 {
        small.append(format!("line {index}"));
    }
    assert_eq!(small.lines.len(), 32);
    assert!(small.text().ends_with("line 99"));
}

#[test]
fn nsf_track_list_lists_and_selects() {
    let mut state = NsfState::new("Demo NSF", 6, 2);
    assert_eq!(state.tracks.len(), 6);
    assert_eq!(state.selected_song(), 2);
    state = state.with_titles(vec![("Intro".to_string(), Some(12.0))]);
    let with_titles = state
        .tracks
        .first()
        .map(|track| track.title.clone())
        .unwrap();
    assert_eq!(with_titles, "Intro");
    state.apply_value(nsf_ids::TRACKS, DialogValue::Index(4));
    assert_eq!(state.selected_song(), 5);
    let actions = state.select().expect("select track");
    assert!(actions.iter().any(|action| matches!(
        action,
        yukines_desktop::ui::dialogs::SessionAction::SelectNsfSong(5)
    )));
    assert_eq!(state.current, 5);
}

// ---------------------------------------------------------------------------
// Layout: zero clipping at 100% / 150% / 200% and scroll math
// ---------------------------------------------------------------------------

#[test]
fn all_windows_zero_clipping_at_all_dpis() {
    let dir = TempDirGuard::new("m4-layout");
    let specs = preview::all_specs(dir.path());
    assert_eq!(specs.len(), 16, "include the nested cheat editor and timer manager");
    for (name, spec) in &specs {
        for dpi in DPIS {
            let tabs = validate_spec(spec, dpi);
            assert!(!tabs.is_empty(), "{name} has no tabs");
            for tab in tabs {
                assert!(
                    tab.ok(),
                    "{name} tab {:?} at {dpi} dpi has problems: {:?}",
                    tab.tab,
                    tab.problems
                );
                assert!(tab.controls > 0, "{name} tab {:?} is empty", tab.tab);
                assert!(
                    tab.content.0 <= tab.page.0 + 2,
                    "{name} content is wider than the page"
                );
            }
            assert!(
                validate_footer(spec, dpi).is_empty(),
                "{name} footer does not fit at {dpi} dpi"
            );
        }
    }
}

#[test]
fn locked_settings_spec_fits_at_all_dpis() {
    let dir = TempDirGuard::new("m4-layout-locked");
    let spec = preview::settings_spec_locked(dir.path());
    for dpi in DPIS {
        for tab in validate_spec(&spec, dpi) {
            assert!(tab.ok(), "locked settings at {dpi}: {:?}", tab.problems);
        }
    }
}

#[test]
fn scrollable_layout_reports_overflow_and_reveal_offsets() {
    let node = LayoutNode::Scrollable {
        id: 1,
        viewport_h: 100,
        spacing: 0,
        scrollbar_w: 18,
        child: Box::new(LayoutNode::VStack {
            spacing: 4,
            children: (0..20)
                .map(|index| LayoutNode::Control {
                    id: 100 + index,
                    pref_w: 100,
                    pref_h: 24,
                    expand_x: true,
                })
                .collect(),
        }),
    };
    let result = compute_layout(&node, 0, 0, 200);
    let region = result.scroll_region(1).expect("scroll region");
    assert!(region.needs_scroll());
    assert!(region.content_h > region.viewport.h);
    assert_eq!(region.max_scroll(), region.content_h - region.viewport.h);
    assert_eq!(region.clamp_offset(-10), 0);
    assert_eq!(region.clamp_offset(100_000), region.max_scroll());

    let last = result.rect(119).expect("last row rect");
    let offset = region.offset_to_reveal(last, 0);
    assert!(offset > 0, "revealing a below-the-fold row scrolls");
    assert!(last.y - offset >= 0);
    assert!(last.bottom() - offset <= region.viewport.h);

    let container = RectI32 {
        x: 0,
        y: 0,
        w: 200,
        h: region.content_h,
    };
    assert!(result.fits(container));
    assert!(result.overlapping_pairs().is_empty());
}

#[test]
fn layout_detects_overflow_and_overlap() {
    let node = LayoutNode::VStack {
        spacing: 0,
        children: vec![
            LayoutNode::Control {
                id: 1,
                pref_w: 400,
                pref_h: 20,
                expand_x: false,
            },
            LayoutNode::Control {
                id: 2,
                pref_w: 100,
                pref_h: 20,
                expand_x: false,
            },
        ],
    };
    let result = compute_layout(&node, 0, 0, 200);
    let narrow = RectI32 {
        x: 0,
        y: 0,
        w: 100,
        h: 100,
    };
    assert!(!result.fits(narrow));

    let mut placed = result.placed.clone();
    placed.push(yukines_desktop::native_ui::PlacedControl {
        id: 3,
        rect: RectI32 {
            x: 0,
            y: 0,
            w: 50,
            h: 20,
        },
        is_group: false,
    });
    let overlapping = yukines_desktop::native_ui::layout::LayoutResult {
        placed,
        content_size: result.content_size,
        scroll_regions: result.scroll_regions.clone(),
    };
    assert_eq!(overlapping.overlapping_pairs().len(), 1);
}

#[test]
fn every_window_reports_measurable_controls() {
    let dir = TempDirGuard::new("m4-measure");
    for (name, spec) in preview::all_specs(dir.path()) {
        let tabs = yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, 144);
        let controls: usize = tabs.iter().map(|tab| tab.controls.len()).sum();
        let total = controls + spec.footer_buttons.len();
        assert!(total >= 4, "{name} exposes only {total} controls");
    }
}

// ---------------------------------------------------------------------------
// Settings: audio mixer + shortcut bindings
// ---------------------------------------------------------------------------

fn settings_state(dir: &Path) -> SettingsState {
    SettingsState::new_with_devices(&Config::default(), false, None, dir, Vec::new())
}

#[test]
fn settings_audio_output_rows_keep_clearance_on_short_screens() {
    use yukines_desktop::native_ui::dialog_layout::{dialog_client_size, measure_spec_in_client};
    use yukines_desktop::native_ui::layout::scale_dip;
    use settings::ids::{BUFFER_FACTOR, OUTPUT_DEVICE, SAMPLE_RATE, STEREO_SETUP};

    let dir = TempDirGuard::new("m4-settings-audio-spacing");
    let spec = settings_state(dir.path()).spec();
    assert_eq!(spec.height_dip, 0);
    for dpi in [96, 120, 144, 192] {
        let (width, height) = dialog_client_size(&spec, dpi);
        let compact = scale_dip(500, dpi);
        for h in [height, compact] {
            let tabs = measure_spec_in_client(&spec, dpi, (width, h));
            let audio = &tabs[settings::TAB_AUDIO];
            assert_eq!(audio.content_h > audio.page_h, h == compact);
            let rows = [OUTPUT_DEVICE, BUFFER_FACTOR, SAMPLE_RATE, STEREO_SETUP]
                .map(|id| audio.controls.iter().find(|c| c.id == id).unwrap().rect);
            for pair in rows.windows(2) {
                assert!(
                    pair[1].y - pair[0].bottom() >= scale_dip(6, dpi),
                    "audio rows too close at {dpi} dpi: {pair:?}"
                );
            }
        }
    }
}

#[test]
fn settings_audio_tab_has_twelve_channel_mixer() {
    let dir = TempDirGuard::new("m4-settings-audio-spec");
    let state = settings_state(dir.path());
    let spec = state.spec();
    for dpi in DPIS {
        let tabs =
            yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, dpi);
        let audio = &tabs[settings::TAB_AUDIO];
        assert_epsm_aligned(
            audio,
            (settings::ids::CH_ENABLE_BASE + 11, settings::ids::CH_VOLUME_BASE + 11),
            (settings::ids::EPSM_ENABLE, settings::ids::EPSM_VOLUME),
        );
        for channel in 0..12u16 {
            let enable = settings::ids::CH_ENABLE_BASE + channel;
            let volume = settings::ids::CH_VOLUME_BASE + channel;
            assert!(
                audio.controls.iter().any(|control| control.id == enable
                    && control.kind == "check"),
                "channel {channel} enable checkbox missing at {dpi} dpi"
            );
            assert!(
                audio.controls.iter().any(|control| control.id == volume
                    && control.kind == "trackbar"),
                "channel {channel} volume slider missing at {dpi} dpi"
            );
        }
        for id in [
            settings::ids::AUDIO_ENABLE_ALL,
            settings::ids::AUDIO_DISABLE_ALL,
            settings::ids::AUDIO_RESET_VOLUMES,
        ] {
            assert!(
                audio.controls.iter().any(|control| control.id == id),
                "mixer action {id} missing at {dpi} dpi"
            );
        }
    }
    // Buffer/sample-rate options match `SettingsForm.cs`.
    assert_eq!(settings::SAMPLE_RATES.len(), 6);
    assert_eq!(settings::BUFFER_LABELS.len(), 4);
}

#[test]
fn nsf_time_defaults_clamp_and_can_be_turned_off_independently() {
    let dir = TempDirGuard::new("m4-nsf-defaults");
    let mut state = settings_state(dir.path());
    assert_eq!(state.config.live().nsf_playback, yukines_bridge::NsfPlayback::default());
    for (id, value) in [
        (settings::ids::NSF_DURATION, 0),
        (settings::ids::NSF_FADE, 99),
        (settings::ids::NSF_SILENCE, 7),
    ] {
        state.apply_value(id, DialogValue::Int(value));
    }
    state.apply().unwrap();
    let timing = state.config.live().nsf_playback;
    assert_eq!(timing.duration_ms, 0);
    assert_eq!(timing.fade_ms, 60_000);
    assert_eq!(timing.silence_ms, 7_000);
    state.config.set("NsfSilenceSecs", -1);
    assert_eq!(state.config.live().nsf_playback.silence_ms, 0);
}

#[test]
fn settings_audio_mixer_applies_channels_and_legacy_flags() {
    let dir = TempDirGuard::new("m4-settings-audio-apply");
    let mut state = settings_state(dir.path());
    state.apply_value(
        settings::ids::CH_VOLUME_BASE,
        DialogValue::Int(150),
    );
    state.apply_value(
        settings::ids::CH_ENABLE_BASE + 3,
        DialogValue::Bool(false),
    );
    for channel in 5..12u16 {
        state.apply_value(
            settings::ids::CH_ENABLE_BASE + channel,
            DialogValue::Bool(false),
        );
    }
    state.apply().expect("EPSM only");
    assert!(state.config.live().enable_expansion);
    assert_eq!(state.config.live().epsm_volume, 100);
    state.apply_value(settings::ids::EPSM_ENABLE, DialogValue::Bool(false));
    state.apply().expect("apply audio");
    let volumes: [i32; 12] = state.config.decode("ChannelVolumes");
    let enabled: [bool; 12] = state.config.decode("ChannelEnabled");
    assert_eq!(volumes[0], 150);
    assert!(!enabled[3], "noise channel must be disabled");
    assert!(enabled[0]);
    assert!(state.config.flag("EnablePulse1", true));
    assert!(!state.config.flag("EnableNoise", true));
    assert!(
        !state.config.flag("EnableExpansionAudio", true),
        "every expansion channel disabled => legacy flag off"
    );

    state.enable_all_channels();
    state.disable_all_channels();
    state.apply().expect("apply disable-all");
    let enabled: [bool; 12] = state.config.decode("ChannelEnabled");
    assert!(enabled.iter().all(|on| !on));
    assert_eq!(state.config.live().epsm_volume, 0);
    assert!(!state.config.flag("EnablePulse1", true));

    state.enable_all_channels();
    state.reset_channel_volumes();
    state.apply().expect("apply enable-all");
    let enabled: [bool; 12] = state.config.decode("ChannelEnabled");
    let volumes: [i32; 12] = state.config.decode("ChannelVolumes");
    assert!(enabled.iter().all(|on| *on));
    assert_eq!(volumes, [100; 12]);
    assert!(state.config.flag("EnableExpansionAudio", true));
    assert_eq!(state.config.live().epsm_volume, 100);
}

#[test]
fn settings_shortcuts_pair_keyboard_and_gamepad_for_every_action() {
    let dir = TempDirGuard::new("m4-settings-shortcuts-spec");
    let state = settings_state(dir.path());
    let spec = state.spec();
    for dpi in DPIS {
        let tabs =
            yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, dpi);
        let controls = &tabs[settings::TAB_SHORTCUTS].controls;
        for index in 0..settings::SHORTCUT_DEFAULTS.len() as u16 {
            let cell = |base: u16| controls.iter()
                .find(|c| c.id == base + index && c.kind == "keycapture").unwrap().rect;
            let key = cell(settings::ids::SHORTCUT_KEY_BASE);
            let joy = cell(settings::ids::SHORTCUT_JOY_BASE);
            assert_eq!(key.y, joy.y);
            assert!(key.x + key.w < joy.x);
            assert!(joy.w > 0 && key.w > 0);
        }
    }
}

#[test]
fn settings_shortcut_actions_stage_and_apply() {
    let dir = TempDirGuard::new("m4-settings-shortcuts-actions");
    let mut state = settings_state(dir.path());
    let key = settings::ids::SHORTCUT_KEY_BASE;
    let joy = settings::ids::SHORTCUT_JOY_BASE;
    state.apply_value(key, DialogValue::Text("Shift+A".into()));
    state.apply_value(joy, DialogValue::Int(4));
    state.clear_shortcut(settings::ids::SHORTCUT_CLEAR_BASE + 1);
    assert!(state.config.value("ShortcutKeys").is_null());
    state.apply().expect("apply shortcuts");
    assert_eq!(state.config.value("ShortcutKeys")["Pause"], "Shift+A");
    assert_eq!(state.config.value("ShortcutKeys")["FrameAdvance"], "None");
    assert_eq!(state.config.value("ShortcutJoyButtons")["Pause"], 4);
    assert_eq!(state.config.value("SdlShortcutButtons")["Pause"], 4);

    state.reset_shortcuts();
    assert_eq!(state.model.text_at(key), "P");
    assert_eq!(state.model.int_at(joy, 0), -1);
    state.cancel();
    assert!(!state.is_dirty());
    assert_eq!(state.model.text_at(key), "Shift+A");
    assert_eq!(state.model.int_at(joy, -1), 4);
    state.apply_value(joy, DialogValue::Int(-1));
    state.apply().unwrap();
    assert_eq!(state.config.shortcut_button("Pause"), None);
    assert_eq!(state.config.value("ShortcutKeys")["Pause"], "Shift+A");
}

#[test]
fn settings_audio_device_combo_has_default_entry() {
    let dir = TempDirGuard::new("m4-settings-devices");
    let state = SettingsState::new_with_devices(
        &Config::default(),
        false,
        None,
        dir.path(),
        vec!["Speakers".to_string(), "Headphones".to_string()],
    );
    assert_eq!(
        state.device_names(),
        vec![
            "Default".to_string(),
            "Speakers".to_string(),
            "Headphones".to_string()
        ]
    );
    let mut state = state;
    state.apply_value(settings::ids::OUTPUT_DEVICE, DialogValue::Index(2));
    state.apply().expect("apply device");
    assert_eq!(state.config.text("OutputDeviceName", ""), "Headphones");
    state.apply_value(settings::ids::OUTPUT_DEVICE, DialogValue::Index(0));
    state.apply().expect("apply default device");
    assert_eq!(state.config.text("OutputDeviceName", ""), "");
}

#[test]
fn settings_video_has_screen_effect_preset() {
    let dir = TempDirGuard::new("m4-settings-shader");
    let mut state = settings_state(dir.path());
    assert_eq!(state.shader_items()[0], "None");
    assert_eq!(state.shader_items()[1], "Scanline");
    assert_eq!(state.shader_items()[2], "Scanline (Diffusion)");
    assert_eq!(state.shader_items()[3], "CRT");
    assert_eq!(state.shader_items()[4], "CRT (Diffusion)");
    let spec = state.spec();
    for dpi in DPIS {
        let tabs = yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, dpi);
        let video = &tabs[settings::TAB_VIDEO];
        assert!(
            video.controls.iter().any(|control| {
                control.id == settings::ids::PRESENTATION_SHADER && control.kind == "combo"
            }),
            "Screen effect combo missing at {dpi} dpi"
        );
        assert!(
            video.content_h <= video.page_h,
            "video tab needs a vertical scrollbar at {dpi} dpi ({} > {})",
            video.content_h,
            video.page_h
        );
    }
    state.apply_value(
        settings::ids::PRESENTATION_SHADER,
        DialogValue::Index(1),
    );
    state.apply().expect("apply shader preset");
    assert_eq!(
        state.config.text("PresentationShader", ""),
        yukines_desktop::config::SCANLINE_SHADER
    );
    assert_eq!(state.config.text("CustomShaderPath", ""), "");
}

#[test]
fn settings_shortcuts_show_default_keys_until_cleared() {
    let dir = TempDirGuard::new("m4-settings-shortcut-defaults");
    let mut state = settings_state(dir.path());
    let base = settings::ids::SHORTCUT_KEY_BASE;
    for (index, (action, key)) in settings::SHORTCUT_DEFAULTS.into_iter().enumerate() {
        assert_eq!(state.model.text_at(base + index as u16), key, "{action}");
    }
    state.clear_shortcut(settings::ids::SHORTCUT_CLEAR_BASE);
    state.apply().unwrap();
    let mut reopened = SettingsState::new_with_devices(&state.config, false, None, dir.path(), vec![]);
    assert_eq!(reopened.model.text_at(base), "None");
    reopened.reset_shortcuts();
    reopened.apply().unwrap();
    assert_eq!(reopened.config.value("ShortcutKeys")["Pause"], "P");
}

#[test]
fn settings_all_eight_tabs_fit_without_scrolling_and_use_gpl2() {
    let dir = TempDirGuard::new("m4-settings-redesign-check");
    let state = settings_state(dir.path());
    let spec = state.spec();
    for dpi in DPIS {
        let tabs = yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, dpi);
        assert_eq!(tabs.len(), 8);
        for tab in &tabs {
            assert!(
                tab.content_h <= tab.page_h,
                "Settings tab {:?} at {dpi} dpi overflows vertically: {}px > {}px",
                tab.title,
                tab.content_h,
                tab.page_h
            );
        }
        let timer = &tabs[settings::TAB_TIMER];
        // The native stepper shares the allocated width with the numeric edit.
        for id in [
            settings::ids::TIMER_OFFSET_X,
            settings::ids::TIMER_OFFSET_Y,
            settings::ids::TIMER_SCALE,
            settings::ids::TIMER_BG_OPACITY,
        ] {
            let spin = timer.controls.iter().find(|control| control.id == id).unwrap();
            assert!(
                spin.rect.w >= 64 * dpi as i32 / 96,
                "Timer value {id} is too narrow for a stepper at {dpi} dpi: {:?}",
                spin.rect
            );
        }
        for id in settings::ids::TIMER_COLOR_IDLE..=settings::ids::TIMER_COLOR_PB {
            let edit = timer.controls.iter().find(|control| control.id == id).unwrap();
            let sample = timer.controls.iter()
                .find(|control| control.id == settings::ids::timer_swatch(id))
                .expect("missing timer color preview");
            assert_eq!(sample.kind, "preview");
            assert_eq!(sample.rect.w, sample.rect.h);
            assert!(sample.rect.w >= 16 * dpi as i32 / 96);
            assert!(sample.rect.x + sample.rect.w < edit.rect.x);
            let center = |r: &yukines_desktop::native_ui::layout::RectI32| r.y + r.h / 2;
            assert!((center(&sample.rect) - center(&edit.rect)).abs() <= 1);
            assert!(
                edit.rect.w >= 80 * dpi as i32 / 96,
                "Timer color {id} cannot show a full hex value at {dpi} dpi: {:?}",
                edit.rect
            );
        }
        let about = &tabs[settings::TAB_ABOUT];
        let license = about
            .controls
            .iter()
            .find(|c| c.id == settings::ids::ABOUT_LICENSE)
            .expect("about license control");
        assert!(
            license.text.contains("GPL-2.0-or-later"),
            "unexpected license text: {}",
            license.text
        );
    }
}

#[test]
fn settings_microphone_lives_on_the_input_tab() {
    let dir = TempDirGuard::new("m4-settings-mic");
    let state = settings_state(dir.path());
    let spec = state.spec();
    let tabs = yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, 96);
    let audio = &tabs[settings::TAB_AUDIO];
    assert!(audio.controls.iter().any(|control|
        control.id == settings::ids::EPSM_VOLUME && control.kind == "trackbar"));
    assert!(
        audio.controls.iter().all(|control| control.id != settings::ids::ENABLE_MIC),
        "microphone checkbox must not be on the Audio tab"
    );
    let input = &tabs[settings::TAB_INPUT];
    assert!(
        input.controls.iter().any(|control| control.id == settings::ids::ENABLE_MIC),
        "microphone checkbox missing from the Input tab"
    );
}

#[test]
fn gun_sight_settings_and_client_pixels_follow_the_visible_game() {
    use yukines_desktop::{osd::Crosshair, video_layout::VideoLayout};
    let dir = TempDirGuard::new("m4-gun-sight");
    let mut cfg = Config::default();
    assert_eq!(cfg.crosshair_style(), 0);
    cfg.set("LightGunCrosshair", 99);
    assert_eq!(cfg.crosshair_style(), 0);
    for style in [1, 2, 0] {
        let mut state = SettingsState::new_with_devices(&cfg, false, None, dir.path(), Vec::new());
        assert_eq!(state.model.index_at(settings::ids::CROSSHAIR, 0), cfg.crosshair_style() as usize);
        state.apply_value(settings::ids::CROSSHAIR, DialogValue::Index(style));
        state.apply().unwrap();
        cfg = state.config;
        assert_eq!(cfg.crosshair_style(), style as u32);
    }
    for (w, h) in [(256, 240), (512, 480), (512, 240), (476, 220)] {
        for r in 0..4 {
            for flip in [false, true] {
                let layout = VideoLayout::compute(1920, 1080, w, h, 8.0 / 7.0, r, flip, false);
                let rect = layout.output_rect;
                for (x, y) in [(rect.x, rect.y), (rect.x + rect.w - 1, rect.y + rect.h - 1)] {
                    assert!(Crosshair::at(0, &layout, x, y).is_none());
                    for style in [1, 2] {
                        let sight = Crosshair::at(style, &layout, x, y).unwrap();
                        assert_eq!((sight.style, sight.x, sight.y), (style, x as u16, y as u16));
                    }
                }
                assert!(Crosshair::at(1, &layout, rect.x - 1, rect.y).is_none());
                assert!(Crosshair::at(2, &layout, rect.x, rect.y + rect.h).is_none());
            }
        }
    }
}

#[test]
fn sprite_limit_modes_keep_the_legacy_boolean_and_round_trip_settings() {
    let dir = TempDirGuard::new("m4-sprite-limit");
    let mut cfg = Config::default();
    assert_eq!(cfg.sprite_limit(), 0);
    cfg.set("UnlimitedSprites", true);
    assert_eq!(cfg.sprite_limit(), 2);
    for (mode, extra, adaptive) in [(1, true, true), (0, false, false), (2, true, false)] {
        let mut state = SettingsState::new_with_devices(&cfg, false, None, dir.path(), Vec::new());
        let id = settings::ids::UNLIMITED_SPRITES;
        assert_eq!(state.model.index_at(id, 99), cfg.sprite_limit());
        state.apply_value(id, DialogValue::Index(mode));
        state.apply().unwrap();
        cfg = state.config;
        assert_eq!(cfg.sprite_limit(), mode);
        let live = cfg.live();
        assert_eq!((live.unlimited_sprites, live.adaptive_sprite_limit), (extra, adaptive));
    }
}

#[test]
fn builtin_palette_names_and_emphasis_survive_settings_and_editor() {
    use yukines_core::rom::patcher::crc32;

    // CRC32 of each original 1536-byte RGB file, in menu order.
    let expected = [
        ("2C02 Default", "2C02 Default", 0x1A990798),
        ("2C02G-J", "NESdev 2C02G (Japan)", 0x98C1EFB5),
        ("2C02G-U", "NESdev 2C02G (USA)", 0x743A4719),
        ("2C07-PAL", "NESdev 2C07 (PAL)", 0x75EC6DD0),
        ("2C03-RGB", "NESdev 2C03 (RGB)", 0x302D7B16),
        ("2C02G NTSC", "Pally 2C02G (NTSC)", 0x7FD98312),
        ("Pally 2C07 (PAL)", "Pally 2C07 (PAL)", 0x656959DB),
        ("Persune-Neutral", "Persune Neutral", 0x01D6AE04),
        ("2C05-99", "2C05-99 (Famicom Titler)", 0x48491FEA),
    ];
    let dir = TempDirGuard::new("builtin-palettes");
    let mut config = Config::default();
    let mut editor = PaletteState::new(Default::default());
    for (i, (name, label, crc)) in expected.into_iter().enumerate() {
        assert_eq!(yukines_desktop::ui::menus::palette_display_label(name), label);
        let index = i + 10;
        config.set("PaletteName", name);
        let mut state = SettingsState::new_with_devices(&config, false, None, dir.path(), Vec::new());
        assert_eq!(state.model.index_at(settings::ids::PALETTE, 0), index);
        state.apply().unwrap();
        assert_eq!(state.config.text("PaletteName", ""), name);
        let palette = state.palette_now().unwrap();
        assert!(palette.has_full_emphasis());
        assert_eq!(palette_preset((i + 6) as u32), Some(palette));
        assert_eq!(crc32(&[&palette.to_pal_bytes()]), crc, "{name}");
        editor.apply_value(palette_dialog::ids::PRESET, DialogValue::Index(index));
        assert_eq!(editor.working, palette);
        assert_eq!(PaletteState::new(palette).model.index_at(palette_dialog::ids::PRESET, 0), index);
    }
    assert!(palette_preset(19).is_none());
}

#[test]
fn new_64_color_presets_keep_original_ids_and_export_rgb_triplets() {
    use yukines_core::rom::patcher::crc32;

    let expected = [
        ("FirebrandX Smooth V2", 0x7FEABFBD),
        ("Wavebeam", 0xB6906508),
        ("Royaltea (PVM-2530)", 0x69DAEC27),
        ("Arcade RGB PPU", 0x725A0412),
    ];
    let dir = TempDirGuard::new("master-palettes");
    let mut state = SettingsState::new_with_devices(&Config::default(), false, None, dir.path(), Vec::new());
    let mut editor = PaletteState::new(Default::default());
    for (i, (name, checksum)) in expected.into_iter().enumerate() {
        let index = i + 4;
        state.apply_value(settings::ids::PALETTE, DialogValue::Index(index));
        state.apply().unwrap();
        assert_eq!(state.config.text("PaletteName", ""), name);
        let palette = state.palette_now().unwrap();
        assert_eq!(palette_preset((15 + i) as u32), Some(palette));
        let bytes = palette.to_pal_bytes();
        assert_eq!(bytes.len(), 192);
        assert_eq!(crc32(&[&bytes]), checksum, "{name}");
        editor.apply_value(palette_dialog::ids::PRESET, DialogValue::Index(index));
        assert_eq!(editor.working, palette);
    }
    // These presets retain their own colors even if the default palette changes.
    assert_eq!(crc32(&[&palette_preset(4).unwrap().to_pal_bytes()]), 0x7EC7D8EF);
    assert_eq!(crc32(&[&palette_preset(5).unwrap().to_pal_bytes()]), 0x509042EC);
}

#[cfg(target_os = "macos")]
#[test]
fn appkit_titles_preserve_literal_ampersands_and_shortcut_hints() {
    use yukines_desktop::native_ui::probe::menu_title;
    assert_eq!(menu_title("&Open ROM...\tCtrl+O"), "Open ROM...    Ctrl+O");
    assert_eq!(menu_title("打开 ROM(&O)..."), "打开 ROM...");
    assert_eq!(menu_title("ファイル(&F)"), "ファイル");
    assert_eq!(menu_title("A && B.nes"), "A & B.nes");
    assert_eq!(menu_title("Color && Composite..."), "Color & Composite...");
}

#[test]
fn movie_record_and_play_dialogs_match_fceux_fields_and_plans() {
    use yukines_desktop::i18n::t;
    use yukines_desktop::movie::{md5_text, MovieInfo, MoviePreview, MovieSource};
    use yukines_desktop::ui::movie_dialog::{self, ids, MovieWindow};

    // Record input: File (+ browse), Record From, Author, OK/Cancel.
    let mut record = MovieWindow::record("C:/movies/demo.fm2");
    assert_eq!(record.name(), "MovieRecord");
    let record_spec = record.spec();
    assert_eq!(record_spec.title, t("movie.record.title"));
    assert!(record_spec
        .footer_buttons
        .iter()
        .any(|button| button.id == yukines_desktop::native_ui::dialog_ids::OK));
    assert!(record_spec
        .footer_buttons
        .iter()
        .any(|button| button.id == yukines_desktop::native_ui::dialog_ids::CANCEL));
    for dpi in DPIS {
        for tab in validate_spec(&record_spec, dpi) {
            assert!(tab.ok(), "MovieRecord at {dpi}: {:?}", tab.problems);
        }
    }
    let measured = yukines_desktop::native_ui::dialog_layout::measure_spec(&record_spec, 144);
    for id in [
        ids::FILE,
        ids::BROWSE,
        ids::RECORD_FROM,
        ids::AUTHOR,
        ids::ERROR,
    ] {
        assert!(
            measured[0].controls.iter().any(|control| control.id == id),
            "MovieRecord is missing control {id}"
        );
    }
    let plan = record.plan().unwrap();
    assert!(plan.record);
    assert_eq!(plan.path, std::path::PathBuf::from("C:/movies/demo.fm2"));
    assert!(plan.options.record && plan.options.fm2);
    assert_eq!(plan.options.source, MovieSource::PowerOn);
    assert!(plan.options.author.is_empty());

    record.model.set_index(ids::RECORD_FROM, 2);
    record.model.set_text(ids::AUTHOR, "  Someone  ");
    record
        .model
        .set_text(ids::FILE, "C:/movies/demo.ymv");
    let plan = record.plan().unwrap();
    assert_eq!(plan.options.source, MovieSource::SaveRam);
    assert_eq!(plan.options.author, "Someone");
    assert!(!plan.options.fm2);

    record.model.set_text(ids::FILE, "C:/movies/noext");
    let plan = record.plan().unwrap();
    assert_eq!(plan.path, std::path::PathBuf::from("C:/movies/noext.ymv"));
    assert!(!plan.options.fm2);

    // `.zip` destinations are compressed FM2 movies (see the record menu entry).
    record.model.set_text(ids::FILE, "C:/movies/demo.ZIP");
    let plan = record.plan().unwrap();
    assert_eq!(plan.path, std::path::PathBuf::from("C:/movies/demo.ZIP"));
    assert!(plan.options.fm2);
    record.model.set_text(ids::FILE, "C:/movies/demo.fm2");

    record.model.set_text(ids::FILE, "   ");
    assert_eq!(record.plan().unwrap_err(), t("movie.record.no_path"));

    // Play Movie: file picker, parameters + metadata + Metadata... button.
    let info = MovieInfo {
        path: std::path::PathBuf::from("C:/movies/demo.fm2"),
        format: "FM2",
        frames: 120,
        index: 0,
        record: false,
        read_only: true,
        rerecord_count: 3,
        source: MovieSource::PowerOn,
        rom_name: "demo.nes".into(),
        rom_checksum: Some([0xAB; 16]),
        emulator: "FCEUX 2.6.6".into(),
        pal: false,
        author: "Author".into(),
        comment: "demo note".into(),
    };
    let length = info.length_text();
    let preview = MoviePreview {
        info,
        current_rom_checksum: Some([0xCD; 16]),
        new_ppu: true,
    };
    let mut play = MovieWindow::play();
    assert_eq!(play.name(), "MoviePlay");
    let preview_path = preview.info.path.clone();
    play.set_play_result(&preview_path, Ok(preview));
    assert_eq!(play.metadata_text(0), length);
    assert_eq!(play.metadata_text(1), "120");
    assert_eq!(play.metadata_text(2), "3");
    assert_eq!(play.metadata_text(3), t("movie.source.power_on"));
    assert_eq!(play.metadata_text(4), "demo.nes");
    assert_eq!(play.metadata_text(5), md5_text(Some([0xAB; 16])));
    assert_eq!(play.metadata_text(6), md5_text(Some([0xCD; 16])));
    assert_eq!(play.metadata_text(7), "FCEUX 2.6.6");
    assert_eq!(play.metadata_text(8), t("movie.meta.no"));
    assert_eq!(play.metadata_text(9), t("movie.meta.yes"));
    let details = play.details_text().expect("metadata details");
    assert!(details.contains("demo.fm2"));
    assert!(details.contains(&t("movie.mode.play_read_only")));

    let plan = play.plan().unwrap();
    assert!(!plan.record);
    assert!(plan.options.read_only);
    assert_eq!(plan.options.stop_frame, None);

    play.model.set_bool(ids::READ_ONLY, false);
    play.model.set_bool(ids::STOP_FRAME_CHECK, true);
    play.model.set_int(ids::STOP_FRAME, 45);
    let plan = play.plan().unwrap();
    assert!(!plan.options.read_only);
    assert_eq!(plan.options.stop_frame, Some(45));

    play.model.set_int(ids::STOP_FRAME, 0);
    assert_eq!(
        play.plan().unwrap_err(),
        t("movie.play.bad_stop_frame")
    );
    play.model.set_bool(ids::STOP_FRAME_CHECK, false);

    let play_spec = play.spec();
    assert_eq!(play_spec.title, t("movie.play.title"));
    for dpi in DPIS {
        for tab in validate_spec(&play_spec, dpi) {
            assert!(tab.ok(), "MoviePlay at {dpi}: {:?}", tab.problems);
        }
    }
    let measured = yukines_desktop::native_ui::dialog_layout::measure_spec(&play_spec, 144);
    for id in [
        ids::FILE,
        ids::BROWSE,
        ids::READ_ONLY,
        ids::STOP_FRAME_CHECK,
        ids::STOP_FRAME,
        ids::METADATA,
        ids::ERROR,
    ] {
        assert!(
            measured[0].controls.iter().any(|control| control.id == id),
            "MoviePlay is missing control {id}"
        );
    }
    for index in 0..movie_dialog::META_COUNT {
        let value = movie_dialog::meta_value_id(index);
        let label = movie_dialog::meta_label_id(index);
        assert!(measured[0].controls.iter().any(|control| control.id == value));
        assert!(measured[0].controls.iter().any(|control| control.id == label));
    }
    assert!(play_spec
        .footer_buttons
        .iter()
        .any(|button| button.id == yukines_desktop::native_ui::dialog_ids::OK));
    assert!(play_spec
        .footer_buttons
        .iter()
        .any(|button| button.id == yukines_desktop::native_ui::dialog_ids::CANCEL));

    // Typing a different path invalidates the inspected metadata.
    play.model.set_text(ids::FILE, "other.ymv");
    play.after_value_change(ids::FILE);
    assert!(play.details_text().is_none());
    assert_eq!(play.metadata_text(0), "-");
    assert_eq!(play.plan().unwrap().path, std::path::PathBuf::from("other.ymv"));

    play.model.set_text(ids::FILE, "");
    assert_eq!(play.plan().unwrap_err(), t("movie.play.no_path"));
}
