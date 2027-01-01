use super::{battery_filename, nes_image, AppSession, Config, TempDir};
use std::fs;
use std::path::Path;
use yukines_bridge::{ControllerMode, ExpansionDevice, PortDevice};
use yukines_desktop::config::{ConfigStore, DataDirectory};
use yukines_desktop::native_ui::DialogValue;
use yukines_desktop::ui::cheats_dialog::CheatsState;
use yukines_desktop::ui::settings::{ids, SettingsState};

fn open(app: &mut AppSession, rom: &Path, cfg: &Config) {
    let mut boot = cfg.effective(Some(rom), None).boot(rom.parent().unwrap());
    boot.bios.system_dir = "keep-me".into();
    assert_eq!(
        app.open_configured(rom.to_owned(), &boot, cfg, false)
            .unwrap(),
        None
    );
    assert_eq!(app.host.boot_config().bios.system_dir, "keep-me");
}

#[test]
fn configured_folders_use_unpatched_content_and_never_change_during_a_session() {
    let dir = TempDir::new();
    let base = dir.0.join("app");
    let rom = dir.0.join("sample.v1.nes");
    let image = nes_image();
    fs::write(&rom, &image).unwrap();
    let mut app = AppSession::with_save_dir(base.join("Save"));
    let mut cfg = Config::default();
    DataDirectory::Battery.set(&mut cfg, "../Battery 区");
    DataDirectory::States.set(&mut cfg, "Slots");
    DataDirectory::Profiles.set(&mut cfg, "Profiles");
    DataDirectory::Cheats.set(&mut cfg, dir.0.join("Cheats").to_str().unwrap());
    let name = battery_filename(&rom, &image);
    let cheat_path = dir.0.join("Cheats").join(&name).with_extension("cht");
    open(&mut app, &rom, &cfg);
    assert!(!base.exists());
    assert_eq!(app.media.cheat_path(), Some(cheat_path.as_path()));
    let mut editor = CheatsState::for_path(Some(cheat_path.clone()));
    editor.add(yukines_bridge::tools::Cheat {
        enabled: true,
        description: "coins".into(),
        address: 0x8000,
        value: 0x42,
        has_compare: false,
        compare: 0,
    });
    editor.save().unwrap();
    assert!(cheat_path.is_file());
    app.host.direct_save_ram_mut().unwrap()[0] = 0x4a;
    app.media.update_game_profile(&cfg, true).unwrap();
    DataDirectory::Battery.set(&mut cfg, "later");
    DataDirectory::States.set(&mut cfg, "later");
    let patch = dir.0.join("sample.ips");
    fs::write(&patch, b"PATCH\x00\x00\x20\x00\x01\xA5EOF").unwrap();
    app.patch(&patch).unwrap();
    assert_eq!(app.host.direct_save_ram().unwrap()[0], 0x4a);
    assert_eq!(app.media.cheat_path(), Some(cheat_path.as_path()));
    assert_eq!(CheatsState::for_path(Some(cheat_path)).cheats.len(), 1);
    app.state(None, 2, true).unwrap();
    app.state(None, 2, false).unwrap();
    assert!(app.media.slots_used()[2]);
    app.unload().unwrap();
    assert!(dir.0.join("Battery 区").join(&name).is_file());
    assert!(base
        .join("Slots")
        .join(&name)
        .with_extension("slot2.state")
        .is_file());
    assert!(base
        .join("Profiles")
        .join(&name)
        .with_extension("settings.json")
        .is_file());
    assert!(!base.join("Save").exists() && !base.join("later").exists());
    assert!(!dir.0.join("sample.v1.nes.cht").exists());
    open(&mut app, &rom, &cfg);
    assert!(!app.media.slots_used()[2]);
    assert_eq!(app.host.direct_save_ram().unwrap()[0], 0);
}

#[test]
fn profile_edits_do_not_change_other_games_boot_input_audio_or_dip() {
    let dir = TempDir::new();
    let a = dir.0.join("a/demo.nes");
    let b = dir.0.join("b/demo.nes");
    for path in [&a, &b] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
    }
    let mut img = nes_image();
    fs::write(&a, &img).unwrap();
    img[777] = 1;
    fs::write(&b, &img).unwrap();
    let mut app = AppSession::with_save_dir(dir.0.join("Save"));
    let mut global = Config::default();
    global.set("RegionMode", 1);
    global.set("ChannelVolumes", [90; 12]);
    global.set("AudioProfile", 0);
    global.set("Port2Device", "StandardPad");
    global.set("DipSwitch", 3);
    open(&mut app, &a, &global);
    app.media.update_game_profile(&global, true).unwrap();
    let mut edited = app.media.effective(&global, None);
    edited.set("RegionMode", 2);
    edited.set("ControllerMode", 1);
    edited.set("Port1Device", "Zapper");
    edited.set("Port2Device", "SnesMouse");
    edited.set("ExpansionDevice", "SuborKeyboard");
    edited.set("AudioProfile", 2);
    edited.set("EpsmVolume", 123);
    edited.set("ChannelVolumes", [61; 12]);
    edited.set("OverscanTop", 4);
    edited.set("ReduceDmcPopping", true);
    edited.set("Language", "ja");
    global = app.media.commit_settings(edited, &global).unwrap();
    app.media.save_game_dip(0xad).unwrap();
    assert_eq!(global.text("Language", ""), "ja");
    assert_eq!(global.int("RegionMode", 0), 1);
    assert_eq!(global.live().channel_volumes, [90; 12]);
    assert!(global.value("OverscanTop").is_null());
    assert!(global.value("Port1Device").is_null());
    open(&mut app, &b, &global);
    assert_eq!(app.host.boot_config().region_mode, 1);
    assert_eq!(app.host.boot_config().port2_device, PortDevice::StandardPad);
    assert_eq!(app.host.live_config().channel_volumes, [90; 12]);
    assert_eq!(app.host.dip_switch(), 3);
    assert!(!app.media.has_game_profile());
    open(&mut app, &a, &global);
    assert_eq!(app.host.boot_config().region_mode, 2);
    assert!(app.host.target_fps() < 51.0);
    assert_eq!(app.host.boot_config().port1_device, PortDevice::Zapper);
    assert_eq!(app.host.boot_config().port2_device, PortDevice::SnesMouse);
    assert_eq!(
        app.host.boot_config().expansion_device,
        ExpansionDevice::SuborKeyboard
    );
    assert_eq!(
        app.host.live_config().controller_mode,
        ControllerMode::Famicom
    );
    assert!(app.host.has_light_gun() && app.host.has_mouse() && app.host.has_keyboard());
    assert_eq!(app.host.live_config().channel_volumes, [61; 12]);
    assert!(app.host.live_config().reduce_dmc_popping);
    assert_eq!(app.host.live_config().epsm_volume, 123);
    assert_eq!(app.media.effective(&global, None).int("AudioProfile", 0), 2);
    assert_eq!(app.host.dip_switch(), 0xad);
    app.host.reset().unwrap();
    assert_eq!(app.host.dip_switch(), 0xad);
    app.media.update_game_profile(&global, false).unwrap();
    open(&mut app, &a, &global);
    assert_eq!(app.host.dip_switch(), 3);
    assert_eq!(app.host.boot_config().region_mode, 1);
    assert_eq!(app.host.live_config().channel_volumes, [90; 12]);
}

#[test]
fn dip_only_profile_and_legacy_video_preserve_unrelated_defaults() {
    let dir = TempDir::new();
    let rom = dir.0.join("demo.nes");
    let image = nes_image();
    fs::write(&rom, &image).unwrap();
    let saves = dir.0.join("Save");
    fs::create_dir_all(&saves).unwrap();
    let path = saves
        .join(battery_filename(&rom, &image))
        .with_extension("settings.json");
    let mut app = AppSession::with_save_dir(saves);
    let mut cfg = Config::default();
    cfg.set(
        "PerGameDipSwitches",
        std::collections::BTreeMap::from([("demo", 33)]),
    );
    fs::write(
        &path,
        r#"{"Overclock":8,"Crop":true,"Edges":[6,7,8,9],"Palette":"Green"}"#,
    )
    .unwrap();
    open(&mut app, &rom, &cfg);
    assert_eq!(app.host.live_config().overclock_extra_lines, 8);
    assert_eq!(app.host.dip_switch(), 33);
    app.media.update_game_profile(&cfg, false).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "null");
    open(&mut app, &rom, &cfg);
    assert_eq!(app.host.live_config().overclock_extra_lines, 0);
    assert_eq!(app.host.boot_config().dip_switch, None);
    app.media.save_game_dip(71).unwrap();
    cfg.set("Port2Device", "SnesMouse");
    cfg.set("ChannelVolumes", [48; 12]);
    open(&mut app, &rom, &cfg);
    assert_eq!(app.host.dip_switch(), 71);
    assert_eq!(app.host.live_config().channel_volumes, [48; 12]);
    assert!(app.host.has_mouse());
    assert!(!app.media.has_game_profile());
    assert_eq!(cfg.value("PerGameDipSwitches")["demo"], 33);
}

#[test]
fn data_folder_editor_stages_each_field_and_persists_only_applied_choices() {
    let dir = TempDir::new();
    let mut store = ConfigStore::open(dir.0.clone());
    let mut editor = SettingsState::new_with_devices(&store.values, false, None, &dir.0, vec![]);
    for (i, folder) in DataDirectory::ALL.into_iter().enumerate() {
        editor.apply_value(ids::DATA_KIND, DialogValue::Index(i));
        assert!(editor.model.text_at(ids::DATA_PATH).is_empty());
        editor.apply_value(ids::DATA_PATH, DialogValue::Text(format!(" group {i} ")));
        assert_eq!(folder.configured(&editor.config), "");
    }
    editor.apply().unwrap();
    editor.apply_value(ids::DATA_PATH, DialogValue::Text("discard".into()));
    editor.apply_value(ids::DATA_KIND, DialogValue::Index(2));
    editor.apply_value(ids::DATA_PATH, DialogValue::Text(String::new()));
    editor.cancel();
    assert!(!editor.is_dirty());
    store.values = editor.config;
    store.save().unwrap();
    let mut config = ConfigStore::open(dir.0.clone()).values;
    for (i, kind) in DataDirectory::ALL.into_iter().enumerate() {
        let dirpath = dir.0.join(format!("group {i}"));
        assert_eq!(
            kind.for_dialog(&config, &dir.0, false).unwrap(),
            Some(dirpath.clone())
        );
        assert!(!dirpath.exists());
        assert_eq!(
            kind.for_dialog(&config, &dir.0, true).unwrap(),
            Some(dirpath.clone())
        );
        assert!(dirpath.is_dir());
        kind.set(&mut config, "  ");
        assert_eq!(kind.resolve(&config, &dir.0), None);
    }
    assert!(config.value("DataDirectories").is_null());
}

#[test]
fn unknown_profile_version_warns_without_overwriting_the_file() {
    let dir = TempDir::new();
    let rom = dir.0.join("test.nes");
    let image = nes_image();
    fs::write(&rom, &image).unwrap();
    let save = dir.0.join("Save");
    fs::create_dir_all(&save).unwrap();
    let path = save
        .join(battery_filename(&rom, &image))
        .with_extension("settings.json");
    let bytes = br#"{"Version":44,"Settings":{"RegionMode":3}}"#;
    fs::write(&path, bytes).unwrap();
    let mut app = AppSession::with_save_dir(save);
    let config = Config::default();
    let warn = app
        .open_configured(rom, &config.boot(&dir.0), &config, false)
        .unwrap();
    assert!(warn.unwrap().contains("settings.json"));
    assert!(!app.media.has_game_profile());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn profile_cannot_redirect_global_data_or_replace_physical_bindings() {
    use yukines_desktop::{input::InputRouter, native_ui::sdl_input::winforms_key};
    let dir = TempDir::new();
    let rom = dir.0.join("profile.nes");
    let img = nes_image();
    fs::write(&rom, &img).unwrap();
    let save = dir.0.join("Save");
    fs::create_dir(&save).unwrap();
    let path = save
        .join(battery_filename(&rom, &img))
        .with_extension("settings.json");
    fs::write(
        &path,
        r#"{
        "Version":1, "Video":{"Overclock":0, "Crop":false, "Edges":[8,8,8,8]},
        "Settings":{
            "RegionMode":2, "Port1Device":"VirtualBoyController",
            "ChannelVolumes":[999,-1],"ChannelPans":[-500,500], "EpsmVolume":222,
            "Language":"ja", "FdsBiosPath":"changed.bin",
            "ShowFrameCounterOsd":false, "RtaMode":true, "RtaOpacity":35,
            "DataDirectories":{"Battery":"elsewhere"}, "SdlHotkeyEnable":12,
            "SdlGamepadBindings":[{"A":1}]
        }
    }"#,
    )
    .unwrap();
    let mut cfg = Config::default();
    cfg.set("Language", "zh");
    cfg.set("FdsBiosPath", "correct.bin");
    cfg.set("ShowFrameCounterOsd", true);
    cfg.set("RtaMode", false);
    cfg.set("RtaOpacity", 76);
    let mut skin = Config::default();
    skin.set("ShowFrameCounterOsd", false);
    skin.set("RtaMode", true);
    skin.set("RtaOpacity", 20);
    cfg.set("SkinOverrides", std::collections::BTreeMap::from([("cabinet", skin)]));
    cfg.set("SdlHotkeyEnable", 1);
    DataDirectory::Battery.set(&mut cfg, "portable");
    let mut app = AppSession::with_save_dir(save);
    open(&mut app, &rom, &cfg);
    let effective = app.media.effective(&cfg, None);
    assert_eq!(effective.text("Language", ""), "zh");
    assert_eq!(effective.text("FdsBiosPath", ""), "correct.bin");
    let skinned = app.media.effective(&cfg, Some(("cabinet", None)));
    for key in ["ShowFrameCounterOsd", "RtaMode", "RtaOpacity"] {
        assert_eq!(effective.value(key), cfg.value(key));
        assert_eq!(skinned.value(key), cfg.value(key));
    }
    assert_eq!(effective.hotkey_enable(), Some(1));
    assert!(effective.value("SdlGamepadBindings").is_null());
    assert_eq!(DataDirectory::Battery.configured(&effective), "portable");
    assert_eq!(app.host.boot_config().region_mode, 2);
    assert_eq!(
        &app.host.live_config().channel_volumes[0..3],
        &[200, 0, 100]
    );
    assert_eq!(&app.host.live_config().channel_pans[0..2], &[-100, 100]);
    assert_eq!(app.host.live_config().epsm_volume, 200);
    let mut router = InputRouter::default();
    router.set_peripherals(app.host.expansion_device(), app.host.snes_ports());
    for key in ["Q", "W"] {
        router.key(winforms_key(key).unwrap(), 0, true);
    }
    let (buttons, _) =
        router.update_with_ports(&cfg, app.media.port_settings(&cfg), [None; 4], true);
    assert_eq!(buttons.snes_extra, [0x30, 0]);
    app.media.commit_settings(effective, &cfg).unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    for key in [
        "DataDirectories",
        "SdlHotkeyEnable",
        "Language",
        "SdlGamepadBindings",
        "FdsBiosPath",
    ] {
        assert!(!saved.contains(key));
    }
}

#[test]
fn failed_profile_commit_does_not_replace_live_values_and_can_be_retried() {
    let dir = TempDir::new();
    let rom = dir.0.join("blocked.nes");
    let img = nes_image();
    fs::write(&rom, &img).unwrap();
    let save = dir.0.join("Save");
    let path = save
        .join(battery_filename(&rom, &img))
        .with_extension("settings.json");
    let mut app = AppSession::with_save_dir(save.clone());
    let mut global = Config::default();
    global.set("RegionMode", 1);
    open(&mut app, &rom, &global);
    app.media.update_game_profile(&global, true).unwrap();
    let mut edited = app.media.effective(&global, None);
    edited.set("RegionMode", 2);
    edited.set("Language", "ja");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(app.media.commit_settings(edited.clone(), &global).is_err());
    assert!(app.media.save_game_dip(5).is_err());
    assert_eq!(fs::read_dir(&save).unwrap().count(), 1);
    assert_eq!(app.media.effective(&global, None).int("RegionMode", 0), 1);
    assert!(app
        .media
        .effective(&global, None)
        .value("DipSwitch")
        .is_null());
    fs::remove_dir(&path).unwrap();
    global = app.media.commit_settings(edited, &global).unwrap();
    assert_eq!(global.text("Language", ""), "ja");
    assert_eq!(global.int("RegionMode", 0), 1);
    open(&mut app, &rom, &global);
    assert_eq!(app.host.boot_config().region_mode, 2);
}

#[test]
fn missing_profile_palette_warns_without_blocking_the_game_or_rewriting_the_file() {
    let dir = TempDir::new();
    let rom = dir.0.join("palette.nes");
    let image = nes_image();
    fs::write(&rom, &image).unwrap();
    let save = dir.0.join("Save");
    let path = save
        .join(battery_filename(&rom, &image))
        .with_extension("settings.json");
    let mut app = AppSession::with_save_dir(save);
    let global = Config::default();
    open(&mut app, &rom, &global);
    let mut profile = global.clone();
    profile.set("PaletteName", "From File");
    profile.set("PaletteFile", dir.0.join("missing.pal"));
    app.media.update_game_profile(&profile, true).unwrap();
    let bytes = fs::read(&path).unwrap();
    let warning = app
        .open_configured(rom, &global.boot(&dir.0), &global, false)
        .unwrap();
    assert!(warning.unwrap().contains("missing.pal"));
    assert!(app.host.is_loaded());
    assert_eq!(
        app.media.effective(&global, None).text("PaletteName", ""),
        "Default"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn nested_stereo_changes_survive_profile_edits_and_respect_legacy_mutes() {
    use yukines_desktop::ui::stereo_dialog::{StereoState, CHANNEL_BASE, CHANNEL_STRIDE};
    let dir = TempDir::new();
    let mut cfg = Config::default();
    cfg.set("EnablePulse1", false);
    cfg.set("EnableExpansionAudio", false);
    let mut settings =
        SettingsState::new_with_devices(&cfg, false, Some("game".into()), &dir.0, vec![]);
    settings.apply_value(ids::DATA_PATH, DialogValue::Text("pending".into()));
    let mut child = StereoState::new(&cfg);
    assert!(!child.channel_enabled(0));
    assert!(!child.channel_enabled(5));
    for index in [0, 5] {
        child.apply_value(
            CHANNEL_BASE + CHANNEL_STRIDE * index,
            DialogValue::Bool(true),
        );
    }
    child.apply().unwrap();
    settings.adopt_child_config(&child.config);
    settings.apply().unwrap();
    let live = settings.config.live();
    assert!(live.enable_pulse1 && live.enable_expansion);
    assert!(live.channel_enabled[0] && live.channel_enabled[5] && !live.channel_enabled[6]);
    assert_eq!(
        DataDirectory::Battery.configured(&settings.config),
        "pending"
    );
}

#[test]
fn epsm_config_and_dialog_baselines_keep_native_stereo_separate() {
    use yukines_desktop::ui::stereo_dialog::{ids::EPSM_VOLUME, StereoState};
    let dir = yukines_tests::TempDirGuard::new("epsm-mixer");
    assert_eq!(Config::default().live().epsm_volume, 100);
    let load = || ConfigStore::open(dir.path().to_owned()).values;
    assert_eq!(load().int("EpsmVolume", -1), 100);
    for (value, expected) in [(-1, 0), (201, 200), (76, 76)] {
        fs::write(
            dir.join("config.json"),
            format!(r#"{{"EpsmVolume":{value}}}"#),
        )
        .unwrap();
        assert_eq!(load().int("EpsmVolume", -1), expected);
    }
    let config = load();
    let mut settings = SettingsState::new_with_devices(&config, false, None, dir.path(), vec![]);
    assert_eq!(settings.model.int_at(ids::EPSM_VOLUME, -1), 76);
    settings.apply_value(ids::EPSM_VOLUME, DialogValue::Int(175));
    settings.apply().unwrap();
    assert_eq!(settings.config.live().epsm_volume, 175);
    settings.reset_channel_volumes();
    assert_eq!(settings.model.int_at(ids::EPSM_VOLUME, -1), 100);
    settings.cancel();
    assert_eq!(settings.model.int_at(ids::EPSM_VOLUME, -1), 175);

    let mut stereo = StereoState::new(&settings.config);
    assert_eq!(stereo.model.int_at(EPSM_VOLUME, -1), 175);
    stereo.apply_value(EPSM_VOLUME, DialogValue::Int(42));
    stereo.apply().unwrap();
    stereo.reset();
    assert_eq!(stereo.model.int_at(EPSM_VOLUME, -1), 100);
    stereo.cancel();
    assert_eq!(stereo.model.int_at(EPSM_VOLUME, -1), 42);
    settings.adopt_child_config(&stereo.config);
    settings.apply().unwrap();
    let live = settings.config.live();
    assert_eq!(live.epsm_volume, 42);
    assert_eq!(live.channel_volumes, [100; 12]);
    assert_eq!(live.channel_pans, config.live().channel_pans);
    stereo.apply_preset(3);
    stereo.apply().unwrap();
    assert_eq!(stereo.config.live().epsm_volume, 0);
    settings.adopt_child_config(&stereo.config);
    assert!(!settings.model.bool_at(ids::EPSM_ENABLE, true));
    assert_eq!(settings.model.int_at(ids::EPSM_VOLUME, -1), 42);
    settings.apply_value(ids::EPSM_ENABLE, DialogValue::Bool(true));
    settings.apply().unwrap();
    assert_eq!(settings.config.live().epsm_volume, 42);
    assert!(settings.config.live().enable_expansion);
    assert_eq!(settings.config.live().channel_enabled, [false; 12]);
}

#[test]
fn epsm_per_game_gain_survives_reopen_without_changing_global_gain() {
    let dir = yukines_tests::TempDirGuard::new("epsm-profile");
    let rom = dir.join("epsm.nes");
    fs::write(&rom, nes_image()).unwrap();
    let mut app = AppSession::with_save_dir(dir.join("Save"));
    let mut global = Config::default();
    global.set("EpsmVolume", 90);
    open(&mut app, &rom, &global);
    let mut local = global.clone();
    local.set("EpsmVolume", 143);
    app.media.update_game_profile(&local, true).unwrap();
    open(&mut app, &rom, &global);
    assert_eq!(app.host.live_config().epsm_volume, 143);
    let mut edited = app.media.effective(&global, None);
    edited.set("EpsmEnabled", false);
    global = app.media.commit_settings(edited, &global).unwrap();
    open(&mut app, &rom, &global);
    assert_eq!(app.host.live_config().epsm_volume, 0);
    let mut restored = app.media.effective(&global, None);
    restored.set("EpsmEnabled", true);
    assert_eq!(restored.live().epsm_volume, 143);
    assert_eq!(global.live().epsm_volume, 90);
    app.media.update_game_profile(&global, false).unwrap();
    open(&mut app, &rom, &global);
    assert_eq!(app.host.live_config().epsm_volume, 90);
}

#[test]
fn overclock_before_nmi_persists_in_per_game_profile_without_changing_global() {
    let dir = yukines_tests::TempDirGuard::new("oc-before-nmi-profile");
    let rom = dir.join("oc.nes");
    fs::write(&rom, nes_image()).unwrap();
    let mut app = AppSession::with_save_dir(dir.join("Save"));
    let mut global = Config::default();
    global.set("OverclockBeforeNmi", 16);
    global.set("OverclockScanlines", 8);
    open(&mut app, &rom, &global);
    assert_eq!(app.host.live_config().overclock_before_nmi, 16);
    assert_eq!(app.host.live_config().overclock_extra_lines, 8);

    let mut local = global.clone();
    local.set("OverclockBeforeNmi", 100);
    local.set("OverclockScanlines", 32);
    app.media.update_game_profile(&local, true).unwrap();
    open(&mut app, &rom, &global);
    assert_eq!(app.host.live_config().overclock_before_nmi, 100);
    assert_eq!(app.host.live_config().overclock_extra_lines, 32);
    assert_eq!(global.live().overclock_before_nmi, 16);
    assert_eq!(global.live().overclock_extra_lines, 8);

    app.media.update_game_profile(&global, false).unwrap();
    open(&mut app, &rom, &global);
    assert_eq!(app.host.live_config().overclock_before_nmi, 16);
    assert_eq!(app.host.live_config().overclock_extra_lines, 8);
}

#[test]
fn color_and_composite_settings_persist_in_per_game_profile_and_adopt_into_settings() {
    use yukines_desktop::ui::color_dialog::{ids as cids, ColorTuningState};

    let dir = yukines_tests::TempDirGuard::new("color-tuning-profile");
    let rom = dir.join("color_test.nes");
    fs::write(&rom, nes_image()).unwrap();
    let mut app = AppSession::with_save_dir(dir.join("Save"));
    let mut global = Config::default();
    global.set("ColorBrightness", 10);
    global.set("CompositeBleed", -15);
    open(&mut app, &rom, &global);
    assert_eq!(app.host.live_config().color_settings.brightness, 10);
    assert_eq!(app.host.live_config().color_settings.bleed, -15);

    let mut settings = SettingsState::new_with_devices(&global, false, None, dir.path(), vec![]);
    let mut child = ColorTuningState::new(&settings.config);
    child.apply_value(cids::BRIGHTNESS, DialogValue::Int(45));
    child.apply_value(cids::CONTRAST, DialogValue::Int(20));
    child.apply_value(cids::HUE, DialogValue::Int(-30));
    child.apply_value(cids::SATURATION, DialogValue::Int(50));
    child.apply_value(cids::GAMMA, DialogValue::Int(-10));
    child.apply_value(cids::SHARPNESS, DialogValue::Int(35));
    child.apply_value(cids::ARTIFACTS, DialogValue::Int(-60));
    child.apply_value(cids::BLEED, DialogValue::Int(25));
    child.apply_value(cids::FRINGING, DialogValue::Int(-40));
    child.apply_value(cids::RESOLUTION, DialogValue::Int(70));
    child.apply().unwrap();

    settings.adopt_child_config(&child.config);
    settings.apply().unwrap();
    app.media.update_game_profile(&settings.config, true).unwrap();

    open(&mut app, &rom, &global);
    let cs = app.host.live_config().color_settings;
    assert_eq!(cs.brightness, 45);
    assert_eq!(cs.contrast, 20);
    assert_eq!(cs.hue, -30);
    assert_eq!(cs.saturation, 50);
    assert_eq!(cs.gamma, -10);
    assert_eq!(cs.sharpness, 35);
    assert_eq!(cs.artifacts, -60);
    assert_eq!(cs.bleed, 25);
    assert_eq!(cs.fringing, -40);
    assert_eq!(cs.resolution, 70);
    assert_eq!(global.live().color_settings.brightness, 10);
    assert_eq!(global.live().color_settings.bleed, -15);
}
