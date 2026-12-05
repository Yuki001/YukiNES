use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use yukines_bridge::{BiosConfig, BootConfig, LiveConfig, PortDevice};

const JOYSTICK_DEFAULT: [i32; 10] = [0, 1, 4, 5, -4, -5, -2, -3, 2, 3];
const RETRY_MS: [u64; 6] = [0, 10, 20, 40, 80, 160];

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Config(Map<String, Value>);

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct GamepadIdentity {
    pub guid: String,
    pub instance: u32,
    pub path: String,
    pub order: usize,
}

pub struct ConfigStore {
    dir: PathBuf,
    pub values: Config,
    blocked: Option<String>,
    notice: Option<String>,
}

impl ConfigStore {
    pub fn open(dir: PathBuf) -> Self {
        let mut result = Self {
            dir,
            values: Config::default(),
            blocked: None,
            notice: None,
        };
        result.load();
        result
    }

    fn load(&mut self) {
        let rust = self.dir.join("desktop-rust.json");
        let baseline = self.dir.join("config.json");
        self.blocked = None;
        self.notice = None;
        match read_config(&rust) {
            Ok(Some(values)) => self.values = values,
            Ok(None) => match read_config(&baseline) {
                Ok(values) => {
                    if let Some(values) = values {
                        self.values = values;
                        if self.values.flag("EnableJoystick", false)
                            || self.values.flag("EnableJoystick2", false)
                        {
                            self.notice = Some("SDL gamepad slots use the standard layout. Rebind any custom WinMM buttons or shortcuts.".into());
                        }
                    }
                    if let Err(error) = self.save() {
                        self.notice = Some(format!("Could not write {}: {error}", rust.display()));
                    }
                }
                Err(error) => {
                    self.blocked = Some(format!("Could not import {} after retrying: {error}. Retry import or confirm creating a new Rust config.", baseline.display()));
                }
            },
            Err(error) => {
                self.blocked = Some(format!("Could not read {} after retrying: {error}. Retry or confirm replacing the Rust config.", rust.display()));
            }
        }
        self.values.normalize();
    }

    pub fn issue(&self) -> Option<&str> {
        self.blocked.as_deref().or(self.notice.as_deref())
    }

    pub fn retry(&mut self) {
        self.load();
    }

    pub fn confirm_new(&mut self) -> io::Result<()> {
        self.write()?;
        self.blocked = None;
        self.notice = None;
        Ok(())
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(issue) = &self.blocked {
            return Err(io::Error::other(issue.clone()));
        }
        self.write()
    }

    fn write(&self) -> io::Result<()> {
        let mut values = self.values.clone();
        values.normalize();
        fs::create_dir_all(&self.dir)?;
        atomic_write(
            &self.dir.join("desktop-rust.json"),
            &serde_json::to_vec_pretty(&values)?,
        )
    }
}

pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut temp_name = path.file_name().unwrap_or_default().to_os_string();
    temp_name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = path.with_file_name(temp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        return yukines_native_ui::win32::platform::replace_file(&temp, path);
        #[cfg(not(windows))]
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn read_config(path: &Path) -> io::Result<Option<Config>> {
    let mut last = None;
    for delay in RETRY_MS {
        if delay != 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice(
                bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
            ) {
                Ok(config) => return Ok(Some(config)),
                Err(error) => last = Some(error.into()),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound && last.is_none() => {
                return Ok(None)
            }
            Err(error) => last = Some(error),
        }
    }
    Err(last.expect("retry loop must produce a result"))
}

impl Config {
    pub fn value(&self, name: &str) -> &Value {
        self.0.get(name).unwrap_or(&Value::Null)
    }

    pub fn set(&mut self, name: &str, value: impl Serialize) {
        self.0.insert(name.into(), json!(value));
    }

    pub fn text<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.value(name).as_str().unwrap_or(default)
    }

    pub fn flag(&self, name: &str, default: bool) -> bool {
        self.value(name).as_bool().unwrap_or(default)
    }

    pub fn int(&self, name: &str, default: i32) -> i32 {
        self.value(name)
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(default)
    }

    pub fn number(&self, name: &str, default: f64) -> f64 {
        self.value(name).as_f64().unwrap_or(default)
    }

    pub fn decode<T: serde::de::DeserializeOwned + Default>(&self, name: &str) -> T {
        serde_json::from_value(self.value(name).clone()).unwrap_or_default()
    }

    fn normalize(&mut self) {
        for name in ["JoystickMap", "JoystickMap2"] {
            let mut map = if self.0.contains_key(name) {
                self.array(name, [-1; 10])
            } else {
                JOYSTICK_DEFAULT
            };
            if name == "JoystickMap"
                && self.value("JoystickMappingVersion").is_null()
                && map[4..8] == [-1; 4]
            {
                map[4..8].copy_from_slice(&JOYSTICK_DEFAULT[4..8]);
            }
            self.set(name, map);
        }
        self.set("JoystickMappingVersion", 1);
        self.set(
            "ChannelVolumes",
            self.array("ChannelVolumes", [100i32; 12])
                .map(|v| v.clamp(0, 200)),
        );
        self.set("ChannelEnabled", self.array("ChannelEnabled", [true; 12]));
        let pans = if self.0.contains_key("ChannelPans") {
            [0i32; 12]
        } else {
            [-50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        };
        self.set(
            "ChannelPans",
            self.array("ChannelPans", pans).map(|v| v.clamp(-100, 100)),
        );
        self.set(
            "PresentationShader",
            shader_name(self.text("PresentationShader", "display.wgsl")),
        );
        for name in [
            "SkinOverrides",
            "PerGameSettings",
            "ShortcutKeys",
            "ShortcutJoyButtons",
            "FourScorePad3",
            "FourScorePad4",
        ] {
            if !self.value(name).is_object() {
                self.set(name, Map::<String, Value>::new());
            }
        }
        if let Some(skins) = self
            .0
            .get_mut("SkinOverrides")
            .and_then(Value::as_object_mut)
        {
            skins.retain(|_, value| value.is_object());
            for skin in skins.values_mut() {
                if let Some(name) = skin["PresentationShader"].as_str() {
                    skin["PresentationShader"] = json!(shader_name(name));
                }
            }
        }
        self.set("RecentRoms", self.recent());
    }

    fn array<T: serde::de::DeserializeOwned, const N: usize>(
        &self,
        name: &str,
        mut defaults: [T; N],
    ) -> [T; N] {
        if let Some(values) = self.value(name).as_array() {
            for (dst, src) in defaults.iter_mut().zip(values) {
                if let Ok(value) = serde_json::from_value(src.clone()) {
                    *dst = value;
                }
            }
        }
        defaults
    }

    pub fn recent(&self) -> Vec<String> {
        self.value("RecentRoms")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|path| !path.is_empty())
            .take(10)
            .map(str::to_owned)
            .collect()
    }

    pub fn boot(&self, dir: &Path) -> BootConfig {
        let port = |name| match self.text(name, "") {
            "Zapper" => PortDevice::Zapper,
            "Arkanoid" => PortDevice::Arkanoid,
            "" if name == "Port2Device" && self.flag("ZapperConnected", false) => {
                PortDevice::Zapper
            }
            _ => PortDevice::StandardPad,
        };
        BootConfig {
            region_mode: self.int("RegionMode", 0).clamp(0, 3) as u8,
            initial_ram_mode: self.int("InitialRamValue", 0).clamp(0, 2) as u8,
            power_up_alignment: self.int("PowerUpAlignment", 0).clamp(0, 2) as u8,
            auto_patch: self.flag("AutoPatch", false),
            enable_game_genie: self.flag("EnableGameGenie", false),
            bios: BiosConfig {
                fds_bios_path: {
                    let fds = dir.join("disksys.rom");
                    let configured = self.text("FdsBiosPath", "");
                    if configured.is_empty() && fds.is_file() {
                        fds.to_string_lossy().into_owned()
                    } else {
                        configured.into()
                    }
                },
                study_box_bios_path: self.bios_path("StudyBoxBiosPath", dir, "studybox.nes"),
                game_genie_bios_path: self.bios_path("GameGenieBiosPath", dir, "gamegenie.nes"),
                system_dir: String::new(),
            },
            port1_device: port("Port1Device"),
            port2_device: port("Port2Device"),
            ..BootConfig::default()
        }
    }

    fn bios_path(&self, key: &str, dir: &Path, filename: &str) -> String {
        let selected = self.text(key, "");
        if selected.trim().is_empty() {
            dir.join(filename).to_string_lossy().into_owned()
        } else {
            selected.into()
        }
    }

    pub fn live(&self) -> LiveConfig {
        use yukines_bridge::{ControllerMode, Vt03PaletteStyle, Vt369SoundMode};
        LiveConfig {
            sample_rate: self.int("SampleRate", 48000).clamp(8000, 192000),
            stereo: self.flag("AudioStereo", false),
            stereo_delay_ms: self.int("StereoDelayMs", 0).clamp(0, 100),
            swap_duty_cycles: self.flag("SwapDutyCycles", false),
            reverse_dmc_bits: self.flag("ReverseDmcBits", false),
            enable_pulse1: self.flag("EnablePulse1", true),
            enable_pulse2: self.flag("EnablePulse2", true),
            enable_triangle: self.flag("EnableTriangle", true),
            enable_noise: self.flag("EnableNoise", true),
            enable_dmc: self.flag("EnableDmc", true),
            enable_expansion: self.flag("EnableExpansionAudio", true),
            channel_volumes: self.array("ChannelVolumes", [100; 12]),
            channel_enabled: self.array("ChannelEnabled", [true; 12]),
            channel_pans: self.array("ChannelPans", [-50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            controller_mode: match self.int("ControllerMode", 0) {
                1 => ControllerMode::Famicom,
                2 => ControllerMode::FourScore,
                _ => ControllerMode::Nes,
            },
            hide_background: self.flag("HideBackground", false),
            hide_sprites: self.flag("HideSprites", false),
            unlimited_sprites: self.flag("UnlimitedSprites", false),
            overclock_extra_lines: self.int("OverclockScanlines", 0).clamp(0, 1000),
            fds_write_protected: self.flag("FdsWriteProtected", false),
            vt03_palette_style: match self.int("Vt03PaletteStyle", 0) {
                1 => Vt03PaletteStyle::Hardware,
                2 => Vt03PaletteStyle::EmuVt,
                _ => Vt03PaletteStyle::Ntsc,
            },
            vt32_remove_blueish_cast: self.flag("Vt32RemoveBlueishCast", true),
            vt369_sound_mode: match self.int("Vt369SoundMode", 0) {
                1 => Vt369SoundMode::Hle,
                _ => Vt369SoundMode::Lle,
            },
            vt369_bios_path: self.text("Vt369BiosPath", "").into(),
        }
    }

    pub fn effective(&self, rom: Option<&Path>, skin: Option<(&str, Option<i32>)>) -> Self {
        let mut result = self.clone();
        if let Some(stem) = rom.and_then(Path::file_stem).and_then(|s| s.to_str()) {
            if let Some(fields) = self.value("PerGameSettings")[stem]
                .as_str()
                .and_then(GameVideo::parse)
            {
                result.set("OverclockScanlines", fields.overclock);
                result.set("OverscanCrop", fields.crop);
                for (name, value) in [
                    "OverscanTop",
                    "OverscanBottom",
                    "OverscanLeft",
                    "OverscanRight",
                ]
                .into_iter()
                .zip(fields.edges)
                {
                    result.set(name, value);
                }
                if let Some(palette) = fields.palette {
                    result.set("PaletteName", palette);
                }
            }
        }
        if let Some((id, fixed_aspect)) = skin {
            let overrides = &self.value("SkinOverrides")[id];
            // Window scale is an integer multiplier. Only a per-skin override can replace
            // the percentage supplied by the skin definition.
            result.0.remove("Scale");
            for name in [
                "Scale",
                "Opacity",
                "SkinOpacity",
                "FilterMode",
                "AspectRatio",
                "PresentationShader",
            ] {
                if !overrides[name].is_null() {
                    result.set(name, &overrides[name]);
                    if name == "PresentationShader" {
                        result.set("CustomShaderPath", "");
                    }
                }
            }
            if let Some(aspect) = fixed_aspect {
                result.set("AspectRatio", aspect);
            }
        }
        result
    }
}

struct GameVideo<'a> {
    overclock: i32,
    crop: bool,
    edges: [i32; 4],
    palette: Option<&'a str>,
}

impl<'a> GameVideo<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let fields: Vec<_> = text.split(',').map(str::trim).collect();
        let ([top, bottom, left, right], palette) = match fields.as_slice() {
            [_, _, l, r] | [_, _, l, r, ""] => (["8", "8", *l, *r], None),
            [_, _, l, r, palette] => (["8", "8", *l, *r], Some(*palette)),
            [_, _, t, b, l, r] | [_, _, t, b, l, r, ""] => ([*t, *b, *l, *r], None),
            [_, _, t, b, l, r, palette] => ([*t, *b, *l, *r], Some(*palette)),
            _ => return None,
        };
        Some(Self {
            overclock: fields[0].parse().ok()?,
            crop: fields[1] == "1",
            edges: [
                top.parse().ok()?,
                bottom.parse().ok()?,
                left.parse().ok()?,
                right.parse().ok()?,
            ],
            palette,
        })
    }
}

fn shader_name(name: &str) -> String {
    match name.strip_suffix(".frag") {
        Some("pixel-sampling") => "display.wgsl".into(),
        Some(base) => format!("{base}.wgsl"),
        None => name.into(),
    }
}
