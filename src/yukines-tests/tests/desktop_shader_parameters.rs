use std::collections::BTreeMap;
use std::path::Path;
use yukines_desktop::config::{Config, ConfigStore, ParameterValues};
use yukines_desktop::native_ui::dialog_layout::measure_spec_in_client;
use yukines_desktop::ui::menus::{build_menu, collect_items, ids, MenuSnapshot};
use yukines_desktop::ui::preview::shader_parameter_demo;
use yukines_desktop::ui::shader_parameters::{
    valid_overrides, ParameterSpec, ParameterTrack, ShaderParameterState, MAX_TRACK_STEPS,
    RESET_ALL, SAVE_PRESET,
};

fn bloom_specs() -> [ParameterSpec; 2] {
    [("bloom", 0.37), ("BLOOM", 0.2)].map(|(name, preset_default)| ParameterSpec {
        name: name.into(),
        description: format!("{name} strength"),
        minimum: 0.0,
        maximum: 1.0,
        step: 0.1,
        preset_default,
    })
}

#[test]
fn persisted_overrides_use_portable_keys_and_preserve_case() {
    let dir = std::env::temp_dir().join(format!("yukines-shader-parameters-{}", std::process::id()));
    let relative = Path::new("shaders/便携 Presets/bloom.slangp");
    let preset = dir.join(relative);
    std::fs::create_dir_all(preset.parent().unwrap()).unwrap();
    std::fs::write(&preset, b"fixture contents").unwrap();
    let mut store = ConfigStore::open(dir.clone());
    let changes = ParameterValues::from([
        ("bloom".into(), 0.4),
        ("BLOOM".into(), 0.9),
        ("deleted".into(), 0.2),
    ]);
    let aliased = dir.join("shaders/便携 Presets/../便携 Presets/./bloom.slangp");
    store.values.set_preset_parameters(&dir, &aliased, &valid_overrides(&bloom_specs(), &changes));
    store.save().unwrap();
    let mut restored = ConfigStore::open(dir.clone()).values;
    let saved = ParameterValues::from([("bloom".into(), 0.4), ("BLOOM".into(), 0.9)]);
    assert_eq!(restored.preset_parameters(&dir, &preset), saved);
    assert_eq!(restored.preset_parameters(&dir, relative), saved);
    let moved = dir.join("moved");
    assert_eq!(restored.preset_parameters(&moved, &moved.join(relative)), saved);
    let key = if cfg!(windows) {
        "shaders/便携 presets/bloom.slangp"
    } else {
        "shaders/便携 Presets/bloom.slangp"
    };
    assert_eq!(restored.preset_parameter_overrides().keys().next().unwrap(), key);
    assert_eq!(std::fs::read(&preset).unwrap(), b"fixture contents");
    restored.set_preset_parameters(&dir, relative, &ParameterValues::new());
    assert!(restored.preset_parameter_overrides().is_empty());
    assert!(restored.value("ShaderParameterOverrides").is_null());

    std::fs::remove_file(dir.join("config.json")).unwrap();
    std::fs::remove_file(&preset).unwrap();
    std::fs::remove_dir(preset.parent().unwrap()).unwrap();
    std::fs::remove_dir(dir.join("shaders")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn overrides_skip_defaults_and_bad_history_independently() {
    let specs = bloom_specs();
    let dir = Path::new("portable");
    let path = Path::new("test.slangp");
    let mut config = Config::default();
    config.set("ShaderParameterOverrides", BTreeMap::from([("test.slangp", BTreeMap::from([
        ("bloom", 1.5), ("BLOOM", 0.6), ("removed", 0.8), ("overflow", 1e90),
    ]))]));
    let saved = config.preset_parameters(dir, path);
    assert!(!saved.contains_key("overflow"));
    assert_eq!(valid_overrides(&specs, &saved), ParameterValues::from([("BLOOM".into(), 0.6)]));

    let defaults = ParameterValues::from([
        ("bloom".into(), specs[0].preset_default),
        ("BLOOM".into(), specs[1].preset_default),
    ]);
    config.set_preset_parameters(dir, path, &valid_overrides(&specs, &defaults));
    assert!(config.preset_parameters(dir, path).is_empty());
    assert!(config.preset_parameter_overrides().is_empty());
}

#[test]
fn float_slider_preserves_fine_steps_partial_endpoints_and_bounds() {
    let fine = ParameterTrack::new(-0.5, 0.5, 0.001).unwrap();
    assert_eq!(fine.steps(), 1000);
    assert!((fine.value(123) - -0.377).abs() < 1e-6);
    assert_eq!(fine.index(fine.value(123)), 123);
    let partial = ParameterTrack::new(0.0, 1.0, 0.3).unwrap();
    assert_eq!(partial.steps(), 4);
    assert_eq!(partial.index(0.91), 3);
    assert_eq!(partial.index(0.98), 4);
    assert_eq!(partial.value(i64::MAX), 1.0);
    assert_eq!(partial.value(i64::MIN), 0.0);
    let wide = ParameterTrack::new(-f32::MAX, f32::MAX, f32::from_bits(1)).unwrap();
    assert_eq!(wide.steps(), MAX_TRACK_STEPS);
    assert_eq!(wide.value(0), -f32::MAX);
    assert_eq!(wide.value(wide.steps()), f32::MAX);
    assert_eq!(wide.index(wide.value(21_234)), 21_234);
    for bad_step in [0.0, -1.0, f32::NAN] {
        let fallback = ParameterTrack::new(-1.0, 1.0, bad_step).unwrap();
        assert_eq!(fallback.value(500), 0.0);
        assert_eq!(fallback.steps(), 1000);
    }
    assert!(ParameterTrack::new(2.0, 2.0, 0.1).is_none());
    assert!(ParameterTrack::new(2.0, 1.0, 0.1).is_none());
    assert!(ParameterTrack::new(f32::NEG_INFINITY, 1.0, 0.1).is_none());
}

#[test]
fn parameter_edits_rollback_to_open_or_applied_values_and_require_the_original_activation() {
    let mut editor = ShaderParameterState::new(
        "bloom.slangp".into(), 7, false, bloom_specs(), &ParameterValues::new(),
    );
    let lower = ShaderParameterState::value_id(0);
    let upper = ShaderParameterState::value_id(1);
    let defaults = editor.values();
    assert!(editor.is_bound_to(Some(7)));
    assert!(!editor.is_bound_to(Some(8)) && !editor.is_bound_to(None));
    assert!(editor.step(lower, 5));
    assert_eq!(editor.values()["bloom"], 0.9);
    assert_eq!(editor.values()["BLOOM"], 0.2);
    assert!(!editor.set_text(lower, "not-a-number"));
    assert!(!editor.set_text(lower, "1.5"));
    editor.cancel();
    assert_eq!(editor.values(), defaults);

    assert!(editor.set_text(upper, "0.6"));
    let applied = editor.values();
    assert_eq!(editor.overrides(), ParameterValues::from([("BLOOM".into(), 0.6)]));
    editor.apply();
    assert!(!editor.model.is_dirty());
    assert!(editor.set_text(lower, "0.0"));
    assert!(editor.reset(ShaderParameterState::reset_id(0)));
    assert_eq!(editor.values()["bloom"], 0.37);
    assert_eq!(editor.values()["BLOOM"], 0.6);
    assert!(editor.reset(RESET_ALL));
    assert_eq!(editor.values(), defaults);
    assert!(editor.overrides().is_empty());
    editor.cancel();
    assert_eq!(editor.values(), applied);
    editor.reset(RESET_ALL);
    editor.apply(); // OK uses the same commit, then disposes of the editor.
    editor.cancel();
    assert_eq!(editor.values(), defaults);
}

#[test]
fn long_parameter_form_is_contained_and_scrollable_at_both_dpis() {
    let count = 156;
    let spec = shader_parameter_demo(count).spec();
    assert_eq!(spec.width_dip, 720);
    assert_eq!(spec.height_dip, 0);
    for dpi in [96, 192] {
        let scale = (dpi / 96) as i32;
        let tabs = measure_spec_in_client(&spec, dpi, (720 * scale, 460 * scale));
        let page = &tabs[0];
        assert_eq!(page.controls.len(), count * 3 + 4);
        let table_controls: Vec<_> = page.controls.iter().filter(|c| !c.is_group).collect();
        for (index, control) in table_controls.iter().enumerate() {
            let (rect, container) = (control.rect, control.container);
            assert!(rect.w > 0 && rect.h > 0);
            assert!(rect.x >= container.x && rect.y >= container.y);
            assert!(rect.right() <= container.right() && rect.bottom() <= container.bottom());
            assert!(table_controls[index + 1..].iter().all(|other| rect.intersect(other.rect).is_none()));
        }
        assert!(page.controls.iter().any(|c| c.text == "Gain for pass 1 (GAIN_0)"));
        assert!(page.controls.iter().any(|c| c.text == "Gain for pass 156 (GAIN_155)"));
        assert!(page.controls.iter().any(|c| c.kind == "floatspin"));
        assert!(page.controls.iter().any(|c| c.kind == "button" && c.text == "R"));
    }
}

#[test]
fn save_as_preset_writes_portable_reference_and_overrides() {
    let dir = std::env::temp_dir().join(format!("yukines-save-preset-{}", std::process::id()));
    let src = dir.join("base/bloom.slangp");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, b"shaders = 0\n").unwrap();
    let mut editor = ShaderParameterState::new(
        src.clone(), 1, false, bloom_specs(), &ParameterValues::new(),
    );
    assert!(editor.spec().footer_buttons.iter().any(|b| b.id == SAVE_PRESET));
    assert!(editor.set_text(ShaderParameterState::value_id(0), "0.8"));
    assert!(editor.save_as_preset(&src).is_err());

    let out = editor.save_as_preset(&dir.join("custom/my-bloom")).unwrap();
    assert_eq!(out.extension().and_then(|e| e.to_str()), Some("slangp"));
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(text, "#reference \"../base/bloom.slangp\"\nbloom = \"0.8\"\n");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parameter_command_is_shared_by_both_menu_variants() {
    for enabled in [false, true] {
        let snapshot = MenuSnapshot { can_edit_shader_parameters: enabled, ..MenuSnapshot::default() };
        for skin in [false, true] {
            let items = collect_items(&build_menu(&snapshot, skin));
            assert_eq!(
                items.iter().filter(|item| item.0 == ids::SHADER_PARAMETERS).collect::<Vec<_>>(),
                [&(ids::SHADER_PARAMETERS, "Shader Parameters...".into(), false, enabled)],
            );
        }
    }
}
