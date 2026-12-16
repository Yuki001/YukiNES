//! Cheats dialog + nested Add/Edit sub-dialog.
//!
//! Parsing/formatting is delegated to `yukines_bridge::tools` (`CheatFile`,
//! `GameGenie`, `ProActionRocky`); this module only owns the dialog state and
//! the `.cht` file round-trip.

use crate::i18n::{t, tf};
use crate::ui::cheat_finder::{self, CheatFinder};
use crate::ui::dialogs::{page_with_footer, single_page, SessionAction};
use std::path::{Path, PathBuf};
use yukines_bridge::tools::{Cheat, CheatFile, GameGenie, ProActionRocky};
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

/// Fixed label column for the nested cheat editor.
pub const CHEAT_LABEL_DIP: i32 = 135;
pub const MIN_LIST_HEIGHT_DIP: i32 = 4 * yukines_native_ui::ROW_H_DIP;

pub mod ids {
    pub const LIST: u16 = 3001;
    pub const ADD: u16 = 3002;
    pub const EDIT: u16 = 3003;
    pub const DELETE: u16 = 3004;
    pub const TOGGLE: u16 = 3005;
    pub const CLEAR_ALL: u16 = 3006;
    pub const IMPORT: u16 = 3007;
    pub const EXPORT: u16 = 3008;
    pub const SAVE: u16 = 3009;
    pub const HINT: u16 = 3010;
}

pub mod edit_ids {
    pub const FORMAT: u16 = 3101;
    pub const CODE: u16 = 3102;
    pub const ADDRESS: u16 = 3103;
    pub const VALUE: u16 = 3104;
    pub const COMPARE: u16 = 3105;
    pub const HAS_COMPARE: u16 = 3106;
    pub const ENABLED: u16 = 3107;
    pub const DESCRIPTION: u16 = 3108;
    pub const HINT: u16 = 3109;
}

/// Cheat code families supported by the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheatFormat {
    GameGenie6,
    GameGenie8,
    ProActionRocky,
    Ram,
}

impl CheatFormat {
    pub fn labels() -> Vec<String> {
        vec![
            t("cheats.format.gg6"),
            t("cheats.format.gg8"),
            t("cheats.format.par"),
            t("cheats.format.ram"),
        ]
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::GameGenie8,
            2 => Self::ProActionRocky,
            3 => Self::Ram,
            _ => Self::GameGenie6,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::GameGenie6 => 0,
            Self::GameGenie8 => 1,
            Self::ProActionRocky => 2,
            Self::Ram => 3,
        }
    }

    /// Best-effort format detection when opening an existing cheat.
    pub fn detect(cheat: &Cheat) -> Self {
        if cheat.address < 0x8000 {
            Self::Ram
        } else if cheat.has_compare {
            Self::GameGenie8
        } else {
            Self::GameGenie6
        }
    }

    pub fn encode(self, cheat: &Cheat) -> String {
        match self {
            Self::GameGenie6 | Self::GameGenie8 => GameGenie::encode(cheat),
            Self::ProActionRocky => ProActionRocky::encode(cheat),
            Self::Ram => format!("{:04X}:{:02X}", cheat.address, cheat.value),
        }
    }
}

/// Loads native or community cheat files.
pub fn load_cheat_file(path: &Path) -> Result<Vec<Cheat>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path:?}: {error}"))?;
    let parsed = CheatFile::parse(&text);
    if parsed.cheats.is_empty() && parsed.skipped > 0 {
        return Err(t("cheats.invalid_file"));
    }
    Ok(parsed.cheats)
}

/// Saves a `.cht` file atomically.
pub fn save_cheat_file(path: &Path, cheats: &[Cheat]) -> Result<(), String> {
    let mut text = String::new();
    for cheat in cheats {
        text.push_str(&CheatFile::format_line(cheat));
        text.push('\n');
    }
    crate::config::atomic_write(path, text.as_bytes()).map_err(|error| error.to_string())
}

/// Default `.cht` path for a ROM (`<rom>.cht`).
pub fn cheat_path_for(rom: Option<&Path>) -> Option<PathBuf> {
    let rom = rom?;
    let mut name = rom.as_os_str().to_os_string();
    name.push(".cht");
    Some(PathBuf::from(name))
}

pub struct CheatsState {
    pub model: DialogModel,
    pub finder: CheatFinder,
    pub cheats: Vec<Cheat>,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub status: String,
}

impl CheatsState {
    pub fn new(rom: Option<&Path>) -> Self {
        Self::for_path(cheat_path_for(rom))
    }

    pub fn for_path(path: Option<PathBuf>) -> Self {
        let (cheats, status) = match path.as_deref() {
            Some(existing) if existing.exists() => match load_cheat_file(existing) {
                Ok(cheats) => {
                    let display = existing.display().to_string();
                    (cheats, tf("cheats.status_loaded", &[("path", &display)]))
                }
                Err(error) => (Vec::new(), error),
            },
            Some(_) => (Vec::new(), t("cheats.status_no_file")),
            None => (Vec::new(), t("cheats.status_no_rom")),
        };
        let mut model = DialogModel::new();
        model.define_index(ids::LIST, 0);
        model.define_bool(cheat_finder::WRAM, false);
        model.define_index(cheat_finder::RESULTS, 0);
        model.define_text(cheat_finder::VALUE, String::new());
        Self {
            model,
            finder: CheatFinder::default(),
            cheats,
            path,
            dirty: false,
            status,
        }
    }

    pub fn spec(&self) -> DialogSpec {
        let items = self.list_items();
        let selected = self.model.index_at(ids::LIST, 0);
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::Control(
                    DialogControlSpec::listview(ids::LIST, items, selected)
                        .with_height(388)
                        .with_min_list_height(MIN_LIST_HEIGHT_DIP),
                ),
                DialogLayoutSpec::hstack(
                    8,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::button(ids::ADD, t("cheats.add"), false)),
                        DialogLayoutSpec::Control(DialogControlSpec::button(ids::EDIT, t("cheats.edit"), false)),
                        DialogLayoutSpec::Control(DialogControlSpec::button(ids::DELETE, t("cheats.delete"), false)),
                        DialogLayoutSpec::Control(DialogControlSpec::button(ids::TOGGLE, t("cheats.toggle"), false)),
                    ],
                ),
                DialogLayoutSpec::hstack(
                    8,
                    vec![
                        DialogLayoutSpec::Control(DialogControlSpec::button(ids::CLEAR_ALL, t("cheats.clear_all"), false)),
                        DialogLayoutSpec::Control(DialogControlSpec::button(ids::IMPORT, t("cheats.import"), false)),
                        DialogLayoutSpec::Control(DialogControlSpec::button(ids::EXPORT, t("cheats.export"), false)),
                    ],
                ),
                DialogLayoutSpec::Control(DialogControlSpec::label(ids::HINT, self.status_line())),
            ],
        );
        let mut spec = page_with_footer(
            &t("cheats.title"),
            720,
            0,
            layout,
            vec![
                DialogControlSpec::button(yukines_native_ui::dialog_ids::OK, t("common.ok"), true),
                DialogControlSpec::button(yukines_native_ui::dialog_ids::CANCEL, t("common.cancel"), false),
            ],
        );
        spec.tabs[0].title = t("cheats.title");
        if self.path.is_some() {
            spec.tabs.push(self.finder_tab());
        }
        spec
    }

    /// Status line shown under the list ("2 cheat(s) - No saved .cht file yet").
    pub fn status_line(&self) -> String {
        let count = self.cheats.len().to_string();
        tf("cheats.status_line", &[("count", &count), ("status", &self.status)])
    }

    pub fn list_items(&self) -> Vec<String> {
        self.cheats
            .iter()
            .enumerate()
            .map(|(index, cheat)| {
                format!(
                    "{:02} {} {:04X}:{:02X}{}{}",
                    index + 1,
                    if cheat.enabled { "[x]" } else { "[ ]" },
                    cheat.address,
                    cheat.value,
                    if cheat.has_compare {
                        format!(" (cmp {:02X})", cheat.compare)
                    } else {
                        String::new()
                    },
                    if cheat.description.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", cheat.description)
                    }
                )
            })
            .collect()
    }

    pub fn selected(&self) -> Option<usize> {
        (!self.cheats.is_empty())
            .then(|| self.model.index_at(ids::LIST, 0).min(self.cheats.len() - 1))
    }

    pub fn select(&mut self, index: usize) {
        self.model.set_index(ids::LIST, index);
    }

    pub fn add(&mut self, cheat: Cheat) {
        self.cheats.push(cheat);
        self.model.set_index(ids::LIST, self.cheats.len() - 1);
        self.dirty = true;
    }

    pub fn replace(&mut self, index: usize, cheat: Cheat) {
        if let Some(slot) = self.cheats.get_mut(index) {
            *slot = cheat;
            self.dirty = true;
        }
    }

    pub fn delete(&mut self, index: usize) {
        if index < self.cheats.len() {
            self.cheats.remove(index);
            self.model
                .set_index(ids::LIST, index.min(self.cheats.len().saturating_sub(1)));
            self.dirty = true;
        }
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some(cheat) = self.cheats.get_mut(index) {
            cheat.enabled = !cheat.enabled;
            self.dirty = true;
        }
    }

    pub fn clear_all(&mut self) {
        self.cheats.clear();
        self.model.set_index(ids::LIST, 0);
        self.dirty = true;
    }

    /// Saves the current list to `path` (or the ROM-derived `.cht` path).
    pub fn save(&mut self) -> Result<Vec<SessionAction>, String> {
        let Some(path) = self.path.clone() else {
            return Err(t("cheats.status_no_rom_save"));
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        save_cheat_file(&path, &self.cheats)?;
        self.dirty = false;
        let count = self.cheats.len().to_string();
        let display = path.display().to_string();
        self.status = tf("cheats.status_saved", &[("count", &count), ("path", &display)]);
        Ok(vec![
            SessionAction::SetCheats(self.cheats.clone()),
            SessionAction::Status(self.status.clone()),
        ])
    }

    pub fn import(&mut self, path: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{path:?}: {error}"))?;
        let parsed = CheatFile::parse(&text);
        if parsed.cheats.is_empty() {
            return Err(t("cheats.invalid_file"));
        }
        let count = parsed.cheats.len().to_string();
        self.select(self.cheats.len());
        self.cheats.extend(parsed.cheats);
        self.dirty = true;
        self.status = tf("cheats.status_imported", &[("count", &count), ("skipped", &parsed.skipped.to_string())]);
        Ok(())
    }

    pub fn export(&mut self, path: &Path) -> Result<(), String> {
        save_cheat_file(path, &self.cheats)?;
        let count = self.cheats.len().to_string();
        let display = path.display().to_string();
        self.status = tf("cheats.status_exported", &[("count", &count), ("path", &display)]);
        Ok(())
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        Vec::new()
    }

    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        if !self.dirty {
            return Ok(Vec::new());
        }
        self.model.mark_applied();
        match self.save() {
            Ok(mut actions) => {
                actions.push(SessionAction::Status(t("cheats.status_applied")));
                Ok(actions)
            }
            Err(_) => Ok(vec![
                SessionAction::SetCheats(self.cheats.clone()),
                SessionAction::Status(t("cheats.status_applied_no_path")),
            ]),
        }
    }

    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        Vec::new()
    }
}

/// Nested Add/Edit cheat sub-dialog state.
pub struct CheatEditState {
    pub model: DialogModel,
    pub index: Option<usize>,
    pub format: CheatFormat,
    pub error: String,
}

impl CheatEditState {
    pub fn new(existing: Option<(usize, &Cheat)>) -> Self {
        let mut model = DialogModel::new();
        let (index, cheat) = match existing {
            Some((index, cheat)) => (Some(index), cheat.clone()),
            None => (None, Cheat::default()),
        };
        let format = existing
            .map(|(_, cheat)| CheatFormat::detect(cheat))
            .unwrap_or(CheatFormat::GameGenie6);
        model.define_index(edit_ids::FORMAT, format.index());
        model.define_text(edit_ids::CODE, format.encode(&cheat));
        model.define_int(edit_ids::ADDRESS, i64::from(cheat.address));
        model.define_int(edit_ids::VALUE, i64::from(cheat.value));
        model.define_int(edit_ids::COMPARE, i64::from(cheat.compare));
        model.define_bool(edit_ids::HAS_COMPARE, cheat.has_compare);
        model.define_bool(edit_ids::ENABLED, cheat.enabled);
        model.define_text(edit_ids::DESCRIPTION, cheat.description.clone());
        Self {
            model,
            index,
            format,
            error: String::new(),
        }
    }

    pub fn spec(&self) -> DialogSpec {
        let is_ram = self.format == CheatFormat::Ram;
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::row_w(
                    CHEAT_LABEL_DIP,
                    DialogControlSpec::label(9100, t("cheats.edit_format")),
                    DialogControlSpec::combo(
                        edit_ids::FORMAT,
                        CheatFormat::labels(),
                        self.model.index_at(edit_ids::FORMAT, 0),
                        240,
                    ),
                ),
                DialogLayoutSpec::row_w(
                    CHEAT_LABEL_DIP,
                    DialogControlSpec::label(9101, t("cheats.edit_code")),
                    DialogControlSpec::edit(
                        edit_ids::CODE,
                        self.model.text_at(edit_ids::CODE),
                    ),
                ),
                DialogLayoutSpec::row_w(
                    CHEAT_LABEL_DIP,
                    DialogControlSpec::label(9102, t("cheats.edit_address")),
                    DialogControlSpec::spin(
                        edit_ids::ADDRESS,
                        self.model.int_at(edit_ids::ADDRESS, 0),
                        0,
                        0xFFFF,
                    ),
                ),
                DialogLayoutSpec::row_w(
                    CHEAT_LABEL_DIP,
                    DialogControlSpec::label(9103, t("cheats.edit_value")),
                    DialogControlSpec::spin(
                        edit_ids::VALUE,
                        self.model.int_at(edit_ids::VALUE, 0),
                        0,
                        0xFF,
                    ),
                ),
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    edit_ids::HAS_COMPARE,
                    t("cheats.edit_has_compare"),
                    self.model.bool_at(edit_ids::HAS_COMPARE, false),
                )),
                DialogLayoutSpec::row_w(
                    CHEAT_LABEL_DIP,
                    DialogControlSpec::label(9104, t("cheats.edit_compare")),
                    DialogControlSpec::spin(
                        edit_ids::COMPARE,
                        self.model.int_at(edit_ids::COMPARE, 0),
                        0,
                        0xFF,
                    ),
                ),
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    edit_ids::ENABLED,
                    t("cheats.edit_enabled"),
                    self.model.bool_at(edit_ids::ENABLED, true),
                )),
                DialogLayoutSpec::row_w(
                    CHEAT_LABEL_DIP,
                    DialogControlSpec::label(9105, t("cheats.edit_description")),
                    DialogControlSpec::edit(
                        edit_ids::DESCRIPTION,
                        self.model.text_at(edit_ids::DESCRIPTION),
                    ),
                ),
                DialogLayoutSpec::Control(DialogControlSpec::hint(
                    edit_ids::HINT,
                    if is_ram {
                        t("cheats.edit_hint_ram")
                    } else {
                        t("cheats.edit_hint_gg")
                    },
                )),
                DialogLayoutSpec::Control(DialogControlSpec::label(9106, self.error.clone())),
            ],
        );
        let title = if self.index.is_some() {
            t("cheats.edit_title_edit")
        } else {
            t("cheats.edit_title_add")
        };
        single_page(&title, 560, 0, layout)
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        if id == edit_ids::CODE {
            self.sync_from_code();
        }
        if id == edit_ids::FORMAT {
            let format = CheatFormat::from_index(self.model.index_at(edit_ids::FORMAT, 0));
            if format != self.format {
                self.format = format;
                // Convert the current code into the new representation.
                if let Ok(cheat) = self.build() {
                    let encoded = self.format.encode(&cheat);
                    self.model.set_text(edit_ids::CODE, encoded);
                }
            }
        }
        Vec::new()
    }

    /// Decodes the code field into the numeric fields (address/value/compare).
    pub fn sync_from_code(&mut self) {
        let format = CheatFormat::from_index(self.model.index_at(edit_ids::FORMAT, 0));
        let code = self.model.text_at(edit_ids::CODE).trim().to_string();
        let decoded = match format {
            CheatFormat::GameGenie6 | CheatFormat::GameGenie8 => GameGenie::decode(&code),
            CheatFormat::ProActionRocky => ProActionRocky::decode(&code),
            CheatFormat::Ram => None,
        };
        if let Some(cheat) = decoded {
            self.model.set_int(edit_ids::ADDRESS, i64::from(cheat.address));
            self.model.set_int(edit_ids::VALUE, i64::from(cheat.value));
            self.model.set_bool(edit_ids::HAS_COMPARE, cheat.has_compare);
            self.model.set_int(edit_ids::COMPARE, i64::from(cheat.compare));
        }
    }

    /// Validates and produces the cheat described by the dialog.
    pub fn build(&self) -> Result<Cheat, String> {
        let format = CheatFormat::from_index(self.model.index_at(edit_ids::FORMAT, 0));
        let code = self.model.text_at(edit_ids::CODE).trim().to_string();
        let mut cheat = match format {
            CheatFormat::GameGenie6 | CheatFormat::GameGenie8 => {
                let decoded = GameGenie::decode(&code).ok_or_else(|| {
                    let quoted = format!("{code:?}");
                    tf("cheats.edit_err_gg_invalid", &[("code", &quoted)])
                })?;
                let expected = if format == CheatFormat::GameGenie8 { 8 } else { 6 };
                if code.len() != expected {
                    let exp = expected.to_string();
                    return Err(tf("cheats.edit_err_gg_len", &[("expected", &exp)]));
                }
                decoded
            }
            CheatFormat::ProActionRocky => ProActionRocky::decode(&code).ok_or_else(|| {
                let quoted = format!("{code:?}");
                tf("cheats.edit_err_par_invalid", &[("code", &quoted)])
            })?,
            CheatFormat::Ram => Cheat {
                address: self.model.int_at(edit_ids::ADDRESS, 0).clamp(0, 0xFFFF) as u16,
                value: self.model.int_at(edit_ids::VALUE, 0).clamp(0, 0xFF) as u8,
                ..Cheat::default()
            },
        };
        if format == CheatFormat::Ram {
            cheat.has_compare = self.model.bool_at(edit_ids::HAS_COMPARE, false);
            if cheat.has_compare {
                cheat.compare = self.model.int_at(edit_ids::COMPARE, 0).clamp(0, 0xFF) as u8;
            }
        }
        cheat.enabled = self.model.bool_at(edit_ids::ENABLED, true);
        cheat.description = self.model.text_at(edit_ids::DESCRIPTION).to_string();
        Ok(cheat)
    }

    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        match self.build() {
            Ok(_) => {
                self.model.mark_applied();
                Ok(Vec::new())
            }
            Err(error) => {
                self.error = error.clone();
                Err(error)
            }
        }
    }

    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        Vec::new()
    }
}
