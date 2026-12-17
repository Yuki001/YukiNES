mod paths;
mod profile;
pub(crate) use profile::GameProfile;
pub use paths::DataDirectory;
pub(crate) use paths::MediaPaths;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use yukines_bridge::config::resolve_epsm_adpcm_path;
use yukines_bridge::{
    BiosConfig, BootConfig, CompositeVideoMode, ExpansionDevice, LiveConfig, PortDevice,
};

pub(crate) const EXPANSION_DEVICES: &[(&str, ExpansionDevice, &str)] = &[
    ("Auto", ExpansionDevice::Auto, "option.expansion.auto"),
    ("None", ExpansionDevice::None, "option.expansion.none"),
    ("FamilyBasicKeyboard", ExpansionDevice::FamilyBasicKeyboard, "option.expansion.family_basic"),
    ("SuborKeyboard", ExpansionDevice::SuborKeyboard, "option.expansion.subor"),
    ("Pec586Keyboard", ExpansionDevice::Pec586Keyboard, "option.expansion.pec586"),
    ("Bit79Keyboard", ExpansionDevice::Bit79Keyboard, "option.expansion.bit79"),
    ("GoldenKeyboard", ExpansionDevice::GoldenKeyboard, "option.expansion.golden"),
    ("SharpC1Cassette", ExpansionDevice::SharpC1Cassette, "option.expansion.sharp_c1"),
    ("DataRecorder", ExpansionDevice::DataRecorder, "option.expansion.recorder"),
    ("AsciiTurboFile", ExpansionDevice::AsciiTurboFile, "option.expansion.turbofile"),
    ("BattleBox", ExpansionDevice::BattleBox, "option.expansion.battle_box"),
    ("BarcodeBattler", ExpansionDevice::BarcodeBattler, "option.expansion.barcode_battler"),
    ("KonamiHyperShot", ExpansionDevice::KonamiHyperShot, "option.expansion.konami_hyper_shot"),
    ("JissenMahjong", ExpansionDevice::JissenMahjong, "option.expansion.jissen_mahjong"),
    ("PartyTap", ExpansionDevice::PartyTap, "option.expansion.party_tap"),
    ("ExcitingBoxing", ExpansionDevice::ExcitingBoxing, "option.expansion.exciting_boxing"),
    ("Pachinko", ExpansionDevice::Pachinko, "option.expansion.pachinko"),
    ("HoriTrack", ExpansionDevice::HoriTrack, "option.expansion.hori_track"),
    ("TopRider", ExpansionDevice::TopRider, "option.expansion.top_rider"),
    ("PokkunMoguraa", ExpansionDevice::PokkunMoguraa, "option.expansion.pokkun_moguraa"),
    ("FcnsController", ExpansionDevice::FcnsController, "option.expansion.fcns"),
    ("CityPatrolmanLightgun", ExpansionDevice::CityPatrolmanLightgun, "option.expansion.city_patrolman"),
    ("Um6578Keyboard", ExpansionDevice::Um6578Keyboard, "option.expansion.um6578"),
    ("Um6578Mouse", ExpansionDevice::Um6578Mouse, "option.expansion.um6578_mouse"),
    ("YuxingKeyboard", ExpansionDevice::YuxingKeyboard, "option.expansion.yuxing"),
];

const JOYSTICK_DEFAULT: [i32; 10] = [0, 1, 4, 5, -4, -5, -2, -3, 2, 3];
const RETRY_MS: [u64; 6] = [0, 10, 20, 40, 80, 160];
const CONFIG_FILE: &str = "config.json";
pub const RECENT_PRESET_LIMIT: usize = 10;
pub const DEFAULT_SHADER: &str = "display.wgsl";
pub const SCANLINE_SHADER: &str = "slangp/scanline.slangp";
pub const SCANLINE_DIFFUSION_SHADER: &str = "slangp/scanline-diffusion.slangp";
pub const CRT_SHADER: &str = "slangp/crt.slangp";
pub const CRT_DIFFUSION_SHADER: &str = "slangp/crt-diffusion.slangp";
pub const SCALE2X_SHADER: &str = "slangp/scale2x.slangp";
pub const HQ2X_SHADER: &str = "slangp/hq2x.slangp";
pub const XBRZ_SHADER: &str = "slangp/xbrz.slangp";
pub const BUILTIN_SLANGP_SHADERS: [&str; 7] = [
    SCANLINE_SHADER,
    SCANLINE_DIFFUSION_SHADER,
    CRT_SHADER,
    CRT_DIFFUSION_SHADER,
    SCALE2X_SHADER,
    HQ2X_SHADER,
    XBRZ_SHADER,
];

pub fn resolve_builtin_slangp(shaders_dir: &Path, name: &str) -> Option<PathBuf> {
    let file = name.strip_prefix("slangp/")?;
    if !file.ends_with(".slangp") {
        return None;
    }
    let rel = Path::new(file);
    match (rel.components().next(), rel.components().nth(1)) {
        (Some(std::path::Component::Normal(_)), None) => Some(shaders_dir.join("slangp").join(rel)),
        _ => None,
    }
}

pub fn discover_shader_presets_in(shaders_dir: &Path) -> Vec<String> {
    let mut presets = vec![DEFAULT_SHADER.to_string()];
    let slangp_dir = shaders_dir.join("slangp");
    if let Ok(entries) = fs::read_dir(&slangp_dir) {
        let mut found: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.ends_with(".slangp"))
            .map(|name| format!("slangp/{name}"))
            .collect();
        found.sort();
        for preferred in BUILTIN_SLANGP_SHADERS {
            if let Some(pos) = found.iter().position(|item| item == preferred) {
                presets.push(found.remove(pos));
            }
        }
        presets.extend(found);
    }
    if let Ok(entries) = fs::read_dir(shaders_dir) {
        let mut extras: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.ends_with(".display.wgsl"))
            .collect();
        extras.sort();
        presets.extend(extras);
    }
    presets
}

/// Parses, reflects, and compiles a `.slangp` preset to WGSL for every pass.
/// When `strict_uniformity` is true, derivative-uniformity suppression is disabled
/// so every shader pass must use explicit LOD sampling in divergent control flow.
pub fn validate_slangp_to_wgsl(path: &Path, strict_uniformity: bool) -> Result<usize, String> {
    use librashader::presets::{ShaderFeatures, ShaderPreset, ShaderPresetPack};
    use librashader::reflect::{
        naga::Naga, targets::WGSL, CompilePresetTarget, CompileShader, ReflectShader,
        SpirvCompilation,
    };
    use librashader::runtime::wgpu::error::FilterChainError;

    let preset = ShaderPreset::try_parse(
        path,
        ShaderFeatures::ORIGINAL_ASPECT_UNIFORMS | ShaderFeatures::FRAMETIME_UNIFORMS,
    )
    .map_err(|e| format!("parse {}: {e}", path.display()))?;
    let pack = ShaderPresetPack::load_from_preset::<FilterChainError>(preset)
        .map_err(|e| format!("load {}: {e}", path.display()))?;
    let (passes, semantics) =
        WGSL::compile_preset_passes::<SpirvCompilation, Naga, FilterChainError>(
            pack.passes.into_iter(),
            pack.textures.iter().map(|t| &t.meta),
        )
        .map_err(|e| format!("compile {}: {e}", path.display()))?;
    let count = passes.len();
    for (index, (_, mut pass)) in passes.into_iter().enumerate() {
        pass.reflect(index, &semantics)
            .map_err(|e| format!("reflect {} pass {index}: {e}", path.display()))?;
        let compiled = pass
            .compile(librashader::reflect::naga::NagaLoweringOptions {
                write_pcb_as_ubo: true,
                sampler_bind_group: 1,
                suppress_derivative_uniformity: !strict_uniformity,
            })
            .map_err(|e| format!("wgsl {} pass {index}: {e}", path.display()))?;
        if compiled.vertex.is_empty() || compiled.fragment.is_empty() {
            return Err(format!("empty WGSL output for {} pass {index}", path.display()));
        }
    }
    Ok(count)
}
const SHADER_PARAMETER_OVERRIDES: &str = "ShaderParameterOverrides";

pub type ParameterValues = BTreeMap<String, f32>;

pub fn preset_parameter_key(dir: &Path, path: &Path) -> String {
    let path = if path.is_relative() && !path.starts_with(dir) {
        dir.join(path)
    } else {
        path.to_owned()
    };
    let portable = crate::skin::manager::config_path(dir, &path);
    let key = portable.components().collect::<PathBuf>();
    if cfg!(windows) {
        key.to_string_lossy().replace('\\', "/").to_lowercase()
    } else {
        key.to_string_lossy().into_owned()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "Kind", content = "Value", rename_all = "PascalCase")]
pub enum ShaderSource {
    #[default]
    Inherit,
    None,
    BuiltIn(String),
    CustomWgsl(PathBuf),
    RetroArch(PathBuf),
}

impl ShaderSource {
    pub fn built_in(name: &str) -> Self {
        match shader_name(name).as_str() {
            "" | DEFAULT_SHADER => Self::None,
            name => Self::BuiltIn(name.to_owned()),
        }
    }

    pub fn builtin_name(&self) -> Option<&str> {
        match self {
            Self::BuiltIn(name) => Some(name),
            Self::None => Some(DEFAULT_SHADER),
            _ => None,
        }
    }

    fn from_layer(layer: &Map<String, Value>) -> Self {
        if let Some(source) = layer.get("ShaderSource") {
            return match serde_json::from_value(source.clone()).unwrap_or_default() {
                Self::BuiltIn(name) => Self::built_in(&name),
                other => other,
            };
        }
        if let Some(path) = layer.get("CustomShaderPath").and_then(Value::as_str) {
            if !path.trim().is_empty() {
                return Self::CustomWgsl(path.into());
            }
        }
        layer.get("PresentationShader")
            .and_then(Value::as_str)
            .map_or(Self::Inherit, Self::built_in)
    }

    fn write(&self, layer: &mut Map<String, Value>) {
        layer.remove("PresentationShader");
        layer.remove("CustomShaderPath");
        layer.insert("ShaderSource".into(), json!(self));
    }
}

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
}

impl ConfigStore {
    pub fn open(dir: PathBuf) -> Self {
        let mut result = Self {
            dir,
            values: Config::default(),
            blocked: None,
        };
        result.load();
        result
    }

    fn load(&mut self) {
        let rust = self.dir.join(CONFIG_FILE);
        self.blocked = None;
        match read_config(&rust) {
            Ok(values) => self.values = values.unwrap_or_default(),
            Err(error) => {
                self.blocked = Some(format!("Could not read {} after retrying: {error}. Retry or confirm replacing the Rust config.", rust.display()));
            }
        }
        self.values.normalize();
    }

    pub fn issue(&self) -> Option<&str> {
        self.blocked.as_deref()
    }

    pub fn retry(&mut self) {
        self.load();
    }

    pub fn confirm_new(&mut self) -> io::Result<()> {
        self.write()?;
        self.blocked = None;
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
        values.0.entry("EpsmAdpcmRomPath").or_insert_with(|| json!(""));
        fs::create_dir_all(&self.dir)?;
        atomic_write(
            &self.dir.join(CONFIG_FILE),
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
        self.value(name).as_str().unwrap_or_else(|| {
            // Keep the old built-in field readable to callers after a unified write.
            if name == "PresentationShader" {
                let source = self.value("ShaderSource");
                match source["Kind"].as_str() {
                    Some("BuiltIn") => return source["Value"].as_str().unwrap_or(default),
                    Some("None") => return DEFAULT_SHADER,
                    _ => {}
                }
            }
            default
        })
    }

    pub fn shader_source(&self) -> ShaderSource {
        ShaderSource::from_layer(&self.0)
    }

    pub fn skin_shader_source(&self, id: &str) -> ShaderSource {
        self.value("SkinOverrides")[id].as_object()
            .map_or(ShaderSource::Inherit, ShaderSource::from_layer)
    }

    pub fn set_shader_source(&mut self, skin: Option<&str>, source: &ShaderSource) {
        if let Some(id) = skin {
            let mut skins: Map<String, Value> = self.decode("SkinOverrides");
            let mut layer = skins.remove(id).and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            source.write(&mut layer);
            skins.insert(id.to_owned(), Value::Object(layer));
            self.set("SkinOverrides", skins);
        } else {
            source.write(&mut self.0);
        }
    }

    pub fn effective_shader(&self, skin: Option<(&str, ShaderSource)>) -> ShaderSource {
        let global = self.shader_source();
        if let Some((id, default)) = skin {
            let source = self.skin_shader_source(id);
            if source != ShaderSource::Inherit {
                return source;
            }
            // Older configs gave a global custom WGSL path precedence over the skin default.
            if default != ShaderSource::Inherit
                && (self.0.contains_key("ShaderSource") || !matches!(global, ShaderSource::CustomWgsl(_)))
            {
                return default;
            }
        }
        if global == ShaderSource::Inherit { ShaderSource::None } else { global }
    }

    pub fn recent_presets(&self) -> Vec<PathBuf> {
        self.value("RecentShaderPresets").as_array().into_iter().flatten()
            .filter_map(Value::as_str)
            .filter(|path| !path.is_empty())
            .take(RECENT_PRESET_LIMIT)
            .map(PathBuf::from)
            .collect()
    }

    pub fn record_preset_activation(&mut self, dir: &Path, path: &Path) {
        let path = crate::skin::manager::config_path(dir, path);
        let mut recent = self.recent_presets();
        recent.retain(|entry| {
            let entry = crate::skin::manager::config_path(dir, &dir.join(entry));
            !entry.as_os_str().eq_ignore_ascii_case(path.as_os_str())
        });
        recent.insert(0, path);
        recent.truncate(RECENT_PRESET_LIMIT);
        self.set("RecentShaderPresets", recent);
    }

    pub fn clear_recent_presets(&mut self) {
        self.set("RecentShaderPresets", Vec::<PathBuf>::new());
    }

    pub fn preset_parameters(&self, dir: &Path, path: &Path) -> ParameterValues {
        self.preset_parameter_overrides()
            .remove(&preset_parameter_key(dir, path))
            .unwrap_or_default()
    }

    pub fn preset_parameter_overrides(&self) -> BTreeMap<String, ParameterValues> {
        self.value(SHADER_PARAMETER_OVERRIDES).as_object().into_iter().flatten()
            .filter_map(|(path, values)| Some((path.clone(), values.as_object()?)))
            .map(|(path, values)| {
                let values = values.iter().filter_map(|(name, value)| {
                    let value = value.as_f64()? as f32;
                    value.is_finite().then(|| (name.clone(), value))
                }).collect();
                (path, values)
            })
            .collect()
    }

    pub fn set_preset_parameters(&mut self, dir: &Path, path: &Path, values: &ParameterValues) {
        let key = preset_parameter_key(dir, path);
        let mut presets = self.preset_parameter_overrides();
        if values.is_empty() {
            presets.remove(&key);
        } else {
            presets.insert(key, values.clone());
        }
        if presets.is_empty() {
            self.0.remove(SHADER_PARAMETER_OVERRIDES);
        } else {
            self.set(SHADER_PARAMETER_OVERRIDES, presets);
        }
    }

    pub fn retain_preset_preferences_from(&mut self, current: &Self) {
        self.set("RecentShaderPresets", current.recent_presets());
        self.0.remove(SHADER_PARAMETER_OVERRIDES);
        if let Some(overrides) = current.0.get(SHADER_PARAMETER_OVERRIDES) {
            self.0.insert(SHADER_PARAMETER_OVERRIDES.into(), overrides.clone());
        }
    }

    pub fn flag(&self, name: &str, default: bool) -> bool {
        self.value(name).as_bool().unwrap_or(default)
    }

    pub fn always_on_top(&self) -> bool {
        self.flag("AlwaysOnTop", false)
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

    pub(crate) fn epsm_enabled(&self) -> bool {
        self.flag("EnableExpansionAudio", true) && self.flag("EpsmEnabled", true)
    }

    pub(crate) fn epsm_volume(&self) -> i32 {
        self.value("EpsmVolume").as_i64().unwrap_or(100).clamp(0, 200) as i32
    }

    fn normalize(&mut self) {
        self.set("AlwaysOnTop", self.always_on_top());
        self.set("EpsmVolume", self.epsm_volume());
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
        if let Some(name) = self.value("PresentationShader").as_str() {
            self.set("PresentationShader", shader_name(name));
        }
        for name in [
            "SkinOverrides",
            "PerGameSettings",
            "PerGameDipSwitches",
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
        let mut boot = BootConfig {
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
                epsm_adpcm_rom_path: resolve_epsm_adpcm_path(self.text("EpsmAdpcmRomPath", ""), dir),
                system_dir: String::new(),
            },
            ..BootConfig::default()
        };
        self.apply_game_boot(&mut boot);
        boot
    }

    pub(crate) fn apply_game_boot(&self, boot: &mut BootConfig) {
        let port = |name| match self.text(name, "") {
            "Zapper" => PortDevice::Zapper,
            "Arkanoid" => PortDevice::Arkanoid,
            "SuborMouse" => PortDevice::SuborMouse,
            "SuborMouse24" => PortDevice::SuborMouse24,
            "SnesMouse" => PortDevice::SnesMouse,
            "YuxingMouse" => PortDevice::YuxingMouse,
            "VirtualBoyController" => PortDevice::VirtualBoyController,
            "SnesController" => PortDevice::SnesController,
            "NesController" => PortDevice::NesController,
            "" if name == "Port2Device" && self.flag("ZapperConnected", false) => {
                PortDevice::Zapper
            }
            _ => PortDevice::StandardPad,
        };
        boot.region_mode = self.int("RegionMode", 0).clamp(0, 3) as u8;
        boot.port1_device = port("Port1Device");
        boot.port2_device = port("Port2Device");
        boot.expansion_device = EXPANSION_DEVICES.iter()
            .find(|(name, _, _)| *name == self.text("ExpansionDevice", "Auto"))
            .map_or(ExpansionDevice::Auto, |(_, device, _)| *device);
        boot.dip_switch = self.value("DipSwitch").as_i64().map(|v| v.clamp(0, 255) as u8);
    }

    fn bios_path(&self, key: &str, dir: &Path, filename: &str) -> String {
        let selected = self.text(key, "");
        if selected.trim().is_empty() {
            dir.join(filename).to_string_lossy().into_owned()
        } else {
            selected.into()
        }
    }

    /// The SDL mapping takes precedence, including an explicit unbind.
    pub fn shortcut_button(&self, action: &str) -> Option<u32> {
        self.value("SdlShortcutButtons")[action]
            .as_i64()
            .or_else(|| self.value("ShortcutJoyButtons")[action].as_i64())
            .and_then(yukines_native_ui::sdl_input::gamepad_binding)
    }

    pub fn hotkey_enable(&self) -> Option<u32> {
        self.value("SdlHotkeyEnable").as_i64()
            .and_then(yukines_native_ui::sdl_input::gamepad_binding)
    }

    pub fn crosshair_style(&self) -> u32 {
        match self.int("LightGunCrosshair", 0) {
            style @ 1..=2 => style as u32,
            _ => 0,
        }
    }

    pub fn sprite_limit(&self) -> usize {
        match (self.flag("UnlimitedSprites", false), self.flag("AdaptiveSpriteLimit", false)) {
            (false, _) => 0,
            (true, true) => 1,
            (true, false) => 2,
        }
    }

    pub(crate) fn set_sprite_limit(&mut self, mode: usize) {
        self.set("UnlimitedSprites", matches!(mode, 1 | 2));
        self.set("AdaptiveSpriteLimit", mode == 1);
    }

    pub(crate) fn mixer_enabled(&self) -> [bool; 12] {
        let mut enabled = self.array("ChannelEnabled", [true; 12]);
        for (index, channel) in enabled.iter_mut().enumerate() {
            let key = ["EnablePulse1", "EnablePulse2", "EnableTriangle", "EnableNoise",
                "EnableDmc", "EnableExpansionAudio"][index.min(5)];
            *channel &= self.flag(key, true);
        }
        enabled
    }

    pub(crate) fn set_mixer(&mut self, enabled: [bool; 12], volumes: [i32; 12], epsm_enabled: bool) {
        self.set("ChannelEnabled", enabled);
        self.set("ChannelVolumes", volumes);
        self.set("EpsmEnabled", epsm_enabled);
        self.set("EnablePulse1", enabled[0]);
        self.set("EnablePulse2", enabled[1]);
        self.set("EnableTriangle", enabled[2]);
        self.set("EnableNoise", enabled[3]);
        self.set("EnableDmc", enabled[4]);
        self.set("EnableExpansionAudio", epsm_enabled || enabled[5..].contains(&true));
    }

    pub fn live(&self) -> LiveConfig {
        use yukines_bridge::{ControllerMode, Vt03PaletteStyle, Vt369SoundMode};
        LiveConfig {
            sample_rate: self.int("SampleRate", 48000).clamp(8000, 192000),
            stereo: self.flag("AudioStereo", false),
            stereo_delay_ms: self.int("StereoDelayMs", 0).clamp(0, 100),
            swap_duty_cycles: self.flag("SwapDutyCycles", false),
            reverse_dmc_bits: self.flag("ReverseDmcBits", false),
            reduce_dmc_popping: self.flag("ReduceDmcPopping", false),
            silence_triangle_high_freq: self.flag("SilenceTriangleHighFreq", true),
            clean_n163: self.flag("CleanN163", true),
            expansion_percent: crate::audio_effects::profile(self).expansion_percent,
            enable_pulse1: self.flag("EnablePulse1", true),
            enable_pulse2: self.flag("EnablePulse2", true),
            enable_triangle: self.flag("EnableTriangle", true),
            enable_noise: self.flag("EnableNoise", true),
            enable_dmc: self.flag("EnableDmc", true),
            enable_expansion: self.flag("EnableExpansionAudio", true),
            epsm_volume: if self.epsm_enabled() { self.epsm_volume() } else { 0 },
            nsf_playback: yukines_bridge::NsfPlayback {
                duration_ms: self.int("NsfDurationSecs", 180).clamp(0, 3600) as u32 * 1000,
                fade_ms: self.int("NsfFadeSecs", 5).clamp(0, 60) as u32 * 1000,
                silence_ms: self.int("NsfSilenceSecs", 5).clamp(0, 60) as u32 * 1000,
            },
            channel_volumes: self.array("ChannelVolumes", [100; 12]),
            channel_enabled: self.array("ChannelEnabled", [true; 12]),
            channel_pans: self.array("ChannelPans", [-50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            controller_mode: match self.int("ControllerMode", 0) {
                1 => ControllerMode::Famicom,
                2 => ControllerMode::FourScore,
                3 => ControllerMode::FamicomFourPlayer,
                _ => ControllerMode::Nes,
            },
            hide_background: self.flag("HideBackground", false),
            hide_sprites: self.flag("HideSprites", false),
            unlimited_sprites: self.flag("UnlimitedSprites", false),
            adaptive_sprite_limit: self.flag("AdaptiveSpriteLimit", false),
            overclock_before_nmi: self.int("OverclockBeforeNmi", 0).clamp(0, 1000),
            overclock_extra_lines: self.int("OverclockScanlines", 0).clamp(0, 1000),
            fds_write_protected: self.flag("FdsWriteProtected", false),
            fds_auto_insert_disk: self.flag("FdsAutoInsertDisk", false),
            fds_fast_forward_on_load: self.flag("FdsFastForwardOnLoad", false),
            composite_mode: parse_composite_mode(self.text("CompositeVideo", "Off")),
            composite_merge_fields: self.flag("CompositeMergeFields", false),
            color_settings: yukines_bridge::VideoColorSettings {
                brightness: self.int("ColorBrightness", 0),
                contrast: self.int("ColorContrast", 0),
                hue: self.int("ColorHue", 0),
                saturation: self.int("ColorSaturation", 0),
                gamma: self.int("ColorGamma", 0),
                sharpness: self.int("CompositeSharpness", 0),
                artifacts: self.int("CompositeArtifacts", 0),
                bleed: self.int("CompositeBleed", 0),
                fringing: self.int("CompositeFringing", 0),
                resolution: self.int("CompositeResolution", 0),
            }
            .clamped(),
            run_ahead_frames: self.int("RunAheadFrames", 0).clamp(0, 4) as u8,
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
        let profile = rom.and_then(|path| GameProfile::legacy(self, path));
        self.effective_with_profile(skin, profile.as_ref())
    }

    pub(crate) fn legacy_game_video(&self, rom: &Path) -> Option<GameVideo> {
        let stem = rom.file_stem()?.to_str()?;
        GameVideo::parse(self.value("PerGameSettings")[stem].as_str()?)
    }

    pub(crate) fn effective_with_profile(
        &self,
        skin: Option<(&str, Option<i32>)>,
        profile: Option<&GameProfile>,
    ) -> Self {
        let mut result = self.clone();
        if let Some(profile) = profile {
            profile.apply(&mut result);
        }
        if let Some(fields) = profile.and_then(|profile| profile.video.as_ref()) {
            result.set("OverclockBeforeNmi", fields.overclock_before_nmi);
            result.set("OverclockScanlines", fields.overclock);
            result.set("OverscanCrop", fields.crop);
            if let Some(mode) = fields.sprite_limit {
                result.set_sprite_limit(mode);
            }
            for (name, value) in GameVideo::EDGES.into_iter().zip(fields.edges) {
                result.set(name, value);
            }
            if let Some(palette) = &fields.palette {
                result.set("PaletteName", palette);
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
                "AspectRatio",
            ] {
                if !overrides[name].is_null() {
                    result.set(name, &overrides[name]);
                }
            }
            if let Some(aspect) = fixed_aspect {
                result.set("AspectRatio", aspect);
            }
            result.set_shader_source(None, &self.effective_shader(Some((id, ShaderSource::Inherit))));
        }
        result
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct GameVideo {
    #[serde(default)]
    overclock_before_nmi: i32,
    overclock: i32,
    crop: bool,
    edges: [i32; 4],
    palette: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sprite_limit: Option<usize>,
}

impl GameVideo {
    const EDGES: [&'static str; 4] = ["OverscanTop", "OverscanBottom", "OverscanLeft", "OverscanRight"];

    pub(crate) fn capture(config: &Config) -> Self {
        Self {
            overclock_before_nmi: config.int("OverclockBeforeNmi", 0),
            overclock: config.int("OverclockScanlines", 0),
            crop: config.flag("OverscanCrop", false),
            edges: Self::EDGES.map(|key| config.int(key, 8)),
            palette: Some(config.text("PaletteName", "Default").to_owned()),
            sprite_limit: Some(config.sprite_limit()),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let fields: Vec<_> = text.split(',').map(str::trim).collect();
        let ([top, bottom, left, right], palette) = match fields.as_slice() {
            [_, _, l, r] | [_, _, l, r, ""] => (["8", "8", *l, *r], None),
            [_, _, l, r, palette] => (["8", "8", *l, *r], Some(*palette)),
            [_, _, t, b, l, r] | [_, _, t, b, l, r, ""] => ([*t, *b, *l, *r], None),
            [_, _, t, b, l, r, palette] => ([*t, *b, *l, *r], Some(*palette)),
            _ => return None,
        };
        Some(Self {
            overclock_before_nmi: 0,
            overclock: fields[0].parse().ok()?,
            crop: fields[1] == "1",
            edges: [
                top.parse().ok()?,
                bottom.parse().ok()?,
                left.parse().ok()?,
                right.parse().ok()?,
            ],
            palette: palette.map(str::to_owned),
            sprite_limit: None,
        })
    }
}

fn shader_name(name: &str) -> String {
    let normalized = match name.strip_suffix(".frag") {
        Some("pixel-sampling") => "display.wgsl".into(),
        Some(base) => format!("{base}.wgsl"),
        None => name.into(),
    };
    match normalized.as_str() {
        "crt.display.wgsl" => CRT_SHADER.into(),
        "scale2x.wgsl" => SCALE2X_SHADER.into(),
        "hq2x.wgsl" => HQ2X_SHADER.into(),
        "xbrz.wgsl" => XBRZ_SHADER.into(),
        _ => normalized,
    }
}

pub fn dip_game_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        raw.to_lowercase()
    } else {
        raw
    }
}

pub fn parse_composite_mode(name: &str) -> CompositeVideoMode {
    match name {
        "Auto" => CompositeVideoMode::Auto,
        "NtscComposite" => CompositeVideoMode::NtscComposite,
        "NtscSVideo" => CompositeVideoMode::NtscSVideo,
        "PalComposite" => CompositeVideoMode::PalComposite,
        _ => CompositeVideoMode::Off,
    }
}

pub fn composite_mode_name(mode: CompositeVideoMode) -> &'static str {
    match mode {
        CompositeVideoMode::Off => "Off",
        CompositeVideoMode::Auto => "Auto",
        CompositeVideoMode::NtscComposite => "NtscComposite",
        CompositeVideoMode::NtscSVideo => "NtscSVideo",
        CompositeVideoMode::PalComposite => "PalComposite",
    }
}
