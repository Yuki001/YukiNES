//! Settings dialog (6 tabs
//! and `docs/settings-dialog-design.md`): General / Video / Audio / Input /
//! Shortcuts / About. `OK` / `Cancel` / `Apply` semantics come from
//! [`DialogModel`]: `Apply` commits, `Cancel` returns to the last applied state.

use crate::app_session::palette;
use crate::config::{Config, ShaderSource};
use crate::ui::dialogs::{footer, index_of, nearest_index, SessionAction};
use std::path::{Path, PathBuf};
use yukines_bridge::tools::Palette;
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogTabSpec, DialogValue,
};

pub const FILTER_NAMES: [&str; 4] = ["None", "Scale2x", "hq2x", "xBRZ"];
pub const ASPECT_NAMES: [&str; 4] = ["1:1 (square)", "8:7 (NTSC)", "5:4", "11:8"];
pub const ROTATION_DEGREES: [i64; 4] = [0, 90, 180, 270];
pub const FF_SPEEDS: [i64; 9] = [0, 2, 3, 4, 5, 6, 8, 10, 16];
pub const OVERCLOCK_LINES: [i64; 7] = [0, 8, 16, 24, 32, 48, 64];
pub const SAMPLE_RATES: [i64; 6] = [11025, 22050, 44100, 48000, 96000, 192000];
pub const BUFFER_LABELS: [&str; 4] = [
    "Low (85 ms)",
    "Normal (170 ms)",
    "High (340 ms)",
    "Very High (680 ms)",
];
pub const BUFFER_VALUES: [f64; 4] = [0.5, 1.0, 2.0, 4.0];

/// Audio channels exposed by the `Channels` mixer (matches `SettingsForm.cs`).
pub const AUDIO_CHANNEL_NAMES: [&str; 12] = [
    "Pulse 1",
    "Pulse 2",
    "Triangle",
    "Noise",
    "DMC",
    "FDS",
    "MMC5",
    "VRC6",
    "VRC7",
    "Namco 163",
    "Sunsoft 5B",
    "Study Box",
];
pub const PALETTE_NAMES: [&str; 7] = [
    "Default",
    "Sony CXA2025AS",
    "Firebrandx Nostalgia (FBX)",
    "Firebrandx YUV",
    "Monochrome",
    "Green",
    "From File",
];
pub const PORT_DEVICES: [&str; 3] = ["StandardPad", "Zapper", "Arkanoid"];
pub const PORT_LABELS: [&str; 3] = [
    "Standard Pad",
    "Zapper (mouse light gun)",
    "Arkanoid Paddle (mouse)",
];

const GROUP_BASE: u16 = 8000;
const LABEL_BASE: u16 = 9000;

pub mod ids {
    pub const PAUSE_BACKGROUND: u16 = 1001;
    pub const FAST_FORWARD: u16 = 1002;
    pub const AUTO_PATCH: u16 = 1003;
    pub const REGION: u16 = 1004;
    pub const POWER_ALIGN: u16 = 1005;
    pub const INITIAL_RAM: u16 = 1006;
    pub const STATE_SLOT: u16 = 1007;
    pub const RECENT_CLEAR: u16 = 1008;
    pub const FDS_BIOS: u16 = 1009;
    pub const FDS_BROWSE: u16 = 1010;
    pub const STUDY_BIOS: u16 = 1011;
    pub const STUDY_BROWSE: u16 = 1012;
    pub const GG_BIOS: u16 = 1013;
    pub const GG_BROWSE: u16 = 1014;
    pub const GG_ENABLE: u16 = 1015;
    pub const FDS_WRITE_PROTECT: u16 = 1016;
    pub const CONFIG_FOLDER: u16 = 1018;
    pub const CONFIG_PATH: u16 = 1019;
    pub const VT03_PALETTE: u16 = 1020;
    pub const VT32_BLUE_CORRECTION: u16 = 1021;
    pub const VT369_SOUND: u16 = 1022;
    pub const VT369_BIOS: u16 = 1023;
    pub const VT369_BROWSE: u16 = 1024;

    pub const FILTER: u16 = 1101;
    pub const SMOOTH: u16 = 1102;
    pub const INTEGER_PIXEL: u16 = 1103;
    pub const ASPECT: u16 = 1104;
    pub const ROTATION: u16 = 1105;
    pub const FLIP: u16 = 1106;
    pub const VSYNC: u16 = 1107;
    pub const FS_INTEGER: u16 = 1108;
    pub const FS_STRETCH: u16 = 1109;
    pub const CROP: u16 = 1110;
    pub const CROP_TOP: u16 = 1111;
    pub const CROP_BOTTOM: u16 = 1112;
    pub const CROP_LEFT: u16 = 1113;
    pub const CROP_RIGHT: u16 = 1114;
    pub const CROP_NTSC: u16 = 1115;
    pub const CROP_PAL: u16 = 1116;
    pub const CROP_ZERO: u16 = 1117;
    pub const PALETTE: u16 = 1118;
    pub const PALETTE_FILE: u16 = 1119;
    pub const PALETTE_BROWSE: u16 = 1120;
    pub const PALETTE_EDITOR: u16 = 1121;
    pub const OSD_FPS: u16 = 1122;
    pub const OSD_INPUT: u16 = 1123;
    pub const UNLIMITED_SPRITES: u16 = 1124;
    pub const OVERCLOCK: u16 = 1125;
    pub const RECORD_RESOLUTION: u16 = 1126;
    pub const HIDE_BACKGROUND: u16 = 1127;
    pub const HIDE_SPRITES: u16 = 1128;
    pub const SCALE: u16 = 1130;
    pub const CUSTOM_SHADER: u16 = 1131;
    pub const PRESENTATION_SHADER: u16 = 1132;
    pub const SHADER_BROWSE: u16 = 1133;
    pub const SHADER_CLEAR: u16 = 1134;

    pub const ENABLE_AUDIO: u16 = 1201;
    pub const SAMPLE_RATE: u16 = 1202;
    pub const BUFFER_FACTOR: u16 = 1203;
    pub const OUTPUT_DEVICE: u16 = 1204;
    pub const STEREO: u16 = 1205;
    pub const STEREO_SETUP: u16 = 1206;
    /// 12-channel mixer: enable checkbox + volume trackbar per channel.
    pub const CH_ENABLE_BASE: u16 = 1600;
    pub const CH_VOLUME_BASE: u16 = 1620;
    pub const AUDIO_ENABLE_ALL: u16 = 1700;
    pub const AUDIO_DISABLE_ALL: u16 = 1701;
    pub const AUDIO_RESET_VOLUMES: u16 = 1702;
    pub const AUDIO_VOLUME_HINT: u16 = 1703;
    pub const SWAP_DUTY: u16 = 1213;
    pub const REVERSE_DMC: u16 = 1214;
    pub const ENABLE_MIC: u16 = 1215;

    pub const CONTROLLER_MODE: u16 = 1301;
    pub const PORT1: u16 = 1302;
    pub const PORT2: u16 = 1303;
    pub const ALLOW_OPPOSITE: u16 = 1304;
    pub const TURBO_PERIOD: u16 = 1305;
    pub const ENABLE_JOYSTICK: u16 = 1306;
    pub const ENABLE_JOYSTICK2: u16 = 1307;
    pub const DEAD_ZONE: u16 = 1308;
    pub const INPUT_CONFIG: u16 = 1309;
    pub const FOURSCORE_CONFIG: u16 = 1310;

    pub const SHORTCUT_LIST: u16 = 1401;
    pub const SHORTCUT_EDIT: u16 = 1402;
    pub const SHORTCUT_CLEAR: u16 = 1403;
    pub const SHORTCUT_JOY: u16 = 1404;
    pub const SHORTCUT_SET_JOY: u16 = 1405;
    pub const SHORTCUT_RESET: u16 = 1406;

    pub const ABOUT_TITLE: u16 = 1501;
    pub const ABOUT_VERSION: u16 = 1502;
    pub const ABOUT_LICENSE: u16 = 1503;
    pub const OPEN_LOG: u16 = 1504;
    pub const OPEN_FOLDER: u16 = 1505;
    pub const ABOUT_BUILD: u16 = 1506;
}

pub const TAB_GENERAL: usize = 0;
pub const TAB_VIDEO: usize = 1;
pub const TAB_AUDIO: usize = 2;
pub const TAB_INPUT: usize = 3;
pub const TAB_SHORTCUTS: usize = 4;
pub const TAB_ABOUT: usize = 5;

/// Shortcut actions shown on the Shortcuts tab (Hold actions are annotated).
pub const SHORTCUT_ACTIONS: [(&str, &str); 13] = [
    ("Pause", "Pause / resume"),
    ("FrameAdvance", "Advance one frame"),
    ("FastForwardToggle", "Fast-forward toggle"),
    ("FastForwardHold", "Fast-forward (hold)"),
    ("RewindHold", "Rewind (hold)"),
    ("SoftReset", "Soft reset"),
    ("HardReset", "Hard reset"),
    ("SaveState", "Save state"),
    ("LoadState", "Load state"),
    ("Screenshot", "Screenshot"),
    ("SlotNext", "Next save slot"),
    ("SlotPrev", "Previous save slot"),
    ("Microphone", "Microphone (hold)"),
];


/// Built-in screen-effect presets (mirrors `Shaders/*.display.wgsl`).
pub use crate::config::{CRT_SHADER, DEFAULT_SHADER};

/// Shortcut defaults, matching `MainForm.DefaultShortcuts` / `input.rs`.
pub const SHORTCUT_DEFAULTS: [(&str, &str); 13] = [
    ("Pause", "P"),
    ("FrameAdvance", "OemPeriod"),
    ("FastForwardToggle", "Oemtilde"),
    ("FastForwardHold", "Tab"),
    ("RewindHold", "Back"),
    ("SoftReset", "R"),
    ("HardReset", "T"),
    ("SaveState", "F5"),
    ("LoadState", "F8"),
    ("Screenshot", "F9"),
    ("SlotNext", "PageUp"),
    ("SlotPrev", "PageDown"),
    ("Microphone", "M"),
];

/// Human-readable key name for the shortcut list.
pub fn pretty_key(name: &str) -> String {
    match name {
        "OemPeriod" => ".".to_string(),
        "Oemtilde" => "`".to_string(),
        "OemMinus" => "-".to_string(),
        "OemPlus" => "=".to_string(),
        "Back" => "Backspace".to_string(),
        "Space" => "Space".to_string(),
        other => other.to_string(),
    }
}

/// Built-in presentation presets (`display.wgsl`, `Shaders/slangp/*.slangp`, `Shaders/*.display.wgsl`).
pub fn discover_shader_presets() -> Vec<String> {
    let mut presets = vec![DEFAULT_SHADER.to_string()];
    presets.extend(crate::config::BUILTIN_SLANGP_SHADERS.map(str::to_owned));
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("Shaders"));
        }
    }
    dirs.push(std::path::PathBuf::from("Shaders"));
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for name in crate::config::discover_shader_presets_in(&dir) {
            if !presets.contains(&name) {
                presets.push(name);
            }
        }
    }
    presets
}

/// Combo label for a shader preset file name.
pub fn shader_label(name: &str) -> String {
    match name {
        DEFAULT_SHADER => "None".to_string(),
        crate::config::SCANLINE_SHADER => "Scanline".to_string(),
        crate::config::SCANLINE_DIFFUSION_SHADER => "Scanline (Diffusion)".to_string(),
        CRT_SHADER => "CRT".to_string(),
        crate::config::CRT_DIFFUSION_SHADER => "CRT (Diffusion)".to_string(),
        other => other
            .strip_prefix("slangp/")
            .unwrap_or(other)
            .trim_end_matches(".slangp")
            .trim_end_matches(".display.wgsl")
            .trim_end_matches(".wgsl")
            .to_string(),
    }
}

/// Combo entries for the output device: `"Default"` plus enumerated devices.
pub fn device_items(devices: &[String]) -> Vec<String> {
    let mut items = vec!["Default".to_string()];
    for name in devices {
        if !name.is_empty() && name != "Default" && !items.contains(name) {
            items.push(name.clone());
        }
    }
    items
}

/// Fixed label column (DIP) so every input in a settings tab starts at the
/// same x, exactly like a WinForms `TableLayoutPanel` fixed column.
pub const LABEL_COLUMN_DIP: i32 = 175;
/// Uniform channel-name width so all 12 volume sliders line up in two columns.
pub const CHANNEL_LABEL_DIP: i32 = 105;

fn label_builder() -> LabelBuilder {
    LabelBuilder {
        next: LABEL_BASE,
        width: LABEL_COLUMN_DIP,
    }
}

struct LabelBuilder {
    next: u16,
    width: i32,
}

impl LabelBuilder {
    fn row(&mut self, label: &str, control: DialogControlSpec) -> DialogLayoutSpec {
        let id = self.next;
        self.next += 1;
        DialogLayoutSpec::row_w(
            self.width,
            DialogControlSpec::label(id, label),
            control,
        )
    }


}

/// Editable settings snapshot + model.
pub struct SettingsState {
    pub config: Config,
    pub model: DialogModel,
    pub aspect_locked: bool,
    pub media_stem: Option<String>,
    pub dir: PathBuf,
    /// SDL playback device names (without the leading `"Default"` entry).
    pub devices: Vec<String>,
    /// Discovered `*.display.wgsl` presets for the `Screen effect` combo.
    pub shader_presets: Vec<String>,
    shader_skin: Option<String>,
    /// Shortcut overrides staged until `Apply`/`OK` (Cancel restores them).
    pub pending_shortcuts: std::collections::BTreeMap<String, String>,
    pub pending_joy: std::collections::BTreeMap<String, i32>,
}

impl SettingsState {
    pub fn new(
        config: &Config,
        aspect_locked: bool,
        media_stem: Option<String>,
        dir: impl Into<PathBuf>,
    ) -> Self {
        Self::new_with_devices(
            config,
            aspect_locked,
            media_stem,
            dir,
            yukines_native_ui::sdl_audio::enumerate_playback_devices(),
        )
    }

    pub fn new_with_devices(
        config: &Config,
        aspect_locked: bool,
        media_stem: Option<String>,
        dir: impl Into<PathBuf>,
        devices: Vec<String>,
    ) -> Self {
        let mut model = DialogModel::new();
        let flag = |key: &str, default: bool| config.flag(key, default);
        let int = |key: &str, default: i32| i64::from(config.int(key, default));

        // --- General -----------------------------------------------------
        model.define_bool(ids::PAUSE_BACKGROUND, flag("PauseInBackground", false));
        model.define_index(
            ids::FAST_FORWARD,
            nearest_index(&FF_SPEEDS, int("FastForwardSpeed", 0)),
        );
        model.define_bool(ids::AUTO_PATCH, flag("AutoPatch", false));
        model.define_index(
            ids::REGION,
            nearest_index(&[0, 1, 2, 3], int("RegionMode", 0)),
        );
        model.define_index(
            ids::POWER_ALIGN,
            nearest_index(&[0, 1, 2], int("PowerUpAlignment", 0)),
        );
        model.define_index(
            ids::INITIAL_RAM,
            nearest_index(&[0, 1, 2], int("InitialRamValue", 0)),
        );
        model.define_int(ids::STATE_SLOT, int("StateSlot", 0) + 1);
        model.define_text(ids::FDS_BIOS, config.text("FdsBiosPath", ""));
        model.define_text(ids::STUDY_BIOS, config.text("StudyBoxBiosPath", ""));
        model.define_text(ids::GG_BIOS, config.text("GameGenieBiosPath", ""));
        model.define_bool(ids::GG_ENABLE, flag("EnableGameGenie", false));
        model.define_bool(ids::FDS_WRITE_PROTECT, flag("FdsWriteProtected", false));
        model.define_text(ids::CONFIG_PATH, "");
        model.define_index(
            ids::VT03_PALETTE,
            nearest_index(&[0, 1, 2], int("Vt03PaletteStyle", 0)),
        );
        model.define_bool(
            ids::VT32_BLUE_CORRECTION,
            flag("Vt32RemoveBlueishCast", true),
        );
        model.define_index(
            ids::VT369_SOUND,
            nearest_index(&[0, 1], int("Vt369SoundMode", 0)),
        );
        model.define_text(ids::VT369_BIOS, config.text("Vt369BiosPath", ""));

        // --- Video -------------------------------------------------------
        model.define_index(
            ids::FILTER,
            nearest_index(&[0, 1, 2, 3], int("FilterMode", 0)),
        );
        let mut shader_presets = discover_shader_presets();
        define_shader_controls(&mut model, &mut shader_presets, config.effective_shader(None));
        model.define_bool(ids::SMOOTH, flag("SmoothFilter", false));
        model.define_bool(ids::INTEGER_PIXEL, flag("IntegerPixelSize", false));
        model.define_index(
            ids::ASPECT,
            nearest_index(&[0, 1, 2, 3], int("AspectRatio", 0)),
        );
        model.define_index(
            ids::ROTATION,
            nearest_index(&ROTATION_DEGREES, int("Rotation", 0)),
        );
        model.define_bool(ids::FLIP, flag("FlipHorizontal", false));
        model.define_bool(ids::VSYNC, flag("VideoVSync", false));
        model.define_bool(ids::FS_INTEGER, flag("FullscreenIntegerScale", false));
        model.define_bool(ids::FS_STRETCH, flag("FullscreenStretch", false));
        model.define_bool(ids::CROP, flag("OverscanCrop", false));
        model.define_int(ids::CROP_TOP, int("OverscanTop", 8));
        model.define_int(ids::CROP_BOTTOM, int("OverscanBottom", 8));
        model.define_int(ids::CROP_LEFT, int("OverscanLeft", 8));
        model.define_int(ids::CROP_RIGHT, int("OverscanRight", 9));
        model.define_index(
            ids::PALETTE,
            index_of(&PALETTE_NAMES, &config.text("PaletteName", "Default")),
        );
        model.define_text(ids::PALETTE_FILE, config.text("PaletteFile", ""));
        model.define_bool(ids::OSD_FPS, flag("ShowFpsOsd", false));
        model.define_bool(ids::OSD_INPUT, flag("ShowInputOsd", false));
        model.define_bool(ids::UNLIMITED_SPRITES, flag("UnlimitedSprites", false));
        model.define_index(
            ids::OVERCLOCK,
            nearest_index(&OVERCLOCK_LINES, int("OverclockScanlines", 0)),
        );
        model.define_index(
            ids::RECORD_RESOLUTION,
            nearest_index(&[1, 2], int("RecordResolution", 1)),
        );
        model.define_bool(ids::HIDE_BACKGROUND, flag("HideBackground", false));
        model.define_bool(ids::HIDE_SPRITES, flag("HideSprites", false));
        model.define_index(
            ids::SCALE,
            nearest_index(&[1, 2, 3, 4, 5, 6], int("Scale", 3)),
        );

        // --- Audio -------------------------------------------------------
        model.define_bool(ids::ENABLE_AUDIO, flag("EnableAudio", true));
        model.define_index(
            ids::SAMPLE_RATE,
            nearest_index(&SAMPLE_RATES, int("SampleRate", 48000)),
        );
        let buffer = config.number("BufferFactor", 1.0);
        model.define_index(
            ids::BUFFER_FACTOR,
            index_of(&BUFFER_VALUES, &buffer),
        );
        let volumes: [i32; 12] = if config.value("ChannelVolumes").is_array() {
            config.decode("ChannelVolumes")
        } else {
            [100; 12]
        };
        let channel_enabled: [bool; 12] = if config.value("ChannelEnabled").is_array() {
            config.decode("ChannelEnabled")
        } else {
            [true; 12]
        };
        let legacy = [
            flag("EnablePulse1", true),
            flag("EnablePulse2", true),
            flag("EnableTriangle", true),
            flag("EnableNoise", true),
            flag("EnableDmc", true),
            flag("EnableExpansionAudio", true),
        ];
        for channel in 0..12 {
            let legacy_on = if channel < 5 {
                legacy[channel]
            } else {
                legacy[5]
            };
            model.define_bool(
                ids::CH_ENABLE_BASE + channel as u16,
                legacy_on && channel_enabled[channel],
            );
            model.define_int(
                ids::CH_VOLUME_BASE + channel as u16,
                i64::from(volumes[channel]),
            );
        }
        let selected = if config.text("OutputDeviceName", "").is_empty() {
            0
        } else {
            device_items(&devices)
                .iter()
                .position(|name| name == config.text("OutputDeviceName", ""))
                .unwrap_or(0)
        };
        model.define_index(ids::OUTPUT_DEVICE, selected);
        model.define_bool(ids::STEREO, flag("AudioStereo", false));
        model.define_bool(ids::SWAP_DUTY, flag("SwapDutyCycles", false));
        model.define_bool(ids::REVERSE_DMC, flag("ReverseDmcBits", false));
        model.define_bool(ids::ENABLE_MIC, flag("EnableMic", false));

        // --- Input -------------------------------------------------------
        model.define_index(
            ids::CONTROLLER_MODE,
            nearest_index(&[0, 1, 2], int("ControllerMode", 0)),
        );
        model.define_index(
            ids::PORT1,
            index_of(&PORT_DEVICES, &config.text("Port1Device", "StandardPad")),
        );
        model.define_index(
            ids::PORT2,
            index_of(&PORT_DEVICES, &config.text("Port2Device", "StandardPad")),
        );
        model.define_bool(ids::ALLOW_OPPOSITE, flag("AllowOppositeDirections", false));
        model.define_int(ids::TURBO_PERIOD, int("TurboPeriodFrames", 4));
        model.define_bool(ids::ENABLE_JOYSTICK, flag("EnableJoystick", false));
        model.define_bool(ids::ENABLE_JOYSTICK2, flag("EnableJoystick2", false));
        model.define_int(
            ids::DEAD_ZONE,
            (config.number("JoystickDeadZone", 0.35) * 100.0).round() as i64,
        );

        // --- Shortcuts ---------------------------------------------------
        model.define_index(ids::SHORTCUT_LIST, 0);

        let joy = config.int("ShortcutJoyButtons", -1);
        let _ = joy;
        let mut state = Self {
            config: config.clone(),
            model,
            aspect_locked,
            media_stem,
            dir: dir.into(),
            devices,
            shader_presets,
            shader_skin: None,
            pending_shortcuts: std::collections::BTreeMap::new(),
            pending_joy: std::collections::BTreeMap::new(),
        };
        let joy = config.value("ShortcutKeys")["Pause"].as_str();
        let _ = joy;
        state.model.define_int(ids::SHORTCUT_JOY, -1);
        state
    }

    /// Combo labels for the `Screen effect` presets.
    pub fn shader_items(&self) -> Vec<String> {
        self.shader_presets
            .iter()
            .map(|name| shader_label(name))
            .chain(["Custom WGSL", "RetroArch (.slangp)"].map(str::to_owned))
            .chain(self.shader_skin.as_ref().map(|_| "Inherit".to_owned()))
            .collect()
    }

    pub fn edit_shader_file(&mut self, path: Option<&Path>, slang: bool) {
        let index = path.map_or(0, |_| self.shader_presets.len() + usize::from(slang));
        let text = path.map_or_else(String::new, |path| {
            crate::skin::manager::config_path(&self.dir, &self.dir.join(path))
                .to_string_lossy().into_owned()
        });
        self.model.set(ids::PRESENTATION_SHADER, DialogValue::Index(index));
        self.model.set(ids::CUSTOM_SHADER, DialogValue::Text(text));
    }

    pub fn browsing_slang(&self) -> bool {
        self.model.index_at(ids::PRESENTATION_SHADER, 0) != self.shader_presets.len()
    }

    pub fn edit_skin_shader(&mut self, id: String) {
        define_shader_controls(
            &mut self.model, &mut self.shader_presets, self.config.skin_shader_source(&id),
        );
        self.shader_skin = Some(id);
    }

    /// Combo entries: `"Default"` followed by the enumerated playback devices.
    pub fn device_names(&self) -> Vec<String> {
        device_items(&self.devices)
    }

    /// Shortcut list rows (action, keyboard, joystick) with staged overrides.
    ///
    /// Unset actions fall back to `MainForm.DefaultShortcuts` (so the list is
    /// never a wall of `(none)`); only an explicit clear shows `(none)`.
    pub fn shortcut_items(&self) -> Vec<String> {
        let keys = self.config.value("ShortcutKeys").clone();
        let joy = self.config.value("ShortcutJoyButtons").clone();
        SHORTCUT_ACTIONS
            .iter()
            .map(|(action, label)| {
                let default = SHORTCUT_DEFAULTS
                    .iter()
                    .find(|(name, _)| name == action)
                    .map(|(_, key)| *key)
                    .unwrap_or("None");
                let key = self
                    .pending_shortcuts
                    .get(*action)
                    .map(String::as_str)
                    .or_else(|| {
                        keys[*action]
                            .as_str()
                            .filter(|value| !value.is_empty())
                    })
                    .unwrap_or(default);
                let key = if key.is_empty() || key.eq_ignore_ascii_case("none") {
                    "(none)".to_string()
                } else {
                    pretty_key(key)
                };
                let button = self
                    .pending_joy
                    .get(*action)
                    .copied()
                    .or_else(|| joy[*action].as_i64().map(|value| value as i32))
                    .filter(|value| *value >= 0)
                    .map(|value| format!("Button {}", value + 1))
                    .unwrap_or_else(|| "(none)".to_string());
                format!("{label}  =  {key}  [{button}]")
            })
            .collect()
    }

    /// Action name of the currently selected shortcut row.
    pub fn selected_shortcut_action(&self) -> &'static str {
        let index = self
            .model
            .index_at(ids::SHORTCUT_LIST, 0)
            .min(SHORTCUT_ACTIONS.len() - 1);
        SHORTCUT_ACTIONS[index].0
    }

    /// `Enable all` in the 12-channel mixer.
    pub fn enable_all_channels(&mut self) {
        for channel in 0..12 {
            self.model
                .set_bool(ids::CH_ENABLE_BASE + channel as u16, true);
        }
    }

    /// `Disable all` in the 12-channel mixer.
    pub fn disable_all_channels(&mut self) {
        for channel in 0..12 {
            self.model
                .set_bool(ids::CH_ENABLE_BASE + channel as u16, false);
        }
    }

    /// `Reset volumes` in the 12-channel mixer (100% = hardware reference).
    pub fn reset_channel_volumes(&mut self) {
        for channel in 0..12 {
            self.model
                .set_int(ids::CH_VOLUME_BASE + channel as u16, 100);
        }
    }

    /// `Clear Keyboard` for the selected action.
    pub fn clear_shortcut(&mut self) {
        let action = self.selected_shortcut_action();
        self.pending_shortcuts
            .insert(action.to_string(), "None".to_string());
    }

    /// `Reset All`: drop every override and restore the built-in defaults.
    pub fn reset_shortcuts(&mut self) {
        for (action, _) in SHORTCUT_ACTIONS {
            self.pending_shortcuts
                .insert(action.to_string(), String::new());
            self.pending_joy.insert(action.to_string(), -1);
        }
    }

    /// `Set Joystick`: bind the selected action to a joystick button index.
    pub fn set_shortcut_joystick(&mut self, button: i32) {
        let action = self.selected_shortcut_action();
        self.pending_joy.insert(action.to_string(), button);
    }

    pub fn spec(&self) -> DialogSpec {
        DialogSpec {
            title: "Settings".to_string(),
            width_dip: 900,
            height_dip: 620,
            tabs: vec![
                DialogTabSpec {
                    title: "General".to_string(),
                    layout: self.general_page(),
                },
                DialogTabSpec {
                    title: "Video".to_string(),
                    layout: self.video_page(),
                },
                DialogTabSpec {
                    title: "Audio".to_string(),
                    layout: self.audio_page(),
                },
                DialogTabSpec {
                    title: "Input".to_string(),
                    layout: self.input_page(),
                },
                DialogTabSpec {
                    title: "Shortcuts".to_string(),
                    layout: self.shortcuts_page(),
                },
                DialogTabSpec {
                    title: "About".to_string(),
                    layout: self.about_page(),
                },
            ],
            footer_buttons: footer(),
        }
    }

    fn general_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        let left = vec![
            DialogLayoutSpec::group(
                GROUP_BASE,
                "Behaviour",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::PAUSE_BACKGROUND,
                            "Pause emulation when the window is in the background",
                            m.bool_at(ids::PAUSE_BACKGROUND, false),
                        )),
                        labels.row(
                            "Fast-forward speed",
                            DialogControlSpec::combo(
                                ids::FAST_FORWARD,
                                FF_SPEEDS
                                    .iter()
                                    .map(|speed| {
                                        if *speed == 0 {
                                            "Unlimited".to_string()
                                        } else {
                                            format!("{speed}x")
                                        }
                                    })
                                    .collect(),
                                m.index_at(ids::FAST_FORWARD, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::AUTO_PATCH,
                            "Automatically apply IPS / UPS / BPS patches",
                            m.bool_at(ids::AUTO_PATCH, false),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            LABEL_BASE + 40,
                            "* Region / power-on options take effect after reset or reload.",
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 1,
                "Region and power-on state",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            "Region mode",
                            DialogControlSpec::combo(
                                ids::REGION,
                                [
                                    "Auto (detect)",
                                    "NTSC",
                                    "PAL",
                                    "Dendy",
                                ]
                                .iter()
                                .map(|s| s.to_string())
                                .collect(),
                                m.index_at(ids::REGION, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            "Power-on alignment",
                            DialogControlSpec::combo(
                                ids::POWER_ALIGN,
                                ["Off", "CPU first", "PPU first"]
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                m.index_at(ids::POWER_ALIGN, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            "Initial RAM value",
                            DialogControlSpec::combo(
                                ids::INITIAL_RAM,
                                ["0x00 (clean)", "0xFF", "Random"]
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                m.index_at(ids::INITIAL_RAM, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            "Save-state slot",
                            DialogControlSpec::spin(
                                ids::STATE_SLOT,
                                m.int_at(ids::STATE_SLOT, 1),
                                1,
                                10,
                            ),
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 4,
                "VT consoles",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            "VT03 palette style",
                            DialogControlSpec::combo(
                                ids::VT03_PALETTE,
                                ["Ntsc", "Hardware", "EmuVt"].map(String::from).into(),
                                m.index_at(ids::VT03_PALETTE, 0),
                                150,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::VT32_BLUE_CORRECTION,
                            "Correct VT32 blue tint",
                            m.bool_at(ids::VT32_BLUE_CORRECTION, true),
                        )),
                        labels.row(
                            "VT369 sound mode",
                            DialogControlSpec::combo(
                                ids::VT369_SOUND,
                                ["LLE", "Firmware HLE"].map(String::from).into(),
                                m.index_at(ids::VT369_SOUND, 0),
                                150,
                            ),
                        ),
                    ],
                ),
            ),
        ];
        let right = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 2,
                "BIOS images",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            "FDS BIOS file",
                            DialogControlSpec::edit(ids::FDS_BIOS, m.text_at(ids::FDS_BIOS)),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::FDS_BROWSE,
                            "Browse...",
                            false,
                        )),
                        labels.row(
                            "Study Box BIOS",
                            DialogControlSpec::edit(ids::STUDY_BIOS, m.text_at(ids::STUDY_BIOS)),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::STUDY_BROWSE,
                            "Browse...",
                            false,
                        )),
                        labels.row(
                            "Game Genie BIOS",
                            DialogControlSpec::edit(ids::GG_BIOS, m.text_at(ids::GG_BIOS)),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::GG_BROWSE,
                            "Browse...",
                            false,
                        )),
                        labels.row(
                            "VT369-00.BIN BIOS",
                            DialogControlSpec::edit(ids::VT369_BIOS, m.text_at(ids::VT369_BIOS)),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::VT369_BROWSE,
                            "Browse...",
                            false,
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::GG_ENABLE,
                            "Enable Game Genie BIOS support",
                            m.bool_at(ids::GG_ENABLE, false),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::FDS_WRITE_PROTECT,
                            "FDS disk is write protected",
                            m.bool_at(ids::FDS_WRITE_PROTECT, false),
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 3,
                "Configuration",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::CONFIG_FOLDER,
                            "Open configuration folder",
                            false,
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::label(
                            ids::CONFIG_PATH,
                            self.dir.to_string_lossy().into_owned(),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::RECENT_CLEAR,
                            "Clear recent ROM list",
                            false,
                        )),
                    ],
                ),
            ),
        ];
        DialogLayoutSpec::two_column(14, 10, left, right)
    }

    fn video_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        // Compact label+spin pair used by the 2x2 Overscan grid.
        let spin_pair = |label_id: u16, text: &str, spin_id: u16, value: i64| {
            DialogLayoutSpec::hstack(
                6,
                vec![
                    DialogLayoutSpec::Control(
                        DialogControlSpec::label(label_id, text)
                            .fixed()
                            .with_width(52),
                    ),
                    DialogLayoutSpec::Control(
                        DialogControlSpec::spin(spin_id, value, 0, 64)
                            .fixed()
                            .with_width(74),
                    ),
                ],
            )
        };
        // WinForms `CheckRow`: two checkboxes side by side on one line.
        let check_row = |left_id: u16, left_text: &str, right_id: u16, right_text: &str| {
            DialogLayoutSpec::hstack(
                8,
                vec![
                    DialogLayoutSpec::Control(
                        DialogControlSpec::check(
                            left_id,
                            left_text,
                            m.bool_at(left_id, false),
                        )
                        .fixed()
                        .with_width(200),
                    ),
                    DialogLayoutSpec::Control(
                        DialogControlSpec::check(
                            right_id,
                            right_text,
                            m.bool_at(right_id, false),
                        )
                        .fixed()
                        .with_width(200),
                    ),
                ],
            )
        };
        let shader_items = self.shader_items();
        let left = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 10,
                "Picture",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            "Pixel filter",
                            DialogControlSpec::combo(
                                ids::FILTER,
                                FILTER_NAMES.iter().map(|s| s.to_string()).collect(),
                                m.index_at(ids::FILTER, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            if self.shader_skin.is_some() { "Skin shader override" } else { "Global shader" },
                            DialogControlSpec::combo(
                                ids::PRESENTATION_SHADER,
                                shader_items,
                                m.index_at(ids::PRESENTATION_SHADER, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::hstack(6, vec![
                            DialogLayoutSpec::Control(DialogControlSpec::edit(
                                ids::CUSTOM_SHADER, m.text_at(ids::CUSTOM_SHADER),
                            ).fixed().with_width(170)),
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::SHADER_BROWSE, "Browse...", false,
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::SHADER_CLEAR, "Clear", false,
                            )),
                        ]),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::SMOOTH,
                            "Smooth filtering (bilinear)",
                            m.bool_at(ids::SMOOTH, false),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::INTEGER_PIXEL,
                            "Integer pixel size in windowed mode",
                            m.bool_at(ids::INTEGER_PIXEL, false),
                        )),
                        labels.row(
                            "Pixel aspect ratio",
                            DialogControlSpec::combo(
                                ids::ASPECT,
                                ASPECT_NAMES.iter().map(|s| s.to_string()).collect(),
                                m.index_at(ids::ASPECT, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            "Rotation",
                            DialogControlSpec::combo(
                                ids::ROTATION,
                                ["0 degrees", "90 degrees", "180 degrees", "270 degrees"]
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                m.index_at(ids::ROTATION, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::FLIP,
                            "Flip horizontally",
                            m.bool_at(ids::FLIP, false),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::VSYNC,
                            "Vertical sync",
                            m.bool_at(ids::VSYNC, false),
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 11,
                "Fullscreen",
                DialogLayoutSpec::vstack(
                    6,
                    vec![check_row(
                        ids::FS_INTEGER,
                        "Integer scale",
                        ids::FS_STRETCH,
                        "Stretch",
                    )],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 12,
                "Overscan",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::CROP,
                            "Crop overscan",
                            m.bool_at(ids::CROP, false),
                        )),
                        DialogLayoutSpec::hstack(
                            10,
                            vec![
                                spin_pair(
                                    LABEL_BASE + 20,
                                    "Top",
                                    ids::CROP_TOP,
                                    m.int_at(ids::CROP_TOP, 8),
                                ),
                                spin_pair(
                                    LABEL_BASE + 21,
                                    "Bottom",
                                    ids::CROP_BOTTOM,
                                    m.int_at(ids::CROP_BOTTOM, 8),
                                ),
                            ],
                        ),
                        DialogLayoutSpec::hstack(
                            10,
                            vec![
                                spin_pair(
                                    LABEL_BASE + 22,
                                    "Left",
                                    ids::CROP_LEFT,
                                    m.int_at(ids::CROP_LEFT, 8),
                                ),
                                spin_pair(
                                    LABEL_BASE + 23,
                                    "Right",
                                    ids::CROP_RIGHT,
                                    m.int_at(ids::CROP_RIGHT, 9),
                                ),
                            ],
                        ),
                        DialogLayoutSpec::hstack(
                            6,
                            vec![
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::CROP_NTSC,
                                    "NTSC defaults",
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::CROP_PAL,
                                    "PAL defaults",
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::CROP_ZERO,
                                    "Zero",
                                    false,
                                )),
                            ],
                        ),
                    ],
                ),
            ),
        ];
        let right = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 13,
                "Palette",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            "Preset",
                            DialogControlSpec::combo(
                                ids::PALETTE,
                                PALETTE_NAMES.iter().map(|s| s.to_string()).collect(),
                                m.index_at(ids::PALETTE, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            "Custom .pal file",
                            DialogControlSpec::edit(
                                ids::PALETTE_FILE,
                                m.text_at(ids::PALETTE_FILE),
                            ),
                        ),
                        DialogLayoutSpec::hstack(
                            6,
                            vec![
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::PALETTE_BROWSE,
                                    "Browse...",
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::PALETTE_EDITOR,
                                    "Palette editor...",
                                    false,
                                )),
                            ],
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 14,
                "OSD",
                DialogLayoutSpec::vstack(
                    6,
                    vec![check_row(
                        ids::OSD_FPS,
                        "Show FPS",
                        ids::OSD_INPUT,
                        "Show input",
                    )],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 15,
                "PPU",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::UNLIMITED_SPRITES,
                            "Unlimited sprites",
                            m.bool_at(ids::UNLIMITED_SPRITES, false),
                        )),
                        labels.row(
                            "Overclock lines",
                            DialogControlSpec::combo(
                                ids::OVERCLOCK,
                                OVERCLOCK_LINES
                                    .iter()
                                    .map(|lines| {
                                        if *lines == 0 {
                                            "Off".to_string()
                                        } else {
                                            format!("+{lines} lines")
                                        }
                                    })
                                    .collect(),
                                m.index_at(ids::OVERCLOCK, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            "AVI resolution",
                            DialogControlSpec::combo(
                                ids::RECORD_RESOLUTION,
                                ["Native (1x)", "Double (2x)"]
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                m.index_at(ids::RECORD_RESOLUTION, 0),
                                170,
                            ),
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 16,
                "Debug display",
                DialogLayoutSpec::vstack(
                    6,
                    vec![check_row(
                        ids::HIDE_BACKGROUND,
                        "Hide background",
                        ids::HIDE_SPRITES,
                        "Hide sprites",
                    )],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 17,
                "Window",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            "Window scale",
                            DialogControlSpec::combo(
                                ids::SCALE,
                                ["1x", "2x", "3x", "4x", "5x", "6x"]
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                m.index_at(ids::SCALE, 2),
                                110,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            LABEL_BASE + 60,
                            if self.media_stem.is_some() {
                                "* This ROM has per-game overrides (they win here)."
                            } else {
                                "* Per-game overrides win over these defaults."
                            },
                        )),
                    ],
                ),
            ),
        ];
        DialogLayoutSpec::two_column(14, 10, left, right)
    }

    fn audio_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        let device_items = self.device_names();
        let output = DialogLayoutSpec::group(
            GROUP_BASE + 20,
            "Output",
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::ENABLE_AUDIO,
                        "Enable audio",
                        m.bool_at(ids::ENABLE_AUDIO, true),
                    )),
                    labels.row(
                        "Sample rate",
                        DialogControlSpec::combo(
                            ids::SAMPLE_RATE,
                            SAMPLE_RATES
                                .iter()
                                .map(|rate| format!("{rate} Hz"))
                                .collect(),
                            m.index_at(ids::SAMPLE_RATE, 3),
                            175,
                        ),
                    ),
                    labels.row(
                        "Buffer size",
                        DialogControlSpec::combo(
                            ids::BUFFER_FACTOR,
                            BUFFER_LABELS.iter().map(|s| s.to_string()).collect(),
                            m.index_at(ids::BUFFER_FACTOR, 1),
                            175,
                        ),
                    ),
                    labels.row(
                        "Output device",
                        DialogControlSpec::combo(
                            ids::OUTPUT_DEVICE,
                            device_items,
                            m.index_at(ids::OUTPUT_DEVICE, 0),
                            190,
                        ),
                    ),
                ],
            ),
        );
        let stereo = DialogLayoutSpec::group(
            GROUP_BASE + 21,
            "Stereo",
            DialogLayoutSpec::vstack(
                6,
                vec![DialogLayoutSpec::hstack(
                    8,
                    vec![
                        DialogLayoutSpec::Control(
                            DialogControlSpec::check(
                                ids::STEREO,
                                "Stereo output",
                                m.bool_at(ids::STEREO, false),
                            )
                            .fixed()
                            .with_width(140),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::STEREO_SETUP,
                            "Stereo Setup...",
                            false,
                        )),
                    ],
                )],
            ),
        );
        let fun = DialogLayoutSpec::group(
            GROUP_BASE + 22,
            "Fun options",
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::SWAP_DUTY,
                        "Swap duty cycles of pulse 1 && 2",
                        m.bool_at(ids::SWAP_DUTY, false),
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::REVERSE_DMC,
                        "Reverse bits of DPCM samples",
                        m.bool_at(ids::REVERSE_DMC, false),
                    )),
                ],
            ),
        );
        let top = DialogLayoutSpec::two_column(
            14,
            10,
            vec![output],
            vec![stereo, fun],
        );

        let channel_row = |channel: usize| {
            let enable = ids::CH_ENABLE_BASE + channel as u16;
            let volume = ids::CH_VOLUME_BASE + channel as u16;
            DialogLayoutSpec::hstack(
                6,
                vec![
                    DialogLayoutSpec::Control(
                        DialogControlSpec::check(
                            enable,
                            AUDIO_CHANNEL_NAMES[channel],
                            m.bool_at(enable, true),
                        )
                        .fixed()
                        .with_width(CHANNEL_LABEL_DIP),
                    ),
                    DialogLayoutSpec::Control(DialogControlSpec::trackbar_suffixed(
                        volume,
                        m.int_at(volume, 100),
                        0,
                        200,
                        "%",
                    )),
                ],
            )
        };
        let builtin = DialogLayoutSpec::vstack(
            4,
            (0..5).map(channel_row).collect::<Vec<_>>(),
        );
        let expansion = DialogLayoutSpec::vstack(
            4,
            (5..12).map(channel_row).collect::<Vec<_>>(),
        );
        let mixer = DialogLayoutSpec::vstack(
            6,
            vec![
                DialogLayoutSpec::two_column(
                    14,
                    4,
                    vec![DialogLayoutSpec::Control(DialogControlSpec::label(
                        LABEL_BASE + 70,
                        "Built-in (2A03)",
                    ))],
                    vec![DialogLayoutSpec::Control(DialogControlSpec::label(
                        LABEL_BASE + 71,
                        "Expansion",
                    ))],
                ),
                DialogLayoutSpec::two_column(14, 4, vec![builtin], vec![expansion]),
            ],
        );
        let channel_actions = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::AUDIO_ENABLE_ALL,
                    "Enable all",
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::AUDIO_DISABLE_ALL,
                    "Disable all",
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::AUDIO_RESET_VOLUMES,
                    "Reset volumes",
                    false,
                )),
                DialogLayoutSpec::Control(
                    DialogControlSpec::hint(
                        ids::AUDIO_VOLUME_HINT,
                        "100% = hardware reference",
                    )
                    .fixed()
                    .with_width(220),
                ),
            ],
        );
        let channels = DialogLayoutSpec::group(
            GROUP_BASE + 23,
            "Channels",
            DialogLayoutSpec::vstack(8, vec![mixer, channel_actions]),
        );
        DialogLayoutSpec::vstack(10, vec![top, channels])
    }

    fn input_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        let left = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 30,
                "Controller",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            "Controller mode",
                            DialogControlSpec::combo(
                                ids::CONTROLLER_MODE,
                                ["NES (2 pads)", "Famicom (hardwired)", "Four Score (4 pads)"]
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                m.index_at(ids::CONTROLLER_MODE, 0),
                                190,
                            ),
                        ),
                        labels.row(
                            "Port 1 device",
                            DialogControlSpec::combo(
                                ids::PORT1,
                                PORT_LABELS.iter().map(|s| s.to_string()).collect(),
                                m.index_at(ids::PORT1, 0),
                                190,
                            ),
                        ),
                        labels.row(
                            "Port 2 device",
                            DialogControlSpec::combo(
                                ids::PORT2,
                                PORT_LABELS.iter().map(|s| s.to_string()).collect(),
                                m.index_at(ids::PORT2, 0),
                                190,
                            ),
                        ),
                        labels.row(
                            "Turbo period (frames)",
                            DialogControlSpec::spin(
                                ids::TURBO_PERIOD,
                                m.int_at(ids::TURBO_PERIOD, 4),
                                1,
                                120,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::ALLOW_OPPOSITE,
                            "Permit Up + Down and Left + Right simultaneously",
                            m.bool_at(ids::ALLOW_OPPOSITE, false),
                        )),
                    ],
                ),
            ),
        ];
        let right = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 32,
                "Microphone",
                DialogLayoutSpec::vstack(
                    6,
                    vec![DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::ENABLE_MIC,
                        "Enable microphone (hold M)",
                        m.bool_at(ids::ENABLE_MIC, false),
                    ))],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 33,
                "Four Score pads 3/4",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            LABEL_BASE + 92,
                            "Pad 3: I/K/U/O + T/F/G/H",
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            LABEL_BASE + 93,
                            "Pad 4: NumPad 1/2/4/5/8/6 + Decimal",
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::FOURSCORE_CONFIG,
                            "Four Score bindings...",
                            false,
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 31,
                "Gamepads",
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::ENABLE_JOYSTICK,
                            "Enable gamepad for controller 1",
                            m.bool_at(ids::ENABLE_JOYSTICK, false),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::ENABLE_JOYSTICK2,
                            "Enable gamepad for controller 2",
                            m.bool_at(ids::ENABLE_JOYSTICK2, false),
                        )),
                        labels.row(
                            "Axis dead zone (%)",
                            DialogControlSpec::spin(
                                ids::DEAD_ZONE,
                                m.int_at(ids::DEAD_ZONE, 35),
                                0,
                                100,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            LABEL_BASE + 90,
                            "* SDL gamepads are matched by GUID + instance + device path.",
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::INPUT_CONFIG,
                            "Input configuration...",
                            false,
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            LABEL_BASE + 91,
                            "* Four Score bindings apply when the mode is Four Score.",
                        )),
                    ],
                ),
            ),
        ];
        DialogLayoutSpec::two_column(14, 10, left, right)
    }

    fn shortcuts_page(&self) -> DialogLayoutSpec {
        let items = self.shortcut_items();
        let selected = self.model.index_at(ids::SHORTCUT_LIST, 0);
        let group = DialogLayoutSpec::group(
            GROUP_BASE + 40,
            "Shortcuts",
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::Control(
                        DialogControlSpec::listview(ids::SHORTCUT_LIST, items, selected)
                            .with_height(300),
                    ),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 100,
                        "Select an action, then choose Change Keyboard or a joystick button.",
                    )),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::SHORTCUT_EDIT,
                                "Change Keyboard...",
                                false,
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::SHORTCUT_CLEAR,
                                "Clear Keyboard",
                                false,
                            )),
                            DialogLayoutSpec::Control(
                                DialogControlSpec::label(LABEL_BASE + 102, "Joystick button")
                                    .fixed()
                                    .with_width(90),
                            ),
                            DialogLayoutSpec::Control(DialogControlSpec::spin(
                                ids::SHORTCUT_JOY,
                                self.model.int_at(ids::SHORTCUT_JOY, -1),
                                -1,
                                31,
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::SHORTCUT_SET_JOY,
                                "Set Joystick",
                                false,
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::SHORTCUT_RESET,
                                "Reset All",
                                false,
                            )),
                        ],
                    ),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 101,
                        "Joystick -1 means unbound. Hold-type actions trigger only while held.",
                    )),
                ],
            ),
        );
        DialogLayoutSpec::vstack(8, vec![group])
    }

    fn about_page(&self) -> DialogLayoutSpec {
        let about = DialogLayoutSpec::group(
            GROUP_BASE + 50,
            "About",
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::label(
                        ids::ABOUT_TITLE,
                        "YukiNES - a cycle-oriented NES/Famicom emulator",
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::label(
                        ids::ABOUT_VERSION,
                        format!("Version {}", env!("CARGO_PKG_VERSION")),
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::label(
                        ids::ABOUT_LICENSE,
                        "License: GPL-3.0-or-later",
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::label(
                        ids::ABOUT_BUILD,
                        "Renderer: wgpu / SDL3 - UI: native Win32 (ComCtl32 v6)",
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 110,
                        "Mapper references: puNES (GPL-2.0+) and libretro-fceumm.",
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 111,
                        "OPLL audio: emu2413 (MIT).",
                    )),
                ],
            ),
        );
        let debug = DialogLayoutSpec::group(
            GROUP_BASE + 51,
            "Debug",
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::button(
                        ids::OPEN_LOG,
                        "Open Log Window",
                        false,
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::button(
                        ids::OPEN_FOLDER,
                        "Open Configuration Folder",
                        false,
                    )),
                ],
            ),
        );
        let keys = DialogLayoutSpec::group(
            GROUP_BASE + 52,
            "Default keys",
            DialogLayoutSpec::vstack(
                4,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 112,
                        "F5/F8 save/load state, F9 screenshot",
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 113,
                        "P pause, . frame advance, ` fast forward",
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 114,
                        "Tab FF (hold), Backspace rewind (hold)",
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        LABEL_BASE + 115,
                        "Alt+Enter fullscreen, F12 settings",
                    )),
                ],
            ),
        );
        DialogLayoutSpec::two_column(
            14,
            10,
            vec![about],
            vec![debug, keys],
        )
    }

    /// Updates the model and returns the ids that changed.
    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        Vec::new()
    }

    /// Carries a nested Input Settings commit into this dialog's baseline.
    pub fn adopt_input_config(&mut self, config: &Config) {
        for (key, id) in [
            ("AllowOppositeDirections", ids::ALLOW_OPPOSITE),
            ("EnableJoystick", ids::ENABLE_JOYSTICK),
            ("EnableJoystick2", ids::ENABLE_JOYSTICK2),
        ] {
            if self.config.flag(key, false) != config.flag(key, false) {
                self.model.define_bool(id, config.flag(key, false));
            }
        }
        if self.config.int("TurboPeriodFrames", 4) != config.int("TurboPeriodFrames", 4) {
            self.model.define_int(ids::TURBO_PERIOD, i64::from(config.int("TurboPeriodFrames", 4)));
        }
        if self.config.number("JoystickDeadZone", 0.35) != config.number("JoystickDeadZone", 0.35) {
            self.model.define_int(
                ids::DEAD_ZONE,
                (config.number("JoystickDeadZone", 0.35) * 100.0).round() as i64,
            );
        }
        self.config = config.clone();
    }

    /// Commits the edited model into the configuration (and marks it applied).
    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        let m = &self.model;
        let mut config = self.config.clone();
        config.set(
            "PauseInBackground",
            m.bool_at(ids::PAUSE_BACKGROUND, false),
        );
        config.set(
            "FastForwardSpeed",
            FF_SPEEDS[m.index_at(ids::FAST_FORWARD, 0).min(FF_SPEEDS.len() - 1)] as i32,
        );
        config.set("AutoPatch", m.bool_at(ids::AUTO_PATCH, false));
        config.set("RegionMode", m.index_at(ids::REGION, 0) as i32);
        config.set("PowerUpAlignment", m.index_at(ids::POWER_ALIGN, 0) as i32);
        config.set("InitialRamValue", m.index_at(ids::INITIAL_RAM, 0) as i32);
        config.set(
            "StateSlot",
            (m.int_at(ids::STATE_SLOT, 1) - 1).clamp(0, 9) as i32,
        );
        config.set("FdsBiosPath", m.text_at(ids::FDS_BIOS).to_string());
        config.set("StudyBoxBiosPath", m.text_at(ids::STUDY_BIOS).to_string());
        config.set("GameGenieBiosPath", m.text_at(ids::GG_BIOS).to_string());
        let vt_bios = m.text_at(ids::VT369_BIOS).trim();
        if !vt_bios.is_empty() && self.model.dirty_controls().contains(&ids::VT369_BIOS) {
            yukines_bridge::tools::read_vt369_bios(Path::new(vt_bios))
                .map_err(|error| error.to_string())?;
        }
        config.set("Vt369BiosPath", vt_bios);
        config.set("Vt03PaletteStyle", m.index_at(ids::VT03_PALETTE, 0));
        config.set(
            "Vt32RemoveBlueishCast",
            m.bool_at(ids::VT32_BLUE_CORRECTION, true),
        );
        config.set("Vt369SoundMode", m.index_at(ids::VT369_SOUND, 0));
        config.set("EnableGameGenie", m.bool_at(ids::GG_ENABLE, false));
        config.set(
            "FdsWriteProtected",
            m.bool_at(ids::FDS_WRITE_PROTECT, false),
        );

        let dirty = m.dirty_controls();
        if dirty.contains(&ids::PRESENTATION_SHADER) || dirty.contains(&ids::CUSTOM_SHADER) {
            let index = m.index_at(ids::PRESENTATION_SHADER, 0);
            let path = m.text_at(ids::CUSTOM_SHADER).trim();
            let count = self.shader_presets.len();
            let source = if let Some(name) = self.shader_presets.get(index) {
                ShaderSource::built_in(name)
            } else if index == count + 2 && self.shader_skin.is_some() {
                ShaderSource::Inherit
            } else if index > count + 1 || path.is_empty() {
                ShaderSource::None
            } else {
                let path = crate::skin::manager::config_path(&self.dir, &self.dir.join(path));
                if index == count {
                    ShaderSource::CustomWgsl(path)
                } else {
                    ShaderSource::RetroArch(path)
                }
            };
            config.set_shader_source(self.shader_skin.as_deref(), &source);
        }
        config.set("FilterMode", m.index_at(ids::FILTER, 0) as i32);
        config.set("SmoothFilter", m.bool_at(ids::SMOOTH, false));
        config.set("IntegerPixelSize", m.bool_at(ids::INTEGER_PIXEL, false));
        if !self.aspect_locked {
            config.set("AspectRatio", m.index_at(ids::ASPECT, 0) as i32);
        }
        config.set(
            "Rotation",
            ROTATION_DEGREES[m.index_at(ids::ROTATION, 0).min(3)] as i32,
        );
        config.set("FlipHorizontal", m.bool_at(ids::FLIP, false));
        config.set("VideoVSync", m.bool_at(ids::VSYNC, false));
        config.set("FullscreenIntegerScale", m.bool_at(ids::FS_INTEGER, false));
        config.set("FullscreenStretch", m.bool_at(ids::FS_STRETCH, false));
        config.set("OverscanCrop", m.bool_at(ids::CROP, false));
        for (id, key) in [
            (ids::CROP_TOP, "OverscanTop"),
            (ids::CROP_BOTTOM, "OverscanBottom"),
            (ids::CROP_LEFT, "OverscanLeft"),
            (ids::CROP_RIGHT, "OverscanRight"),
        ] {
            config.set(key, m.int_at(id, 0).clamp(0, 127) as i32);
        }
        config.set(
            "PaletteName",
            PALETTE_NAMES[m.index_at(ids::PALETTE, 0).min(PALETTE_NAMES.len() - 1)],
        );
        config.set("PaletteFile", m.text_at(ids::PALETTE_FILE).to_string());
        config.set("ShowFpsOsd", m.bool_at(ids::OSD_FPS, false));
        config.set("ShowInputOsd", m.bool_at(ids::OSD_INPUT, false));
        config.set(
            "UnlimitedSprites",
            m.bool_at(ids::UNLIMITED_SPRITES, false),
        );
        config.set(
            "OverclockScanlines",
            OVERCLOCK_LINES[m.index_at(ids::OVERCLOCK, 0).min(OVERCLOCK_LINES.len() - 1)] as i32,
        );
        config.set(
            "RecordResolution",
            [1, 2][m.index_at(ids::RECORD_RESOLUTION, 0).min(1)],
        );
        config.set("HideBackground", m.bool_at(ids::HIDE_BACKGROUND, false));
        config.set("HideSprites", m.bool_at(ids::HIDE_SPRITES, false));
        config.set(
            "Scale",
            [1, 2, 3, 4, 5, 6][m.index_at(ids::SCALE, 2).min(5)],
        );

        config.set("EnableAudio", m.bool_at(ids::ENABLE_AUDIO, true));
        config.set(
            "SampleRate",
            SAMPLE_RATES[m.index_at(ids::SAMPLE_RATE, 1).min(SAMPLE_RATES.len() - 1)] as i32,
        );
        config.set(
            "BufferFactor",
            BUFFER_VALUES[m.index_at(ids::BUFFER_FACTOR, 1).min(BUFFER_VALUES.len() - 1)],
        );
        let device = self.device_names();
        let device_index = m
            .index_at(ids::OUTPUT_DEVICE, 0)
            .min(device.len().saturating_sub(1));
        config.set(
            "OutputDeviceName",
            if device_index == 0 {
                String::new()
            } else {
                device[device_index].clone()
            },
        );
        config.set("AudioStereo", m.bool_at(ids::STEREO, false));

        // 12-channel mixer -> ChannelEnabled/ChannelVolumes plus the legacy
        // per-APU flags, exactly like `SettingsForm.ApplyAudioPage`.
        let mut channel_enabled = [true; 12];
        let mut channel_volumes = [100i32; 12];
        for channel in 0..12 {
            channel_enabled[channel] =
                m.bool_at(ids::CH_ENABLE_BASE + channel as u16, true);
            channel_volumes[channel] = m
                .int_at(ids::CH_VOLUME_BASE + channel as u16, 100)
                .clamp(0, 200) as i32;
        }
        config.set("ChannelEnabled", channel_enabled);
        config.set("ChannelVolumes", channel_volumes);
        config.set("EnablePulse1", channel_enabled[0]);
        config.set("EnablePulse2", channel_enabled[1]);
        config.set("EnableTriangle", channel_enabled[2]);
        config.set("EnableNoise", channel_enabled[3]);
        config.set("EnableDmc", channel_enabled[4]);
        config.set(
            "EnableExpansionAudio",
            channel_enabled[5..].iter().any(|on| *on),
        );
        config.set("SwapDutyCycles", m.bool_at(ids::SWAP_DUTY, false));
        config.set("ReverseDmcBits", m.bool_at(ids::REVERSE_DMC, false));
        config.set("EnableMic", m.bool_at(ids::ENABLE_MIC, false));

        config.set("ControllerMode", m.index_at(ids::CONTROLLER_MODE, 0) as i32);
        config.set(
            "Port1Device",
            PORT_DEVICES[m.index_at(ids::PORT1, 0).min(PORT_DEVICES.len() - 1)],
        );
        config.set(
            "Port2Device",
            PORT_DEVICES[m.index_at(ids::PORT2, 0).min(PORT_DEVICES.len() - 1)],
        );
        config.set(
            "AllowOppositeDirections",
            m.bool_at(ids::ALLOW_OPPOSITE, false),
        );
        config.set(
            "TurboPeriodFrames",
            m.int_at(ids::TURBO_PERIOD, 4).clamp(1, 120) as i32,
        );
        config.set("EnableJoystick", m.bool_at(ids::ENABLE_JOYSTICK, false));
        config.set("EnableJoystick2", m.bool_at(ids::ENABLE_JOYSTICK2, false));
        config.set(
            "JoystickDeadZone",
            (m.int_at(ids::DEAD_ZONE, 35).clamp(0, 100) as f64) / 100.0,
        );

        if !self.pending_shortcuts.is_empty() || !self.pending_joy.is_empty() {
            let mut keys = config.value("ShortcutKeys").clone();
            if !keys.is_object() {
                keys = serde_json::json!({});
            }
            let mut joy = config.value("ShortcutJoyButtons").clone();
            if !joy.is_object() {
                joy = serde_json::json!({});
            }
            if let Some(object) = keys.as_object_mut() {
                for (action, value) in &self.pending_shortcuts {
                    object.insert(action.clone(), serde_json::json!(value));
                }
            }
            if let Some(object) = joy.as_object_mut() {
                for (action, value) in &self.pending_joy {
                    object.insert(action.clone(), serde_json::json!(value));
                }
            }
            config.set("ShortcutKeys", keys);
            config.set("ShortcutJoyButtons", joy);
            self.pending_shortcuts.clear();
            self.pending_joy.clear();
        }
        self.config = config;
        self.model.mark_applied();
        let mut actions = vec![SessionAction::ApplyLive, SessionAction::ApplyVideo];
        if let Ok(palette) = palette(&self.config) {
            actions.insert(0, SessionAction::SetPalette(palette));
        }
        Ok(actions)
    }

    /// `Cancel`: back to the last applied snapshot (config was never touched by
    /// unapplied edits, so only the model and live preview need restoring).
    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.pending_shortcuts.clear();
        self.pending_joy.clear();
        self.model.rollback();
        let mut actions = Vec::new();
        if let Ok(palette) = palette(&self.config) {
            actions.push(SessionAction::SetPalette(palette));
        }
        actions.push(SessionAction::ApplyVideo);
        actions
    }

    pub fn palette_now(&self) -> Option<Palette> {
        palette(&self.config).ok()
    }

    pub fn config_dir(&self) -> &Path {
        &self.dir
    }

    /// Settings count actually bound to the model (used by `--probe-ui`).
    pub fn setting_count(&self) -> usize {
        self.model.len()
    }
}

fn define_shader_controls(
    model: &mut DialogModel, presets: &mut Vec<String>, source: ShaderSource,
) {
    let index = match &source {
        ShaderSource::CustomWgsl(_) => presets.len(),
        ShaderSource::RetroArch(_) => presets.len() + 1,
        ShaderSource::Inherit => presets.len() + 2,
        ShaderSource::None => 0,
        ShaderSource::BuiltIn(name) => presets.iter().position(|item| item == name)
            .unwrap_or_else(|| {
                presets.push(name.clone());
                presets.len() - 1
            }),
    };
    let path = match &source {
        ShaderSource::CustomWgsl(path) | ShaderSource::RetroArch(path) => path.to_string_lossy(),
        _ => "".into(),
    };
    model.define_index(ids::PRESENTATION_SHADER, index);
    model.define_text(ids::CUSTOM_SHADER, path);
}
