use std::fs;
#[cfg(windows)]
use std::fs::OpenOptions;
#[cfg(windows)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use yukines_desktop::config::{Config, ConfigStore, GamepadIdentity};
use yukines_desktop::skin::manager;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("yukines-config-{}-{nonce}-{index}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn local_config_read_retries_a_concurrent_partial_write() {
    let temp = TempDir::new();
    let path = temp.0.join("config.json");
    let partial = br#"{"SampleRate":"#;
    fs::write(&path, partial).unwrap();
    let (ready, begin) = mpsc::channel();
    let dir = temp.0.clone();
    let read = thread::spawn(move || {
        ready.send(()).unwrap();
        ConfigStore::open(dir)
    });
    begin.recv().unwrap();
    thread::sleep(Duration::from_millis(50));
    assert_eq!(fs::read(&path).unwrap(), partial);
    let complete = br#"{"SampleRate":22050,"PresentationShader":"crt.display.frag","JoystickMap":[7],"JoystickMap2":null,"ChannelVolumes":[201,-2],"ChannelEnabled":[false],"ChannelPans":[-150],"SkinOverrides":null}"#;
    fs::write(&path, complete).unwrap();
    let imported = read.join().unwrap();
    assert_eq!(imported.issue(), None);
    assert_eq!(imported.values.live().sample_rate, 22050);
    assert_eq!(
        imported.values.text("PresentationShader", ""),
        yukines_desktop::config::CRT_SHADER
    );
    assert_eq!(
        imported.values.decode::<[i32; 10]>("JoystickMap"),
        [7, -1, -1, -1, -4, -5, -2, -3, -1, -1]
    );
    assert_eq!(
        imported.values.decode::<[i32; 10]>("JoystickMap2"),
        [-1; 10]
    );
    assert_eq!(imported.values.int("JoystickMappingVersion", 0), 1);
    assert_eq!(
        imported.values.live().channel_volumes[..4],
        [200, 0, 100, 100]
    );
    assert_eq!(
        imported.values.live().channel_enabled[..3],
        [false, true, true]
    );
    assert_eq!(imported.values.live().channel_pans[..3], [-100, 0, 0]);
    assert!(imported
        .values
        .value("SkinOverrides")
        .as_object()
        .unwrap()
        .is_empty());
    assert_eq!(fs::read(path).unwrap(), complete);
}

#[cfg(windows)]
#[test]
fn local_config_read_waits_out_windows_sharing_lock() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = TempDir::new();
    let path = temp.0.join("config.json");
    let mut writer = OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    writer.write_all(br#"{"SampleRate":44100}"#).unwrap();
    let (ready, begin) = mpsc::channel();
    let dir = temp.0.clone();
    let read = thread::spawn(move || {
        ready.send(()).unwrap();
        ConfigStore::open(dir)
    });
    begin.recv().unwrap();
    thread::sleep(Duration::from_millis(60));
    drop(writer);
    let imported = read.join().unwrap();
    assert_eq!(imported.issue(), None);
    assert_eq!(imported.values.live().sample_rate, 44100);
}

#[test]
fn corrupt_local_config_is_preserved_and_can_be_retried() {
    let temp = TempDir::new();
    let path = temp.0.join("config.json");
    fs::write(&path, b"{").unwrap();
    let mut store = ConfigStore::open(temp.0.clone());
    assert_eq!(store.values.live().sample_rate, 48000);
    assert!(store.issue().unwrap().contains("Could not read"));
    assert!(store.save().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    fs::write(&path, br#"{"SampleRate":22050}"#).unwrap();
    store.retry();
    assert_eq!(store.issue(), None);
    assert_eq!(store.values.live().sample_rate, 22050);
}

#[test]
fn always_on_top_is_a_global_boolean_across_restarts() {
    let dir = yukines_tests::TempDirGuard::new("always-on-top");
    let path = dir.path().join("config.json");
    assert!(!Config::default().always_on_top());
    fs::write(&path, br#"{"AlwaysOnTop":"true"}"#).unwrap();
    let mut store = ConfigStore::open(dir.path().into());
    assert!(!store.values.always_on_top());
    for enabled in [true, false] {
        store.values.set("AlwaysOnTop", enabled);
        manager::set_skin_override(&mut store.values, "skin", "AlwaysOnTop", !enabled);
        store.save().unwrap();
        store = ConfigStore::open(dir.path().into());
        assert_eq!(store.values.value("AlwaysOnTop").as_bool(), Some(enabled));
        let skin = store.values.effective(None, Some(("skin", None)));
        assert_eq!(skin.always_on_top(), enabled);
    }
}

#[test]
fn settings_are_local_to_each_directory() {
    let temp = TempDir::new();
    let previous = temp.0.join("desktop-rust.json");
    let previous_settings = br#"{"SampleRate":22050,"OutputDeviceName":"USB Audio"}"#;
    fs::write(&previous, previous_settings).unwrap();
    let mut store = ConfigStore::open(temp.0.clone());
    assert_eq!(store.issue(), None);
    assert_eq!(store.values.live().sample_rate, 48000);
    assert!(!temp.0.join("config.json").exists());
    store.values.set("SampleRate", 96000);
    store.values.set("OutputDeviceName", "USB Audio");
    store.values.set("CustomShaderPath", "custom.wgsl");
    store.values.set(
        "PerGameSettings",
        [
            ("one", "10,1,3,4,Green"),
            ("two", "20,1,1,2,5,6,Monochrome"),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>(),
    );
    store.values.set(
        "SdlGamepads",
        [
            GamepadIdentity {
                guid: "test-guid".into(),
                instance: 7,
                path: "device-path".into(),
                order: 1,
            },
            GamepadIdentity::default(),
            GamepadIdentity::default(),
            GamepadIdentity::default(),
        ],
    );
    store.save().unwrap();
    let restarted = ConfigStore::open(temp.0.clone());
    assert_eq!(restarted.issue(), None);
    assert_eq!(restarted.values.live().sample_rate, 96000);
    assert_eq!(restarted.values.text("OutputDeviceName", ""), "USB Audio");
    assert_eq!(restarted.values.text("CustomShaderPath", ""), "custom.wgsl");
    assert_eq!(
        restarted
            .values
            .decode::<[GamepadIdentity; 4]>("SdlGamepads")[0]
            .path,
        "device-path"
    );
    assert_eq!(
        restarted.values.value("PerGameSettings")["one"],
        "10,1,3,4,Green"
    );
    assert_eq!(fs::read(previous).unwrap(), previous_settings);

    let other = TempDir::new();
    let other_store = ConfigStore::open(other.0.clone());
    assert_eq!(other_store.values.live().sample_rate, 48000);
    assert!(!other.0.join("config.json").exists());
}

#[test]
fn saved_skin_reference_follows_the_executable_directory() {
    let original = TempDir::new();
    let moved = TempDir::new();
    let relative = PathBuf::from("Skins").join("sample").join("skin.json");
    let old_skin = original.0.join(&relative);
    let new_skin = moved.0.join(&relative);
    fs::create_dir_all(old_skin.parent().unwrap()).unwrap();
    fs::write(&old_skin, b"{}").unwrap();
    assert_eq!(manager::config_path(&original.0, &old_skin), relative);

    fs::create_dir_all(new_skin.parent().unwrap()).unwrap();
    fs::rename(&old_skin, &new_skin).unwrap();
    assert_eq!(manager::resolve_path(&moved.0, &relative), new_skin);
    assert_eq!(manager::resolve_path(&moved.0, &old_skin), new_skin);
    assert_eq!(
        manager::resolve_path(&moved.0, Path::new("sample")),
        new_skin
    );
    assert_eq!(manager::config_path(&moved.0, &new_skin), relative);

    let external = original.0.join("custom.json");
    fs::write(&external, b"{}").unwrap();
    assert_eq!(manager::config_path(&moved.0, &external), external);
    assert_eq!(manager::resolve_path(&moved.0, &external), external);
}

#[test]
fn effective_preferences_are_recomputed_from_global_defaults() {
    let mut cfg = Config::default();
    cfg.set("PaletteName", "Default");
    cfg.set("AspectRatio", 1);
    cfg.set("PerGameSettings", serde_fixture());
    let legacy = cfg.effective(Some(Path::new("one.zip")), None);
    assert_eq!(legacy.int("OverclockScanlines", 0), 10);
    assert_eq!(legacy.int("OverscanTop", 0), 8);
    assert_eq!(legacy.int("OverscanRight", 0), 4);
    assert_eq!(legacy.text("PaletteName", ""), "Green");
    let current = cfg.effective(Some(Path::new("two.nes")), None);
    assert_eq!(current.int("OverscanTop", 0), 1);
    assert_eq!(current.int("OverscanBottom", 0), 2);
    assert_eq!(current.text("PaletteName", ""), "Monochrome");
    let baseline = cfg.effective(Some(Path::new("three.nes")), None);
    assert_eq!(baseline.int("OverclockScanlines", 0), 0);
    assert_eq!(baseline.text("PaletteName", ""), "Default");
    let mut skin = std::collections::BTreeMap::new();
    skin.insert("AspectRatio", 2);
    cfg.set(
        "SkinOverrides",
        std::collections::BTreeMap::from([("skin", skin)]),
    );
    assert_eq!(
        cfg.effective(None, Some(("skin", None)))
            .int("AspectRatio", 0),
        2
    );
    assert_eq!(
        cfg.effective(None, Some(("skin", Some(3))))
            .int("AspectRatio", 0),
        3
    );
}

fn serde_fixture() -> std::collections::BTreeMap<&'static str, &'static str> {
    [
        ("one", "10,1,3,4,Green"),
        ("two", "20,1,1,2,5,6,Monochrome"),
    ]
    .into_iter()
    .collect()
}

#[test]
fn portable_executable_keeps_settings_and_assets_together() {
    use yukines_desktop::installation::Installation;
    let dir = TempDir::new();
    let layout = Installation::for_executable(&dir.0.join("YukiNES"), None).unwrap();
    assert_eq!(layout.data, dir.0);
    assert_eq!(layout.resources, dir.0);
    assert_eq!(layout.extra("Locales"), None);
}

#[cfg(target_os = "macos")]
#[test]
fn mac_app_moves_without_losing_configuration_or_writing_into_its_bundle() {
    use yukines_desktop::installation::Installation;
    let root = TempDir::new();
    let executable = root.0.join("验收 测试.app/Contents/MacOS/YukiNES");
    let original = Installation::for_executable(&executable, Some(&root.0)).unwrap();
    let moved = Installation::for_executable(Path::new("/Applications/YukiNES.app/Contents/MacOS/YukiNES"), Some(&root.0)).unwrap();
    assert_eq!(original.resources, root.0.join("验收 测试.app/Contents/Resources"));
    assert_eq!(original.data, root.0.join("Library/Application Support/YukiNES"));
    assert_eq!(original.extra("Skins"), Some(original.data.join("Skins")));
    assert_eq!(original.data, moved.data);
    assert_ne!(original.resources, moved.resources);
    let mut store = ConfigStore::open(original.data);
    store.values.set("Language", "ja");
    store.save().unwrap();
    assert_eq!(ConfigStore::open(moved.data).values.text("Language", ""), "ja");
    assert!(!original.resources.exists());
    assert!(Installation::for_executable(&executable, None).is_err());
}

#[test]
fn fast_forward_defaults_to_unlimited_and_preserves_each_speed() {
    use yukines_desktop::native_ui::DialogValue;
    use yukines_desktop::ui::settings::{ids, SettingsState, FF_SPEEDS};

    let dir = TempDir::new();
    let mut store = ConfigStore::open(dir.0.clone());
    let settings =
        |config: &Config| SettingsState::new_with_devices(config, false, None, &dir.0, vec![]);
    assert_eq!(store.values.fast_forward_speed(), 0);
    let mut state = settings(&store.values);
    assert_eq!(state.model.index_at(ids::FAST_FORWARD, usize::MAX), 0);
    assert_eq!(FF_SPEEDS, [0, 2, 3, 4, 5, 6, 8, 10, 16]);
    for (index, speed) in FF_SPEEDS.into_iter().enumerate().rev() {
        state.apply_value(ids::FAST_FORWARD, DialogValue::Index(index));
        state.apply().unwrap();
        store.values = state.config;
        store.save().unwrap();
        store = ConfigStore::open(dir.0.clone());
        assert_eq!(store.values.int("FastForwardSpeed", -1), speed as i32);
        assert_eq!(store.values.fast_forward_speed(), speed as u32);
        state = settings(&store.values);
        assert_eq!(state.model.index_at(ids::FAST_FORWARD, usize::MAX), index);
    }
}

#[test]
fn slow_motion_defaults_and_settings_survive_reopening() {
    use yukines_desktop::native_ui::DialogValue;
    use yukines_desktop::ui::settings::{ids, speed_percent, SettingsState, SLOW_SPEEDS};

    let dir = TempDir::new();
    fs::write(dir.0.join("config.json"), br#"{"FastForwardSpeed":2}"#).unwrap();
    let mut store = ConfigStore::open(dir.0.clone());
    assert_eq!(store.values.slow_speed_permille(), 500);
    let mut state = SettingsState::new_with_devices(&store.values, false, None, &dir.0, vec![]);
    assert_eq!(state.model.index_at(ids::SLOW_SPEED, 0), 2);
    assert_eq!(state.model.index_at(ids::SLOW_VOLUME, 0), 4);
    assert_eq!(
        SLOW_SPEEDS.map(speed_percent),
        ["12.5%", "25%", "50%", "75%"]
    );
    for (index, speed) in SLOW_SPEEDS.into_iter().enumerate() {
        state.apply_value(ids::SLOW_SPEED, DialogValue::Index(index));
        state.apply_value(ids::SLOW_VOLUME, DialogValue::Index(index));
        state.apply().unwrap();
        store.values = state.config.clone();
        store.save().unwrap();
        store = ConfigStore::open(dir.0.clone());
        assert_eq!(store.values.slow_speed_permille(), speed);
        assert_eq!(store.values.int("SlowMotionVolume", -1), index as i32 * 25);
    }
    for (raw, expected) in [(0, 100), (333, 333), (2000, 900)] {
        store.values.set("SlowMotionSpeedPermille", raw);
        let mut state = SettingsState::new_with_devices(&store.values, false, None, &dir.0, vec![]);
        state.apply().unwrap();
        assert_eq!(state.config.int("SlowMotionSpeedPermille", 0), expected);
    }
}
