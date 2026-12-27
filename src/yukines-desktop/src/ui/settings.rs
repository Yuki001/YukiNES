//! Settings dialog: General / Video / Audio / Input / Shortcuts / RTA / Timer / About.
//! `OK` / `Cancel` / `Apply` semantics come from
//! [`DialogModel`]: `Apply` commits, `Cancel` returns to the last applied state.

use crate::app_session::palette;
use crate::audio_effects::PROFILES;
use crate::avi_recorder::AviCodec;
use crate::config::{Config, DataDirectory, ShaderSource};
use crate::i18n::{self, t, tf, LanguageInfo};
use crate::ui::dialogs::{footer, index_of, nearest_index, SessionAction};
use crate::ui::menus::{composite_label, palette_display_label};
use std::path::{Path, PathBuf};
use yukines_bridge::tools::{Palette, PALETTE_PRESETS};
use yukines_bridge::{ExpansionDevice, MouseKind};
use yukines_native_ui::sdl_input::gamepad_binding;
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogTabSpec, DialogValue,
};

pub const ASPECT_NAMES: [&str; 4] = ["1:1 (square)", "8:7 (NTSC)", "5:4", "11:8"];
pub const ROTATION_DEGREES: [i64; 4] = [0, 90, 180, 270];
pub const SLOW_SPEEDS: [u32; 4] = [125, 250, 500, 750];

pub fn speed_percent(permille: u32) -> String {
    format!("{}%", f64::from(permille) / 10.0)
}

pub const FF_SPEEDS: [i64; 9] = [0, 2, 3, 4, 5, 6, 8, 10, 16];
pub const OVERCLOCK_LINES: [i64; 10] = [0, 8, 16, 24, 32, 48, 64, 100, 200, 400];
pub const SAMPLE_RATES: [i64; 6] = [11025, 22050, 44100, 48000, 96000, 192000];
pub const BUFFER_LABELS: [&str; 4] = [
    "Low (25 ms)",
    "Normal (50 ms)",
    "High (100 ms)",
    "Very High (200 ms)",
];
pub const BUFFER_VALUES: [f64; 4] = [0.5, 1.0, 2.0, 4.0];

const AUDIO_FLAGS: [(u16, &str, bool); 6] = [
    (ids::REDUCE_DMC, "ReduceDmcPopping", false),
    (ids::SILENCE_TRIANGLE, "SilenceTriangleHighFreq", true),
    (ids::CLEAN_N163, "CleanN163", true),
    (ids::CROSSFEED, "AudioCrossfeed", false),
    (ids::REVERB, "AudioReverb", false),
    (ids::DYNAMIC_RATE, "DynamicRateControl", false),
];
const NSF_TIMING: [(u16, &str, &str, i64, i64); 3] = [
    (
        ids::NSF_DURATION,
        "NsfDurationSecs",
        "settings.audio.nsf_duration",
        180,
        3600,
    ),
    (
        ids::NSF_FADE,
        "NsfFadeSecs",
        "settings.audio.nsf_fade",
        5,
        60,
    ),
    (
        ids::NSF_SILENCE,
        "NsfSilenceSecs",
        "settings.audio.nsf_silence",
        5,
        60,
    ),
];
const EQ_BANDS: [(u16, &str, &str); 3] = [
    (ids::EQ_BASS, "EqBassDb", "settings.audio.bass"),
    (ids::EQ_MID, "EqMidDb", "settings.audio.mid"),
    (ids::EQ_TREBLE, "EqTrebleDb", "settings.audio.treble"),
];
const PLAYBACK_VOLUMES: [(u16, &str, &str, i64); 3] = [
    (
        ids::BACKGROUND_VOLUME,
        "BackgroundVolume",
        "settings.audio.background",
        100,
    ),
    (
        ids::FAST_VOLUME,
        "FastForwardVolume",
        "settings.audio.fast",
        0,
    ),
    (
        ids::SLOW_VOLUME,
        "SlowMotionVolume",
        "settings.audio.slow",
        100,
    ),
];
const VOLUME_STEPS: [i64; 5] = [0, 25, 50, 75, 100];

/// The last mixer row controls the native stereo EPSM output.
pub const AUDIO_CHANNEL_NAMES: [&str; 13] = [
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
    "EPSM (YMF288)",
];
pub const EPSM_CHANNEL: usize = AUDIO_CHANNEL_NAMES.len() - 1;
pub const PORT_DEVICES: [&str; 10] = [
    "StandardPad",
    "Zapper",
    "Arkanoid",
    "SuborMouse",
    "SuborMouse24",
    "SnesMouse",
    "SnesController",
    "NesController",
    "VirtualBoyController",
    "YuxingMouse",
];
pub const PORT_LABELS: [&str; 3] = [
    "Standard Pad",
    "Zapper (mouse light gun)",
    "Arkanoid Paddle (mouse)",
];

const GROUP_BASE: u16 = 8000;
const LABEL_BASE: u16 = 9000;
const SWATCH_SIDE: usize = 18;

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
    pub const LANGUAGE: u16 = 1025;
    pub const EPSM_ROM: u16 = 1026;
    pub const EPSM_BROWSE: u16 = 1027;
    pub const RUN_AHEAD: u16 = 1028;
    pub const FDS_AUTO_INSERT: u16 = 1029;
    pub const FDS_FAST_FORWARD: u16 = 1030;
    pub const HISTORY_SECONDS: u16 = 1031;
    pub const HISTORY_LIMIT: u16 = 1032;
    pub const DATA_KIND: u16 = 1033;
    pub const DATA_PATH: u16 = 1034;
    pub const DATA_BROWSE: u16 = 1035;
    pub const SLOW_SPEED: u16 = 1036;
    pub(super) const DATA_VALUE: u16 = 1040;

    pub const COMPOSITE_VIDEO: u16 = 1135;
    pub const COMPOSITE_MERGE: u16 = 1136;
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
    pub const COLOR_TUNING: u16 = 1139;
    pub const OSD_FPS: u16 = 1122;
    pub const OSD_INPUT: u16 = 1123;
    pub const OSD_FRAME: u16 = 1140;
    pub const OSD_LAG: u16 = 1141;
    pub const OSD_MOVIE_STATUS: u16 = 1142;
    pub const INPUT_HUD_PLAYERS: u16 = 1143;
    pub const CROSSHAIR: u16 = 1137;
    pub const UNLIMITED_SPRITES: u16 = 1124;
    pub const OVERCLOCK: u16 = 1125;
    pub const OVERCLOCK_BEFORE_NMI: u16 = 1138;
    pub const RECORD_RESOLUTION: u16 = 1126;
    pub const RECORD_CODEC: u16 = 1129;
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
    /// Mixer: enable checkbox + volume trackbar per channel.
    pub const CH_ENABLE_BASE: u16 = 1600;
    pub const CH_VOLUME_BASE: u16 = 1620;
    pub const EPSM_ENABLE: u16 = CH_ENABLE_BASE + super::EPSM_CHANNEL as u16;
    pub const EPSM_VOLUME: u16 = CH_VOLUME_BASE + super::EPSM_CHANNEL as u16;
    pub const AUDIO_ENABLE_ALL: u16 = 1700;
    pub const AUDIO_DISABLE_ALL: u16 = 1701;
    pub const AUDIO_RESET_VOLUMES: u16 = 1702;
    pub const AUDIO_VOLUME_HINT: u16 = 1703;
    pub const SWAP_DUTY: u16 = 1213;
    pub const REVERSE_DMC: u16 = 1214;
    pub const ENABLE_MIC: u16 = 1215;
    pub const REDUCE_DMC: u16 = 1216;
    pub const SILENCE_TRIANGLE: u16 = 1217;
    pub const CLEAN_N163: u16 = 1218;
    pub const AUDIO_PROFILE: u16 = 1219;
    pub const CROSSFEED: u16 = 1220;
    pub const REVERB: u16 = 1221;
    pub const EQ_BASS: u16 = 1222;
    pub const EQ_MID: u16 = 1223;
    pub const EQ_TREBLE: u16 = 1224;
    pub const BACKGROUND_VOLUME: u16 = 1225;
    pub const FAST_VOLUME: u16 = 1226;
    pub const DYNAMIC_RATE: u16 = 1227;
    pub const NSF_DURATION: u16 = 1228;
    pub const NSF_FADE: u16 = 1229;
    pub const NSF_SILENCE: u16 = 1230;
    pub const SLOW_VOLUME: u16 = 1231;

    pub const CONTROLLER_MODE: u16 = 1301;
    pub const PORT1: u16 = 1302;
    pub const PORT2: u16 = 1303;
    pub const ALLOW_OPPOSITE: u16 = 1304;
    pub const TURBO_PERIOD: u16 = 1305;
    pub const EXPANSION: u16 = 1306;
    pub const PERIPHERAL_GUIDE: u16 = 1307;
    pub const INPUT_CONFIG: u16 = 1309;
    pub const FOURSCORE_CONFIG: u16 = 1310;
    pub const ATTACHED_BASE: u16 = 1311;

    pub const SHORTCUT_KEY_BASE: u16 = 1800;
    pub const SHORTCUT_JOY_BASE: u16 = 1920;
    pub const SHORTCUT_CLEAR_BASE: u16 = 2040;
    pub const SHORTCUT_CLEAR_END: u16 =
        SHORTCUT_CLEAR_BASE + super::SHORTCUT_DEFAULTS.len() as u16 - 1;
    pub const HOTKEY_ENABLE: u16 = 1405;
    pub const BLOCK_HOTKEYS: u16 = 1407;
    pub const SHORTCUT_RESET: u16 = 1406;

    pub const ABOUT_TITLE: u16 = 1501;
    pub const ABOUT_VERSION: u16 = 1502;
    pub const ABOUT_LICENSE: u16 = 1503;
    pub const OPEN_LOG: u16 = 1504;
    pub const OPEN_FOLDER: u16 = 1505;
    pub const ABOUT_BUILD: u16 = 1506;

    /// Independent RTA / speedrun mode page.
    pub const RTA_ENABLE: u16 = 1507;
    pub const RTA_SHOW_LOGO: u16 = 1508;
    pub const RTA_SHOW_VERSION: u16 = 1509;
    pub const RTA_SHOW_ROM_CHECKSUM: u16 = 1510;
    pub const RTA_SHOW_REGION: u16 = 1511;
    pub const RTA_SHOW_MAPPER: u16 = 1512;
    pub const RTA_SHOW_INPUT: u16 = 1513;
    pub const RTA_TURBO_COLOR: u16 = 1514;
    pub const RTA_SHOW_FRAME: u16 = 1515;
    pub const RTA_SHOW_LAG: u16 = 1516;
    pub const RTA_SHOW_SPEED: u16 = 1517;
    pub const RTA_SHOW_MOVIE: u16 = 1518;
    pub const RTA_HUD_POSITION: u16 = 1519;
    pub const RTA_OPACITY: u16 = 1520;

    /// Built-in racing timer page (Phase 3).
    pub const TIMER_ENABLE: u16 = 2100;
    pub const TIMER_STYLE: u16 = 2101;
    pub const TIMER_FORMAT: u16 = 2102;
    pub const TIMER_METHOD: u16 = 2103;
    pub const TIMER_POSITION: u16 = 2104;
    pub const TIMER_OFFSET_X: u16 = 2105;
    pub const TIMER_OFFSET_Y: u16 = 2106;
    pub const TIMER_SCALE: u16 = 2107;
    pub const TIMER_BG_OPACITY: u16 = 2108;
    pub const TIMER_FIXED_HOURS: u16 = 2109;
    pub const TIMER_SHOW_MILLIS: u16 = 2110;
    pub const TIMER_SHOW_MODE_NAME: u16 = 2111;
    pub const TIMER_SHOW_STATE: u16 = 2112;
    pub const TIMER_SHOW_BG: u16 = 2113;
    pub const TIMER_SHOW_BORDER: u16 = 2114;
    pub const TIMER_SHOW_SHADOW: u16 = 2115;
    pub const TIMER_SHOW_END_SUMMARY: u16 = 2116;
    pub const TIMER_AUTO_START: u16 = 2117;
    pub const TIMER_RESET_PROTECTION: u16 = 2118;
    pub const TIMER_START_OFFSET_MS: u16 = 2119;
    pub const TIMER_COLOR_RESET: u16 = 2120;
    pub const TIMER_COLOR_IDLE: u16 = 2121;
    pub const TIMER_COLOR_COUNTDOWN: u16 = 2122;
    pub const TIMER_COLOR_RUNNING: u16 = 2123;
    pub const TIMER_COLOR_PAUSED: u16 = 2124;
    pub const TIMER_COLOR_FINISHED: u16 = 2125;
    pub const TIMER_COLOR_WARNING: u16 = 2126;
    pub const TIMER_COLOR_PB: u16 = 2127;
    pub const TIMER_SPLIT_PLAN_JSON: u16 = 2128;
    pub const TIMER_SPLIT_EXAMPLE: u16 = 2129;
    pub const TIMER_EXPORT_JSON: u16 = 2130;
    pub const TIMER_EXPORT_CSV: u16 = 2131;
    pub const TIMER_CLEAR_HISTORY: u16 = 2132;
    pub const TIMER_OPEN_MANAGER: u16 = 2133;
    pub const TIMER_SWATCH_BASE: u16 = 2140;

    pub fn timer_swatch(edit: u16) -> u16 {
        TIMER_SWATCH_BASE + (edit - TIMER_COLOR_IDLE)
    }
}

pub const TAB_GENERAL: usize = 0;
pub const TAB_VIDEO: usize = 1;
pub const TAB_AUDIO: usize = 2;
pub const TAB_INPUT: usize = 3;
pub const TAB_SHORTCUTS: usize = 4;
pub const TAB_RTA: usize = 5;
pub const TAB_TIMER: usize = 6;
pub const TAB_ABOUT: usize = 7;

/// Built-in screen-effect presets (mirrors `Shaders/*.display.wgsl`).
pub use crate::config::{CRT_SHADER, DEFAULT_SHADER};

/// Number of general actions before the per-slot save/load shortcuts.
pub const GENERAL_SHORTCUT_COUNT: usize = 35;
/// Save slots share the menu's 0..10 numbering (`StateSlot 0..=9`).
pub const SLOT_COUNT: usize = 10;

pub(super) const AVI_SHORTCUT: (&str, &str) = ("ToggleAviRecording", "Ctrl+R");
pub(super) const MOVIE_SHORTCUT: (&str, &str) = ("ToggleMovieRecording", "Ctrl+M");

/// Keyboard defaults shared by the binding rows and the input router.
/// Per-slot save/load actions follow the general actions:
/// `SaveStateSlot1..10` (`Shift+1..0`) then `LoadStateSlot1..10` (`Ctrl+1..0`).
pub const SHORTCUT_DEFAULTS: [(&str, &str); GENERAL_SHORTCUT_COUNT + 2 * SLOT_COUNT] = [
    ("Pause", "P"),
    ("FrameAdvance", "OemPeriod"),
    ("FastForwardToggle", "Oemtilde"),
    ("FastForwardHold", "Tab"),
    ("SlowMotionToggle", "None"),
    ("SlowMotionHold", "None"),
    ("RewindHold", "Back"),
    ("SoftReset", "R"),
    ("HardReset", "T"),
    ("SaveState", "F5"),
    ("LoadState", "F8"),
    ("Screenshot", "F9"),
    AVI_SHORTCUT,
    MOVIE_SHORTCUT,
    ("SlotNext", "PageUp"),
    ("SlotPrev", "PageDown"),
    ("Microphone", "M"),
    ("FdsNextSide", "None"),
    ("VsInsertCoin1", "None"),
    ("VsInsertCoin2", "None"),
    ("VsServiceButton", "None"),
    ("ToggleFrameCounter", "None"),
    ("ToggleLagCounter", "None"),
    ("ResetLagCounter", "None"),
    ("ToggleMovieReadOnly", "Q"),
    ("StopMovie", "F7"),
    ("TimerStartOrSplit", "D1"),
    ("TimerTogglePause", "D2"),
    ("TimerReset", "D3"),
    ("TimerUndoSplit", "D4"),
    ("TimerSkipSplit", "D5"),
    ("TimerFinish", "D6"),
    ("TimerToggleVisibility", "D7"),
    ("TimerVisualPause", "D8"),
    ("TimerCycleMode", "D9"),
    ("SaveStateSlot1", "Shift+D1"),
    ("SaveStateSlot2", "Shift+D2"),
    ("SaveStateSlot3", "Shift+D3"),
    ("SaveStateSlot4", "Shift+D4"),
    ("SaveStateSlot5", "Shift+D5"),
    ("SaveStateSlot6", "Shift+D6"),
    ("SaveStateSlot7", "Shift+D7"),
    ("SaveStateSlot8", "Shift+D8"),
    ("SaveStateSlot9", "Shift+D9"),
    ("SaveStateSlot10", "Shift+D0"),
    ("LoadStateSlot1", "Ctrl+D1"),
    ("LoadStateSlot2", "Ctrl+D2"),
    ("LoadStateSlot3", "Ctrl+D3"),
    ("LoadStateSlot4", "Ctrl+D4"),
    ("LoadStateSlot5", "Ctrl+D5"),
    ("LoadStateSlot6", "Ctrl+D6"),
    ("LoadStateSlot7", "Ctrl+D7"),
    ("LoadStateSlot8", "Ctrl+D8"),
    ("LoadStateSlot9", "Ctrl+D9"),
    ("LoadStateSlot10", "Ctrl+D0"),
];

/// Built-in presentation presets (`display.wgsl`, `Shaders/slangp/*.slangp`, `Shaders/*.display.wgsl`).
pub fn discover_shader_presets() -> Vec<String> {
    let mut presets = vec![DEFAULT_SHADER.to_string()];
    presets.extend(crate::config::BUILTIN_SLANGP_SHADERS.map(str::to_owned));
    let mut dirs = Vec::new();
    if let Ok(install) = crate::installation::Installation::current() {
        dirs.push(install.resources.join("Shaders"));
        dirs.extend(install.extra("Shaders"));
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
        DEFAULT_SHADER => t("common.none"),
        crate::config::SCANLINE_SHADER => t("option.shader.scanline"),
        crate::config::SCANLINE_DIFFUSION_SHADER => t("option.shader.scanline_diffusion"),
        CRT_SHADER => t("option.shader.crt"),
        crate::config::CRT_DIFFUSION_SHADER => t("option.shader.crt_diffusion"),
        crate::config::SCALE2X_SHADER => "Scale2x".to_string(),
        crate::config::HQ2X_SHADER => "hq2x".to_string(),
        crate::config::XBRZ_SHADER => "xBRZ".to_string(),
        other => other
            .strip_prefix("slangp/")
            .unwrap_or(other)
            .trim_end_matches(".slangp")
            .trim_end_matches(".display.wgsl")
            .trim_end_matches(".wgsl")
            .to_string(),
    }
}

pub fn audio_channel_label(index: usize) -> String {
    let key = match index {
        0 => "option.channel.pulse1",
        1 => "option.channel.pulse2",
        2 => "option.channel.triangle",
        3 => "option.channel.noise",
        4 => "option.channel.dmc",
        5 => "option.channel.fds",
        6 => "option.channel.mmc5",
        7 => "option.channel.vrc6",
        8 => "option.channel.vrc7",
        9 => "option.channel.namco163",
        10 => "option.channel.sunsoft5b",
        11 => "option.channel.studybox",
        EPSM_CHANNEL => "settings.audio.epsm",
        _ => {
            return AUDIO_CHANNEL_NAMES
                .get(index)
                .copied()
                .unwrap_or("")
                .to_string()
        }
    };
    t(key)
}

pub fn shortcut_action_label(action: &str) -> String {
    t(&format!("settings.shortcuts.action.{action}"))
}

fn aspect_labels() -> Vec<String> {
    vec![
        t("option.aspect.1_1_square"),
        t("option.aspect.8_7_ntsc"),
        t("option.aspect.5_4"),
        t("option.aspect.11_8"),
    ]
}

fn buffer_labels() -> Vec<String> {
    vec![
        t("option.buffer.low"),
        t("option.buffer.normal"),
        t("option.buffer.high"),
        t("option.buffer.very_high"),
    ]
}

fn port_labels() -> Vec<String> {
    vec![
        t("option.port.standard_pad"),
        t("option.port.zapper"),
        t("option.port.arkanoid"),
        t("option.port.subor_mouse"),
        t("option.port.subor_mouse24"),
        t("option.port.snes_mouse"),
        t("option.port.snes_controller"),
        t("option.port.nes_controller"),
        t("option.port.virtual_boy"),
        t("option.port.yuxing_mouse"),
    ]
}

/// Combo entries for the output device: localized `"Default"` plus enumerated devices.
pub fn device_items(devices: &[String]) -> Vec<String> {
    let default_label = t("common.default");
    let mut items = vec![default_label.clone()];
    for name in devices {
        if !name.is_empty() && name != "Default" && name != &default_label && !items.contains(name)
        {
            items.push(name.clone());
        }
    }
    items
}

/// Standard label column (DIP) so inputs line up cleanly without wasting width.
pub const LABEL_COLUMN_DIP: i32 = 140;
/// Compact label column (DIP) for BIOS paths, audio output, and right-side rows.
pub const LABEL_COLUMN_SM_DIP: i32 = 112;
/// Allow room for the checkbox and the full EPSM chip name in both columns.
pub const CHANNEL_LABEL_DIP: i32 = 120;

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
    fn alloc(&mut self) -> u16 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn row(&mut self, label: &str, control: DialogControlSpec) -> DialogLayoutSpec {
        let id = self.alloc();
        DialogLayoutSpec::row_w(self.width, DialogControlSpec::label(id, label), control)
    }

    fn row_w(&mut self, width: i32, label: &str, control: DialogControlSpec) -> DialogLayoutSpec {
        let id = self.alloc();
        DialogLayoutSpec::row_w(width, DialogControlSpec::label(id, label), control)
    }

    fn browse_row(
        &mut self,
        width: i32,
        label: &str,
        edit: DialogControlSpec,
        browse: DialogControlSpec,
    ) -> DialogLayoutSpec {
        let id = self.alloc();
        DialogLayoutSpec::hstack(
            6,
            vec![
                DialogLayoutSpec::Control(
                    DialogControlSpec::label(id, label)
                        .fixed()
                        .with_width(width),
                ),
                DialogLayoutSpec::Control(edit.expanding()),
                DialogLayoutSpec::Control(browse.fixed()),
            ],
        )
    }
}

pub fn validate_epsm_rom(path: &Path) -> Result<(), String> {
    yukines_bridge::tools::read_epsm_adpcm_rom(path)
        .map(|_| ())
        .map_err(|_| {
            tf(
                "settings.general.epsm_rom_invalid",
                &[("path", &path.to_string_lossy())],
            )
        })
}

/// Live connections are read-only. Pending changes in the device combos
/// only affect this summary once the core has actually reconnected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttachedDevices {
    pub mice: [Option<MouseKind>; 2],
    pub keyboard: Option<ExpansionDevice>,
    pub passthrough: bool,
}

impl AttachedDevices {
    pub fn active(media: &crate::app_session::MediaStatus, passthrough: bool) -> Self {
        Self {
            mice: media.mouse_ports,
            keyboard: media.keyboard_device,
            passthrough,
        }
    }

    pub fn values(self) -> [String; 4] {
        let mouse = |port| {
            t(match port {
                None => "common.none",
                Some(MouseKind::Subor) => "option.port.subor_mouse",
                Some(MouseKind::Subor24) => "option.port.subor_mouse24",
                Some(MouseKind::Snes) => "option.port.snes_mouse",
                Some(MouseKind::Yuxing) => "option.port.yuxing_mouse",
                Some(MouseKind::SuborPs2) => "settings.input.subor_ps2",
                Some(MouseKind::BbkPs2) => "settings.input.bbk_ps2",
            })
        };
        let keyboard = match self.keyboard {
            Some(ExpansionDevice::Um6578Keyboard) => "settings.input.um_keyboard",
            Some(ExpansionDevice::SuborKeyboard) if self.mice[1] == Some(MouseKind::BbkPs2) => {
                "settings.input.bbk_keyboard"
            }
            Some(device) => crate::config::EXPANSION_DEVICES
                .iter()
                .find(|(_, candidate, _)| *candidate == device)
                .map_or("common.none", |(_, _, name)| *name),
            None => "common.none",
        };
        let mode = match (self.keyboard, self.passthrough) {
            (None, _) => "common.none",
            (_, true) => "settings.input.passthrough",
            (_, false) => "settings.input.shortcuts",
        };
        [
            mouse(self.mice[0]),
            mouse(self.mice[1]),
            t(keyboard),
            t(mode),
        ]
    }
}

/// Editable settings snapshot + model.
pub struct SettingsState {
    pub config: Config,
    pub model: DialogModel,
    pub aspect_locked: bool,
    pub media_stem: Option<String>,
    pub attached: AttachedDevices,
    pub dir: PathBuf,
    /// SDL playback device names (without the leading `"Default"` entry).
    pub devices: Vec<String>,
    /// Discovered `*.display.wgsl` presets for the `Screen effect` combo.
    pub shader_presets: Vec<String>,
    shader_skin: Option<String>,
    /// Available UI languages discovered from `Locales/*.json`.
    pub languages: Vec<LanguageInfo>,
}

fn palette_names() -> impl Iterator<Item = &'static str> {
    PALETTE_PRESETS
        .iter()
        .map(|preset| preset.name)
        .chain(["From File"])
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
            nearest_index(&FF_SPEEDS, i64::from(config.fast_forward_speed())),
        );
        model.define_index(
            ids::SLOW_SPEED,
            SLOW_SPEEDS
                .iter()
                .position(|&v| v == config.slow_speed_permille())
                .unwrap_or(SLOW_SPEEDS.len()),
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
        model.define_index(ids::DATA_KIND, 0);
        model.define_text(ids::DATA_PATH, DataDirectory::Battery.configured(config));
        for (index, folder) in DataDirectory::ALL.into_iter().enumerate() {
            model.define_text(ids::DATA_VALUE + index as u16, folder.configured(config));
        }
        model.define_text(ids::FDS_BIOS, config.text("FdsBiosPath", ""));
        model.define_text(ids::STUDY_BIOS, config.text("StudyBoxBiosPath", ""));
        model.define_text(ids::GG_BIOS, config.text("GameGenieBiosPath", ""));
        model.define_bool(ids::GG_ENABLE, flag("EnableGameGenie", false));
        model.define_bool(ids::FDS_WRITE_PROTECT, flag("FdsWriteProtected", false));
        model.define_bool(ids::FDS_AUTO_INSERT, flag("FdsAutoInsertDisk", false));
        model.define_bool(ids::FDS_FAST_FORWARD, flag("FdsFastForwardOnLoad", false));
        model.define_index(
            ids::RUN_AHEAD,
            nearest_index(&[0, 1, 2, 3, 4], int("RunAheadFrames", 0)),
        );
        model.define_index(
            ids::HISTORY_SECONDS,
            nearest_index(&crate::history::DURATIONS, int("HistorySeconds", 300)),
        );
        model.define_index(
            ids::HISTORY_LIMIT,
            nearest_index(&crate::history::LIMITS, int("HistoryMemoryMiB", 16)),
        );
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
        model.define_text(ids::EPSM_ROM, config.text("EpsmAdpcmRomPath", ""));
        let languages = i18n::available_languages();
        let active_lang = {
            let configured = config.text("Language", "").trim();
            if configured.is_empty() {
                i18n::current_code()
            } else {
                configured.to_string()
            }
        };
        let lang_index = languages
            .iter()
            .position(|lang| lang.code.eq_ignore_ascii_case(&active_lang))
            .unwrap_or(0);
        model.define_index(ids::LANGUAGE, lang_index);

        // --- Video -------------------------------------------------------
        model.define_index(
            ids::COMPOSITE_VIDEO,
            index_of(
                &crate::ui::menus::ids::COMPOSITE_MODES,
                &config.text("CompositeVideo", "Off"),
            ),
        );
        model.define_bool(ids::COMPOSITE_MERGE, flag("CompositeMergeFields", false));
        let mut shader_presets = discover_shader_presets();
        define_shader_controls(
            &mut model,
            &mut shader_presets,
            config.effective_shader(None),
        );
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
            palette_names()
                .position(|name| name == config.text("PaletteName", "Default"))
                .unwrap_or_default(),
        );
        model.define_text(ids::PALETTE_FILE, config.text("PaletteFile", ""));
        model.define_bool(ids::OSD_FPS, flag("ShowFpsOsd", false));
        model.define_bool(ids::OSD_INPUT, flag("ShowInputOsd", false));
        model.define_bool(ids::OSD_FRAME, flag("ShowFrameCounterOsd", false));
        model.define_bool(ids::OSD_LAG, flag("ShowLagCounterOsd", false));
        model.define_bool(ids::OSD_MOVIE_STATUS, flag("ShowMovieStatusOsd", false));
        model.define_index(
            ids::INPUT_HUD_PLAYERS,
            (int("InputHudPlayers", 1).clamp(1, 4) - 1) as usize,
        );
        model.define_index(ids::CROSSHAIR, config.crosshair_style() as usize);
        model.define_index(ids::UNLIMITED_SPRITES, config.sprite_limit());
        model.define_index(
            ids::OVERCLOCK_BEFORE_NMI,
            nearest_index(&OVERCLOCK_LINES, int("OverclockBeforeNmi", 0)),
        );
        model.define_index(
            ids::OVERCLOCK,
            nearest_index(&OVERCLOCK_LINES, int("OverclockScanlines", 0)),
        );
        model.define_index(
            ids::RECORD_RESOLUTION,
            nearest_index(&[1, 2], int("RecordResolution", 1)),
        );
        model.define_index(ids::RECORD_CODEC, AviCodec::config_index(config));
        model.define_bool(ids::HIDE_BACKGROUND, flag("HideBackground", false));
        model.define_bool(ids::HIDE_SPRITES, flag("HideSprites", false));
        model.define_index(
            ids::SCALE,
            nearest_index(&[1, 2, 3, 4, 5, 6], int("Scale", 3)),
        );

        // --- RTA / speedrun mode -----------------------------------------
        model.define_bool(ids::RTA_ENABLE, flag("RtaMode", false));
        model.define_bool(ids::RTA_SHOW_LOGO, flag("RtaShowLogo", true));
        model.define_bool(ids::RTA_SHOW_VERSION, flag("RtaShowVersion", true));
        model.define_bool(ids::RTA_SHOW_ROM_CHECKSUM, flag("RtaShowRomChecksum", true));
        model.define_bool(ids::RTA_SHOW_REGION, flag("RtaShowRegion", true));
        model.define_bool(ids::RTA_SHOW_MAPPER, flag("RtaShowMapper", true));
        model.define_bool(ids::RTA_SHOW_INPUT, flag("RtaShowInput", true));
        model.define_bool(ids::RTA_TURBO_COLOR, flag("RtaTurboColor", true));
        model.define_bool(ids::RTA_SHOW_FRAME, flag("RtaShowFrame", true));
        model.define_bool(ids::RTA_SHOW_LAG, flag("RtaShowLag", true));
        model.define_bool(ids::RTA_SHOW_SPEED, flag("RtaShowSpeed", true));
        model.define_bool(ids::RTA_SHOW_MOVIE, flag("RtaShowMovie", true));
        model.define_index(ids::RTA_HUD_POSITION, int("RtaHudPosition", 0).clamp(0, 3) as usize);
        model.define_int(ids::RTA_OPACITY, int("RtaOpacity", 100).clamp(20, 100));

        // --- Built-in racing timer ----------------------------------------
        {
            let tc = crate::rta::timer_config::TimerConfig::from_config(config);
            model.define_bool(ids::TIMER_ENABLE, tc.enabled);
            model.define_index(ids::TIMER_STYLE, tc.style.index() as usize);
            model.define_index(ids::TIMER_FORMAT, tc.format.index() as usize);
            model.define_index(
                ids::TIMER_METHOD,
                usize::from(tc.timing_method == crate::rta::timer_commands::TimingMethod::EmulationTime),
            );
            model.define_index(ids::TIMER_POSITION, tc.position.index() as usize);
            model.define_int(ids::TIMER_OFFSET_X, i64::from(tc.offset_x));
            model.define_int(ids::TIMER_OFFSET_Y, i64::from(tc.offset_y));
            model.define_int(ids::TIMER_SCALE, i64::from(tc.scale_percent));
            model.define_int(ids::TIMER_BG_OPACITY, i64::from(tc.background_opacity));
            model.define_bool(ids::TIMER_FIXED_HOURS, tc.fixed_hours);
            model.define_bool(ids::TIMER_SHOW_MILLIS, tc.show_millis);
            model.define_bool(ids::TIMER_SHOW_MODE_NAME, tc.show_mode_name);
            model.define_bool(ids::TIMER_SHOW_STATE, tc.show_state);
            model.define_bool(ids::TIMER_SHOW_BG, tc.show_background);
            model.define_bool(ids::TIMER_SHOW_BORDER, tc.show_border);
            model.define_bool(ids::TIMER_SHOW_SHADOW, tc.show_shadow);
            model.define_bool(ids::TIMER_SHOW_END_SUMMARY, tc.show_end_summary);
            model.define_index(ids::TIMER_AUTO_START, tc.auto_start.index() as usize);
            model.define_index(ids::TIMER_RESET_PROTECTION, tc.reset_protection.index() as usize);
            model.define_int(ids::TIMER_START_OFFSET_MS, tc.start_offset_ms);
            model.define_text(
                ids::TIMER_COLOR_IDLE,
                crate::rta::timer_config::TimerColors::to_hex(tc.colors.idle),
            );
            model.define_text(ids::TIMER_COLOR_COUNTDOWN, crate::rta::timer_config::TimerColors::to_hex(tc.colors.countdown));
            model.define_text(ids::TIMER_COLOR_RUNNING, crate::rta::timer_config::TimerColors::to_hex(tc.colors.running));
            model.define_text(ids::TIMER_COLOR_PAUSED, crate::rta::timer_config::TimerColors::to_hex(tc.colors.paused));
            model.define_text(ids::TIMER_COLOR_FINISHED, crate::rta::timer_config::TimerColors::to_hex(tc.colors.finished));
            model.define_text(ids::TIMER_COLOR_WARNING, crate::rta::timer_config::TimerColors::to_hex(tc.colors.warning));
            model.define_text(ids::TIMER_COLOR_PB, crate::rta::timer_config::TimerColors::to_hex(tc.colors.personal_best));
            model.define_text(
                ids::TIMER_SPLIT_PLAN_JSON,
                config.text("RtaTimerSplitPlanJson", ""),
            );
        }

        // --- Audio -------------------------------------------------------
        model.define_bool(ids::ENABLE_AUDIO, flag("EnableAudio", true));
        model.define_index(
            ids::SAMPLE_RATE,
            nearest_index(&SAMPLE_RATES, int("SampleRate", 48000)),
        );
        let buffer = config.number("BufferFactor", 1.0);
        model.define_index(ids::BUFFER_FACTOR, index_of(&BUFFER_VALUES, &buffer));
        model.define_bool(ids::EPSM_ENABLE, config.epsm_enabled());
        model.define_int(ids::EPSM_VOLUME, i64::from(config.epsm_volume()));
        let volumes = config.live().channel_volumes;
        let channel_enabled = config.mixer_enabled();
        for channel in 0..12 {
            model.define_bool(
                ids::CH_ENABLE_BASE + channel as u16,
                channel_enabled[channel],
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
        for (id, key, default) in AUDIO_FLAGS {
            model.define_bool(id, flag(key, default));
        }
        for (id, key, _, default, max) in NSF_TIMING {
            model.define_int(id, int(key, default as i32).clamp(0, max));
        }
        let profile = int("AudioProfile", 0) as usize;
        model.define_index(
            ids::AUDIO_PROFILE,
            if profile < PROFILES.len() { profile } else { 0 },
        );
        for (id, key, _) in EQ_BANDS {
            model.define_index(id, (int(key, 0).clamp(-12, 12) + 12) as usize);
        }
        for (id, key, _, default) in PLAYBACK_VOLUMES {
            model.define_index(id, nearest_index(&VOLUME_STEPS, int(key, default as i32)));
        }
        model.define_bool(ids::ENABLE_MIC, flag("EnableMic", false));

        // --- Input -------------------------------------------------------
        model.define_index(
            ids::CONTROLLER_MODE,
            nearest_index(&[0, 1, 2, 3], int("ControllerMode", 0)),
        );
        model.define_index(
            ids::PORT1,
            index_of(&PORT_DEVICES, &config.text("Port1Device", "StandardPad")),
        );
        model.define_index(
            ids::PORT2,
            index_of(&PORT_DEVICES, &config.text("Port2Device", "StandardPad")),
        );
        model.define_index(
            ids::EXPANSION,
            crate::config::EXPANSION_DEVICES
                .iter()
                .position(|(name, _, _)| *name == config.text("ExpansionDevice", "Auto"))
                .unwrap_or_default(),
        );
        model.define_bool(ids::ALLOW_OPPOSITE, flag("AllowOppositeDirections", false));
        model.define_int(ids::TURBO_PERIOD, int("TurboPeriodFrames", 4));

        // --- Shortcuts ---------------------------------------------------
        for (index, (action, default)) in SHORTCUT_DEFAULTS.into_iter().enumerate() {
            let key = crate::input::shortcut_binding(config, action, default);
            model.define_text(ids::SHORTCUT_KEY_BASE + index as u16, key);
            model.define_int(
                ids::SHORTCUT_JOY_BASE + index as u16,
                config.shortcut_button(action).map_or(-1, i64::from),
            );
        }
        model.define_int(
            ids::HOTKEY_ENABLE,
            config.hotkey_enable().map_or(-1, i64::from),
        );
        model.define_bool(ids::BLOCK_HOTKEYS, config.flag("BlockHotkeyButtons", true));
        Self {
            config: config.clone(),
            model,
            aspect_locked,
            media_stem,
            dir: dir.into(),
            devices,
            shader_presets,
            shader_skin: None,
            languages,
            attached: AttachedDevices::default(),
        }
    }

    /// Combo labels for the `Screen effect` presets.
    pub fn shader_items(&self) -> Vec<String> {
        self.shader_presets
            .iter()
            .map(|name| shader_label(name))
            .chain([t("option.shader.custom_wgsl"), t("option.shader.retroarch")])
            .chain(
                self.shader_skin
                    .as_ref()
                    .map(|_| t("option.shader.inherit")),
            )
            .collect()
    }

    pub fn edit_shader_file(&mut self, path: Option<&Path>, slang: bool) {
        let index = path.map_or(0, |_| self.shader_presets.len() + usize::from(slang));
        let text = path.map_or_else(String::new, |path| {
            crate::skin::manager::config_path(&self.dir, &self.dir.join(path))
                .to_string_lossy()
                .into_owned()
        });
        self.model
            .set(ids::PRESENTATION_SHADER, DialogValue::Index(index));
        self.model.set(ids::CUSTOM_SHADER, DialogValue::Text(text));
    }

    pub fn browsing_slang(&self) -> bool {
        self.model.index_at(ids::PRESENTATION_SHADER, 0) != self.shader_presets.len()
    }

    pub fn edit_skin_shader(&mut self, id: String) {
        define_shader_controls(
            &mut self.model,
            &mut self.shader_presets,
            self.config.skin_shader_source(&id),
        );
        self.shader_skin = Some(id);
    }

    /// Combo entries: `"Default"` followed by the enumerated playback devices.
    pub fn device_names(&self) -> Vec<String> {
        device_items(&self.devices)
    }

    pub fn is_dirty(&self) -> bool {
        self.model.is_dirty()
    }

    pub fn show_timer_swatches(&self, dialog: &yukines_native_ui::host::Dialog) {
        for edit in ids::TIMER_COLOR_IDLE..=ids::TIMER_COLOR_PB {
            self.show_timer_swatch(dialog, edit);
        }
    }

    /// Refresh the read-only sample without rewriting the edit or moving its caret.
    pub fn show_timer_swatch(&self, dialog: &yukines_native_ui::host::Dialog, edit: u16) {
        use crate::rta::timer_config::TimerColors;
        if !(ids::TIMER_COLOR_IDLE..=ids::TIMER_COLOR_PB).contains(&edit) {
            return;
        }
        let Some(color) = TimerColors::parse_hex(self.model.text_at(edit)) else {
            // Keep the previous sample while a hex value is incomplete.
            return;
        };
        let mut pixels = [[126, 126, 126, 255]; SWATCH_SIDE * SWATCH_SIDE];
        for row in pixels.chunks_exact_mut(SWATCH_SIDE).take(SWATCH_SIDE - 1).skip(1) {
            row[1..SWATCH_SIDE - 1].fill(color);
        }
        dialog.set_frame_preview(
            ids::timer_swatch(edit),
            (SWATCH_SIDE as u32, SWATCH_SIDE as u32),
            pixels.as_flattened(),
        );
    }

    pub fn reset_timer_colors(&mut self) {
        use crate::rta::timer_config::TimerColors;
        let d = TimerColors::default();
        self.model.set_text(ids::TIMER_COLOR_IDLE, TimerColors::to_hex(d.idle));
        self.model.set_text(ids::TIMER_COLOR_COUNTDOWN, TimerColors::to_hex(d.countdown));
        self.model.set_text(ids::TIMER_COLOR_RUNNING, TimerColors::to_hex(d.running));
        self.model.set_text(ids::TIMER_COLOR_PAUSED, TimerColors::to_hex(d.paused));
        self.model.set_text(ids::TIMER_COLOR_FINISHED, TimerColors::to_hex(d.finished));
        self.model.set_text(ids::TIMER_COLOR_WARNING, TimerColors::to_hex(d.warning));
        self.model.set_text(ids::TIMER_COLOR_PB, TimerColors::to_hex(d.personal_best));
    }

    pub fn load_split_example(&mut self) {
        let json = crate::rta::splits::SplitPlan::mega_man_example().to_json();
        self.model
            .set_text(ids::TIMER_SPLIT_PLAN_JSON, json.replace('\n', " "));
    }

    pub fn enable_all_channels(&mut self) {
        self.set_all_channels(true);
    }

    pub fn disable_all_channels(&mut self) {
        self.set_all_channels(false);
    }

    fn set_all_channels(&mut self, enabled: bool) {
        for id in ids::CH_ENABLE_BASE..=ids::EPSM_ENABLE {
            self.model.set_bool(id, enabled);
        }
    }

    /// Reset gains to the hardware reference without changing mute states.
    pub fn reset_channel_volumes(&mut self) {
        for id in ids::CH_VOLUME_BASE..=ids::EPSM_VOLUME {
            self.model.set_int(id, 100);
        }
    }

    pub fn clear_shortcut(&mut self, button: u16) {
        if (ids::SHORTCUT_CLEAR_BASE..=ids::SHORTCUT_CLEAR_END).contains(&button) {
            let index = button - ids::SHORTCUT_CLEAR_BASE;
            self.model.set_text(ids::SHORTCUT_KEY_BASE + index, "None");
        }
    }

    /// Restore the built-in shortcuts and disable the modifier.
    pub fn reset_shortcuts(&mut self) {
        self.model.set_int(ids::HOTKEY_ENABLE, -1);
        self.model.set_bool(ids::BLOCK_HOTKEYS, true);
        for (index, (_, default)) in SHORTCUT_DEFAULTS.into_iter().enumerate() {
            self.model
                .set_text(ids::SHORTCUT_KEY_BASE + index as u16, default);
            self.model
                .set_int(ids::SHORTCUT_JOY_BASE + index as u16, -1);
        }
    }

    pub fn spec(&self) -> DialogSpec {
        DialogSpec {
            title: self.media_stem.as_ref().map_or_else(
                || t("settings.title"),
                |stem| tf("settings.profile_title", &[("stem", stem)]),
            ),
            width_dip: 900,
            height_dip: 0,
            tabs: vec![
                DialogTabSpec {
                    title: t("settings.tab.general"),
                    layout: self.general_page(),
                },
                DialogTabSpec {
                    title: t("settings.tab.video"),
                    layout: self.video_page(),
                },
                DialogTabSpec {
                    title: t("settings.tab.audio"),
                    layout: self.audio_page(),
                },
                DialogTabSpec {
                    title: t("settings.tab.input"),
                    layout: self.input_page(),
                },
                DialogTabSpec {
                    title: t("settings.tab.shortcuts"),
                    layout: self.shortcuts_page(),
                },
                DialogTabSpec {
                    title: t("settings.tab.rta"),
                    layout: self.rta_page(),
                },
                DialogTabSpec {
                    title: t("settings.tab.timer"),
                    layout: self.timer_page(),
                },
                DialogTabSpec {
                    title: t("settings.tab.about"),
                    layout: self.about_page(),
                },
            ],
            footer_buttons: footer(),
        }
    }

    /// Independent RTA / speedrun HUD page. RTA overrides these OSD flags only
    /// while enabled; turning it off restores every legacy display setting.
    fn rta_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        let positions = [
            t("settings.rta.position.top_left"),
            t("settings.rta.position.top_right"),
            t("settings.rta.position.bottom_left"),
            t("settings.rta.position.bottom_right"),
        ];
        DialogLayoutSpec::vstack(
            10,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::hint(
                    GROUP_BASE + 60,
                    t("settings.rta.group_mode"),
                )),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::RTA_ENABLE,
                            t("settings.rta.enable"),
                            m.bool_at(ids::RTA_ENABLE, false),
                        )),
                            DialogLayoutSpec::hstack(
                                10,
                                vec![
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_LOGO,
                                        t("settings.rta.show_logo"),
                                        m.bool_at(ids::RTA_SHOW_LOGO, true),
                                    )),
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_VERSION,
                                        t("settings.rta.show_version"),
                                        m.bool_at(ids::RTA_SHOW_VERSION, true),
                                    )),
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_ROM_CHECKSUM,
                                        t("settings.rta.show_rom_checksum"),
                                        m.bool_at(ids::RTA_SHOW_ROM_CHECKSUM, true),
                                    )),
                                ],
                            ),
                            DialogLayoutSpec::hstack(
                                10,
                                vec![
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_REGION,
                                        t("settings.rta.show_region"),
                                        m.bool_at(ids::RTA_SHOW_REGION, true),
                                    )),
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_MAPPER,
                                        t("settings.rta.show_mapper"),
                                        m.bool_at(ids::RTA_SHOW_MAPPER, true),
                                    )),
                                ],
                            ),
                    ],
                ),
                DialogLayoutSpec::group(
                    GROUP_BASE + 62,
                    t("settings.rta.group_hud"),
                    DialogLayoutSpec::vstack(
                        6,
                        vec![
                            DialogLayoutSpec::hstack(
                                10,
                                vec![
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_INPUT,
                                        t("settings.rta.show_input"),
                                        m.bool_at(ids::RTA_SHOW_INPUT, true),
                                    )),
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_TURBO_COLOR,
                                        t("settings.rta.turbo_color"),
                                        m.bool_at(ids::RTA_TURBO_COLOR, true),
                                    )),
                                ],
                            ),
                            DialogLayoutSpec::hstack(
                                10,
                                vec![
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_FRAME,
                                        t("settings.rta.show_frame"),
                                        m.bool_at(ids::RTA_SHOW_FRAME, true),
                                    )),
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_LAG,
                                        t("settings.rta.show_lag"),
                                        m.bool_at(ids::RTA_SHOW_LAG, true),
                                    )),
                                ],
                            ),
                            DialogLayoutSpec::hstack(
                                10,
                                vec![
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_SPEED,
                                        t("settings.rta.show_speed"),
                                        m.bool_at(ids::RTA_SHOW_SPEED, true),
                                    )),
                                    DialogLayoutSpec::Control(DialogControlSpec::check(
                                        ids::RTA_SHOW_MOVIE,
                                        t("settings.rta.show_movie"),
                                        m.bool_at(ids::RTA_SHOW_MOVIE, true),
                                    )),
                                ],
                            ),
                            labels.row_w(
                                180,
                                &t("settings.rta.position"),
                                DialogControlSpec::combo(
                                    ids::RTA_HUD_POSITION,
                                    positions.to_vec(),
                                    m.index_at(ids::RTA_HUD_POSITION, 0),
                                    200,
                                ),
                            ),
                            labels.row_w(
                                180,
                                &t("settings.rta.opacity"),
                                DialogControlSpec::spin(
                                    ids::RTA_OPACITY,
                                    m.int_at(ids::RTA_OPACITY, 100),
                                    20,
                                    100,
                                )
                                .with_width(120),
                            ),
                        ],
                    ),
                ),
                DialogLayoutSpec::Control(DialogControlSpec::hint(
                    labels.alloc(),
                    t("settings.rta.hint"),
                )),
            ],
        )
    }

    /// Built-in racing timer settings (Phase 3), independent of `RtaMode`.
    fn timer_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        let combo = |items: Vec<String>| items;
        let styles = combo([
            t("settings.timer.style.classic"),
            t("settings.timer.style.compact"),
            t("settings.timer.style.frame"),
            t("settings.timer.style.advanced"),
        ]
        .to_vec());
        let formats = vec![
            "HH:MM:SS.mmm".into(),
            "HH:MM:SS.cc".into(),
            "HH:MM:SS".into(),
            "MM:SS.mmm".into(),
            "MM:SS.cc".into(),
            t("settings.timer.style.frame"),
        ];
        let methods = combo([t("settings.timer.method.real"), t("settings.timer.method.emulation")].to_vec());
        let positions = combo([
            t("settings.timer.pos.tl"),
            t("settings.timer.pos.tc"),
            t("settings.timer.pos.tr"),
            t("settings.timer.pos.ml"),
            t("settings.timer.pos.c"),
            t("settings.timer.pos.mr"),
            t("settings.timer.pos.bl"),
            t("settings.timer.pos.bc"),
            t("settings.timer.pos.br"),
        ]
        .to_vec());
        let auto_starts = combo([
            t("settings.timer.auto.manual"),
            t("settings.timer.auto.rom_loaded"),
            t("settings.timer.auto.power_on"),
            t("settings.timer.auto.reset"),
            t("settings.timer.auto.first_input"),
        ]
        .to_vec());
        let reset_modes = combo([
            t("settings.timer.reset.immediate"),
            t("settings.timer.reset.long_press"),
            t("settings.timer.reset.confirm"),
        ]
        .to_vec());

        let general = DialogLayoutSpec::group(
            GROUP_BASE + 70,
            t("settings.timer.group.general"),
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::TIMER_ENABLE,
                        t("settings.timer.enable"),
                        m.bool_at(ids::TIMER_ENABLE, false),
                    )),
                    labels.row_w(
                        180,
                        &t("settings.timer.auto_start"),
                        DialogControlSpec::combo(ids::TIMER_AUTO_START, auto_starts, m.index_at(ids::TIMER_AUTO_START, 0), 220),
                    ),
                    labels.row_w(
                        180,
                        &t("settings.timer.reset_protection"),
                        DialogControlSpec::combo(ids::TIMER_RESET_PROTECTION, reset_modes, m.index_at(ids::TIMER_RESET_PROTECTION, 0), 220),
                    ),
                    labels.row_w(
                        180,
                        &t("settings.timer.start_offset"),
                        DialogControlSpec::spin(ids::TIMER_START_OFFSET_MS, m.int_at(ids::TIMER_START_OFFSET_MS, 0), -600_000, 600_000).with_width(130),
                    ),
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::TIMER_SHOW_END_SUMMARY,
                        t("settings.timer.show_end_summary"),
                        m.bool_at(ids::TIMER_SHOW_END_SUMMARY, true),
                    )),
                ],
            ),
        );
        let format = DialogLayoutSpec::group(
            GROUP_BASE + 71,
            t("settings.timer.group.format"),
            DialogLayoutSpec::vstack(
                6,
                vec![
                    labels.row_w(
                        180,
                        &t("settings.timer.method"),
                        DialogControlSpec::combo(ids::TIMER_METHOD, methods, m.index_at(ids::TIMER_METHOD, 0), 220),
                    ),
                    labels.row_w(
                        180,
                        &t("settings.timer.style"),
                        DialogControlSpec::combo(ids::TIMER_STYLE, styles, m.index_at(ids::TIMER_STYLE, 0), 220),
                    ),
                    labels.row_w(
                        180,
                        &t("settings.timer.format"),
                        DialogControlSpec::combo(ids::TIMER_FORMAT, formats, m.index_at(ids::TIMER_FORMAT, 0), 220),
                    ),
                    DialogLayoutSpec::hstack(
                        10,
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::check(
                                ids::TIMER_FIXED_HOURS,
                                t("settings.timer.fixed_hours"),
                                m.bool_at(ids::TIMER_FIXED_HOURS, false),
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::check(
                                ids::TIMER_SHOW_MILLIS,
                                t("settings.timer.show_millis"),
                                m.bool_at(ids::TIMER_SHOW_MILLIS, true),
                            )),
                        ],
                    ),
                    DialogLayoutSpec::hstack(
                        10,
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::check(
                                ids::TIMER_SHOW_MODE_NAME,
                                t("settings.timer.show_mode_name"),
                                m.bool_at(ids::TIMER_SHOW_MODE_NAME, false),
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::check(
                                ids::TIMER_SHOW_STATE,
                                t("settings.timer.show_state"),
                                m.bool_at(ids::TIMER_SHOW_STATE, false),
                            )),
                        ],
                    ),
                ],
            ),
        );
        let appearance = DialogLayoutSpec::group(
            GROUP_BASE + 72,
            t("settings.timer.group.appearance"),
            DialogLayoutSpec::vstack(
                6,
                vec![
                    labels.row_w(
                        180,
                        &t("settings.timer.position"),
                        DialogControlSpec::combo(ids::TIMER_POSITION, positions, m.index_at(ids::TIMER_POSITION, 2), 220),
                    ),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            labels.row_w(
                                120,
                                &t("settings.timer.offset_x"),
                                DialogControlSpec::spin(ids::TIMER_OFFSET_X, m.int_at(ids::TIMER_OFFSET_X, 0), -2000, 2000).with_width(100),
                            ),
                            labels.row_w(
                                120,
                                &t("settings.timer.offset_y"),
                                DialogControlSpec::spin(ids::TIMER_OFFSET_Y, m.int_at(ids::TIMER_OFFSET_Y, 0), -2000, 2000).with_width(100),
                            ),
                        ],
                    ),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            labels.row_w(
                                120,
                                &t("settings.timer.scale"),
                                DialogControlSpec::spin(ids::TIMER_SCALE, m.int_at(ids::TIMER_SCALE, 100), 50, 300).with_width(100),
                            ),
                            labels.row_w(
                                150,
                                &t("settings.timer.bg_opacity"),
                                DialogControlSpec::spin(ids::TIMER_BG_OPACITY, m.int_at(ids::TIMER_BG_OPACITY, 55), 0, 100).with_width(100),
                            ),
                        ],
                    ),
                    DialogLayoutSpec::hstack(
                        10,
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::check(
                                ids::TIMER_SHOW_BG,
                                t("settings.timer.show_bg"),
                                m.bool_at(ids::TIMER_SHOW_BG, true),
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::check(
                                ids::TIMER_SHOW_BORDER,
                                t("settings.timer.show_border"),
                                m.bool_at(ids::TIMER_SHOW_BORDER, false),
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::check(
                                ids::TIMER_SHOW_SHADOW,
                                t("settings.timer.show_shadow"),
                                m.bool_at(ids::TIMER_SHOW_SHADOW, true),
                            )),
                        ],
                    ),
                ],
            ),
        );
        let mut color = |id, key: &str| {
            let sample = DialogControlSpec {
                id: ids::timer_swatch(id),
                text: String::new(),
                kind: yukines_native_ui::DialogControlKind::FramePreview,
                pref_w_dip: SWATCH_SIDE as i32,
                pref_h_dip: SWATCH_SIDE as i32,
                expand_x: false,
            };
            DialogLayoutSpec::hstack(
                4,
                vec![
                    DialogLayoutSpec::control(
                        DialogControlSpec::label(labels.alloc(), t(key)).fixed().with_width(86),
                    ),
                    DialogLayoutSpec::control(sample),
                    DialogLayoutSpec::control(DialogControlSpec::edit(id, m.text_at(id))),
                ],
            )
        };
        // Each edit needs room for the entire #RRGGBB value at every DPI.
        let colors = DialogLayoutSpec::group(
            GROUP_BASE + 73,
            t("settings.timer.group.colors"),
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::two_column(
                        10,
                        6,
                        vec![
                            color(ids::TIMER_COLOR_IDLE, "settings.timer.color.idle"),
                            color(ids::TIMER_COLOR_COUNTDOWN, "settings.timer.color.countdown"),
                            color(ids::TIMER_COLOR_RUNNING, "settings.timer.color.running"),
                            color(ids::TIMER_COLOR_PAUSED, "settings.timer.color.paused"),
                        ],
                        vec![
                            color(ids::TIMER_COLOR_FINISHED, "settings.timer.color.finished"),
                            color(ids::TIMER_COLOR_WARNING, "settings.timer.color.warning"),
                            color(ids::TIMER_COLOR_PB, "settings.timer.color.pb"),
                        ],
                    ),
                    DialogLayoutSpec::Control(DialogControlSpec::button(
                        ids::TIMER_COLOR_RESET,
                        t("settings.timer.color_reset"),
                        false,
                    )),
                ],
            ),
        );
        let splits = DialogLayoutSpec::group(
            GROUP_BASE + 74,
            t("settings.timer.group.splits"),
            DialogLayoutSpec::vstack(
                6,
                vec![
                    labels.browse_row(
                        180,
                        &t("settings.timer.split_plan"),
                        DialogControlSpec::edit(ids::TIMER_SPLIT_PLAN_JSON, m.text_at(ids::TIMER_SPLIT_PLAN_JSON)),
                        DialogControlSpec::button(ids::TIMER_SPLIT_EXAMPLE, t("settings.timer.split_example"), false),
                    ),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::button(ids::TIMER_OPEN_MANAGER, t("settings.timer.open_manager"), false)),
                            DialogLayoutSpec::Control(DialogControlSpec::button(ids::TIMER_EXPORT_JSON, t("settings.timer.export_json"), false)),
                            DialogLayoutSpec::Control(DialogControlSpec::button(ids::TIMER_EXPORT_CSV, t("settings.timer.export_csv"), false)),
                            DialogLayoutSpec::Control(DialogControlSpec::button(ids::TIMER_CLEAR_HISTORY, t("settings.timer.clear_history"), false)),
                        ],
                    ),
                ],
            ),
        );
        DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::two_column(14, 10, vec![general, appearance], vec![format, colors]),
                splits,
            ],
        )
    }

    fn general_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        let browse = t("common.browse");
        let language_names: Vec<String> = self
            .languages
            .iter()
            .map(|lang| lang.name.clone())
            .collect();
        let left = vec![
            DialogLayoutSpec::group(
                GROUP_BASE,
                t("settings.general.group_emulation"),
                DialogLayoutSpec::vstack(
                    4,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::PAUSE_BACKGROUND,
                            t("settings.general.pause_background"),
                            m.bool_at(ids::PAUSE_BACKGROUND, false),
                        )),
                        labels.row(
                            &t("settings.general.fast_forward"),
                            DialogControlSpec::combo(
                                ids::FAST_FORWARD,
                                FF_SPEEDS
                                    .iter()
                                    .map(|speed| {
                                        if *speed == 0 {
                                            t("settings.general.fast_forward_unlimited")
                                        } else {
                                            format!("{speed}x")
                                        }
                                    })
                                    .collect(),
                                m.index_at(ids::FAST_FORWARD, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            &t("settings.general.slow_motion"),
                            DialogControlSpec::combo(
                                ids::SLOW_SPEED,
                                self.slow_speeds().map(speed_percent).collect(),
                                m.index_at(ids::SLOW_SPEED, 2),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::hstack(
                            6,
                            vec![
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::label(
                                        labels.alloc(),
                                        t("settings.general.save_slot"),
                                    )
                                    .fixed()
                                    .with_width(LABEL_COLUMN_DIP),
                                ),
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::spin(
                                        ids::STATE_SLOT,
                                        m.int_at(ids::STATE_SLOT, 1),
                                        1,
                                        10,
                                    )
                                    .fixed()
                                    .with_width(78),
                                ),
                                DialogLayoutSpec::Control(DialogControlSpec::hint(
                                    labels.alloc(),
                                    "(1 - 10)",
                                )),
                            ],
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::AUTO_PATCH,
                            t("settings.general.auto_patch"),
                            m.bool_at(ids::AUTO_PATCH, false),
                        )),
                        labels.row(
                            &t("settings.general.run_ahead"),
                            DialogControlSpec::combo(
                                ids::RUN_AHEAD,
                                vec![
                                    t("option.run_ahead.off"),
                                    t("option.run_ahead.1"),
                                    t("option.run_ahead.2"),
                                    t("option.run_ahead.3"),
                                    t("option.run_ahead.4"),
                                ],
                                m.index_at(ids::RUN_AHEAD, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            &t("history.duration"),
                            DialogControlSpec::combo(
                                ids::HISTORY_SECONDS,
                                crate::history::DURATIONS
                                    .iter()
                                    .map(|&s| match s {
                                        0 => t("option.run_ahead.off"),
                                        30 => t("history.seconds"),
                                        _ => crate::i18n::tf(
                                            "history.minutes",
                                            &[("n", &(s / 60).to_string())],
                                        ),
                                    })
                                    .collect(),
                                m.index_at(ids::HISTORY_SECONDS, 4),
                                170,
                            ),
                        ),
                        labels.row(
                            &t("history.limit"),
                            DialogControlSpec::combo(
                                ids::HISTORY_LIMIT,
                                crate::history::LIMITS
                                    .iter()
                                    .map(|v| format!("{v} MiB"))
                                    .collect(),
                                m.index_at(ids::HISTORY_LIMIT, 2),
                                170,
                            ),
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 1,
                t("settings.general.group_hardware"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            &t("settings.general.region"),
                            DialogControlSpec::combo(
                                ids::REGION,
                                vec![
                                    t("settings.general.region.auto"),
                                    "NTSC".to_string(),
                                    "PAL".to_string(),
                                    "Dendy".to_string(),
                                ],
                                m.index_at(ids::REGION, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            &t("settings.general.power_align"),
                            DialogControlSpec::combo(
                                ids::POWER_ALIGN,
                                vec![
                                    t("common.off"),
                                    t("settings.general.power_align.cpu"),
                                    t("settings.general.power_align.ppu"),
                                ],
                                m.index_at(ids::POWER_ALIGN, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            &t("settings.general.initial_ram"),
                            DialogControlSpec::combo(
                                ids::INITIAL_RAM,
                                vec![
                                    t("settings.general.initial_ram.00"),
                                    t("settings.general.initial_ram.ff"),
                                    t("settings.general.initial_ram.random"),
                                ],
                                m.index_at(ids::INITIAL_RAM, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.general.hardware_hint"),
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 4,
                t("settings.general.group_vt"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            &t("settings.general.vt03_palette"),
                            DialogControlSpec::combo(
                                ids::VT03_PALETTE,
                                ["Ntsc", "Hardware", "EmuVt"].map(String::from).into(),
                                m.index_at(ids::VT03_PALETTE, 0),
                                170,
                            ),
                        ),
                        labels.row(
                            &t("settings.general.vt369_sound"),
                            DialogControlSpec::combo(
                                ids::VT369_SOUND,
                                vec![
                                    t("settings.general.vt369_sound.lle"),
                                    t("settings.general.vt369_sound.hle"),
                                ],
                                m.index_at(ids::VT369_SOUND, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::VT32_BLUE_CORRECTION,
                            t("settings.general.vt32_blue_fix"),
                            m.bool_at(ids::VT32_BLUE_CORRECTION, true),
                        )),
                    ],
                ),
            ),
        ];
        let right = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 2,
                t("settings.general.group_bios"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.browse_row(
                            LABEL_COLUMN_DIP,
                            &t("settings.general.fds_bios"),
                            DialogControlSpec::edit(ids::FDS_BIOS, m.text_at(ids::FDS_BIOS)),
                            DialogControlSpec::button(ids::FDS_BROWSE, browse.clone(), false),
                        ),
                        labels.browse_row(
                            LABEL_COLUMN_DIP,
                            &t("settings.general.gg_bios"),
                            DialogControlSpec::edit(ids::GG_BIOS, m.text_at(ids::GG_BIOS)),
                            DialogControlSpec::button(ids::GG_BROWSE, browse.clone(), false),
                        ),
                        labels.browse_row(
                            LABEL_COLUMN_DIP,
                            &t("settings.general.study_bios"),
                            DialogControlSpec::edit(ids::STUDY_BIOS, m.text_at(ids::STUDY_BIOS)),
                            DialogControlSpec::button(ids::STUDY_BROWSE, browse.clone(), false),
                        ),
                        labels.browse_row(
                            LABEL_COLUMN_DIP,
                            &t("settings.general.vt369_bios"),
                            DialogControlSpec::edit(ids::VT369_BIOS, m.text_at(ids::VT369_BIOS)),
                            DialogControlSpec::button(ids::VT369_BROWSE, browse.clone(), false),
                        ),
                        labels.browse_row(
                            LABEL_COLUMN_DIP,
                            &t("settings.general.epsm_rom"),
                            DialogControlSpec::edit(ids::EPSM_ROM, m.text_at(ids::EPSM_ROM)),
                            DialogControlSpec::button(ids::EPSM_BROWSE, browse, false),
                        ),
                        DialogLayoutSpec::hstack(
                            8,
                            vec![
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::GG_ENABLE,
                                    t("settings.general.gg_enable"),
                                    m.bool_at(ids::GG_ENABLE, false),
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::FDS_WRITE_PROTECT,
                                    t("settings.general.fds_write_protect"),
                                    m.bool_at(ids::FDS_WRITE_PROTECT, false),
                                )),
                            ],
                        ),
                        DialogLayoutSpec::hstack(
                            8,
                            vec![
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::FDS_FAST_FORWARD,
                                    t("settings.general.fds_fast_forward"),
                                    m.bool_at(ids::FDS_FAST_FORWARD, false),
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::FDS_AUTO_INSERT,
                                    t("settings.general.fds_auto_insert"),
                                    m.bool_at(ids::FDS_AUTO_INSERT, false),
                                )),
                            ],
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 3,
                t("settings.general.group_config"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row_w(
                            LABEL_COLUMN_SM_DIP,
                            &t("settings.general.language"),
                            DialogControlSpec::combo(
                                ids::LANGUAGE,
                                language_names,
                                m.index_at(ids::LANGUAGE, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.general.config_dir"),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::label(
                            ids::CONFIG_PATH,
                            self.dir.to_string_lossy().into_owned(),
                        )),
                        DialogLayoutSpec::hstack(
                            8,
                            vec![
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::CONFIG_FOLDER,
                                    t("settings.general.open_config_folder"),
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::RECENT_CLEAR,
                                    t("settings.general.clear_recent"),
                                    false,
                                )),
                            ],
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 5,
                t("settings.paths.group"),
                DialogLayoutSpec::vstack(
                    5,
                    vec![
                        labels.row_w(
                            LABEL_COLUMN_SM_DIP,
                            &t("settings.paths.kind"),
                            DialogControlSpec::combo(
                                ids::DATA_KIND,
                                DataDirectory::ALL.iter().map(|k| t(k.label())).collect(),
                                m.index_at(ids::DATA_KIND, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::hstack(
                            6,
                            vec![
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::edit(
                                        ids::DATA_PATH,
                                        m.text_at(ids::DATA_PATH),
                                    )
                                    .expanding(),
                                ),
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::button(
                                        ids::DATA_BROWSE,
                                        t("common.browse"),
                                        false,
                                    )
                                    .fixed(),
                                ),
                            ],
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.paths.hint"),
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
        let browse = t("common.browse");
        let spin_pair = |labels: &mut LabelBuilder, text: &str, spin_id: u16, value: i64| {
            DialogLayoutSpec::hstack(
                6,
                vec![
                    DialogLayoutSpec::Control(
                        DialogControlSpec::label(labels.alloc(), text)
                            .fixed()
                            .with_width(50),
                    ),
                    DialogLayoutSpec::Control(
                        DialogControlSpec::spin(spin_id, value, 0, 64)
                            .fixed()
                            .with_width(72),
                    ),
                ],
            )
        };
        let check_row = |left_id: u16, left_text: String, right_id: u16, right_text: String| {
            DialogLayoutSpec::hstack(
                8,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        left_id,
                        left_text,
                        m.bool_at(left_id, false),
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        right_id,
                        right_text,
                        m.bool_at(right_id, false),
                    )),
                ],
            )
        };
        let shader_items = self.shader_items();
        let avi_codecs = AviCodec::choices()
            .iter()
            .map(|(_, codec)| match codec {
                AviCodec::Vfw(_) => t("settings.video.avi_vfw"),
                AviCodec::H264 => t("settings.video.avi_videotoolbox"),
                AviCodec::Zmbv => t("settings.video.avi_zmbv"),
                AviCodec::Rgb24 => t("settings.video.avi_rgb24"),
            })
            .collect();
        let left = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 10,
                t("settings.video.group_display"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row_w(
                            126,
                            &t("settings.video.window_scale"),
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
                        labels.row_w(
                            126,
                            &t("settings.video.aspect"),
                            DialogControlSpec::combo(
                                ids::ASPECT,
                                aspect_labels(),
                                m.index_at(ids::ASPECT, 0),
                                170,
                            ),
                        ),
                        check_row(
                            ids::INTEGER_PIXEL,
                            t("settings.video.integer_scale"),
                            ids::VSYNC,
                            t("settings.video.vsync"),
                        ),
                        check_row(
                            ids::FS_INTEGER,
                            t("settings.video.fs_integer"),
                            ids::FS_STRETCH,
                            t("settings.video.fs_stretch"),
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 11,
                t("settings.video.group_filter"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row_w(
                            126,
                            &t("settings.video.composite_video"),
                            DialogControlSpec::combo(
                                ids::COMPOSITE_VIDEO,
                                crate::ui::menus::ids::COMPOSITE_MODES
                                    .iter()
                                    .map(|mode| composite_label(mode))
                                    .collect(),
                                m.index_at(ids::COMPOSITE_VIDEO, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::COMPOSITE_MERGE,
                            t("settings.video.composite_merge"),
                            m.bool_at(ids::COMPOSITE_MERGE, false),
                        )),
                        labels.row_w(
                            126,
                            &if self.shader_skin.is_some() {
                                t("settings.video.skin_shader")
                            } else {
                                t("settings.video.global_shader")
                            },
                            DialogControlSpec::combo(
                                ids::PRESENTATION_SHADER,
                                shader_items,
                                m.index_at(ids::PRESENTATION_SHADER, 0),
                                170,
                            ),
                        ),
                        DialogLayoutSpec::hstack(
                            6,
                            vec![
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::label(
                                        labels.alloc(),
                                        t("settings.video.shader_file"),
                                    )
                                    .fixed()
                                    .with_width(126),
                                ),
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::edit(
                                        ids::CUSTOM_SHADER,
                                        m.text_at(ids::CUSTOM_SHADER),
                                    )
                                    .expanding(),
                                ),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::SHADER_BROWSE,
                                    browse.clone(),
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::SHADER_CLEAR,
                                    t("common.clear"),
                                    false,
                                )),
                            ],
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::SMOOTH,
                            t("settings.video.smooth"),
                            m.bool_at(ids::SMOOTH, false),
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 15,
                t("settings.video.group_ppu"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row_w(
                            LABEL_COLUMN_DIP,
                            &t("settings.video.unlimited_sprites"),
                            DialogControlSpec::combo(
                                ids::UNLIMITED_SPRITES,
                                vec![
                                    t("common.off"),
                                    t("settings.video.sprite_adaptive"),
                                    t("settings.video.sprite_unlimited"),
                                ],
                                m.index_at(ids::UNLIMITED_SPRITES, 0),
                                140,
                            ),
                        ),
                        labels.row_w(
                            LABEL_COLUMN_DIP,
                            &t("settings.video.overclock_before_nmi"),
                            DialogControlSpec::combo(
                                ids::OVERCLOCK_BEFORE_NMI,
                                OVERCLOCK_LINES
                                    .iter()
                                    .map(|lines| {
                                        if *lines == 0 {
                                            t("common.off")
                                        } else {
                                            let count = lines.to_string();
                                            tf(
                                                "settings.video.overclock_lines",
                                                &[("lines", &count)],
                                            )
                                        }
                                    })
                                    .collect(),
                                m.index_at(ids::OVERCLOCK_BEFORE_NMI, 0),
                                140,
                            ),
                        ),
                        labels.row_w(
                            LABEL_COLUMN_DIP,
                            &t("settings.video.overclock"),
                            DialogControlSpec::combo(
                                ids::OVERCLOCK,
                                OVERCLOCK_LINES
                                    .iter()
                                    .map(|lines| {
                                        if *lines == 0 {
                                            t("common.off")
                                        } else {
                                            let count = lines.to_string();
                                            tf(
                                                "settings.video.overclock_lines",
                                                &[("lines", &count)],
                                            )
                                        }
                                    })
                                    .collect(),
                                m.index_at(ids::OVERCLOCK, 0),
                                140,
                            ),
                        ),
                        check_row(
                            ids::HIDE_BACKGROUND,
                            t("settings.video.hide_bg"),
                            ids::HIDE_SPRITES,
                            t("settings.video.hide_sprites"),
                        ),
                    ],
                ),
            ),
        ];
        let right = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 12,
                t("settings.video.group_overscan"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::hstack(
                            8,
                            vec![
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::label(
                                        labels.alloc(),
                                        t("settings.video.rotation"),
                                    )
                                    .fixed()
                                    .with_width(62),
                                ),
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::combo(
                                        ids::ROTATION,
                                        ROTATION_DEGREES
                                            .iter()
                                            .map(|deg| {
                                                let deg_s = deg.to_string();
                                                tf(
                                                    "settings.video.rotation_deg",
                                                    &[("deg", &deg_s)],
                                                )
                                            })
                                            .collect(),
                                        m.index_at(ids::ROTATION, 0),
                                        118,
                                    )
                                    .fixed()
                                    .with_width(118),
                                ),
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::FLIP,
                                    t("settings.video.flip_h"),
                                    m.bool_at(ids::FLIP, false),
                                )),
                            ],
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::CROP,
                            t("settings.video.crop_enable"),
                            m.bool_at(ids::CROP, false),
                        )),
                        DialogLayoutSpec::hstack(
                            14,
                            vec![
                                spin_pair(
                                    &mut labels,
                                    &t("settings.video.crop_top"),
                                    ids::CROP_TOP,
                                    m.int_at(ids::CROP_TOP, 8),
                                ),
                                spin_pair(
                                    &mut labels,
                                    &t("settings.video.crop_bottom"),
                                    ids::CROP_BOTTOM,
                                    m.int_at(ids::CROP_BOTTOM, 8),
                                ),
                            ],
                        ),
                        DialogLayoutSpec::hstack(
                            14,
                            vec![
                                spin_pair(
                                    &mut labels,
                                    &t("settings.video.crop_left"),
                                    ids::CROP_LEFT,
                                    m.int_at(ids::CROP_LEFT, 8),
                                ),
                                spin_pair(
                                    &mut labels,
                                    &t("settings.video.crop_right"),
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
                                    t("settings.video.crop_ntsc"),
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::CROP_PAL,
                                    t("settings.video.crop_pal"),
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::CROP_ZERO,
                                    t("settings.video.crop_zero"),
                                    false,
                                )),
                            ],
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 14,
                t("settings.video.group_osd"),
                DialogLayoutSpec::vstack(
                    4,
                    vec![
                        DialogLayoutSpec::hstack(
                            8,
                            vec![
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::OSD_FPS,
                                    t("settings.video.osd_fps"),
                                    m.bool_at(ids::OSD_FPS, false),
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::OSD_FRAME,
                                    t("settings.video.osd_frame"),
                                    m.bool_at(ids::OSD_FRAME, false),
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::check(
                                    ids::OSD_LAG,
                                    t("settings.video.osd_lag"),
                                    m.bool_at(ids::OSD_LAG, false),
                                )),
                            ],
                        ),
                        check_row(
                            ids::OSD_INPUT,
                            t("settings.video.osd_input"),
                            ids::OSD_MOVIE_STATUS,
                            t("settings.video.osd_movie_status"),
                        ),
                        labels.row_w(
                            LABEL_COLUMN_SM_DIP,
                            &t("settings.video.input_hud_players"),
                            DialogControlSpec::combo(
                                ids::INPUT_HUD_PLAYERS,
                                vec![
                                    t("settings.video.input_players_1"),
                                    t("settings.video.input_players_2"),
                                    t("settings.video.input_players_3"),
                                    t("settings.video.input_players_4"),
                                ],
                                m.index_at(ids::INPUT_HUD_PLAYERS, 0),
                                170,
                            ),
                        ),
                        labels.row_w(
                            LABEL_COLUMN_SM_DIP,
                            &t("settings.video.crosshair"),
                            DialogControlSpec::combo(
                                ids::CROSSHAIR,
                                vec![
                                    t("option.crosshair.off"),
                                    t("option.crosshair.cross"),
                                    t("option.crosshair.dot"),
                                ],
                                m.index_at(ids::CROSSHAIR, 0),
                                170,
                            ),
                        ),
                        labels.row_w(
                            LABEL_COLUMN_SM_DIP,
                            &t("settings.video.avi_resolution"),
                            DialogControlSpec::combo(
                                ids::RECORD_RESOLUTION,
                                vec![
                                    t("settings.video.avi_native"),
                                    t("settings.video.avi_double"),
                                ],
                                m.index_at(ids::RECORD_RESOLUTION, 0),
                                170,
                            ),
                        ),
                        labels.row_w(
                            LABEL_COLUMN_SM_DIP,
                            &t("settings.video.avi_codec"),
                            DialogControlSpec::combo(
                                ids::RECORD_CODEC,
                                avi_codecs,
                                m.index_at(ids::RECORD_CODEC, 0),
                                170,
                            ),
                        ),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 13,
                t("settings.video.group_palette"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row_w(
                            126,
                            &t("settings.video.palette_preset"),
                            DialogControlSpec::combo(
                                ids::PALETTE,
                                palette_names().map(palette_display_label).collect(),
                                m.index_at(ids::PALETTE, 0),
                                170,
                            ),
                        ),
                        labels.browse_row(
                            126,
                            &t("settings.video.custom_pal"),
                            DialogControlSpec::edit(
                                ids::PALETTE_FILE,
                                m.text_at(ids::PALETTE_FILE),
                            ),
                            DialogControlSpec::button(ids::PALETTE_BROWSE, browse, false),
                        ),
                        DialogLayoutSpec::hstack(
                            6,
                            vec![
                                DialogLayoutSpec::spacer(),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::COLOR_TUNING,
                                    t("settings.video.open_color_tuning"),
                                    false,
                                )),
                                DialogLayoutSpec::Control(DialogControlSpec::button(
                                    ids::PALETTE_EDITOR,
                                    t("settings.video.open_palette_editor"),
                                    false,
                                )),
                            ],
                        ),
                    ],
                ),
            ),
        ];
        DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::two_column(14, 10, left, right),
                DialogLayoutSpec::Control(DialogControlSpec::hint(
                    labels.alloc(),
                    if self.media_stem.is_some() {
                        t("settings.video.global_hint_rom")
                    } else {
                        t("settings.video.global_hint_default")
                    },
                )),
            ],
        )
    }

    fn audio_page(&self) -> DialogLayoutSpec {
        // A native closed combo box can extend a few pixels past its measured row.
        const ROW_GAP: i32 = 6;
        let mut labels = label_builder();
        let m = &self.model;
        let check = |id, key| {
            DialogLayoutSpec::Control(DialogControlSpec::check(id, t(key), m.bool_at(id, false)))
        };
        let combo = |id, items| DialogControlSpec::combo(id, items, m.index_at(id, 0), 100);
        let volumes = PLAYBACK_VOLUMES
            .iter()
            .map(|&(id, _, label, _)| {
                DialogLayoutSpec::row(
                    DialogControlSpec::label(labels.alloc(), t(label)),
                    combo(id, VOLUME_STEPS.iter().map(|v| format!("{v}%")).collect()),
                )
            })
            .collect();
        let bands = EQ_BANDS
            .iter()
            .map(|&(id, _, label)| {
                DialogLayoutSpec::row(
                    DialogControlSpec::label(labels.alloc(), t(label)),
                    combo(id, (-12..=12).map(|db| format!("{db} dB")).collect()),
                )
            })
            .collect();
        let mut row = |id, key, items| labels.row_w(LABEL_COLUMN_SM_DIP, &t(key), combo(id, items));
        let output = DialogLayoutSpec::group(
            GROUP_BASE + 20,
            t("settings.audio.group_output"),
            DialogLayoutSpec::vstack(
                ROW_GAP,
                vec![
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            check(ids::ENABLE_AUDIO, "settings.audio.enable_audio"),
                            check(ids::DYNAMIC_RATE, "settings.audio.dynamic_rate"),
                        ],
                    ),
                    row(
                        ids::OUTPUT_DEVICE,
                        "settings.audio.output_device",
                        self.device_names(),
                    ),
                    row(
                        ids::BUFFER_FACTOR,
                        "settings.audio.buffer_latency",
                        buffer_labels(),
                    ),
                    row(
                        ids::SAMPLE_RATE,
                        "settings.audio.sample_rate",
                        SAMPLE_RATES
                            .iter()
                            .map(|rate| format!("{rate} Hz"))
                            .collect(),
                    ),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            check(ids::STEREO, "settings.audio.enable_stereo"),
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::STEREO_SETUP,
                                t("settings.audio.stereo_setup"),
                                false,
                            )),
                        ],
                    ),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            check(ids::CROSSFEED, "settings.audio.crossfeed"),
                            check(ids::REVERB, "settings.audio.reverb"),
                        ],
                    ),
                ],
            ),
        );
        let profiles = PROFILES
            .iter()
            .map(|p| t(&format!("settings.audio.profile.{}", p.label)))
            .collect();
        let hardware = DialogLayoutSpec::group(
            GROUP_BASE + 22,
            t("settings.audio.group_quirks"),
            DialogLayoutSpec::vstack(
                ROW_GAP,
                vec![
                    row(ids::AUDIO_PROFILE, "settings.audio.profile", profiles),
                    check(ids::SWAP_DUTY, "settings.audio.swap_duty"),
                    check(ids::REVERSE_DMC, "settings.audio.reverse_dmc"),
                    check(ids::SILENCE_TRIANGLE, "settings.audio.triangle"),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            check(ids::REDUCE_DMC, "settings.audio.reduce_dmc"),
                            check(ids::CLEAN_N163, "settings.audio.clean_n163"),
                        ],
                    ),
                    DialogLayoutSpec::hstack(8, bands),
                ],
            ),
        );
        let top = DialogLayoutSpec::two_column(14, 8, vec![output], vec![hardware]);

        let channel_row = |channel: usize| {
            let enable = ids::CH_ENABLE_BASE + channel as u16;
            let volume = ids::CH_VOLUME_BASE + channel as u16;
            DialogLayoutSpec::hstack(
                6,
                vec![
                    DialogLayoutSpec::Control(
                        DialogControlSpec::check(
                            enable,
                            audio_channel_label(channel),
                            m.bool_at(enable, true),
                        )
                        .fixed()
                        .with_width(CHANNEL_LABEL_DIP),
                    ),
                    DialogLayoutSpec::Control(
                        DialogControlSpec::trackbar_suffixed(
                            volume,
                            m.int_at(volume, 100),
                            0,
                            200,
                            "%",
                        )
                        .expanding(),
                    ),
                ],
            )
        };
        let builtin = DialogLayoutSpec::vstack(4, (0..5).map(channel_row).collect::<Vec<_>>());
        let expansion = DialogLayoutSpec::vstack(4, (5..=EPSM_CHANNEL).map(channel_row).collect());
        let timing = NSF_TIMING
            .iter()
            .map(|&(id, _, key, default, max)| {
                DialogLayoutSpec::row(
                    DialogControlSpec::label(labels.alloc(), t(key)),
                    DialogControlSpec::spin(id, m.int_at(id, default), 0, max).with_width(58),
                )
            })
            .collect();
        let music = DialogLayoutSpec::vstack(
            3,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::label(
                    labels.alloc(),
                    t("settings.audio.nsf"),
                )),
                DialogLayoutSpec::hstack(8, timing),
            ],
        );
        let headings = DialogLayoutSpec::two_column(
            18,
            4,
            vec![DialogLayoutSpec::hstack(
                8,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::label(
                        labels.alloc(),
                        t("settings.audio.builtin_apu"),
                    )),
                    DialogLayoutSpec::Control(
                        DialogControlSpec::hint(
                            ids::AUDIO_VOLUME_HINT,
                            t("settings.audio.volume_hint"),
                        )
                        .fixed(),
                    ),
                ],
            )],
            vec![DialogLayoutSpec::Control(DialogControlSpec::label(
                labels.alloc(),
                t("settings.audio.expansion_audio"),
            ))],
        );
        let channel_actions = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::AUDIO_ENABLE_ALL,
                    t("settings.audio.enable_all"),
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::AUDIO_DISABLE_ALL,
                    t("settings.audio.disable_all"),
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::AUDIO_RESET_VOLUMES,
                    t("settings.audio.reset_volumes"),
                    false,
                )),
            ],
        );
        let mixer = DialogLayoutSpec::two_column(
            18,
            4,
            vec![builtin, music, channel_actions],
            vec![expansion],
        );
        let channels = DialogLayoutSpec::group(
            GROUP_BASE + 23,
            t("settings.audio.group_mixer"),
            DialogLayoutSpec::vstack(4, vec![headings, mixer]),
        );
        let playback = DialogLayoutSpec::hstack(
            14,
            vec![
                DialogLayoutSpec::Control(
                    DialogControlSpec::label(labels.alloc(), t("settings.audio.playback_volume"))
                        .fixed(),
                ),
                DialogLayoutSpec::hstack(14, volumes),
            ],
        );
        DialogLayoutSpec::vstack(8, vec![top, playback, channels])
    }

    fn input_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let m = &self.model;
        let ports = port_labels();
        let left = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 30,
                t("settings.input.group_mapping"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.input.bindings_hint"),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::INPUT_CONFIG,
                            t("settings.input.bindings_btn"),
                            false,
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.input.bindings_note"),
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 31,
                t("settings.input.group_behaviour"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::hstack(
                            6,
                            vec![
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::label(
                                        labels.alloc(),
                                        t("settings.input.turbo_period"),
                                    )
                                    .fixed()
                                    .with_width(LABEL_COLUMN_DIP),
                                ),
                                DialogLayoutSpec::Control(
                                    DialogControlSpec::spin(
                                        ids::TURBO_PERIOD,
                                        m.int_at(ids::TURBO_PERIOD, 4),
                                        1,
                                        120,
                                    )
                                    .fixed()
                                    .with_width(78),
                                ),
                                DialogLayoutSpec::Control(DialogControlSpec::hint(
                                    labels.alloc(),
                                    t("settings.input.turbo_hint"),
                                )),
                            ],
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::check(
                            ids::ALLOW_OPPOSITE,
                            t("settings.input.allow_opposite"),
                            m.bool_at(ids::ALLOW_OPPOSITE, false),
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 35,
                t("settings.input.attached"),
                DialogLayoutSpec::vstack(
                    6,
                    [
                        "settings.input.mouse1",
                        "settings.input.mouse2",
                        "settings.input.keyboard",
                        "settings.input.routing",
                    ]
                    .into_iter()
                    .zip(self.attached.values())
                    .enumerate()
                    .map(|(index, (name, value))| {
                        labels.row(
                            &t(name),
                            DialogControlSpec::label(ids::ATTACHED_BASE + index as u16, value)
                                .expanding(),
                        )
                    })
                    .collect(),
                ),
            ),
        ];
        let right = vec![
            DialogLayoutSpec::group(
                GROUP_BASE + 34,
                t("settings.input.group_ports"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        labels.row(
                            &t("settings.input.controller_mode"),
                            DialogControlSpec::combo(
                                ids::CONTROLLER_MODE,
                                vec![
                                    t("settings.input.mode.nes"),
                                    t("settings.input.mode.famicom"),
                                    t("settings.input.mode.fourscore"),
                                    t("settings.input.mode.famicom_four_player"),
                                ],
                                m.index_at(ids::CONTROLLER_MODE, 0),
                                190,
                            ),
                        ),
                        labels.row(
                            &t("settings.input.port1"),
                            DialogControlSpec::combo(
                                ids::PORT1,
                                ports.clone(),
                                m.index_at(ids::PORT1, 0),
                                190,
                            ),
                        ),
                        labels.row(
                            &t("settings.input.port2"),
                            DialogControlSpec::combo(
                                ids::PORT2,
                                ports,
                                m.index_at(ids::PORT2, 0),
                                190,
                            ),
                        ),
                        labels.row(
                            &t("settings.input.expansion_device"),
                            DialogControlSpec::combo(
                                ids::EXPANSION,
                                crate::config::EXPANSION_DEVICES
                                    .iter()
                                    .map(|(_, _, label)| t(label))
                                    .collect(),
                                m.index_at(ids::EXPANSION, 0),
                                190,
                            ),
                        ),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::PERIPHERAL_GUIDE,
                            t("settings.input.peripheral_guide_btn"),
                            false,
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 33,
                t("settings.input.group_fourscore"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.input.fourscore_hint"),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.input.fourscore_pad3"),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::hint(
                            labels.alloc(),
                            t("settings.input.fourscore_pad4"),
                        )),
                        DialogLayoutSpec::Control(DialogControlSpec::button(
                            ids::FOURSCORE_CONFIG,
                            t("settings.input.fourscore_btn"),
                            false,
                        )),
                    ],
                ),
            ),
            DialogLayoutSpec::group(
                GROUP_BASE + 32,
                t("settings.input.group_famicom"),
                DialogLayoutSpec::vstack(
                    6,
                    vec![DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::ENABLE_MIC,
                        t("settings.input.enable_mic"),
                        m.bool_at(ids::ENABLE_MIC, false),
                    ))],
                ),
            ),
        ];
        DialogLayoutSpec::two_column(14, 10, left, right)
    }

    fn shortcuts_page(&self) -> DialogLayoutSpec {
        let mut labels = label_builder();
        let mut column = |range: std::ops::Range<usize>| {
            let keyboard_header =
                DialogControlSpec::label(labels.alloc(), t("settings.shortcuts.col_keyboard"));
            let gamepad_header =
                DialogControlSpec::label(labels.alloc(), t("settings.shortcuts.col_gamepad"));
            let clear_header = DialogControlSpec::label(labels.alloc(), "");
            let mut row = |action,
                           keyboard: DialogControlSpec,
                           clear: DialogControlSpec,
                           gamepad: DialogControlSpec| {
                DialogLayoutSpec::hstack(
                    5,
                    vec![
                        DialogLayoutSpec::control(
                            DialogControlSpec::label(labels.alloc(), action)
                                .fixed()
                                .with_width(144),
                        ),
                        DialogLayoutSpec::control(keyboard.fixed().with_width(106)),
                        DialogLayoutSpec::control(clear.fixed().with_width(26)),
                        DialogLayoutSpec::control(gamepad.expanding()),
                    ],
                )
            };
            let mut rows = vec![row(
                t("settings.shortcuts.col_action"),
                keyboard_header,
                clear_header,
                gamepad_header,
            )];
            for index in range {
                let key = ids::SHORTCUT_KEY_BASE + index as u16;
                let joy = ids::SHORTCUT_JOY_BASE + index as u16;
                rows.push(row(
                    shortcut_action_label(SHORTCUT_DEFAULTS[index].0),
                    DialogControlSpec::shortcut_capture(key, self.model.text_at(key)),
                    DialogControlSpec::button(ids::SHORTCUT_CLEAR_BASE + index as u16, "×", false),
                    DialogControlSpec::gamepad_capture(joy, self.model.int_at(joy, -1)),
                ));
            }
            DialogLayoutSpec::vstack(6, rows)
        };
        let general_split = GENERAL_SHORTCUT_COUNT / 2;
        let general = DialogLayoutSpec::group(
            GROUP_BASE + 40,
            t("settings.shortcuts.group_actions"),
            DialogLayoutSpec::two_column(
                16,
                0,
                vec![column(0..general_split)],
                vec![column(general_split..GENERAL_SHORTCUT_COUNT)],
            ),
        );
        let save_slots = GENERAL_SHORTCUT_COUNT..GENERAL_SHORTCUT_COUNT + SLOT_COUNT;
        let load_slots =
            GENERAL_SHORTCUT_COUNT + SLOT_COUNT..GENERAL_SHORTCUT_COUNT + SLOT_COUNT * 2;
        let slots = DialogLayoutSpec::group(
            GROUP_BASE + 41,
            t("settings.shortcuts.group_slots"),
            DialogLayoutSpec::two_column(16, 0, vec![column(save_slots)], vec![column(load_slots)]),
        );
        let rows = DialogLayoutSpec::vstack(8, vec![general, slots]);
        let hotkeys = DialogLayoutSpec::group(
            GROUP_BASE + 42,
            t("settings.shortcuts.group_hotkeys"),
            DialogLayoutSpec::two_column(
                16,
                6,
                vec![
                    labels.row_w(
                        124,
                        &t("settings.shortcuts.enable"),
                        DialogControlSpec::gamepad_capture(
                            ids::HOTKEY_ENABLE,
                            self.model.int_at(ids::HOTKEY_ENABLE, -1),
                        ),
                    ),
                    DialogLayoutSpec::control(DialogControlSpec::check(
                        ids::BLOCK_HOTKEYS,
                        t("settings.shortcuts.block"),
                        self.model.bool_at(ids::BLOCK_HOTKEYS, true),
                    )),
                ],
                vec![
                    DialogLayoutSpec::control(DialogControlSpec::hint(
                        labels.alloc(),
                        t("settings.shortcuts.enable_hint"),
                    )),
                    DialogLayoutSpec::control(DialogControlSpec::hint(
                        labels.alloc(),
                        t("settings.shortcuts.enable_example"),
                    )),
                ],
            ),
        );
        let actions = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::control(DialogControlSpec::hint(
                    labels.alloc(),
                    t("settings.shortcuts.capture_hint"),
                )),
                DialogLayoutSpec::control(DialogControlSpec::button(
                    ids::SHORTCUT_RESET,
                    t("settings.shortcuts.reset_all"),
                    false,
                )),
            ],
        );
        DialogLayoutSpec::scrollable(
            GROUP_BASE + 43,
            480,
            DialogLayoutSpec::vstack(10, vec![rows, hotkeys, actions]),
        )
    }

    fn about_page(&self) -> DialogLayoutSpec {
        let platform_text = |key: &str| t(&yukines_native_ui::system::toolkit_label(key));
        let fullscreen_settings = yukines_native_ui::system::fullscreen_and_preferences_hint();
        let mut labels = label_builder();
        let identity = DialogLayoutSpec::group(
            GROUP_BASE + 50,
            "YukiNES",
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            DialogLayoutSpec::Control(
                                DialogControlSpec::label(
                                    ids::ABOUT_TITLE,
                                    t("settings.about.subtitle"),
                                )
                                .expanding(),
                            ),
                            DialogLayoutSpec::Control(
                                DialogControlSpec::label(
                                    ids::ABOUT_VERSION,
                                    tf(
                                        "settings.about.version",
                                        &[("version", env!("CARGO_PKG_VERSION"))],
                                    ),
                                )
                                .fixed(),
                            ),
                        ],
                    ),
                    DialogLayoutSpec::two_column(
                        18,
                        4,
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::label(
                                ids::ABOUT_LICENSE,
                                t("settings.about.license"),
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::label(
                                ids::ABOUT_BUILD,
                                platform_text("settings.about.build"),
                            )),
                        ],
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::label(
                                labels.alloc(),
                                platform_text("settings.about.toolkit"),
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::label(
                                labels.alloc(),
                                t("settings.about.third_party"),
                            )),
                        ],
                    ),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        labels.alloc(),
                        t("settings.about.references"),
                    )),
                ],
            ),
        );
        let key_row = |labels: &mut LabelBuilder, action: String, key: &str| {
            let a = labels.alloc();
            let k = labels.alloc();
            DialogLayoutSpec::hstack(
                8,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::label(a, action).expanding()),
                    DialogLayoutSpec::Control(
                        DialogControlSpec::hint(k, key).fixed().with_width(110),
                    ),
                ],
            )
        };
        let keys = DialogLayoutSpec::group(
            GROUP_BASE + 52,
            t("settings.about.group_keys"),
            DialogLayoutSpec::vstack(
                4,
                vec![
                    key_row(&mut labels, t("settings.about.key_save_load"), "F5 / F8"),
                    key_row(&mut labels, t("settings.about.key_screenshot"), "F9"),
                    key_row(&mut labels, t("settings.about.key_pause_frame"), "P / ."),
                    key_row(&mut labels, t("settings.about.key_ff"), "` / Tab"),
                    key_row(&mut labels, t("settings.about.key_rewind"), "Backspace"),
                    key_row(
                        &mut labels,
                        t("settings.about.key_fullscreen_settings"),
                        fullscreen_settings,
                    ),
                ],
            ),
        );
        let debug = DialogLayoutSpec::group(
            GROUP_BASE + 51,
            t("settings.about.group_diagnostics"),
            DialogLayoutSpec::vstack(
                8,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        labels.alloc(),
                        platform_text("settings.about.diagnostics_hint"),
                    )),
                    DialogLayoutSpec::hstack(
                        8,
                        vec![
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::OPEN_LOG,
                                t("settings.about.open_log"),
                                false,
                            )),
                            DialogLayoutSpec::Control(DialogControlSpec::button(
                                ids::OPEN_FOLDER,
                                t("settings.about.open_config_folder"),
                                false,
                            )),
                        ],
                    ),
                    DialogLayoutSpec::Control(DialogControlSpec::hint(
                        labels.alloc(),
                        platform_text("settings.about.portable_hint"),
                    )),
                ],
            ),
        );
        DialogLayoutSpec::vstack(
            10,
            vec![
                identity,
                DialogLayoutSpec::two_column(14, 10, vec![keys], vec![debug]),
            ],
        )
    }

    /// Updates the model and returns the ids that changed.
    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        // The visible editor is shared. Its per-category values participate in
        // the same Apply/Cancel baseline as the rest of the dialog.
        if let (ids::DATA_KIND, DialogValue::Index(index)) = (id, &value) {
            let index = (*index).min(DataDirectory::ALL.len() - 1);
            let text = self
                .model
                .text_at(ids::DATA_VALUE + index as u16)
                .to_owned();
            self.model.define_index(id, index);
            self.model.define_text(ids::DATA_PATH, text);
            return Vec::new();
        }
        if let (ids::DATA_PATH, DialogValue::Text(path)) = (id, &value) {
            let index = self.model.index_at(ids::DATA_KIND, 0);
            self.model.set_text(ids::DATA_VALUE + index as u16, path);
        }
        self.model.set(id, value);
        Vec::new()
    }

    /// Copy only changed child controls so unsaved edits on other tabs survive.
    pub fn adopt_child_config(&mut self, config: &Config) {
        if self.config.int("ControllerMode", 0) != config.int("ControllerMode", 0) {
            self.model.define_index(
                ids::CONTROLLER_MODE,
                config.int("ControllerMode", 0).clamp(0, 3) as usize,
            );
        }
        let old = self.config.live();
        let new = config.live();
        let old_enabled = self.config.mixer_enabled();
        let new_enabled = config.mixer_enabled();
        if self.config.epsm_enabled() != config.epsm_enabled() {
            self.model
                .define_bool(ids::EPSM_ENABLE, config.epsm_enabled());
        }
        if self.config.epsm_volume() != config.epsm_volume() {
            self.model
                .define_int(ids::EPSM_VOLUME, i64::from(config.epsm_volume()));
        }
        if old.stereo != new.stereo {
            self.model.define_bool(ids::STEREO, new.stereo);
        }
        for channel in 0..12 {
            if old_enabled[channel] != new_enabled[channel] {
                self.model
                    .define_bool(ids::CH_ENABLE_BASE + channel as u16, new_enabled[channel]);
            }
            if old.channel_volumes[channel] != new.channel_volumes[channel] {
                self.model.define_int(
                    ids::CH_VOLUME_BASE + channel as u16,
                    i64::from(new.channel_volumes[channel]),
                );
            }
        }
        self.config = config.clone();
    }

    // Preserve a valid custom speed when applying unrelated settings.
    fn slow_speeds(&self) -> impl Iterator<Item = u32> {
        let speed = self.config.slow_speed_permille();
        SLOW_SPEEDS
            .into_iter()
            .chain((!SLOW_SPEEDS.contains(&speed)).then_some(speed))
    }

    /// Commits the edited model into the configuration (and marks it applied).
    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        let m = &self.model;
        let mut config = self.config.clone();
        config.set("PauseInBackground", m.bool_at(ids::PAUSE_BACKGROUND, false));
        config.set(
            "FastForwardSpeed",
            FF_SPEEDS[m.index_at(ids::FAST_FORWARD, 0).min(FF_SPEEDS.len() - 1)] as i32,
        );
        config.set(
            "SlowMotionSpeedPermille",
            self.slow_speeds()
                .nth(m.index_at(ids::SLOW_SPEED, 2))
                .unwrap_or(500),
        );
        for (index, folder) in DataDirectory::ALL.into_iter().enumerate() {
            folder.set(&mut config, m.text_at(ids::DATA_VALUE + index as u16));
        }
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
        let epsm_rom = m.text_at(ids::EPSM_ROM).trim();
        if !epsm_rom.is_empty() && m.dirty_controls().contains(&ids::EPSM_ROM) {
            validate_epsm_rom(Path::new(epsm_rom))?;
        }
        config.set("EpsmAdpcmRomPath", epsm_rom);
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
        config.set("FdsAutoInsertDisk", m.bool_at(ids::FDS_AUTO_INSERT, false));
        config.set(
            "FdsFastForwardOnLoad",
            m.bool_at(ids::FDS_FAST_FORWARD, false),
        );
        config.set(
            "HistorySeconds",
            crate::history::DURATIONS
                .get(m.index_at(ids::HISTORY_SECONDS, 4))
                .copied()
                .unwrap_or(300),
        );
        config.set(
            "HistoryMemoryMiB",
            crate::history::LIMITS
                .get(m.index_at(ids::HISTORY_LIMIT, 2))
                .copied()
                .unwrap_or(16),
        );
        config.set(
            "RunAheadFrames",
            m.index_at(ids::RUN_AHEAD, 0).min(4) as i32,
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
        let comp_idx = m
            .index_at(ids::COMPOSITE_VIDEO, 0)
            .min(crate::ui::menus::ids::COMPOSITE_MODES.len() - 1);
        config.set(
            "CompositeVideo",
            crate::ui::menus::ids::COMPOSITE_MODES[comp_idx],
        );
        config.set(
            "CompositeMergeFields",
            m.bool_at(ids::COMPOSITE_MERGE, false),
        );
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
            palette_names()
                .nth(m.index_at(ids::PALETTE, 0))
                .unwrap_or("Default"),
        );
        config.set("PaletteFile", m.text_at(ids::PALETTE_FILE).to_string());
        config.set("ShowFpsOsd", m.bool_at(ids::OSD_FPS, false));
        config.set("ShowInputOsd", m.bool_at(ids::OSD_INPUT, false));
        config.set("ShowFrameCounterOsd", m.bool_at(ids::OSD_FRAME, false));
        config.set("ShowLagCounterOsd", m.bool_at(ids::OSD_LAG, false));
        config.set(
            "ShowMovieStatusOsd",
            m.bool_at(ids::OSD_MOVIE_STATUS, false),
        );
        config.set(
            "InputHudPlayers",
            m.index_at(ids::INPUT_HUD_PLAYERS, 0).min(3) as i32 + 1,
        );
        config.set("RtaMode", m.bool_at(ids::RTA_ENABLE, false));
        config.set("RtaShowLogo", m.bool_at(ids::RTA_SHOW_LOGO, true));
        config.set("RtaShowVersion", m.bool_at(ids::RTA_SHOW_VERSION, true));
        config.set("RtaShowRomChecksum", m.bool_at(ids::RTA_SHOW_ROM_CHECKSUM, true));
        config.set("RtaShowRegion", m.bool_at(ids::RTA_SHOW_REGION, true));
        config.set("RtaShowMapper", m.bool_at(ids::RTA_SHOW_MAPPER, true));
        config.set("RtaShowInput", m.bool_at(ids::RTA_SHOW_INPUT, true));
        config.set("RtaTurboColor", m.bool_at(ids::RTA_TURBO_COLOR, true));
        config.set("RtaShowFrame", m.bool_at(ids::RTA_SHOW_FRAME, true));
        config.set("RtaShowLag", m.bool_at(ids::RTA_SHOW_LAG, true));
        config.set("RtaShowSpeed", m.bool_at(ids::RTA_SHOW_SPEED, true));
        config.set("RtaShowMovie", m.bool_at(ids::RTA_SHOW_MOVIE, true));
        config.set("RtaHudPosition", m.index_at(ids::RTA_HUD_POSITION, 0).min(3) as i32);
        config.set("RtaOpacity", m.int_at(ids::RTA_OPACITY, 100).clamp(20, 100) as i32);
        {
            use crate::rta::timer_config::{TimerColors, TimerConfig};
            use crate::rta::timer_commands::TimingMethod;
            let mut tc = TimerConfig::from_config(&config);
            tc.enabled = m.bool_at(ids::TIMER_ENABLE, false);
            tc.style = crate::rta::timer_config::TimerStyle::from_index(m.index_at(ids::TIMER_STYLE, 0) as i32);
            tc.format = crate::rta::timer_config::TimerFormat::from_index(m.index_at(ids::TIMER_FORMAT, 0) as i32);
            tc.timing_method = if m.index_at(ids::TIMER_METHOD, 0) == 1 {
                TimingMethod::EmulationTime
            } else {
                TimingMethod::RealTime
            };
            tc.position = crate::rta::timer_config::TimerPosition::from_index(m.index_at(ids::TIMER_POSITION, 2) as i32);
            tc.offset_x = m.int_at(ids::TIMER_OFFSET_X, 0).clamp(-2000, 2000) as i32;
            tc.offset_y = m.int_at(ids::TIMER_OFFSET_Y, 0).clamp(-2000, 2000) as i32;
            tc.scale_percent = m.int_at(ids::TIMER_SCALE, 100).clamp(50, 300) as u32;
            tc.background_opacity = m.int_at(ids::TIMER_BG_OPACITY, 55).clamp(0, 100) as u32;
            tc.fixed_hours = m.bool_at(ids::TIMER_FIXED_HOURS, false);
            tc.show_millis = m.bool_at(ids::TIMER_SHOW_MILLIS, true);
            tc.show_mode_name = m.bool_at(ids::TIMER_SHOW_MODE_NAME, false);
            tc.show_state = m.bool_at(ids::TIMER_SHOW_STATE, false);
            tc.show_background = m.bool_at(ids::TIMER_SHOW_BG, false);
            tc.show_border = m.bool_at(ids::TIMER_SHOW_BORDER, false);
            tc.show_shadow = m.bool_at(ids::TIMER_SHOW_SHADOW, true);
            tc.show_end_summary = m.bool_at(ids::TIMER_SHOW_END_SUMMARY, true);
            tc.auto_start = crate::rta::timer_config::AutoStartMode::from_index(m.index_at(ids::TIMER_AUTO_START, 0) as i32);
            tc.reset_protection = crate::rta::timer_config::ResetProtection::from_index(m.index_at(ids::TIMER_RESET_PROTECTION, 0) as i32);
            tc.start_offset_ms = m.int_at(ids::TIMER_START_OFFSET_MS, 0).clamp(-600_000, 600_000);
            let color = |id: u16, fallback: [u8; 4]| {
                TimerColors::parse_hex(m.text_at(id)).unwrap_or(fallback)
            };
            tc.colors.idle = color(ids::TIMER_COLOR_IDLE, tc.colors.idle);
            tc.colors.countdown = color(ids::TIMER_COLOR_COUNTDOWN, tc.colors.countdown);
            tc.colors.running = color(ids::TIMER_COLOR_RUNNING, tc.colors.running);
            tc.colors.paused = color(ids::TIMER_COLOR_PAUSED, tc.colors.paused);
            tc.colors.finished = color(ids::TIMER_COLOR_FINISHED, tc.colors.finished);
            tc.colors.warning = color(ids::TIMER_COLOR_WARNING, tc.colors.warning);
            tc.colors.personal_best = color(ids::TIMER_COLOR_PB, tc.colors.personal_best);
            tc.write_to_config(&mut config);
            let plan = m.text_at(ids::TIMER_SPLIT_PLAN_JSON);
            if plan != self.config.text("RtaTimerSplitPlanJson", "") {
                crate::rta::splits::SplitPlan::from_json(plan)?;
            }
            config.set("RtaTimerSplitPlanJson", plan);
        }
        config.set("LightGunCrosshair", m.index_at(ids::CROSSHAIR, 0).min(2));
        config.set_sprite_limit(m.index_at(ids::UNLIMITED_SPRITES, 0));
        config.set(
            "OverclockBeforeNmi",
            OVERCLOCK_LINES[m
                .index_at(ids::OVERCLOCK_BEFORE_NMI, 0)
                .min(OVERCLOCK_LINES.len() - 1)] as i32,
        );
        config.set(
            "OverclockScanlines",
            OVERCLOCK_LINES[m.index_at(ids::OVERCLOCK, 0).min(OVERCLOCK_LINES.len() - 1)] as i32,
        );
        config.set(
            "RecordResolution",
            [1, 2][m.index_at(ids::RECORD_RESOLUTION, 0).min(1)],
        );
        let codecs = AviCodec::choices();
        let selected = codecs.get(m.index_at(ids::RECORD_CODEC, 0)).unwrap_or(&codecs[0]);
        config.set("RecordCodec", selected.0);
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
            BUFFER_VALUES[m
                .index_at(ids::BUFFER_FACTOR, 1)
                .min(BUFFER_VALUES.len() - 1)],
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
        for (id, key, default) in AUDIO_FLAGS {
            config.set(key, m.bool_at(id, default));
        }
        for (id, key, _, default, max) in NSF_TIMING {
            config.set(key, m.int_at(id, default).clamp(0, max));
        }
        config.set(
            "AudioProfile",
            m.index_at(ids::AUDIO_PROFILE, 0).min(PROFILES.len() - 1),
        );
        for (id, key, _) in EQ_BANDS {
            config.set(key, m.index_at(id, 12).min(24) as i32 - 12);
        }
        for (id, key, _, _) in PLAYBACK_VOLUMES {
            config.set(
                key,
                VOLUME_STEPS[m.index_at(id, 0).min(VOLUME_STEPS.len() - 1)],
            );
        }

        let mut channel_enabled = [true; 12];
        let mut channel_volumes = [100i32; 12];
        for channel in 0..12 {
            channel_enabled[channel] = m.bool_at(ids::CH_ENABLE_BASE + channel as u16, true);
            channel_volumes[channel] = m
                .int_at(ids::CH_VOLUME_BASE + channel as u16, 100)
                .clamp(0, 200) as i32;
        }
        config.set_mixer(
            channel_enabled,
            channel_volumes,
            m.bool_at(ids::EPSM_ENABLE, true),
        );
        config.set("EpsmVolume", m.int_at(ids::EPSM_VOLUME, 100).clamp(0, 200));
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
        let expansion = &crate::config::EXPANSION_DEVICES;
        config.set(
            "ExpansionDevice",
            expansion[m.index_at(ids::EXPANSION, 0).min(expansion.len() - 1)].0,
        );
        config.set(
            "AllowOppositeDirections",
            m.bool_at(ids::ALLOW_OPPOSITE, false),
        );
        config.set(
            "TurboPeriodFrames",
            m.int_at(ids::TURBO_PERIOD, 4).clamp(1, 120) as i32,
        );

        let enable = m.int_at(ids::HOTKEY_ENABLE, -1);
        let mut keys = serde_json::Map::new();
        let mut buttons = serde_json::Map::new();
        for (index, (action, _)) in SHORTCUT_DEFAULTS.into_iter().enumerate() {
            let key = ids::SHORTCUT_KEY_BASE + index as u16;
            let joy = ids::SHORTCUT_JOY_BASE + index as u16;
            let button = gamepad_binding(m.int_at(joy, -1)).map_or(-1, i64::from);
            if enable >= 0 && button == enable {
                return Err(t("settings.shortcuts.same_button"));
            }
            if dirty.contains(&key) {
                keys.insert(action.into(), serde_json::json!(m.text_at(key)));
            }
            if dirty.contains(&joy) {
                buttons.insert(action.into(), serde_json::json!(button));
                if button >= 0 {
                    config.set("EnableJoystick", true);
                }
            }
        }
        config.set("SdlHotkeyEnable", enable);
        config.set("BlockHotkeyButtons", m.bool_at(ids::BLOCK_HOTKEYS, true));
        for (name, edits) in [
            ("ShortcutKeys", &keys),
            ("SdlShortcutButtons", &buttons),
            ("ShortcutJoyButtons", &buttons),
        ] {
            if !edits.is_empty() {
                let mut bindings = config.value(name).as_object().cloned().unwrap_or_default();
                bindings.extend(edits.clone());
                config.set(name, bindings);
            }
        }
        let mut language_changed = None;
        if dirty.contains(&ids::LANGUAGE) {
            if let Some(lang) = self.languages.get(m.index_at(ids::LANGUAGE, 0)) {
                config.set("Language", &lang.code);
                language_changed = Some(lang.code.clone());
            }
        }
        self.config = config;
        self.model.mark_applied();
        let mut actions = vec![SessionAction::ApplyLive, SessionAction::ApplyVideo];
        if let Ok(palette) = palette(&self.config) {
            actions.insert(0, SessionAction::SetPalette(palette));
        }
        if let Some(code) = language_changed {
            actions.push(SessionAction::SetLanguage(code));
        }
        Ok(actions)
    }

    /// `Cancel`: back to the last applied snapshot (config was never touched by
    /// unapplied edits, so only the model and live preview need restoring).
    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        let index = self.model.index_at(ids::DATA_KIND, 0);
        let path = self
            .model
            .text_at(ids::DATA_VALUE + index as u16)
            .to_owned();
        self.model.define_text(ids::DATA_PATH, path);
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
    model: &mut DialogModel,
    presets: &mut Vec<String>,
    source: ShaderSource,
) {
    let index =
        match &source {
            ShaderSource::CustomWgsl(_) => presets.len(),
            ShaderSource::RetroArch(_) => presets.len() + 1,
            ShaderSource::Inherit => presets.len() + 2,
            ShaderSource::None => 0,
            ShaderSource::BuiltIn(name) => presets
                .iter()
                .position(|item| item == name)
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
