//! iNES / NES 2.0 header editor.
//!
//! * Archived media is read-only: the header belongs to an archive entry, so we
//!   refuse write-back with an explicit notice.
//! * The first write-back to a loose `.nes` file creates `<rom>.bak` with the
//!   original bytes and never overwrites an existing backup.
//! * Header fields are validated (`InesHeader::build` + `validate_image_len`)
//!   before writing, and the media is reloaded afterwards.

use crate::ui::dialogs::{page_with_footer, SessionAction};
use std::path::{Path, PathBuf};
use yukines_bridge::tools::InesHeader;
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

pub mod ids {
    pub const FORMAT: u16 = 6001;
    pub const MAPPER: u16 = 6002;
    pub const SUBMAPPER: u16 = 6003;
    pub const PRG: u16 = 6004;
    pub const CHR: u16 = 6005;
    pub const MIRRORING: u16 = 6006;
    pub const BATTERY: u16 = 6007;
    pub const TRAINER: u16 = 6008;
    pub const FOUR_SCREEN: u16 = 6009;
    pub const BYTE8: u16 = 6010;
    pub const SAVE: u16 = 6011;
    pub const INFO: u16 = 6012;
    pub const VALIDATION: u16 = 6013;
    pub const HINT: u16 = 6014;
}

pub const MIRROR_NAMES: [&str; 4] = ["Horizontal", "Vertical", "Four screen", "Single screen"];

/// Fixed label column, matching `HeaderEditorForm.cs`.
pub const HEADER_LABEL_DIP: i32 = 145;

pub struct HeaderState {
    pub model: DialogModel,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub read_only: bool,
    pub read_only_reason: String,
    pub status: String,
}

impl HeaderState {
    /// Loads the header of `path`. `bytes` must be the raw (un-patched) media.
    pub fn open(path: &Path, bytes: Vec<u8>, archived: bool) -> Result<Self, String> {
        let header = InesHeader::parse(&bytes).map_err(|error| error.to_string())?;
        let mut model = DialogModel::new();
        model.define_index(ids::FORMAT, usize::from(header.nes2));
        model.define_int(ids::MAPPER, i64::from(header.mapper));
        model.define_int(ids::SUBMAPPER, i64::from(header.submapper));
        model.define_int(ids::PRG, i64::from(header.prg_size_byte));
        model.define_int(ids::CHR, i64::from(header.chr_size_byte));
        model.define_index(ids::MIRRORING, usize::from(header.flags6_low & 0x01));
        model.define_bool(ids::BATTERY, header.flags6_low & 0x02 != 0);
        model.define_bool(ids::TRAINER, header.flags6_low & 0x04 != 0);
        model.define_bool(ids::FOUR_SCREEN, header.flags6_low & 0x08 != 0);
        model.define_int(ids::BYTE8, i64::from(header.byte8_ines));
        let read_only_reason = if archived {
            "This ROM was loaded from an archive. The header is read-only.".to_string()
        } else {
            String::new()
        };
        Ok(Self {
            model,
            path: path.to_path_buf(),
            bytes,
            read_only: archived,
            read_only_reason,
            status: String::new(),
        })
    }

    pub fn spec(&self) -> DialogSpec {
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::label(
                    ids::INFO,
                    format!("{} ({} bytes)", self.path.display(), self.bytes.len()),
                )),
                DialogLayoutSpec::Control(DialogControlSpec::hint(
                    ids::HINT,
                    if self.read_only {
                        self.read_only_reason.clone()
                    } else {
                        "The first save creates <rom>.bak; an existing .bak is never overwritten."
                            .to_string()
                    },
                )),
                DialogLayoutSpec::row_w(
                    HEADER_LABEL_DIP,
                    DialogControlSpec::label(9100, "Header format"),
                    DialogControlSpec::combo(
                        ids::FORMAT,
                        ["iNES", "NES 2.0"].iter().map(|s| s.to_string()).collect(),
                        self.model.index_at(ids::FORMAT, 0),
                        150,
                    ),
                ),
                DialogLayoutSpec::row_w(
                    HEADER_LABEL_DIP,
                    DialogControlSpec::label(9101, "Mapper number"),
                    DialogControlSpec::spin(
                        ids::MAPPER,
                        self.model.int_at(ids::MAPPER, 0),
                        0,
                        4095,
                    ),
                ),
                DialogLayoutSpec::row_w(
                    HEADER_LABEL_DIP,
                    DialogControlSpec::label(9102, "Submapper"),
                    DialogControlSpec::spin(
                        ids::SUBMAPPER,
                        self.model.int_at(ids::SUBMAPPER, 0),
                        0,
                        15,
                    ),
                ),
                DialogLayoutSpec::row_w(
                    HEADER_LABEL_DIP,
                    DialogControlSpec::label(9103, "PRG size byte"),
                    DialogControlSpec::spin(ids::PRG, self.model.int_at(ids::PRG, 1), 0, 255),
                ),
                DialogLayoutSpec::row_w(
                    HEADER_LABEL_DIP,
                    DialogControlSpec::label(9104, "CHR size byte"),
                    DialogControlSpec::spin(ids::CHR, self.model.int_at(ids::CHR, 1), 0, 255),
                ),
                DialogLayoutSpec::row_w(
                    HEADER_LABEL_DIP,
                    DialogControlSpec::label(9105, "Mirroring"),
                    DialogControlSpec::combo(
                        ids::MIRRORING,
                        MIRROR_NAMES.iter().map(|s| s.to_string()).collect(),
                        self.model.index_at(ids::MIRRORING, 0),
                        150,
                    ),
                ),
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    ids::BATTERY,
                    "Battery-backed save RAM",
                    self.model.bool_at(ids::BATTERY, false),
                )),
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    ids::TRAINER,
                    "Contains a 512-byte trainer",
                    self.model.bool_at(ids::TRAINER, false),
                )),
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    ids::FOUR_SCREEN,
                    "Four-screen VRAM",
                    self.model.bool_at(ids::FOUR_SCREEN, false),
                )),
                DialogLayoutSpec::row_w(
                    HEADER_LABEL_DIP,
                    DialogControlSpec::label(9106, "iNES byte 8"),
                    DialogControlSpec::spin(
                        ids::BYTE8,
                        self.model.int_at(ids::BYTE8, 0),
                        0,
                        255,
                    ),
                ),
                DialogLayoutSpec::Control(DialogControlSpec::label(
                    ids::VALIDATION,
                    self.status.clone(),
                )),
            ],
        );
        page_with_footer(
            "Header Editor",
            620,
            0,
            layout,
            vec![
                DialogControlSpec::button(ids::SAVE, "Save to ROM file", false),
                DialogControlSpec::button(
                    yukines_native_ui::dialog_ids::CANCEL,
                    "Close",
                    true,
                ),
            ],
        )
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        Vec::new()
    }

    /// Builds a header from the current dialog values.
    pub fn header(&self) -> Result<InesHeader, String> {
        let m = &self.model;
        let nes2 = m.index_at(ids::FORMAT, 0) == 1;
        let mut flags6_low = m.index_at(ids::MIRRORING, 0).min(1) as u8;
        if m.bool_at(ids::BATTERY, false) {
            flags6_low |= 0x02;
        }
        if m.bool_at(ids::TRAINER, false) {
            flags6_low |= 0x04;
        }
        if m.bool_at(ids::FOUR_SCREEN, false) {
            flags6_low |= 0x08;
        }
        let header = InesHeader {
            nes2,
            mapper: m.int_at(ids::MAPPER, 0).clamp(0, 4095) as u16,
            submapper: m.int_at(ids::SUBMAPPER, 0).clamp(0, 15) as u8,
            prg_size_byte: m.int_at(ids::PRG, 1).clamp(0, 255) as u8,
            chr_size_byte: m.int_at(ids::CHR, 1).clamp(0, 255) as u8,
            flags6_low,
            flags7_low: 0,
            byte8_ines: m.int_at(ids::BYTE8, 0).clamp(0, 255) as u8,
            tail: [0; 7],
        };
        header.build().map_err(|error| error.to_string())?;
        header
            .validate_image_len(self.bytes.len() as u64)
            .map_err(|error| error.to_string())?;
        Ok(header)
    }

    /// Backup path (`<rom>.bak`), created once and never overwritten.
    pub fn backup_path(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_os_string();
        name.push(".bak");
        PathBuf::from(name)
    }

    /// Writes the edited header back to the loose `.nes` file and asks for a reload.
    pub fn write_back(&mut self) -> Result<Vec<SessionAction>, String> {
        if self.read_only {
            self.status = self.read_only_reason.clone();
            return Err(self.read_only_reason.clone());
        }
        if self.bytes.len() < 16 {
            return Err("Media is shorter than a 16-byte iNES header.".to_string());
        }
        let header = self.header()?;
        let built = header.build().map_err(|error| error.to_string())?;
        let backup = self.backup_path();
        if !backup.exists() {
            crate::config::atomic_write(&backup, &self.bytes)
                .map_err(|error| format!("could not create {}: {error}", backup.display()))?;
        }
        let mut updated = self.bytes.clone();
        updated[..16].copy_from_slice(&built);
        crate::config::atomic_write(&self.path, &updated)
            .map_err(|error| format!("could not write {}: {error}", self.path.display()))?;
        self.bytes = updated;
        self.status = format!("Header written to {}", self.path.display());
        Ok(vec![
            SessionAction::ReloadMedia,
            SessionAction::Status(self.status.clone()),
        ])
    }

    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        // Archived media and unchanged headers are no-ops: `OK` must not
        // turn into a failed write.
        if self.read_only || !self.model.is_dirty() {
            self.model.mark_applied();
            return Ok(Vec::new());
        }
        let actions = self.write_back()?;
        self.model.mark_applied();
        Ok(actions)
    }

    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        Vec::new()
    }

    /// Backup path used by `--probe-ui` assertions.
    pub fn backup(&self) -> PathBuf {
        self.backup_path()
    }
}
