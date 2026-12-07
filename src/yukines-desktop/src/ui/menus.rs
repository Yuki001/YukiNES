//! Full 5-level native `HMENU` declaration, dynamic refresh and status-bar state.
//!
//! Pure data: the desktop layer fills a [`MenuSnapshot`] from `AppSession` + `Config`, this module
//! renders it into a [`MenuSpec`] (initial build / skin popup) and can incrementally re-apply the
//! snapshot to an existing native menu from `WM_INITMENUPOPUP`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::config::{ShaderSource, DEFAULT_SHADER, RECENT_PRESET_LIMIT};
use yukines_native_ui::win32::menu::{MenuHandle, MenuRegistry};
pub use yukines_native_ui::MenuItemSpec;
use yukines_native_ui::MenuSpec;

/// Command ids. Ranges are reserved so the dynamic lists can be rebuilt on demand.
pub mod ids {
    pub const FILE_ROOT: u16 = 100;
    pub const EMU_ROOT: u16 = 200;
    pub const OPTIONS_ROOT: u16 = 300;
    pub const SKIN_ROOT: u16 = 400;
    pub const HELP_ROOT: u16 = 500;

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
    pub const SOFT_RESET: u16 = 1203;
    pub const HARD_RESET: u16 = 1204;
    pub const TURN_OFF: u16 = 1205;
    pub const FDS: u16 = 1206;
    pub const FDS_EJECT: u16 = 1250;
    pub const FDS_SIDE: u16 = 1252;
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
    pub const CHEATS: u16 = 1217;
    pub const NSF_LIST: u16 = 1218;
    pub const HEADER_EDITOR: u16 = 1219;
    pub const PER_GAME: u16 = 1220;
    pub const PER_GAME_SAVE: u16 = 1320;
    pub const PER_GAME_CLEAR: u16 = 1321;

    pub const SCALE: u16 = 1400;
    pub const SCALE_ITEM: u16 = 1420;
    pub const FULLSCREEN: u16 = 1401;
    pub const FILTER: u16 = 1402;
    pub const FILTER_ITEM: u16 = 1430;
    pub const ASPECT: u16 = 1403;
    pub const ASPECT_ITEM: u16 = 1440;
    pub const PALETTE: u16 = 1404;
    pub const PALETTE_ITEM: u16 = 1450;
    pub const PALETTE_FROM_FILE: u16 = 1460;
    pub const PALETTE_EDITOR: u16 = 1461;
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
    pub const VSYNC: u16 = 1408;
    pub const SETTINGS_GENERAL: u16 = 1409;
    pub const SETTINGS_VIDEO: u16 = 1410;
    pub const SETTINGS_AUDIO: u16 = 1411;
    pub const SETTINGS_INPUT: u16 = 1412;
    pub const SETTINGS_SHORTCUTS: u16 = 1413;
    pub const SHOW_LOG: u16 = 1414;

    pub const SKIN: u16 = 1500;
    pub const SKIN_NONE: u16 = 1501;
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

    pub const RECENT_ITEM_END: u16 = RECENT_ITEM + 9;
    pub const FDS_SIDE_END: u16 = FDS_SIDE + 7;
    pub const SLOT_ITEM_END: u16 = SLOT_ITEM + 9;
    pub const SCALE_ITEM_END: u16 = SCALE_ITEM + 5;
    pub const FILTER_ITEM_END: u16 = FILTER_ITEM + 3;
    pub const ASPECT_ITEM_END: u16 = ASPECT_ITEM + 3;
    pub const PALETTE_ITEM_END: u16 = PALETTE_ITEM + 5;
    pub const SHADER_ITEM_END: u16 = SHADER_ITEM + 11;
    pub const RECENT_PRESET_ITEM_END: u16 = RECENT_PRESET_ITEM + crate::config::RECENT_PRESET_LIMIT as u16 - 1;
    pub const SKIN_ITEM_END: u16 = SKIN_ITEM + 15;
    pub const SKIN_OPACITY_ITEM_END: u16 = SKIN_OPACITY_ITEM + 3;
    pub const VIEWPORT_OPACITY_ITEM_END: u16 = VIEWPORT_OPACITY_ITEM + 3;
    pub const SKIN_SIZE_ITEM_END: u16 = SKIN_SIZE_ITEM + 6;

    pub const MAX_SKINS: usize = 16;
    pub const MAX_SHADERS: usize = 12;
    pub const OPACITIES: [f64; 4] = [1.0, 0.8, 0.5, 0.3];
    pub const SCALES: [f64; 7] = [0.35, 0.5, 0.65, 0.8, 1.0, 1.25, 1.5];
    pub const PALETTE_NAMES: [&str; 6] = [
        "Default",
        "Sony CXA2025AS",
        "Firebrandx Nostalgia (FBX)",
        "Firebrandx YUV",
        "Monochrome",
        "Green",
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
    pub fds_sides: i32,
    pub fds_current: i32,
    pub fds_pending: i32,
    pub is_studybox: bool,
    pub has_tape: bool,
    pub is_nsf: bool,
    pub paused: bool,
    pub fast: bool,
    pub recording_avi: bool,
    pub recording_wav: bool,
    pub scale: i32,
    pub fullscreen: bool,
    pub filter: i32,
    pub filter_xbrz_available: bool,
    pub aspect: i32,
    pub aspect_locked: bool,
    pub palette: String,
    pub show_fps: bool,
    pub show_input: bool,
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
        items,
    }
}

const SEPARATOR: MenuItemSpec = MenuItemSpec::Separator;

fn recent_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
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
            None => action(ids::RECENT_ITEM + index as u16, "(empty)", false),
        })
        .collect();
    items.push(SEPARATOR);
    items.push(action(
        ids::RECENT_CLEAR,
        "Clear List",
        !snapshot.recent.is_empty(),
    ));
    items
}

fn slot_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items: Vec<MenuItemSpec> = (0..10u16)
        .map(|index| {
            let used = snapshot.slots_used[index as usize];
            radio(
                ids::SLOT_ITEM + index,
                format!(
                    "Slot {}{}",
                    index + 1,
                    if used { "" } else { " (empty)" }
                ),
                usize::from(snapshot.slot) == usize::from(index),
                true,
            )
        })
        .collect();
    items.push(SEPARATOR);
    items.push(action(ids::SLOT_NEXT, "Next Slot\tPageUp", true));
    items.push(action(ids::SLOT_PREV, "Previous Slot\tPageDown", true));
    items
}

fn fds_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    if !snapshot.is_fds {
        return vec![action(ids::FDS_EJECT, "Insert disk...", false)];
    }
    let side_name = |side: i32| format!("Disk {} Side {}", side / 2 + 1, if side % 2 == 0 { "A" } else { "B" });
    let mut items = vec![action(
        ids::FDS_EJECT,
        "Eject disk",
        snapshot.fds_current >= 0 || snapshot.fds_pending >= 0,
    )];
    if snapshot.fds_pending >= 0 {
        items.push(action(
            0,
            format!("Changing to {}...", side_name(snapshot.fds_pending)),
            false,
        ));
    }
    items.push(SEPARATOR);
    for side in 0..snapshot.fds_sides.clamp(0, 8) {
        let inserted = snapshot.fds_current == side;
        let text = if inserted {
            format!("{} (inserted)", side_name(side))
        } else {
            format!(
                "{} {}",
                if snapshot.fds_current >= 0 || snapshot.fds_pending >= 0 {
                    "Switch to"
                } else {
                    "Insert"
                },
                side_name(side)
            )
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

fn studybox_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        action(ids::TAPE_INSERT, "Insert cassette...", snapshot.is_studybox),
        action(ids::TAPE_EJECT, "Eject cassette", snapshot.has_tape),
        SEPARATOR,
        action(0, "Cassette inserted", false),
    ]
}

fn skin_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items = vec![radio(
        ids::SKIN_NONE,
        "No Skin",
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
    items.push(action(ids::SKIN_CUSTOM, "Custom...", true));
    items
}

impl MenuSnapshot {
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
    recent.push(action(ids::CLEAR_PRESETS, "Clear Recent Presets", !snapshot.recent_presets.is_empty()));
    items.extend([
        SEPARATOR,
        action(ids::LOAD_SLANG, "Load RetroArch Preset (.slangp)...", true),
        submenu(ids::RECENT_PRESETS, "Recent Presets", recent),
        action(ids::SHADER_PARAMETERS, "Shader Parameters...", snapshot.can_edit_shader_parameters),
        action(ids::RELOAD_SLANG, "Reload Preset", snapshot.can_reload_preset),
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

fn aspect_label(index: i32) -> &'static str {
    match index {
        1 => "8:7 (NTSC TV)",
        2 => "5:4 (4:3 DAR)",
        3 => "11:8 (PAL)",
        _ => "1:1",
    }
}

fn palette_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    let mut items: Vec<MenuItemSpec> = ids::PALETTE_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            radio(
                ids::PALETTE_ITEM + index as u16,
                *name,
                snapshot.palette == *name,
                true,
            )
        })
        .collect();
    items.push(SEPARATOR);
    items.push(action(ids::PALETTE_FROM_FILE, "From File...", true));
    items.push(action(ids::PALETTE_EDITOR, "Palette Editor...", true));
    items
}

fn emulation_items(snapshot: &MenuSnapshot) -> Vec<MenuItemSpec> {
    vec![
        check(ids::PAUSE, "&Pause\tP", snapshot.paused, snapshot.has_media),
        action(ids::FRAME_ADVANCE, "Frame Ad&vance\t.", snapshot.has_media),
        check(
            ids::FAST_FORWARD,
            "Toggle &Fast Forward\t`",
            snapshot.fast,
            snapshot.has_media,
        ),
        SEPARATOR,
        action(ids::SOFT_RESET, "&Soft Reset\tR", snapshot.has_media),
        action(ids::HARD_RESET, "&Hard Reset\tT", snapshot.has_media),
        action(ids::TURN_OFF, "Turn &Off", snapshot.has_media),
        submenu(ids::FDS, "FDS", fds_items(snapshot)),
        submenu(ids::STUDYBOX, "StudyBox", studybox_items(snapshot)),
        SEPARATOR,
        action(ids::SAVE_STATE, "&Save State\tF5", snapshot.has_media),
        action(ids::LOAD_STATE, "&Load State\tF8", snapshot.has_media),
        submenu(ids::SLOT, "S&lot", slot_items(snapshot)),
        action(
            ids::SAVE_STATE_AS,
            "Save State to &File...",
            snapshot.has_media,
        ),
        action(
            ids::LOAD_STATE_FROM,
            "Load State from File...",
            snapshot.has_media,
        ),
        SEPARATOR,
        action(ids::SCREENSHOT, "Save &Screenshot\tF9", snapshot.has_media),
        action(
            ids::SCREENSHOT_1X,
            "Save Unaltered NES Screen (&1x)",
            snapshot.has_media,
        ),
        action(
            ids::RECORD_AVI,
            if snapshot.recording_avi {
                "Stop AVI Recording"
            } else {
                "Record &AVI..."
            },
            snapshot.has_media,
        ),
        action(
            ids::RECORD_WAV,
            if snapshot.recording_wav {
                "Stop WAV Recording"
            } else {
                "Start WAV &Recording"
            },
            snapshot.has_media,
        ),
        SEPARATOR,
        action(ids::CHEATS, "&Cheats...", snapshot.has_media),
        action(ids::NSF_LIST, "NSF Track &List...", snapshot.is_nsf),
        action(
            ids::HEADER_EDITOR,
            "&Header Editor...",
            snapshot.has_media && !snapshot.is_nsf && !snapshot.is_studybox,
        ),
        SEPARATOR,
        submenu(
            ids::PER_GAME,
            "&Per-Game Settings",
            vec![
                action(
                    ids::PER_GAME_SAVE,
                    "Save Current Video Settings for This ROM",
                    snapshot.has_media,
                ),
                action(
                    ids::PER_GAME_CLEAR,
                    "Clear Entry for This ROM",
                    snapshot.has_media,
                ),
            ],
        ),
    ]
}

/// The full application menu (5 levels deep including sub-submenus).
pub fn build_menu(snapshot: &MenuSnapshot, popup: bool) -> MenuSpec {
    let mut items = vec![
        submenu(
            ids::FILE_ROOT,
            "&File",
            vec![
                action(ids::OPEN, "&Open ROM...\tCtrl+O", true),
                submenu(ids::RECENT, "Recent Roms", recent_items(snapshot)),
                action(
                    ids::APPLY_PATCH,
                    "Apply &Patch...",
                    snapshot.has_media && !snapshot.is_nsf && !snapshot.is_studybox,
                ),
                SEPARATOR,
                action(ids::CONFIG_FOLDER, "Open &Configuration Folder", true),
                SEPARATOR,
                action(ids::EXIT, "E&xit", true),
            ],
        ),
        submenu(ids::EMU_ROOT, "&Emulation", emulation_items(snapshot)),
        submenu(
            ids::OPTIONS_ROOT,
            "&Options",
            vec![
                submenu(
                    ids::SCALE,
                    "&Scale",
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
                action(ids::FULLSCREEN, "&Fullscreen\tAlt+Enter", true),
                submenu(
                    ids::FILTER,
                    "&Filter",
                    [
                        (0, "None"),
                        (1, "Scale2x"),
                        (2, "hq2x"),
                        (3, "xBRZ"),
                    ]
                    .into_iter()
                    .map(|(value, name)| {
                        radio(
                            ids::FILTER_ITEM + value as u16,
                            name,
                            snapshot.filter == value,
                            value != 3 || snapshot.filter_xbrz_available,
                        )
                    })
                    .collect(),
                ),
                submenu(
                    ids::ASPECT,
                    "&Aspect Ratio",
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
                submenu(ids::PALETTE, "&Palette", palette_items(snapshot)),
                submenu(ids::SHADER, "&Shader", shader_items(snapshot)),
                SEPARATOR,
                check(
                    ids::SHOW_FPS,
                    "Show &FPS (OSD)",
                    snapshot.show_fps,
                    true,
                ),
                check(
                    ids::SHOW_INPUT,
                    "Show &Input (OSD)",
                    snapshot.show_input,
                    true,
                ),
                check(ids::VSYNC, "&VSync", snapshot.vsync, true),
                SEPARATOR,
                action(ids::SETTINGS_GENERAL, "&General Settings...\tF12", true),
                action(ids::SETTINGS_VIDEO, "&Video Settings...", true),
                action(ids::SETTINGS_AUDIO, "&Audio Settings...", true),
                action(ids::SETTINGS_INPUT, "&Input Settings...", true),
                action(ids::SETTINGS_SHORTCUTS, "Short&cut Settings...", true),
                SEPARATOR,
                action(ids::SHOW_LOG, "Show &Log", true),
            ],
        ),
        submenu(ids::SKIN_ROOT, "S&kin", skin_items(snapshot)),
        submenu(ids::HELP_ROOT, "&Help", vec![action(ids::ABOUT, "&About...", true)]),
    ];
    if popup {
        items.push(SEPARATOR);
        items.push(action(ids::SKIN_RETURN_NORMAL, "Return to normal window", true));
        items.push(submenu(
            ids::SKIN_OPACITY,
            "Skin opacity",
            opacity_items(ids::SKIN_OPACITY_ITEM, snapshot.active_skin_opacity),
        ));
        items.push(submenu(
            ids::VIEWPORT_OPACITY,
            "Viewport opacity",
            opacity_items(ids::VIEWPORT_OPACITY_ITEM, snapshot.active_skin_viewport_opacity),
        ));
        items.push(submenu(
            ids::SKIN_SIZE,
            "Skin size",
            skin_size_items(snapshot),
        ));
        items.push(action(ids::SKIN_DEFAULTS, "Use skin defaults", true));
        items.push(action(ids::SKIN_EXIT, "E&xit", true));
    }
    MenuSpec { items }
}

/// Dynamic submenu payloads keyed by logical submenu id.
fn dynamic_items(snapshot: &MenuSnapshot, id: u16) -> Option<Vec<MenuItemSpec>> {
    Some(match id {
        ids::RECENT => recent_items(snapshot),
        ids::SLOT => slot_items(snapshot),
        ids::FDS => fds_items(snapshot),
        ids::STUDYBOX => studybox_items(snapshot),
        ids::SKIN_ROOT => skin_items(snapshot),
        ids::SHADER => shader_items(snapshot),
        _ => return None,
    })
}

/// Re-applies `snapshot` to the popup about to be displayed (`WM_INITMENUPOPUP`).
///
/// Dynamic submenus are rebuilt in place; every other item is updated by command id through the
/// registry that maps ids to their owning popup, so refresh never depends on recursive lookups.
pub fn apply_snapshot(
    snapshot: &MenuSnapshot,
    handle: &MenuHandle,
    popup_hmenu: isize,
) -> Result<(), String> {
    if let Some(id) = handle.popup_id(popup_hmenu) {
        if let Some(items) = dynamic_items(snapshot, id) {
            handle.rebuild(popup_hmenu, &items)?;
            return Ok(());
        }
    }
    for (id, text, checked, enabled) in fixed_states(snapshot) {
        if popup_hmenu != 0 && handle.owner_of_item(id) != Some(popup_hmenu) {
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
            "Apply &Patch...".into(),
            None,
            snapshot.has_media && !snapshot.is_nsf && !snapshot.is_studybox,
        ),
        (
            ids::PER_GAME_SAVE,
            "Save Current Video Settings for This ROM".into(),
            None,
            snapshot.has_media,
        ),
        (
            ids::PER_GAME_CLEAR,
            "Clear Entry for This ROM".into(),
            None,
            snapshot.has_media,
        ),
        (
            ids::FULLSCREEN,
            "&Fullscreen\tAlt+Enter".into(),
            None,
            true,
        ),
        (
            ids::SHOW_FPS,
            "Show &FPS (OSD)".into(),
            Some(snapshot.show_fps),
            true,
        ),
        (
            ids::SHOW_INPUT,
            "Show &Input (OSD)".into(),
            Some(snapshot.show_input),
            true,
        ),
        (
            ids::VSYNC,
            "&VSync".into(),
            Some(snapshot.vsync),
            true,
        ),
    ];
    out.extend(emulation_items(snapshot).into_iter().filter_map(|item| {
        match item {
            MenuItemSpec::Action { id, text, enabled } => Some((id, text, None, enabled)),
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
            } => Some((id, text, Some(checked), enabled)),
            MenuItemSpec::Submenu { .. } | MenuItemSpec::Separator => None,
        }
    }));
    for scale in 1..=6i32 {
        out.push((
            ids::SCALE_ITEM + scale as u16 - 1,
            format!("&{scale}x"),
            Some(snapshot.scale == scale),
            true,
        ));
    }
    for value in 0..4i32 {
        out.push((
            ids::FILTER_ITEM + value as u16,
            ["None", "Scale2x", "hq2x", "xBRZ"][value as usize].to_string(),
            Some(snapshot.filter == value),
            value != 3 || snapshot.filter_xbrz_available,
        ));
        // A fixed skin PAR disables every Aspect Ratio entry (§5.4).
        out.push((
            ids::ASPECT_ITEM + value as u16,
            aspect_label(value).to_string(),
            Some(snapshot.aspect == value),
            !snapshot.aspect_locked,
        ));
    }
    for (index, name) in ids::PALETTE_NAMES.iter().enumerate() {
        out.push((
            ids::PALETTE_ITEM + index as u16,
            (*name).to_string(),
            Some(snapshot.palette == *name),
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
            format!(
                "Slot {}{}",
                index + 1,
                if snapshot.slots_used[index] {
                    ""
                } else {
                    " (empty)"
                }
            ),
            Some(usize::from(snapshot.slot) == index),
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

/// Registry lookup helper for tests / probes.
pub fn popup_id(registry: &MenuRegistry, hmenu: isize) -> Option<u16> {
    registry.popup_id(hmenu)
}
