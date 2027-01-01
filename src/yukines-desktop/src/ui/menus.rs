//! Full 5-level native menu declaration, dynamic refresh and status-bar state.
//!
//! Pure data: the desktop layer fills a [`MenuSnapshot`] from `AppSession` + `Config`, this module
//! renders it into a [`MenuSpec`] (initial build / skin popup) and can incrementally re-apply the
//! snapshot to an existing native menu before a submenu opens.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::app_session::FloppyStatus;
use crate::config::{Config, ShaderSource, DEFAULT_SHADER, RECENT_PRESET_LIMIT};
use crate::i18n::{self, t, tf};
use crate::input::shortcut_label;
use super::settings::{AVI_SHORTCUT, MOVIE_SHORTCUT};
use yukines_bridge::tools::{PALETTE_64_COUNT, PALETTE_PRESETS};
use yukines_bridge::{DriveUnit, TapeStatus};
use yukines_native_ui::host::{MenuCommands, MenuHandle, Popup};
pub use yukines_native_ui::MenuItemSpec;
use yukines_native_ui::MenuSpec;

pub const WINDOW_SCALE_ACTIONS: [&str; 6] = [
    "Scale1", "Scale2", "Scale3", "Scale4", "Scale5", "Scale6",
];

/// Command ids. Ranges are reserved so the dynamic lists can be rebuilt on demand.
pub mod ids {
    pub const FILE_ROOT: u16 = 100;
    pub const EMU_ROOT: u16 = 200;
    pub const VIEW_ROOT: u16 = 300;
    pub const TOOLS_ROOT: u16 = 400;
    pub const SETTINGS_ROOT: u16 = 500;
    pub const SKIN_ROOT: u16 = 600;
    pub const HELP_ROOT: u16 = 700;

    pub const OPEN: u16 = 1000;
    pub const RECENT: u16 = 1001;
    pub const RECENT_ITEM: u16 = 1100;
    pub const RECENT_CLEAR: u16 = 1110;
    pub const APPLY_PATCH: u16 = 1002;
    pub const CONFIG_FOLDER: u16 = 1003;
    pub const EXIT: u16 = 1004;

    pub const PAUSE: u16 = 1200;
    pub const FRAME_ADVANCE: u16 = 1201;
    pub const FAST_FORWARD: u16 = 1202;
    pub const SLOW_MOTION: u16 = 1234;
    pub const SOFT_RESET: u16 = 1203;
    pub const HARD_RESET: u16 = 1204;
    pub const TURN_OFF: u16 = 1205;
    pub const FDS: u16 = 1206;
    pub const SB_DRIVE: u16 = 1232;
    pub const SB_OPEN: u16 = 1260;
    pub const SB_TOGGLE: u16 = 1261;
    pub const SB_SAVE: u16 = 1262;
    pub const SB_PROTECT: u16 = 1263;
    pub const YUXING_DRIVE: u16 = 1233;
    pub const YUXING_OPEN: u16 = 1264;
    pub const YUXING_TOGGLE: u16 = 1265;
    pub const YUXING_SAVE: u16 = 1266;
    pub const YUXING_PROTECT: u16 = 1267;
    pub const FDS_EJECT: u16 = 1250;
    pub const FDS_NEXT_SIDE: u16 = 1251;
    pub const FDS_SIDE: u16 = 1252;
    pub const VS_SYSTEM: u16 = 1227;
    pub const VS_COIN1: u16 = 1228;
    pub const VS_COIN2: u16 = 1229;
    pub const VS_SERVICE: u16 = 1230;
    pub const DIP_SWITCHES: u16 = 1231;
    pub const STUDYBOX: u16 = 1207;
    pub const TAPE_INSERT: u16 = 1270;
    pub const TAPE_EJECT: u16 = 1271;
    pub const SAVE_STATE: u16 = 1208;
    pub const LOAD_STATE: u16 = 1209;
    pub const SLOT: u16 = 1210;
    pub const SLOT_ITEM: u16 = 1300;
    pub const SLOT_NEXT: u16 = 1310;
    pub const SLOT_PREV: u16 = 1311;
    pub const SAVE_STATE_AS: u16 = 1211;
    pub const LOAD_STATE_FROM: u16 = 1212;
    pub const SCREENSHOT: u16 = 1213;
    pub const SCREENSHOT_1X: u16 = 1214;
    pub const RECORD_AVI: u16 = 1215;
    pub const RECORD_WAV: u16 = 1216;
    pub const MOVIE_RECORD: u16 = 1273;
    pub const MOVIE_FM2: u16 = 1274;
    pub const MOVIE_FM2_ZIP: u16 = 1278;
    pub const MOVIE_PLAY: u16 = 1275;
    pub const MOVIE_STOP: u16 = 1276;
    pub const MOVIE_TOGGLE_READ_ONLY: u16 = 1279;
    pub const HISTORY: u16 = 1277;
    pub const RTA_MODE: u16 = 1280;
    pub const RTA_TIMER: u16 = 1281;
    pub const SETTINGS_RTA: u16 = 1282;
    pub const SETTINGS_TIMER: u16 = 1283;
    pub const CHEATS: u16 = 1217;
    pub const NSF_LIST: u16 = 1218;
    pub const HEADER_EDITOR: u16 = 1219;
    pub const PER_GAME: u16 = 1220;
    pub const BARCODE: u16 = 1221;
    pub const KEYBOARD_MODE: u16 = 1222;
    pub const DATA_RECORDER: u16 = 1223;
    pub const PLAY_TAPE: u16 = 1224;
    pub const RECORD_TAPE: u16 = 1225;
    pub const STOP_TAPE: u16 = 1226;
    pub const PER_GAME_SAVE: u16 = 1320;
    pub const PER_GAME_CLEAR: u16 = 1321;

    pub const SCALE: u16 = 1400;
    pub const SCALE_ITEM: u16 = 1420;
    pub const FULLSCREEN: u16 = 1401;
    pub const ALWAYS_ON_TOP: u16 = 1417;
    pub const COMPOSITE: u16 = 1416;
    pub const COMPOSITE_ITEM: u16 = 1434;
    pub const COMPOSITE_ITEM_END: u16 = COMPOSITE_ITEM + 4;
    pub const COMPOSITE_MERGE: u16 = 1439;
    pub const ASPECT: u16 = 1403;
    pub const ASPECT_ITEM: u16 = 1440;
    pub const PALETTE: u16 = 1404;
    pub const PALETTE_64: u16 = 1418;
    pub const PALETTE_512: u16 = 1419;
    pub const PALETTE_SPECIAL: u16 = 1469;
    pub const PALETTE_ITEM: u16 = ASPECT_ITEM_END + 1;
    pub const PALETTE_ITEM_END: u16 = PALETTE_ITEM + super::PALETTE_PRESETS.len() as u16 - 1;
    pub const PALETTE_FROM_FILE: u16 = 1466;
    pub const PALETTE_EDITOR: u16 = 1467;
    pub const COLOR_TUNING: u16 = 1468;
    const _: () = assert!(PALETTE_ITEM_END < PALETTE_FROM_FILE);
    pub const SHADER: u16 = 1405;
    pub const SHADER_ITEM: u16 = 1470;
    pub const LOAD_SLANG: u16 = 1482;
    pub const RECENT_PRESETS: u16 = 1483;
    pub const RELOAD_SLANG: u16 = 1484;
    pub const CLEAR_PRESETS: u16 = 1485;
    pub const SHADER_PARAMETERS: u16 = 1486;
    pub const RECENT_PRESET_ITEM: u16 = 1490;
    pub const SHOW_FPS: u16 = 1406;
    pub const SHOW_INPUT: u16 = 1407;
    pub const SHOW_FRAME_COUNTER: u16 = 1426;
    pub const SHOW_LAG_COUNTER: u16 = 1427;
    pub const SHOW_MOVIE_STATUS: u16 = 1428;
    pub const RESET_LAG_COUNTER: u16 = 1429;
    pub const INPUT_HUD_PLAYERS: u16 = 1430;
    pub const INPUT_HUD_PLAYERS_ITEM: u16 = 1491;
    pub const VSYNC: u16 = 1408;
    pub const SETTINGS_GENERAL: u16 = 1409;
    pub const SETTINGS_VIDEO: u16 = 1410;
    pub const SETTINGS_AUDIO: u16 = 1411;
    pub const SETTINGS_INPUT: u16 = 1412;
    pub const SETTINGS_SHORTCUTS: u16 = 1413;
    pub const SHOW_LOG: u16 = 1414;
    pub const LANGUAGE: u16 = 1415;

    pub const SKIN: u16 = 1500;
    pub const SKIN_NONE: u16 = 1501;
    pub const LANGUAGE_ITEM: u16 = 1520;
    pub const LANGUAGE_ITEM_END: u16 = LANGUAGE_ITEM + crate::i18n::MAX_LANGUAGES as u16 - 1;
    pub const SKIN_ITEM: u16 = 1600;
    pub const SKIN_CUSTOM: u16 = 1660;
    pub const SKIN_OPACITY: u16 = 1670;
    pub const VIEWPORT_OPACITY: u16 = 1671;
    pub const SKIN_SIZE: u16 = 1672;
    pub const SKIN_DEFAULTS: u16 = 1673;
    pub const SKIN_RETURN_NORMAL: u16 = 1674;
    pub const SKIN_EXIT: u16 = 1675;
    pub const SKIN_OPACITY_ITEM: u16 = 1680;
    pub const VIEWPORT_OPACITY_ITEM: u16 = 1690;
    pub const SKIN_SIZE_ITEM: u16 = 1700;

    pub const HELP: u16 = 1800;
    pub const ABOUT: u16 = 1801;
    pub const PERIPHERAL_GUIDE: u16 = 1802;

    pub const RECENT_ITEM_END: u16 = RECENT_ITEM + 9;
    pub const FDS_SIDE_END: u16 = FDS_SIDE + 7;
    pub const SLOT_ITEM_END: u16 = SLOT_ITEM + 9;
    pub const SCALE_ITEM_END: u16 = SCALE_ITEM + 5;
    pub const ASPECT_ITEM_END: u16 = ASPECT_ITEM + 3;
    pub const SHADER_ITEM_END: u16 = SHADER_ITEM + 11;
    pub const RECENT_PRESET_ITEM_END: u16 = RECENT_PRESET_ITEM + crate::config::RECENT_PRESET_LIMIT as u16 - 1;
    pub const SKIN_ITEM_END: u16 = SKIN_ITEM + 15;
    pub const SKIN_OPACITY_ITEM_END: u16 = SKIN_OPACITY_ITEM + 3;
    pub const VIEWPORT_OPACITY_ITEM_END: u16 = VIEWPORT_OPACITY_ITEM + 3;
    pub const INPUT_HUD_PLAYERS_ITEM_END: u16 = INPUT_HUD_PLAYERS_ITEM + 3;
    pub const SKIN_SIZE_ITEM_END: u16 = SKIN_SIZE_ITEM + 6;

    pub const MAX_SKINS: usize = 16;
    pub const MAX_SHADERS: usize = 12;
    pub const OPACITIES: [f64; 4] = [1.0, 0.8, 0.5, 0.3];
    pub const SCALES: [f64; 7] = [0.35, 0.5, 0.65, 0.8, 1.0, 1.25, 1.5];
    pub const COMPOSITE_MODES: [&str; 5] = [
        "Off",
        "Auto",
        "NtscComposite",
        "NtscSVideo",
        "PalComposite",
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinEntry {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
pub struct MenuSnapshot {
    pub recent: Vec<String>,
    pub slot: u8,
    pub slots_used: [bool; 10],
    pub has_media: bool,
    pub patched: bool,
    pub is_fds: bool,
    pub floppy: Option<FloppyStatus>,
    pub fds_sides: i32,
    pub fds_current: i32,
    pub fds_pending: i32,
    pub is_vs_system: bool,
    pub is_playchoice: bool,
    pub is_studybox: bool,
    pub has_tape: bool,
    pub has_barcode_reader: bool,
    pub keyboard_mode: bool,
    pub has_data_recorder: bool,
    pub tape_status: TapeStatus,
    pub is_nsf: bool,
    pub paused: bool,
    pub fast: bool,
    pub slow: bool,
    pub recording_avi: bool,
    pub recording_wav: bool,
    pub movie_active: bool,
    pub avi_shortcut: Option<String>,
    pub movie_shortcut: Option<String>,
    pub scale: i32,
    pub fullscreen: bool,
    pub always_on_top: bool,
    pub composite_mode: String,
    pub composite_merge_fields: bool,
    pub aspect: i32,
    pub aspect_locked: bool,
    pub palette: String,
    pub show_fps: bool,
    pub show_input: bool,
    pub show_frame_counter: bool,
    pub show_lag_counter: bool,
    pub show_movie_status: bool,
    pub rta_mode: bool,
    pub rta_timer_enabled: bool,
    pub input_players: u8,
    pub vsync: bool,
    pub skins: Vec<SkinEntry>,
    pub active_skin: Option<String>,
    pub active_skin_scale: f64,
    pub active_skin_viewport_opacity: f64,
    pub active_skin_opacity: f64,
    pub skin_scale_min: f64,
    pub skin_scale_max: f64,
    pub shader_presets: Vec<String>,
    pub shader: String,
    pub active_preset: Option<PathBuf>,
    pub recent_presets: Vec<PathBuf>,
    pub can_reload_preset: bool,
    pub can_edit_shader_parameters: bool,
    pub languages: Vec<(String, String)>,
    pub active_language: String,
    pub config_blocked: bool,
    pub config_notice: Option<String>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&&")
}

fn action(id: u16, text: impl Into<String>, enabled: bool) -> MenuItemSpec {
    MenuItemSpec::Action {
        id,
        text: text.into(),
        enabled,
    }
}

fn check(id: u16, text: impl Into<String>, checked: bool, enabled: bool) -> MenuItemSpec {
    MenuItemSpec::Check {
        id,
        text: text.into(),
        checked,
        enabled,
    }
}

fn radio(id: u16, text: impl Into<String>, checked: bool, enabled: bool) -> MenuItemSpec {
    MenuItemSpec::Radio {
        id,
        text: text.into(),
        checked,
        enabled,
    }
}

fn submenu(id: u16, text: impl Into<String>, items: Vec<MenuItemSpec>) -> MenuItemSpec {
    MenuItemSpec::Submenu {
        id,
        text: text.into(),
        enabled: true,
        items,
    }
}

const SEPARATOR: MenuItemSpec = MenuItemSpec::Separator;

fn recent_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let empty = t("common.empty_paren");
    let mut items: Vec<MenuItemSpec> = (0..10)
        .map(|index| match snapshot.recent.get(index) {
            Some(path) => action(
                ids::RECENT_ITEM + index as u16,
                escape(
                    Path::new(path)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone())
                        .as_str(),
                ),
                true,
            ),
            None => action(ids::RECENT_ITEM + index as u16, empty.clone(), false),
        })
        .collect();
    items.push(SEPARATOR);
    items.push(action(
        ids::RECENT_CLEAR,
        t("menu.file.recent_clear"),
        !snapshot.recent.is_empty(),
    ));
    items
}

fn slot_label(index: usize, used: bool) -> String {
    let slot = (index + 1).to_string();
    if used {
        tf("menu.emu.slot_item", &[("slot", &slot)])
    } else {
        tf("menu.emu.slot_item_empty", &[("slot", &slot)])
    }
}

fn slot_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items: Vec<MenuItemSpec> = (0..10u16)
        .map(|index| {
            let used = snapshot.slots_used[index as usize];
            radio(
                ids::SLOT_ITEM + index,
                slot_label(usize::from(index), used),
                usize::from(snapshot.slot) == usize::from(index),
                true,
            )
        })
        .collect();
    items.push(SEPARATOR);
    items.push(action(ids::SLOT_NEXT, t("menu.emu.slot_next"), true));
    items.push(action(ids::SLOT_PREV, t("menu.emu.slot_prev"), true));
    items
}

fn fds_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items = vec![
        action(
            ids::FDS_NEXT_SIDE,
            t("menu.emu.fds_next_side"),
            snapshot.is_fds && snapshot.fds_sides > 1,
        ),
        action(
            ids::FDS_EJECT,
            t("menu.emu.fds_eject_disk"),
            snapshot.is_fds && (snapshot.fds_current >= 0 || snapshot.fds_pending >= 0),
        ),
    ];
    if !snapshot.is_fds || snapshot.fds_sides <= 0 {
        return items;
    }
    let side_name = |side: i32| {
        let disk = (side / 2 + 1).to_string();
        let letter = if side % 2 == 0 { "A" } else { "B" };
        tf("menu.emu.fds_disk_side", &[("disk", &disk), ("side", letter)])
    };
    items.push(SEPARATOR);
    for side in 0..snapshot.fds_sides.clamp(0, 8) {
        let inserted = snapshot.fds_current == side;
        let name = side_name(side);
        let text = if inserted {
            tf("menu.emu.fds_inserted", &[("side", &name)])
        } else if snapshot.fds_current >= 0 || snapshot.fds_pending >= 0 {
            tf("menu.emu.fds_switch_to", &[("side", &name)])
        } else {
            tf("menu.emu.fds_insert", &[("side", &name)])
        };
        items.push(radio(
            ids::FDS_SIDE + side as u16,
            text,
            inserted,
            !inserted && snapshot.fds_pending != side,
        ));
    }
    items
}

pub fn floppy_title(unit: DriveUnit) -> String {
    t(match unit {
        DriveUnit::A => "menu.emu.yuxing_drive",
        DriveUnit::B => "menu.emu.sb_drive",
    })
}

/// Reject commands queued for a different machine, including after a media change.
pub fn floppy_command_enabled(id: u16, drive: Option<FloppyStatus>) -> bool {
    let unit = match id {
        ids::YUXING_OPEN..=ids::YUXING_PROTECT => DriveUnit::A,
        ids::SB_OPEN..=ids::SB_PROTECT => DriveUnit::B,
        _ => return false,
    };
    drive.is_some_and(|d| {
        d.unit == unit && (d.has_disk || matches!(id, ids::YUXING_OPEN | ids::SB_OPEN))
    })
}

fn floppy_items(snapshot: &MenuSnapshot, unit: DriveUnit) -> Vec<MenuItemSpec> {
    let (open, toggle, protect, save) = match unit {
        DriveUnit::A => (
            ids::YUXING_OPEN,
            ids::YUXING_TOGGLE,
            ids::YUXING_PROTECT,
            ids::YUXING_SAVE,
        ),
        DriveUnit::B => (ids::SB_OPEN, ids::SB_TOGGLE, ids::SB_PROTECT, ids::SB_SAVE),
    };
    let drive = snapshot.floppy.filter(|d| d.unit == unit);
    let enabled = |id| floppy_command_enabled(id, drive);
    vec![
        action(open, t("menu.emu.sb_open"), enabled(open)),
        action(
            toggle,
            t(if drive.is_some_and(|d| d.inserted) {
                "menu.emu.sb_eject"
            } else {
                "menu.emu.sb_insert"
            }),
            enabled(toggle),
        ),
        check(
            protect,
            t("menu.emu.sb_protect"),
            drive.is_some_and(|d| d.has_disk && d.write_protected),
            enabled(protect),
        ),
        action(save, t("menu.emu.sb_save"), enabled(save)),
    ]
}

fn studybox_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        action(ids::TAPE_INSERT, t("menu.emu.studybox_insert"), snapshot.is_studybox),
        action(
            ids::TAPE_EJECT,
            t("menu.emu.studybox_eject"),
            snapshot.is_studybox && snapshot.has_tape,
        ),
    ]
}

fn skin_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items = vec![radio(
        ids::SKIN_NONE,
        t("menu.skin.none"),
        snapshot.active_skin.is_none(),
        true,
    )];
    for (index, skin) in snapshot.skins.iter().take(ids::MAX_SKINS).enumerate() {
        items.push(radio(
            ids::SKIN_ITEM + index as u16,
            escape(&skin.name),
            snapshot.active_skin.as_deref() == Some(skin.id.as_str()),
            true,
        ));
    }
    items.push(SEPARATOR);
    items.push(action(ids::SKIN_CUSTOM, t("menu.skin.custom"), true));
    items
}

fn resolved_languages(snapshot: &MenuSnapshot) -> Vec<(String, String)> {
    if !snapshot.languages.is_empty() {
        snapshot.languages.clone()
    } else {
        i18n::available_languages()
            .into_iter()
            .map(|lang| (lang.code, lang.name))
            .collect()
    }
}

fn resolved_active_language(snapshot: &MenuSnapshot) -> String {
    if !snapshot.active_language.is_empty() {
        snapshot.active_language.clone()
    } else {
        i18n::current_code()
    }
}

fn language_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let active = resolved_active_language(snapshot);
    resolved_languages(snapshot)
        .into_iter()
        .take(i18n::MAX_LANGUAGES)
        .enumerate()
        .map(|(index, (code, name))| {
            radio(
                ids::LANGUAGE_ITEM + index as u16,
                escape(&name),
                code.eq_ignore_ascii_case(&active),
                true,
            )
        })
        .collect()
}

impl MenuSnapshot {
    pub fn set_recording_shortcuts(&mut self, cfg: &Config) {
        self.avi_shortcut = Some(shortcut_label(cfg, AVI_SHORTCUT));
        self.movie_shortcut = Some(shortcut_label(cfg, MOVIE_SHORTCUT));
    }

    pub fn shader_selection(&self, id: u16) -> Option<ShaderSource> {
        match id {
            ids::SHADER_ITEM if self.shader_presets.is_empty() => Some(ShaderSource::None),
            ids::SHADER_ITEM..=ids::SHADER_ITEM_END => self.shader_presets
                .get(usize::from(id - ids::SHADER_ITEM))
                .map(|name| ShaderSource::built_in(name)),
            ids::RECENT_PRESET_ITEM..=ids::RECENT_PRESET_ITEM_END => self.recent_presets
                .get(usize::from(id - ids::RECENT_PRESET_ITEM))
                .cloned().map(ShaderSource::RetroArch),
            _ => None,
        }
    }
}

fn shader_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items: Vec<_> = snapshot.shader_presets.iter().map(String::as_str)
        .chain(snapshot.shader_presets.is_empty().then_some(DEFAULT_SHADER))
        .take(ids::MAX_SHADERS)
        .enumerate()
        .map(|(index, name)| {
            radio(
                ids::SHADER_ITEM + index as u16,
                escape(&super::settings::shader_label(name)),
                snapshot.shader == name,
                true,
            )
        })
        .collect();
    let mut recent: Vec<_> = snapshot.recent_presets.iter().take(RECENT_PRESET_LIMIT)
        .enumerate().map(|(index, path)| {
            radio(
                ids::RECENT_PRESET_ITEM + index as u16,
                escape(&path.to_string_lossy()),
                snapshot.active_preset.as_ref() == Some(path),
                true,
            )
        }).collect();
    recent.push(SEPARATOR);
    recent.push(action(
        ids::CLEAR_PRESETS,
        t("menu.options.shader_clear_presets"),
        !snapshot.recent_presets.is_empty(),
    ));
    items.extend([
        SEPARATOR,
        action(ids::LOAD_SLANG, t("menu.options.shader_load_slang"), true),
        submenu(ids::RECENT_PRESETS, t("menu.options.shader_recent_presets"), recent),
        action(
            ids::SHADER_PARAMETERS,
            t("menu.options.shader_parameters"),
            snapshot.can_edit_shader_parameters,
        ),
        action(ids::RELOAD_SLANG, t("menu.options.shader_reload"), snapshot.can_reload_preset),
    ]);
    items
}

fn opacity_items(base: u16, current: f64) -> Vec<MenuItemSpec> {
    ids::OPACITIES
        .iter()
        .enumerate()
        .map(|(index, value)| {
            radio(
                base + index as u16,
                format!("{:.0}%", value * 100.0),
                (current - value).abs() < 0.001,
                true,
            )
        })
        .collect()
}

fn skin_size_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items = Vec::new();
    for (index, value) in ids::SCALES.iter().enumerate() {
        if snapshot.active_skin.is_some()
            && (*value < snapshot.skin_scale_min - 0.0001
                || *value > snapshot.skin_scale_max + 0.0001)
        {
            continue;
        }
        items.push(radio(
            ids::SKIN_SIZE_ITEM + index as u16,
            format!("{:.0}%", value * 100.0),
            (snapshot.active_skin_scale - value).abs() < 0.001,
            true,
        ));
    }
    items
}

fn aspect_label(index: i32) -> String {
    match index {
        1 => t("option.aspect.8_7_ntsc_tv"),
        2 => t("option.aspect.5_4_dar"),
        3 => t("option.aspect.11_8_pal"),
        _ => t("option.aspect.1_1"),
    }
}

pub fn palette_display_label(canonical: &str) -> String {
    match canonical {
        "Default" => t("option.palette.default"),
        "Sony CXA2025AS" => t("option.palette.sony"),
        "Firebrandx Nostalgia (FBX)" => t("option.palette.fbx_nostalgia"),
        "Firebrandx YUV" => t("option.palette.fbx_yuv"),
        "Arcade RGB PPU" => t("option.palette.arcade_rgb"),
        "Monochrome" => t("option.palette.monochrome"),
        "Green" => t("option.palette.green"),
        "2C02G-J" => "NESdev 2C02G (Japan)".to_string(),
        "2C02G-U" => "NESdev 2C02G (USA)".to_string(),
        "2C07-PAL" => "NESdev 2C07 (PAL)".to_string(),
        "2C03-RGB" => "NESdev 2C03 (RGB)".to_string(),
        "2C02G NTSC" => "Pally 2C02G (NTSC)".to_string(),
        "Persune-Neutral" => "Persune Neutral".to_string(),
        "2C05-99" => "2C05-99 (Famicom Titler)".to_string(),
        "From File" => t("option.palette.from_file"),
        other => other.to_string(),
    }
}

fn palette_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut base = Vec::new();
    let mut full = Vec::new();
    let mut special = Vec::new();
    for (index, preset) in PALETTE_PRESETS.iter().enumerate() {
        // Organize only the menu. Preset IDs stay stable across all selectors.
        let group = match preset.name {
            "Monochrome" | "Green" => &mut special,
            _ if index < PALETTE_64_COUNT => &mut base,
            "2C02G-J" | "2C02G NTSC" | "Persune-Neutral" => {
                full.push(SEPARATOR);
                &mut full
            }
            _ => &mut full,
        };
        group.push(radio(
            ids::PALETTE_ITEM + index as u16,
            palette_display_label(preset.name),
            snapshot.palette == preset.name,
            true,
        ));
    }
    let mut items = vec![
        submenu(ids::PALETTE_64, t("menu.options.palette_64"), base),
        submenu(ids::PALETTE_512, t("menu.options.palette_512"), full),
        submenu(ids::PALETTE_SPECIAL, t("menu.options.palette_special"), special),
    ];
    items.push(SEPARATOR);
    items.push(action(ids::PALETTE_FROM_FILE, t("menu.options.palette_from_file"), true));
    items.push(action(ids::PALETTE_EDITOR, t("menu.options.palette_editor"), true));
    items.push(action(ids::COLOR_TUNING, t("menu.options.color_tuning"), true));
    items
}

fn emulation_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        check(ids::PAUSE, t("menu.emu.pause"), snapshot.paused, snapshot.has_media),
        action(ids::FRAME_ADVANCE, t("menu.emu.frame_advance"), snapshot.has_media),
        check(
            ids::FAST_FORWARD,
            t("menu.emu.fast_forward"),
            snapshot.fast,
            snapshot.has_media,
        ),
        check(
            ids::SLOW_MOTION,
            t("menu.emu.slow_motion"),
            snapshot.slow,
            snapshot.has_media,
        ),
        SEPARATOR,
        action(ids::SOFT_RESET, t("menu.emu.soft_reset"), snapshot.has_media),
        action(ids::HARD_RESET, t("menu.emu.hard_reset"), snapshot.has_media),
        action(ids::TURN_OFF, t("menu.emu.turn_off"), snapshot.has_media),
        SEPARATOR,
        action(ids::SAVE_STATE, t("menu.emu.save_state"), snapshot.has_media),
        action(ids::LOAD_STATE, t("menu.emu.load_state"), snapshot.has_media),
        submenu(ids::SLOT, t("menu.emu.slot"), slot_items(snapshot)),
        action(
            ids::SAVE_STATE_AS,
            t("menu.emu.save_state_as"),
            snapshot.has_media,
        ),
        action(
            ids::LOAD_STATE_FROM,
            t("menu.emu.load_state_from"),
            snapshot.has_media,
        ),
        SEPARATOR,
        MenuItemSpec::Submenu {
            id: ids::FDS,
            text: t("menu.emu.fds"),
            enabled: snapshot.is_fds,
            items: fds_items(snapshot),
        },
        MenuItemSpec::Submenu {
            id: ids::YUXING_DRIVE,
            text: floppy_title(DriveUnit::A),
            enabled: snapshot.floppy.is_some_and(|d| d.unit == DriveUnit::A),
            items: floppy_items(snapshot, DriveUnit::A),
        },
        MenuItemSpec::Submenu {
            id: ids::SB_DRIVE,
            text: floppy_title(DriveUnit::B),
            enabled: snapshot.floppy.is_some_and(|d| d.unit == DriveUnit::B),
            items: floppy_items(snapshot, DriveUnit::B),
        },
        MenuItemSpec::Submenu {
            id: ids::STUDYBOX,
            text: t("menu.emu.studybox"),
            enabled: snapshot.is_studybox,
            items: studybox_items(snapshot),
        },
        MenuItemSpec::Submenu {
            id: ids::VS_SYSTEM,
            text: t("menu.emu.vs_system"),
            enabled: snapshot.is_vs_system || snapshot.is_playchoice,
            items: vs_items(snapshot),
        },
        action(
            ids::DIP_SWITCHES,
            t("menu.emu.dip_switches"),
            snapshot.has_media && !snapshot.is_nsf && !snapshot.is_studybox && !snapshot.is_fds,
        ),
        SEPARATOR,
        MenuItemSpec::Submenu {
            id: ids::DATA_RECORDER,
            text: t("menu.emu.data_recorder"),
            enabled: snapshot.has_data_recorder,
            items: data_recorder_items(snapshot),
        },
        action(ids::BARCODE, t("menu.emu.barcode"), snapshot.has_barcode_reader),
        check(ids::KEYBOARD_MODE, keyboard_mode_label(), snapshot.keyboard_mode, true),
    ]
}

fn view_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        submenu(
            ids::SCALE,
            t("menu.options.scale"),
            (1..=6)
                .map(|scale| {
                    radio(
                        ids::SCALE_ITEM + scale as u16 - 1,
                        format!("&{scale}x"),
                        snapshot.scale == scale,
                        true,
                    )
                })
                .collect(),
        ),
        submenu(
            ids::ASPECT,
            t("menu.options.aspect"),
            (0..4)
                .map(|value| {
                    radio(
                        ids::ASPECT_ITEM + value as u16,
                        aspect_label(value),
                        snapshot.aspect == value,
                        !snapshot.aspect_locked,
                    )
                })
                .collect(),
        ),
        action(ids::FULLSCREEN, t("menu.options.fullscreen"), true),
        check(
            ids::ALWAYS_ON_TOP,
            t("menu.options.always_on_top"),
            snapshot.always_on_top,
            true,
        ),
        SEPARATOR,
        submenu(
            ids::COMPOSITE,
            t("menu.options.composite"),
            composite_items(snapshot),
        ),
        submenu(ids::PALETTE, t("menu.options.palette"), palette_items(snapshot)),
        submenu(ids::SHADER, t("menu.options.shader"), shader_items(snapshot)),
        SEPARATOR,
        check(
            ids::SHOW_FPS,
            t("menu.options.show_fps"),
            snapshot.show_fps,
            true,
        ),
        check(
            ids::SHOW_INPUT,
            t("menu.options.show_input"),
            snapshot.show_input,
            true,
        ),
        submenu(
            ids::INPUT_HUD_PLAYERS,
            t("menu.options.input_hud_players"),
            (1..=4)
                .map(|count| {
                    radio(
                        ids::INPUT_HUD_PLAYERS_ITEM + count as u16 - 1,
                        t(&format!("menu.options.input_hud_players_{count}")),
                        snapshot.input_players == count,
                        true,
                    )
                })
                .collect(),
        ),
        check(
            ids::SHOW_FRAME_COUNTER,
            t("menu.options.show_frame_counter"),
            snapshot.show_frame_counter,
            true,
        ),
        check(
            ids::SHOW_LAG_COUNTER,
            t("menu.options.show_lag_counter"),
            snapshot.show_lag_counter,
            true,
        ),
        check(
            ids::SHOW_MOVIE_STATUS,
            t("menu.options.show_movie_status"),
            snapshot.show_movie_status,
            true,
        ),
        check(ids::VSYNC, t("menu.options.vsync"), snapshot.vsync, true),
    ]
}

fn tools_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let history = snapshot.has_media && !snapshot.is_nsf && snapshot.tape_status == TapeStatus::Stopped;
    let movie = history && !snapshot.movie_active;
    let fm2 = movie && !snapshot.is_fds && !snapshot.is_studybox;
    // Keep the translated movie title reusable by the file picker. The
    // toggle appears only beside the operation it would perform now.
    let caption = |key: &str, shortcut: &str| {
        let mut text = t(key);
        if !shortcut.is_empty() {
            text.push('\t');
            text.push_str(&escape(shortcut));
        }
        text
    };
    let avi_key = snapshot.avi_shortcut.as_deref().unwrap_or(AVI_SHORTCUT.1);
    let movie_key = snapshot.movie_shortcut.as_deref().unwrap_or(MOVIE_SHORTCUT.1);
    vec![
        action(ids::SCREENSHOT, t("menu.emu.screenshot"), snapshot.has_media),
        action(
            ids::SCREENSHOT_1X,
            t("menu.emu.screenshot_1x"),
            snapshot.has_media,
        ),
        action(
            ids::RECORD_AVI,
            caption(
                if snapshot.recording_avi { "menu.emu.stop_avi" } else { "menu.emu.record_avi" },
                avi_key,
            ),
            snapshot.has_media,
        ),
        action(
            ids::RECORD_WAV,
            if snapshot.recording_wav {
                t("menu.emu.stop_wav")
            } else {
                t("menu.emu.record_wav")
            },
            snapshot.has_media,
        ),
        SEPARATOR,
        action(ids::HISTORY, t("history.title"), history),
        action(
            ids::MOVIE_RECORD,
            caption("movie.record", if snapshot.movie_active { "" } else { movie_key }),
            movie,
        ),
        action(ids::MOVIE_FM2_ZIP, t("movie.fm2_zip"), fm2),
        action(ids::MOVIE_PLAY, t("movie.play"), movie),
        action(
            ids::MOVIE_STOP,
            caption("movie.stop", if snapshot.movie_active { movie_key } else { "" }),
            snapshot.movie_active,
        ),
        action(
            ids::MOVIE_TOGGLE_READ_ONLY,
            t("movie.toggle_read_only"),
            snapshot.movie_active,
        ),
        action(
            ids::RESET_LAG_COUNTER,
            t("menu.tools.reset_lag"),
            snapshot.has_media && !snapshot.is_nsf,
        ),
        SEPARATOR,
        check(ids::RTA_MODE, t("menu.tools.rta_mode"), snapshot.rta_mode, true),
        check(ids::RTA_TIMER, t("menu.tools.timer"), snapshot.rta_timer_enabled, true),
        action(ids::SETTINGS_RTA, t("menu.tools.rta_settings"), true),
        action(ids::SETTINGS_TIMER, t("menu.tools.timer_settings"), true),
        SEPARATOR,
        action(ids::CHEATS, t("menu.emu.cheats"), snapshot.has_media),
        action(ids::NSF_LIST, t("menu.emu.nsf_list"), snapshot.is_nsf),
        action(
            ids::HEADER_EDITOR,
            t("menu.emu.header_editor"),
            snapshot.has_media && !snapshot.is_nsf && !snapshot.is_studybox,
        ),
        SEPARATOR,
        action(ids::SHOW_LOG, t("menu.options.show_log"), true),
    ]
}

fn settings_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        submenu(ids::LANGUAGE, t("menu.options.language"), language_items(snapshot)),
        SEPARATOR,
        action(ids::SETTINGS_GENERAL, t("menu.options.settings_general"), true),
        action(ids::SETTINGS_VIDEO, t("menu.options.settings_video"), true),
        action(ids::SETTINGS_AUDIO, t("menu.options.settings_audio"), true),
        action(ids::SETTINGS_INPUT, t("menu.options.settings_input"), true),
        action(ids::SETTINGS_SHORTCUTS, t("menu.options.settings_shortcuts"), true),
        SEPARATOR,
        submenu(
            ids::PER_GAME,
            t("menu.emu.per_game"),
            vec![
                action(
                    ids::PER_GAME_SAVE,
                    t("menu.emu.per_game_save"),
                    snapshot.has_media,
                ),
                action(
                    ids::PER_GAME_CLEAR,
                    t("menu.emu.per_game_clear"),
                    snapshot.has_media,
                ),
            ],
        ),
    ]
}

/// The full application menu (7 top-level menus, fixed layout with context-sensitive graying).
pub fn build_menu(snapshot: &MenuSnapshot, popup: bool) -> MenuSpec {
    let mut items = vec![
        submenu(
            ids::FILE_ROOT,
            t("menu.file"),
            vec![
                action(ids::OPEN, t("menu.file.open_rom"), true),
                submenu(ids::RECENT, t("menu.file.recent_roms"), recent_items(snapshot)),
                action(
                    ids::APPLY_PATCH,
                    t("menu.file.apply_patch"),
                    snapshot.has_media && !snapshot.is_nsf && !snapshot.is_studybox,
                ),
                SEPARATOR,
                action(ids::CONFIG_FOLDER, t("menu.file.config_folder"), true),
                SEPARATOR,
                action(ids::EXIT, t("menu.file.exit"), true),
            ],
        ),
        submenu(ids::EMU_ROOT, t("menu.emulation"), emulation_items(snapshot)),
        submenu(ids::VIEW_ROOT, t("menu.view"), view_items(snapshot)),
        submenu(ids::TOOLS_ROOT, t("menu.tools"), tools_items(snapshot)),
        submenu(ids::SETTINGS_ROOT, t("menu.settings"), settings_items(snapshot)),
        submenu(ids::SKIN_ROOT, t("menu.skin"), skin_items(snapshot)),
        submenu(
            ids::HELP_ROOT,
            t("menu.help"),
            vec![
                action(ids::PERIPHERAL_GUIDE, t("menu.help.peripheral_guide"), true),
                SEPARATOR,
                action(ids::ABOUT, t("menu.help.about"), true),
            ],
        ),
    ];
    if popup {
        let skin_controls = !snapshot.fullscreen;
        items.push(SEPARATOR);
        items.push(action(ids::SKIN_RETURN_NORMAL, t("menu.skin.return_normal"), skin_controls));
        items.push(MenuItemSpec::Submenu {
            id: ids::SKIN_OPACITY,
            text: t("menu.skin.opacity"),
            enabled: skin_controls,
            items: opacity_items(ids::SKIN_OPACITY_ITEM, snapshot.active_skin_opacity),
        });
        items.push(MenuItemSpec::Submenu {
            id: ids::VIEWPORT_OPACITY,
            text: t("menu.skin.viewport_opacity"),
            enabled: skin_controls,
            items: opacity_items(ids::VIEWPORT_OPACITY_ITEM, snapshot.active_skin_viewport_opacity),
        });
        items.push(MenuItemSpec::Submenu {
            id: ids::SKIN_SIZE,
            text: t("menu.skin.size"),
            enabled: skin_controls,
            items: skin_size_items(snapshot),
        });
        items.push(action(ids::SKIN_DEFAULTS, t("menu.skin.defaults"), skin_controls));
        items.push(action(ids::SKIN_EXIT, t("menu.file.exit"), true));
    }
    MenuSpec { items }
}

/// Dynamic submenu payloads keyed by logical submenu id.
fn keyboard_mode_label() -> String {
    format!("{}\t{}", t("menu.emu.keyboard_mode"), t("key.scroll_lock"))
}

fn data_recorder_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        action(ids::PLAY_TAPE, t("menu.emu.play_tape"), snapshot.has_data_recorder),
        action(ids::RECORD_TAPE, t("menu.emu.record_tape"), snapshot.has_data_recorder),
        action(ids::STOP_TAPE, t("menu.emu.stop_tape"), snapshot.tape_status != TapeStatus::Stopped),
    ]
}

fn vs_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        action(
            ids::VS_COIN1,
            t("menu.emu.vs_coin1"),
            snapshot.is_vs_system || snapshot.is_playchoice,
        ),
        action(
            ids::VS_COIN2,
            t("menu.emu.vs_coin2"),
            snapshot.is_vs_system || snapshot.is_playchoice,
        ),
        SEPARATOR,
        action(ids::VS_SERVICE, t("menu.emu.vs_service"), snapshot.is_vs_system),
    ]
}

pub fn composite_label(mode: &str) -> String {
    match mode {
        "Auto" => t("option.composite.auto"),
        "NtscComposite" => t("option.composite.ntsc"),
        "NtscSVideo" => t("option.composite.ntsc_svideo"),
        "PalComposite" => t("option.composite.pal"),
        _ => t("option.composite.off"),
    }
}

fn composite_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let active = if snapshot.composite_mode.is_empty() {
        "Off"
    } else {
        snapshot.composite_mode.as_str()
    };
    let mut items: Vec<MenuItemSpec> = ids::COMPOSITE_MODES
        .iter()
        .enumerate()
        .map(|(index, mode)| {
            radio(
                ids::COMPOSITE_ITEM + index as u16,
                composite_label(mode),
                active == *mode,
                true,
            )
        })
        .collect();
    items.push(SEPARATOR);
    items.push(check(
        ids::COMPOSITE_MERGE,
        t("menu.options.composite_merge"),
        snapshot.composite_merge_fields,
        active != "Off" && active != "NtscSVideo",
    ));
    items
}

fn dynamic_items(snapshot: &MenuSnapshot, id: u16) -> Option<Vec<MenuItemSpec>> {
    Some(match id {
        ids::RECENT => recent_items(snapshot),
        ids::SLOT => slot_items(snapshot),
        ids::FDS => fds_items(snapshot),
        ids::YUXING_DRIVE => floppy_items(snapshot, DriveUnit::A),
        ids::SB_DRIVE => floppy_items(snapshot, DriveUnit::B),
        ids::VS_SYSTEM => vs_items(snapshot),
        ids::STUDYBOX => studybox_items(snapshot),
        ids::DATA_RECORDER => data_recorder_items(snapshot),
        ids::COMPOSITE => composite_items(snapshot),
        ids::SKIN_ROOT => skin_items(snapshot),
        ids::SHADER => shader_items(snapshot),
        ids::LANGUAGE => language_items(snapshot),
        _ => return None,
    })
}

/// System menu roles shared by the live window and its probe.
pub const SYSTEM_COMMANDS: MenuCommands = MenuCommands {
    open: ids::OPEN,
    preferences: ids::SETTINGS_GENERAL,
    fullscreen: ids::FULLSCREEN,
};

/// Re-applies `snapshot` to the popup about to be displayed.
///
/// Dynamic submenus are rebuilt in place; every other item is updated by command id through the
/// registry that maps ids to their owning popup, so refresh never depends on recursive lookups.
pub fn apply_snapshot(
    snapshot: &MenuSnapshot,
    handle: &MenuHandle,
    popup: Popup,
) -> Result<(), String> {
    if popup.is_root() || handle.popup_id(popup) == Some(ids::EMU_ROOT) {
        handle.set_submenu_enabled(ids::FDS, snapshot.is_fds);
        let unit = snapshot.floppy.map(|d| d.unit);
        handle.set_submenu_enabled(ids::YUXING_DRIVE, unit == Some(DriveUnit::A));
        handle.set_submenu_enabled(ids::SB_DRIVE, unit == Some(DriveUnit::B));
        handle.set_submenu_enabled(ids::STUDYBOX, snapshot.is_studybox);
        handle.set_submenu_enabled(
            ids::VS_SYSTEM,
            snapshot.is_vs_system || snapshot.is_playchoice,
        );
        handle.set_submenu_enabled(ids::DATA_RECORDER, snapshot.has_data_recorder);
    }
    if let Some(id) = handle.popup_id(popup) {
        if let Some(items) = dynamic_items(snapshot, id) {
            handle.rebuild(popup, &items)?;
            return Ok(());
        }
    }
    for (id, text, checked, enabled) in fixed_states(snapshot) {
        if !popup.is_root() && handle.owner_of_item(id) != Some(popup) {
            continue;
        }
        match checked {
            Some(checked) => handle.set_item(id, &text, checked, enabled),
            None => handle.set_action(id, &text, enabled),
        }
    }
    Ok(())
}

/// All non-dynamic menu items with their current text/check/enabled state.
pub fn fixed_states(snapshot: &MenuSnapshot) -> Vec<(u16, String, Option<bool>, bool)> {
    let mut out: Vec<(u16, String, Option<bool>, bool)> = vec![
        (
            ids::APPLY_PATCH,
            t("menu.file.apply_patch"),
            None,
            snapshot.has_media && !snapshot.is_nsf && !snapshot.is_studybox,
        ),
        (
            ids::PER_GAME_SAVE,
            t("menu.emu.per_game_save"),
            None,
            snapshot.has_media,
        ),
        (
            ids::PER_GAME_CLEAR,
            t("menu.emu.per_game_clear"),
            None,
            snapshot.has_media,
        ),
        (
            ids::FULLSCREEN,
            t("menu.options.fullscreen"),
            None,
            true,
        ),
        (
            ids::ALWAYS_ON_TOP,
            t("menu.options.always_on_top"),
            Some(snapshot.always_on_top),
            true,
        ),
        (
            ids::SHOW_FPS,
            t("menu.options.show_fps"),
            Some(snapshot.show_fps),
            true,
        ),
        (
            ids::SHOW_INPUT,
            t("menu.options.show_input"),
            Some(snapshot.show_input),
            true,
        ),
        (
            ids::SHOW_FRAME_COUNTER,
            t("menu.options.show_frame_counter"),
            Some(snapshot.show_frame_counter),
            true,
        ),
        (
            ids::SHOW_LAG_COUNTER,
            t("menu.options.show_lag_counter"),
            Some(snapshot.show_lag_counter),
            true,
        ),
        (
            ids::SHOW_MOVIE_STATUS,
            t("menu.options.show_movie_status"),
            Some(snapshot.show_movie_status),
            true,
        ),
        (
            ids::VSYNC,
            t("menu.options.vsync"),
            Some(snapshot.vsync),
            true,
        ),
        (
            ids::PERIPHERAL_GUIDE,
            t("menu.help.peripheral_guide"),
            None,
            true,
        ),
        (ids::ABOUT, t("menu.help.about"), None, true),
    ];
    for item in emulation_items(snapshot)
        .into_iter()
        .chain(tools_items(snapshot))
    {
        match item {
            MenuItemSpec::Action { id, text, enabled } => out.push((id, text, None, enabled)),
            MenuItemSpec::Check {
                id,
                text,
                checked,
                enabled,
            }
            | MenuItemSpec::Radio {
                id,
                text,
                checked,
                enabled,
            } => out.push((id, text, Some(checked), enabled)),
            MenuItemSpec::Submenu { .. } | MenuItemSpec::Separator => {}
        }
    }
    for scale in 1..=6i32 {
        out.push((
            ids::SCALE_ITEM + scale as u16 - 1,
            format!("&{scale}x"),
            Some(snapshot.scale == scale),
            true,
        ));
    }
    for value in 0..4i32 {
        // A fixed skin PAR disables every Aspect Ratio entry (§5.4).
        out.push((
            ids::ASPECT_ITEM + value as u16,
            aspect_label(value),
            Some(snapshot.aspect == value),
            !snapshot.aspect_locked,
        ));
    }
    for (index, preset) in PALETTE_PRESETS.iter().enumerate() {
        out.push((
            ids::PALETTE_ITEM + index as u16,
            palette_display_label(preset.name),
            Some(snapshot.palette == preset.name),
            true,
        ));
    }
    for (index, name) in snapshot.shader_presets.iter().take(ids::MAX_SHADERS).enumerate() {
        out.push((
            ids::SHADER_ITEM + index as u16,
            escape(&super::settings::shader_label(name)),
            Some(snapshot.shader == *name),
            true,
        ));
    }
    for index in 0..10usize {
        out.push((
            ids::SLOT_ITEM + index as u16,
            slot_label(index, snapshot.slots_used[index]),
            Some(usize::from(snapshot.slot) == index),
            true,
        ));
    }
    for count in 1..=4u8 {
        out.push((
            ids::INPUT_HUD_PLAYERS_ITEM + u16::from(count - 1),
            t(&format!("menu.options.input_hud_players_{count}")),
            Some(snapshot.input_players == count),
            true,
        ));
    }
    out
}

/// Full state of every menu item, used by the headless menu tests.
pub fn menu_item_state(snapshot: &MenuSnapshot) -> HashMap<u16, (String, Option<bool>, bool)> {
    fixed_states(snapshot)
        .into_iter()
        .map(|(id, text, checked, enabled)| (id, (text, checked, enabled)))
        .collect()
}

/// Walks a built [`MenuSpec`] collecting `(id, text, checked, enabled)` for every leaf item.
pub fn collect_items(spec: &MenuSpec) -> Vec<(u16, String, bool, bool)> {
    fn walk(items: &[MenuItemSpec], out: &mut Vec<(u16, String, bool, bool)>) {
        for item in items {
            match item {
                MenuItemSpec::Action { id, text, enabled } => {
                    out.push((*id, text.clone(), false, *enabled))
                }
                MenuItemSpec::Check {
                    id,
                    text,
                    checked,
                    enabled,
                }
                | MenuItemSpec::Radio {
                    id,
                    text,
                    checked,
                    enabled,
                } => out.push((*id, text.clone(), *checked, *enabled)),
                MenuItemSpec::Separator => {}
                MenuItemSpec::Submenu { items, .. } => walk(items, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(&spec.items, &mut out);
    out
}

/// Collects every submenu id (recursively) from a built [`MenuSpec`].
pub fn collect_submenus(spec: &MenuSpec) -> Vec<u16> {
    fn walk(items: &[MenuItemSpec], out: &mut Vec<u16>) {
        for item in items {
            if let MenuItemSpec::Submenu { id, items, .. } = item {
                out.push(*id);
                walk(items, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&spec.items, &mut out);
    out
}

/// Number of nesting levels (roots count as level 1).
pub fn menu_depth(spec: &MenuSpec) -> usize {
    fn walk(items: &[MenuItemSpec]) -> usize {
        items
            .iter()
            .map(|item| match item {
                MenuItemSpec::Submenu { items, .. } => 1 + walk(items),
                _ => 1,
            })
            .max()
            .unwrap_or(0)
    }
    walk(&spec.items)
}
