//! Shared plumbing for the native business dialogs.

use crate::config::Config;
use crate::i18n::t;
use yukines_bridge::tools::{Cheat, Palette};
use yukines_bridge::VideoColorSettings;
use yukines_native_ui::{DialogControlSpec, DialogSpec, DialogTabSpec};

/// Side effects a dialog requests from the desktop after a value edit,
/// `Apply`, `OK` or `Cancel`. Keeping them as data makes the whole dialog
/// behaviour headlessly testable.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum SessionAction {
    SetPalette(Palette),
    SetColorSettings(VideoColorSettings),
    SetCheats(Vec<Cheat>),
    SetLanguage(String),
    ApplyLive,
    ApplyVideo,
    ApplyAudio,
    ReloadMedia,
    OpenLog,
    OpenConfigFolder,
    OpenPaletteEditor,
    OpenColorTuning,
    OpenInputConfig(usize),
    OpenSettings(usize),
    SelectNsfSong(i32),
    CopyToClipboard(String),
    Status(String),
}

/// Standard `OK` / `Cancel` / `Apply` footer.
pub fn footer() -> Vec<DialogControlSpec> {
    vec![
        DialogControlSpec::button(yukines_native_ui::dialog_ids::OK, t("common.ok"), true),
        DialogControlSpec::button(yukines_native_ui::dialog_ids::CANCEL, t("common.cancel"), false),
        DialogControlSpec::button(yukines_native_ui::dialog_ids::APPLY, t("common.apply"), false),
    ]
}

pub fn single_page(
    title: &str,
    width_dip: i32,
    height_dip: i32,
    layout: yukines_native_ui::DialogLayoutSpec,
) -> DialogSpec {
    page_with_footer(title, width_dip, height_dip, layout, footer())
}

/// Single-page dialog with a custom footer (Log / NSF list / Header editor use
/// task-specific action bars instead of the generic `OK/Cancel/Apply`).
pub fn page_with_footer(
    title: &str,
    width_dip: i32,
    height_dip: i32,
    layout: yukines_native_ui::DialogLayoutSpec,
    footer_buttons: Vec<DialogControlSpec>,
) -> DialogSpec {
    DialogSpec {
        title: title.to_string(),
        width_dip,
        height_dip,
        tabs: vec![DialogTabSpec {
            title: String::new(),
            layout,
        }],
        footer_buttons,
    }
}

/// Trimmed (or default) text from a config key.
pub fn text_or(config: &Config, key: &str, default: &str) -> String {
    let value = config.text(key, default).trim().to_string();
    if value.is_empty() {
        default.to_string()
    } else {
        value
    }
}

/// Index of `value` inside `options`, falling back to the first entry.
pub fn index_of<T: PartialEq>(options: &[T], value: &T) -> usize {
    options.iter().position(|item| item == value).unwrap_or(0)
}

/// Nearest index for a numeric config value (so out-of-range data never panics).
pub fn nearest_index(options: &[i64], value: i64) -> usize {
    options
        .iter()
        .enumerate()
        .min_by_key(|(_, option)| (**option - value).abs())
        .map(|(index, _)| index)
        .unwrap_or(0)
}

pub const PATCH_LIST: u16 = 7400;
pub const PATCH_SKIP: u16 = 7401;

pub struct PatchPicker {
    pub model: yukines_native_ui::DialogModel,
    media: crate::app_session::PreparedMedia,
    pub tape: Option<std::path::PathBuf>,
}

impl PatchPicker {
    pub fn new(media: crate::app_session::PreparedMedia, tape: Option<std::path::PathBuf>) -> Self {
        let mut model = yukines_native_ui::DialogModel::new();
        model.define_index(PATCH_LIST, 0);
        Self { model, media, tape }
    }

    pub fn spec(&self) -> DialogSpec {
        use yukines_native_ui::{dialog_ids, DialogLayoutSpec};
        let items = self
            .media
            .patches()
            .iter()
            .map(|path| {
                let format = match yukines_bridge::tools::patch_format(path) {
                    Some(0) => "IPS",
                    Some(1) => "UPS",
                    Some(2) => "BPS",
                    _ => "VCDIFF / xdelta3",
                };
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let size = path
                    .metadata()
                    .map(|m| format!("{} B", m.len()))
                    .unwrap_or_else(|_| "?".into());
                format!("{format}    {size}    {name}")
            })
            .collect();
        page_with_footer(
            &t("dialog.patch.title"),
            560,
            0,
            DialogLayoutSpec::Control(DialogControlSpec::listview(
                PATCH_LIST,
                items,
                self.model.index_at(PATCH_LIST, 0),
            )),
            vec![
                DialogControlSpec::button(dialog_ids::OK, t("common.apply"), true),
                DialogControlSpec::button(PATCH_SKIP, t("dialog.patch.skip"), false),
                DialogControlSpec::button(dialog_ids::CANCEL, t("common.cancel"), false),
            ],
        )
    }

    pub fn finish(
        mut self,
        accepted: bool,
        skip: bool,
    ) -> Result<Option<crate::app_session::PreparedMedia>, String> {
        if !accepted {
            return Ok(None);
        }
        self.media
            .select((!skip).then(|| self.model.index_at(PATCH_LIST, 0)))?;
        Ok(Some(self.media))
    }
}
