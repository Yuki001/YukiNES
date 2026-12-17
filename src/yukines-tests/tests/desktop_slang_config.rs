use std::path::{Path, PathBuf};
use yukines_desktop::config::{
    discover_shader_presets_in, resolve_builtin_slangp, validate_slangp_to_wgsl, Config,
    ConfigStore, ShaderSource, BUILTIN_SLANGP_SHADERS, CRT_SHADER, HQ2X_SHADER,
    RECENT_PRESET_LIMIT, SCALE2X_SHADER, XBRZ_SHADER,
};
use yukines_desktop::native_ui::DialogValue;
use yukines_desktop::skin::manager;
use yukines_desktop::ui::menus::{self, ids, MenuSnapshot};
use yukines_desktop::ui::settings::{ids as settings_ids, SettingsState};

#[test]
fn legacy_custom_shader_wins_until_a_unified_selection_replaces_it() {
    let dir = std::env::temp_dir().join(format!("yukines-slang-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, r#"{
        "CustomShaderPath": "old.wgsl",
        "PresentationShader": "crt.display.frag",
        "SkinOverrides": {"other": {"PresentationShader": "pixel-sampling.frag"}}
    }"#).unwrap();
    let mut store = ConfigStore::open(dir.clone());
    let config = &mut store.values;
    let custom = ShaderSource::CustomWgsl("old.wgsl".into());
    let crt = manager::default_shader(Some("crt"));
    assert_eq!(config.effective_shader(None), custom);
    assert_eq!(config.effective_shader(Some(("skin", crt.clone()))), custom);
    assert_eq!(config.effective_shader(Some(("other", crt.clone()))), ShaderSource::None);

    config.set_shader_source(None, &crt);
    store.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("CustomShaderPath"));
    let restored = ConfigStore::open(dir.clone()).values;
    assert_eq!(restored.shader_source(), ShaderSource::BuiltIn(CRT_SHADER.into()));
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn shader_layers_replace_the_entire_source_and_distinguish_none_from_inherit() {
    let mut config = Config::default();
    let global = ShaderSource::RetroArch("Presets/global.slangp".into());
    let crt = manager::default_shader(Some("crt"));
    config.set_shader_source(None, &global);
    assert_eq!(config.effective_shader(Some(("skin", crt.clone()))), crt);

    let custom = ShaderSource::CustomWgsl("skin.wgsl".into());
    for source in [&custom, &ShaderSource::None] {
        config.set_shader_source(Some("skin"), source);
        assert_eq!(config.effective_shader(Some(("skin", crt.clone()))), *source);
        assert_eq!(config.effective_shader(None), global);
    }
    config.set_shader_source(Some("skin"), &ShaderSource::Inherit);
    assert_eq!(config.effective_shader(Some(("skin", crt.clone()))), crt);
    assert_eq!(config.effective_shader(Some(("skin", ShaderSource::Inherit))), global);
}

#[test]
fn portable_presets_follow_the_program_directory_and_recent_activations_are_bounded() {
    let old = Path::new("old-install");
    let moved = Path::new("new-install");
    let portable = Path::new("Shaders/着色器 Presets/example.slangp");
    let mut config = Config::default();
    config.record_preset_activation(old, &old.join(portable));
    let entry = config.recent_presets().remove(0);
    assert_eq!(entry, portable);
    assert_eq!(moved.join(entry), moved.join(portable));

    for number in 0..RECENT_PRESET_LIMIT {
        config.record_preset_activation(old, &old.join(format!("{number}.slangp")));
    }
    assert_eq!(config.recent_presets().len(), RECENT_PRESET_LIMIT);
    assert!(!config.recent_presets().contains(&portable.to_owned()));
    config.record_preset_activation(old, &old.join("0.slangp"));
    assert_eq!(config.recent_presets()[0], Path::new("0.slangp"));
    assert_eq!(config.recent_presets().len(), RECENT_PRESET_LIMIT);
    config.clear_recent_presets();
    assert!(config.recent_presets().is_empty());
}

#[test]
fn shader_commands_resolve_the_snapshot_used_to_build_each_menu() {
    let first = MenuSnapshot {
        shader_presets: vec!["display.wgsl".into(), CRT_SHADER.into()],
        recent_presets: vec![PathBuf::from("first.slangp"), PathBuf::from("second.slangp")],
        active_preset: Some("second.slangp".into()),
        can_reload_preset: true,
        ..MenuSnapshot::default()
    };
    let mut next = first.clone();
    next.shader_presets.reverse();
    next.recent_presets.reverse();
    for skin in [false, true] {
        let items = menus::collect_items(&menus::build_menu(&first, skin));
        assert!(items.iter().any(|item| item.0 == ids::RELOAD_SLANG && item.3));
        assert!(items.iter().any(|item| item.0 == ids::RECENT_PRESET_ITEM + 1 && item.2));
        assert_eq!(first.shader_selection(ids::RECENT_PRESET_ITEM), Some(ShaderSource::RetroArch("first.slangp".into())));
        assert_eq!(first.shader_selection(ids::SHADER_ITEM + 1), Some(ShaderSource::BuiltIn(CRT_SHADER.into())));
    }
    assert_eq!(next.shader_selection(ids::RECENT_PRESET_ITEM), Some(ShaderSource::RetroArch("second.slangp".into())));
    assert_eq!(next.shader_selection(ids::SHADER_ITEM + 1), Some(ShaderSource::None));
    assert_eq!(first.shader_selection(ids::RECENT_PRESET_ITEM + 2), None);
}

#[test]
fn global_video_settings_show_none_for_an_inherited_or_missing_source() {
    let defaults = Config::default();
    let mut inherited = Config::default();
    inherited.set_shader_source(None, &ShaderSource::Inherit);
    for config in [&defaults, &inherited] {
        let mut dialog = SettingsState::new_with_devices(config, false, None, "portable", Vec::new());
        let items = dialog.shader_items();
        assert!(!items.iter().any(|item| item == "Inherit"));
        assert_eq!(items[dialog.model.index_at(settings_ids::PRESENTATION_SHADER, 0)], "None");

        // Even a staged index from the skin-only entry cannot write Inherit globally.
        dialog.edit_shader_file(Some(Path::new("Presets/example.slangp")), true);
        dialog.apply_value(settings_ids::PRESENTATION_SHADER, DialogValue::Index(items.len()));
        dialog.apply().unwrap();
        assert_eq!(dialog.config.shader_source(), ShaderSource::None);
    }
}

#[test]
fn video_settings_stage_preset_changes_and_clear_the_selected_layer_only() {
    let dir = Path::new("portable");
    let mut config = Config::default();
    let global = ShaderSource::BuiltIn(CRT_SHADER.into());
    config.set_shader_source(None, &global);
    let mut dialog = SettingsState::new_with_devices(&config, false, None, dir, Vec::new());
    dialog.edit_skin_shader("skin".into());
    let items = dialog.shader_items();
    let inherit = items.iter().position(|item| item == "Inherit").unwrap();
    assert_eq!(dialog.model.index_at(settings_ids::PRESENTATION_SHADER, 0), inherit);
    let path = Path::new("Presets/new preset.slangp");
    dialog.edit_shader_file(Some(path), true);
    assert_eq!(dialog.config.skin_shader_source("skin"), ShaderSource::Inherit);
    dialog.cancel();
    assert_eq!(dialog.config.skin_shader_source("skin"), ShaderSource::Inherit);
    dialog.edit_shader_file(Some(path), true);
    dialog.apply().unwrap();
    assert_eq!(dialog.config.skin_shader_source("skin"), ShaderSource::RetroArch(path.into()));
    dialog.edit_shader_file(None, false);
    dialog.apply().unwrap();
    assert_eq!(dialog.config.skin_shader_source("skin"), ShaderSource::None);
    dialog.apply_value(settings_ids::PRESENTATION_SHADER, DialogValue::Index(inherit));
    dialog.apply().unwrap();
    assert_eq!(dialog.config.skin_shader_source("skin"), ShaderSource::Inherit);
    assert_eq!(dialog.config.shader_source(), global);
}

#[test]
fn builtin_pixel_filter_slangp_presets_discover_resolve_and_compile_to_wgsl() {
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../yukines-desktop/Shaders");
    let discovered = discover_shader_presets_in(&shaders_dir);
    for preset in BUILTIN_SLANGP_SHADERS {
        assert!(
            discovered.iter().any(|item| item == preset),
            "builtin preset {preset} missing from discovered list: {discovered:?}"
        );
        let path = resolve_builtin_slangp(&shaders_dir, preset).expect("resolve builtin slangp");
        assert!(path.is_file(), "missing preset file {}", path.display());
        let strict = matches!(preset, SCALE2X_SHADER | HQ2X_SHADER | XBRZ_SHADER);
        let pass_count =
            validate_slangp_to_wgsl(&path, strict).expect("compile builtin slangp to WGSL");
        assert!(pass_count >= 1, "{preset} produced zero passes");
    }
    assert_eq!(
        manager::default_shader(Some("scale2x")),
        ShaderSource::BuiltIn(SCALE2X_SHADER.into())
    );
    assert_eq!(
        manager::default_shader(Some("hq2x")),
        ShaderSource::BuiltIn(HQ2X_SHADER.into())
    );
    assert_eq!(
        manager::default_shader(Some("xbrz")),
        ShaderSource::BuiltIn(XBRZ_SHADER.into())
    );
    assert_eq!(yukines_desktop::ui::settings::shader_label(SCALE2X_SHADER), "Scale2x");
    assert_eq!(yukines_desktop::ui::settings::shader_label(HQ2X_SHADER), "hq2x");
    assert_eq!(yukines_desktop::ui::settings::shader_label(XBRZ_SHADER), "xBRZ");
}
