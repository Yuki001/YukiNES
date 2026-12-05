use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Barrier};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use yukines_desktop::config::{Config, ConfigStore, GamepadIdentity};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("yukines-config-{}-{nonce}", std::process::id()));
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
fn initial_import_retries_a_concurrent_partial_write() {
    let temp = TempDir::new();
    let baseline = temp.0.join("config.json");
    fs::write(&baseline, r#"{"SampleRate":"#).unwrap();
    let (ready, begin) = mpsc::channel();
    let dir = temp.0.clone();
    let read = thread::spawn(move || {
        ready.send(()).unwrap();
        ConfigStore::open(dir)
    });
    begin.recv().unwrap();
    thread::sleep(Duration::from_millis(50));
    assert!(!temp.0.join("desktop-rust.json").exists());
    let complete = br#"{"SampleRate":22050,"PresentationShader":"crt.display.frag","JoystickMap":[7],"JoystickMap2":null,"ChannelVolumes":[201,-2],"ChannelEnabled":[false],"ChannelPans":[-150],"SkinOverrides":null}"#;
    fs::write(&baseline, complete).unwrap();
    let imported = read.join().unwrap();
    assert_eq!(imported.issue(), None);
    assert_eq!(imported.values.live().sample_rate, 22050);
    assert_eq!(
        imported.values.text("PresentationShader", ""),
        "crt.display.wgsl"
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
    assert_eq!(fs::read(baseline).unwrap(), complete);
    assert_eq!(
        ConfigStore::open(temp.0.clone()).values.live().sample_rate,
        22050
    );
}

#[cfg(windows)]
#[test]
fn initial_import_waits_out_windows_sharing_lock() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = TempDir::new();
    let baseline = temp.0.join("config.json");
    let mut writer = OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&baseline)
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
    assert!(!temp.0.join("desktop-rust.json").exists());
    drop(writer);
    let imported = read.join().unwrap();
    assert_eq!(imported.issue(), None);
    assert_eq!(imported.values.live().sample_rate, 44100);
}

#[test]
fn corrupt_baseline_is_never_silently_committed_and_can_be_retried() {
    let temp = TempDir::new();
    let baseline = temp.0.join("config.json");
    fs::write(&baseline, b"{").unwrap();
    let mut store = ConfigStore::open(temp.0.clone());
    assert_eq!(store.values.live().sample_rate, 48000);
    assert!(store.issue().unwrap().contains("Retry import"));
    assert!(store.save().is_err());
    assert!(!temp.0.join("desktop-rust.json").exists());
    assert_eq!(fs::read(&baseline).unwrap(), b"{");
    fs::write(&baseline, br#"{"SampleRate":22050}"#).unwrap();
    store.retry();
    assert_eq!(store.issue(), None);
    assert_eq!(store.values.live().sample_rate, 22050);
    assert!(temp.0.join("desktop-rust.json").exists());
}

#[test]
fn csharp_overwrites_cannot_replace_rust_preferences_on_restart() {
    let temp = TempDir::new();
    let baseline = temp.0.join("config.json");
    fs::write(&baseline, br#"{"SampleRate":22050,"OutputDeviceId":2}"#).unwrap();
    let mut store = ConfigStore::open(temp.0.clone());
    assert_eq!(store.values.live().sample_rate, 22050);
    store.values.set("SampleRate", 48000);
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
    let original = fs::read(temp.0.join("desktop-rust.json")).unwrap();

    let barrier = Arc::new(Barrier::new(2));
    let started = Arc::clone(&barrier);
    let writer = thread::spawn(move || {
        for _ in 0..8 {
            let mut file = File::create(&baseline).unwrap();
            file.write_all(b"{").unwrap();
            started.wait();
            started.wait();
            file.write_all(br#""SampleRate":44100}"#).unwrap();
        }
    });
    for _ in 0..8 {
        barrier.wait();
        let restarted = ConfigStore::open(temp.0.clone());
        barrier.wait();
        assert_eq!(restarted.issue(), None);
        assert_eq!(restarted.values.live().sample_rate, 48000);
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
        assert_eq!(
            fs::read(temp.0.join("desktop-rust.json")).unwrap(),
            original
        );
    }
    writer.join().unwrap();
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
