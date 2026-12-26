//! FCEUX-style "Record input" and "Play Movie" configuration dialogs.
//!
//! Both dialogs are modal: opening one pauses emulation, confirming starts the
//! recording/playback and closes the dialog, and cancelling leaves emulation
//! untouched. The layout mirrors the FCEUX Movie Record / Movie Play windows:
//! file picker, record source / playback parameters and movie metadata.

use crate::i18n::{t, tf};
use crate::movie::{md5_text, MoviePreview, MovieStartOptions, MovieSource};
use crate::ui::dialogs::page_with_footer;
use std::path::{Path, PathBuf};
use yukines_native_ui::{
    dialog_ids, DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec,
};

pub mod ids {
    pub const FILE: u16 = 6600;
    pub const BROWSE: u16 = 6601;
    pub const RECORD_FROM: u16 = 6602;
    pub const AUTHOR: u16 = 6603;
    pub const READ_ONLY: u16 = 6604;
    pub const STOP_FRAME_CHECK: u16 = 6605;
    pub const STOP_FRAME: u16 = 6606;
    pub const METADATA: u16 = 6607;
    pub const ERROR: u16 = 6608;
    pub const FILE_LABEL: u16 = 6609;
    pub const RECORD_FROM_LABEL: u16 = 6610;
    pub const AUTHOR_LABEL: u16 = 6611;
    pub const GROUP_PARAMETERS: u16 = 6612;
    pub const META_VALUE_BASE: u16 = 6620;
    pub const META_LABEL_BASE: u16 = 6630;
}

pub const META_COUNT: usize = 10;
/// Label column width for the metadata rows (DIP).
pub const META_LABEL_W_DIP: i32 = 170;
pub const DIALOG_W_DIP: i32 = 660;
pub const RECORD_DIALOG_W_DIP: i32 = 520;

pub const META_LABEL_KEYS: [&str; META_COUNT] = [
    "movie.meta.length",
    "movie.meta.frames",
    "movie.meta.record_count",
    "movie.meta.recorded_from",
    "movie.meta.rom_used",
    "movie.meta.rom_checksum",
    "movie.meta.current_rom_sum",
    "movie.meta.emulator_used",
    "movie.meta.pal",
    "movie.meta.new_ppu",
];

pub fn meta_value_id(index: usize) -> u16 {
    ids::META_VALUE_BASE + index as u16
}

pub fn meta_label_id(index: usize) -> u16 {
    ids::META_LABEL_BASE + index as u16
}

/// Which FCEUX-style movie dialog is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovieKind {
    Record,
    Play,
}

/// Validated values read from a movie dialog when the user confirms it.
#[derive(Debug, Clone)]
pub struct MoviePlan {
    pub record: bool,
    pub path: PathBuf,
    pub options: MovieStartOptions,
}

/// Default recording destination: `<rom stem>.<ext>` next to the ROM.
/// `ext` is `ymv`, `fm2` or `zip` (ZIP-compressed FM2).
pub fn default_record_path(rom: Option<&Path>, fallback_dir: &Path, ext: &str) -> PathBuf {
    let stem = rom
        .and_then(Path::file_stem)
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("movie");
    let dir = rom
        .and_then(Path::parent)
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(fallback_dir);
    dir.join(format!("{stem}.{ext}"))
}

pub struct MovieWindow {
    pub kind: MovieKind,
    pub model: DialogModel,
    pub preview: Option<MoviePreview>,
    pub error: String,
}

impl MovieWindow {
    /// Record input dialog, prefilled with the suggested movie path.
    pub fn record(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut model = DialogModel::new();
        model.define_text(ids::FILE, path.to_string_lossy());
        model.define_index(ids::RECORD_FROM, 0);
        model.define_text(ids::AUTHOR, "");
        model.define_text(ids::ERROR, "");
        Self {
            kind: MovieKind::Record,
            model,
            preview: None,
            error: String::new(),
        }
    }

    /// Play Movie dialog; starts with an empty file field like FCEUX.
    pub fn play() -> Self {
        let mut model = DialogModel::new();
        model.define_text(ids::FILE, "");
        model.define_bool(ids::READ_ONLY, true);
        model.define_bool(ids::STOP_FRAME_CHECK, false);
        model.define_int(ids::STOP_FRAME, 0);
        model.define_text(ids::ERROR, "");
        for index in 0..META_COUNT {
            model.define_text(meta_value_id(index), "-");
        }
        Self {
            kind: MovieKind::Play,
            model,
            preview: None,
            error: String::new(),
        }
    }

    pub fn name(&self) -> &'static str {
        match self.kind {
            MovieKind::Record => "MovieRecord",
            MovieKind::Play => "MoviePlay",
        }
    }

    pub fn is_record(&self) -> bool {
        self.kind == MovieKind::Record
    }

    pub fn is_play(&self) -> bool {
        self.kind == MovieKind::Play
    }

    pub fn path_text(&self) -> &str {
        self.model.text_at(ids::FILE).trim()
    }

    pub fn error_text(&self) -> &str {
        &self.error
    }

    pub fn stop_frame_enabled(&self) -> bool {
        self.model.bool_at(ids::STOP_FRAME_CHECK, false)
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        let error = error.into();
        self.model.set_text(ids::ERROR, error.clone());
        self.error = error;
    }

    /// Updates the file field from a browse result without clearing it.
    pub fn set_record_path(&mut self, path: &Path) {
        self.model.set_text(ids::FILE, path.to_string_lossy());
        self.set_error("");
    }

    /// Stores a browsed playback path and the inspected metadata (or error).
    pub fn set_play_result(&mut self, path: &Path, result: Result<MoviePreview, String>) {
        self.model.set_text(ids::FILE, path.to_string_lossy());
        match result {
            Ok(preview) => {
                self.write_metadata(Some(&preview));
                self.preview = Some(preview);
                self.set_error("");
            }
            Err(error) => {
                self.preview = None;
                self.write_metadata(None);
                self.set_error(error);
            }
        }
    }

    /// Discards inspected metadata after the user types a different path.
    pub fn clear_preview(&mut self) {
        self.preview = None;
        self.write_metadata(None);
        self.set_error("");
    }

    /// Called after a native edit changed the model value.
    pub fn after_value_change(&mut self, id: u16) {
        if self.kind == MovieKind::Play && id == ids::FILE {
            self.clear_preview();
        }
    }

    /// Current metadata row text (used by native syncing and tests).
    pub fn metadata_text(&self, index: usize) -> &str {
        self.model.text_at(meta_value_id(index))
    }

    /// Detailed metadata shown by the `Metadata...` button.
    pub fn details_text(&self) -> Option<String> {
        self.preview.as_ref().map(|preview| preview.info.summary())
    }

    fn write_metadata(&mut self, preview: Option<&MoviePreview>) {
        let values = metadata_texts(preview);
        for (index, value) in values.iter().enumerate() {
            self.model.set_text(meta_value_id(index), value);
        }
    }

    /// Validates the fields and turns them into an engine start request.
    pub fn plan(&self) -> Result<MoviePlan, String> {
        let raw = self.path_text();
        if raw.is_empty() {
            return Err(t(if self.is_record() {
                "movie.record.no_path"
            } else {
                "movie.play.no_path"
            }));
        }
        let mut path = PathBuf::from(raw);
        if self.is_record() {
            if path.extension().is_none() {
                path.set_extension("ymv");
            }
            let fm2 = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("fm2") || ext.eq_ignore_ascii_case("zip")
                });
            let source = match self.model.index_at(ids::RECORD_FROM, 0) {
                1 => MovieSource::Savestate,
                2 => MovieSource::SaveRam,
                _ => MovieSource::PowerOn,
            };
            let author = self.model.text_at(ids::AUTHOR).trim().to_string();
            Ok(MoviePlan {
                record: true,
                path,
                options: MovieStartOptions {
                    record: true,
                    fm2,
                    source,
                    read_only: false,
                    stop_frame: None,
                    author,
                },
            })
        } else {
            let stop_frame = if self.model.bool_at(ids::STOP_FRAME_CHECK, false) {
                let frame = self.model.int_at(ids::STOP_FRAME, 0);
                if frame <= 0 {
                    return Err(t("movie.play.bad_stop_frame"));
                }
                Some(frame as usize)
            } else {
                None
            };
            Ok(MoviePlan {
                record: false,
                path,
                options: MovieStartOptions {
                    record: false,
                    fm2: false,
                    source: MovieSource::Savestate,
                    read_only: self.model.bool_at(ids::READ_ONLY, true),
                    stop_frame,
                    author: String::new(),
                },
            })
        }
    }

    pub fn spec(&self) -> DialogSpec {
        match self.kind {
            MovieKind::Record => self.record_spec(),
            MovieKind::Play => self.play_spec(),
        }
    }

    fn record_spec(&self) -> DialogSpec {
        let body = DialogLayoutSpec::vstack(
            10,
            vec![
                file_row(self.model.text_at(ids::FILE), 96),
                DialogLayoutSpec::row_w(
                    96,
                    DialogControlSpec::label(ids::RECORD_FROM_LABEL, t("movie.input.record_from")),
                    DialogControlSpec::combo(
                        ids::RECORD_FROM,
                        vec![
                            t("movie.record.from_start"),
                            t("movie.record.from_now"),
                            t("movie.record.from_sram"),
                        ],
                        self.model.index_at(ids::RECORD_FROM, 0),
                        260,
                    ),
                ),
                DialogLayoutSpec::row_w(
                    96,
                    DialogControlSpec::label(ids::AUTHOR_LABEL, t("movie.input.author")),
                    DialogControlSpec::edit(ids::AUTHOR, self.model.text_at(ids::AUTHOR)),
                ),
                DialogLayoutSpec::Control(DialogControlSpec::hint(ids::ERROR, self.error_text())),
            ],
        );
        page_with_footer(
            &t("movie.record.title"),
            RECORD_DIALOG_W_DIP,
            0,
            body,
            footer(),
        )
    }

    fn play_spec(&self) -> DialogSpec {
        let parameters = DialogLayoutSpec::group(
            ids::GROUP_PARAMETERS,
            t("movie.play.parameters"),
            DialogLayoutSpec::vstack(
                6,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::check(
                        ids::READ_ONLY,
                        t("movie.play.open_read_only"),
                        self.model.bool_at(ids::READ_ONLY, true),
                    )),
                    DialogLayoutSpec::hstack(
                        6,
                        vec![
                            DialogLayoutSpec::Control(
                                DialogControlSpec::check(
                                    ids::STOP_FRAME_CHECK,
                                    t("movie.play.pause_at_frame"),
                                    self.model.bool_at(ids::STOP_FRAME_CHECK, false),
                                )
                                .fixed(),
                            ),
                            DialogLayoutSpec::Control(
                                DialogControlSpec::spin(
                                    ids::STOP_FRAME,
                                    self.model.int_at(ids::STOP_FRAME, 0),
                                    0,
                                    9_999_999,
                                )
                                .with_width(140),
                            ),
                        ],
                    ),
                ],
            ),
        );
        let metadata_rows: Vec<DialogLayoutSpec> = (0..META_COUNT)
            .map(|index| {
                DialogLayoutSpec::row_w(
                    META_LABEL_W_DIP,
                    DialogControlSpec::label(meta_label_id(index), t(META_LABEL_KEYS[index])),
                    DialogControlSpec::label(
                        meta_value_id(index),
                        self.model.text_at(meta_value_id(index)),
                    ),
                )
            })
            .collect();
        let metadata = DialogLayoutSpec::hstack(
            10,
            vec![
                DialogLayoutSpec::vstack(2, metadata_rows),
                DialogLayoutSpec::Control(
                    DialogControlSpec::button(ids::METADATA, t("movie.play.metadata"), false)
                        .fixed(),
                ),
            ],
        );
        let body = DialogLayoutSpec::vstack(
            8,
            vec![
                file_row(self.model.text_at(ids::FILE), 76),
                parameters,
                metadata,
                DialogLayoutSpec::Control(DialogControlSpec::hint(ids::ERROR, self.error_text())),
            ],
        );
        page_with_footer(
            &t("movie.play.title"),
            DIALOG_W_DIP,
            0,
            body,
            footer(),
        )
    }
}

fn file_row(path: &str, label_w: i32) -> DialogLayoutSpec {
    DialogLayoutSpec::hstack(
        6,
        vec![
            DialogLayoutSpec::Control(
                DialogControlSpec::label(ids::FILE_LABEL, t("movie.input.file"))
                    .with_width(label_w)
                    .fixed(),
            ),
            DialogLayoutSpec::Control(DialogControlSpec::edit(ids::FILE, path).expanding()),
            DialogLayoutSpec::Control(
                DialogControlSpec::button(ids::BROWSE, t("movie.input.browse"), false)
                    .with_width(44)
                    .fixed(),
            ),
        ],
    )
}

fn footer() -> Vec<DialogControlSpec> {
    vec![
        DialogControlSpec::button(dialog_ids::OK, t("common.ok"), true),
        DialogControlSpec::button(dialog_ids::CANCEL, t("common.cancel"), false),
    ]
}

fn yes_no(value: bool) -> String {
    t(if value {
        "movie.meta.yes"
    } else {
        "movie.meta.no"
    })
}

fn metadata_texts(preview: Option<&MoviePreview>) -> [String; META_COUNT] {
    let Some(preview) = preview else {
        return std::array::from_fn(|_| "-".to_string());
    };
    let info = &preview.info;
    let dash = || "-".to_string();
    [
        info.length_text(),
        info.frames.to_string(),
        info.rerecord_count.to_string(),
        info.source.label(),
        if info.rom_name.is_empty() {
            dash()
        } else {
            info.rom_name.clone()
        },
        md5_text(info.rom_checksum),
        md5_text(preview.current_rom_checksum),
        if info.emulator.is_empty() {
            dash()
        } else {
            info.emulator.clone()
        },
        yes_no(info.pal),
        yes_no(preview.new_ppu),
    ]
}

/// Pushes derived text and enabled states into the native controls. The file
/// field, checkboxes and spin value are values and are written by the caller.
pub fn push_native(native: &yukines_native_ui::host::Dialog, state: &MovieWindow) {
    native.set_control_text(ids::ERROR, state.error_text());
    if state.kind != MovieKind::Play {
        return;
    }
    for index in 0..META_COUNT {
        let id = meta_value_id(index);
        native.set_control_text(id, state.model.text_at(id));
    }
    let has_path = !state.path_text().is_empty();
    native.set_control_enabled(dialog_ids::OK, has_path);
    native.set_control_enabled(ids::READ_ONLY, has_path);
    native.set_control_enabled(ids::STOP_FRAME_CHECK, has_path);
    native.set_control_enabled(
        ids::STOP_FRAME,
        has_path && state.stop_frame_enabled(),
    );
}

/// Formats the overwrite confirmation for an existing recording destination.
pub fn overwrite_message(path: &Path) -> String {
    tf(
        "movie.record.overwrite",
        &[("file", &path.to_string_lossy())],
    )
}
