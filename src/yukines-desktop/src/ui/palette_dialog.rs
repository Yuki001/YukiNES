//! Palette editor: 64-colour swatch grid, RGB sliders, hex readout, presets,
//! monochrome/green transforms and `.pal` import/export.
//!
//! Live preview: every edit produces [`SessionAction::SetPalette`] so the
//! renderer is updated immediately. `Apply` commits the palette, a later edit
//! previews again, and `Cancel` restores both the committed palette data and
//! the rendered frame (the desktop re-uploads it).

use crate::ui::dialogs::{single_page, SessionAction};
use std::path::Path;
use yukines_bridge::tools::{palette_from_pal, palette_preset, Palette};
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

pub const PRESET_NAMES: [&str; 6] = [
    "Default",
    "Sony CXA2025AS",
    "Firebrandx Nostalgia (FBX)",
    "Firebrandx YUV",
    "Monochrome",
    "Green",
];

pub mod ids {
    pub const GRID: u16 = 4001;
    pub const RED: u16 = 4002;
    pub const GREEN: u16 = 4003;
    pub const BLUE: u16 = 4004;
    pub const HEX: u16 = 4005;
    pub const PRESET: u16 = 4006;
    pub const MONOCHROME: u16 = 4007;
    pub const GREEN_SCREEN: u16 = 4008;
    pub const RESET: u16 = 4009;
    pub const IMPORT: u16 = 4010;
    pub const EXPORT: u16 = 4011;
    pub const SELECTED: u16 = 4012;
}

pub struct PaletteState {
    pub model: DialogModel,
    pub working: Palette,
    /// Palette committed by the last `Apply` (or the palette at open time).
    pub applied: Palette,
    pub status: String,
}

impl PaletteState {
    pub fn new(palette: Palette) -> Self {
        let mut model = DialogModel::new();
        model.define_index(ids::GRID, 0);
        model.define_int(ids::RED, 0);
        model.define_int(ids::GREEN, 0);
        model.define_int(ids::BLUE, 0);
        model.define_index(ids::PRESET, 0);
        model.define_text(ids::HEX, hex_of(palette.colors()[0]));
        model.define_text(ids::SELECTED, "00".to_string());
        let mut state = Self {
            model,
            working: palette,
            applied: palette,
            status: "Live preview: changes are shown immediately.".to_string(),
        };
        state.select(0);
        state
    }

    pub fn selected(&self) -> usize {
        self.model.index_at(ids::GRID, 0).min(63)
    }

    pub fn spec(&self) -> DialogSpec {
        let colors = *self.working.colors();
        // Mirrors `PaletteEditorForm.cs`: full-width 16 x 4 swatch grid on top,
        // then the selected colour row, then preset/transform/file actions.
        let selected_row = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::label(
                    ids::SELECTED,
                    format!("Selected: ${:02X}", self.selected()),
                ))
                .fixed_width(96),
                DialogLayoutSpec::Control(DialogControlSpec::label(4101, "R")).fixed_width(16),
                DialogLayoutSpec::Control(DialogControlSpec::spin(
                    ids::RED,
                    self.model.int_at(ids::RED, 0),
                    0,
                    255,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::label(4102, "G")).fixed_width(16),
                DialogLayoutSpec::Control(DialogControlSpec::spin(
                    ids::GREEN,
                    self.model.int_at(ids::GREEN, 0),
                    0,
                    255,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::label(4103, "B")).fixed_width(16),
                DialogLayoutSpec::Control(DialogControlSpec::spin(
                    ids::BLUE,
                    self.model.int_at(ids::BLUE, 0),
                    0,
                    255,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::label(4104, "Hex")).fixed_width(34),
                DialogLayoutSpec::Control(DialogControlSpec::edit(
                    ids::HEX,
                    self.model.text_at(ids::HEX),
                )),
            ],
        );
        let preset_row = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::label(4100, "Preset")).fixed_width(56),
                DialogLayoutSpec::Control(DialogControlSpec::combo(
                    ids::PRESET,
                    PRESET_NAMES.iter().map(|s| s.to_string()).collect(),
                    self.model.index_at(ids::PRESET, 0),
                    190,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::MONOCHROME,
                    "Monochrome",
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::GREEN_SCREEN,
                    "Green",
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::RESET,
                    "Reset to Default",
                    false,
                )),
            ],
        );
        let file_row = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::IMPORT,
                    "Import .pal...",
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::EXPORT,
                    "Export .pal...",
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::label(4105, self.status.clone())),
            ],
        );
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::color_grid(
                    ids::GRID,
                    self.selected(),
                    colors,
                )),
                selected_row,
                preset_row,
                file_row,
            ],
        );
        // Auto height (WinForms `AutoSize`): no empty lower half.
        single_page("Palette Editor", 720, 0, layout)
    }

    fn select(&mut self, index: usize) {
        let index = index.min(63);
        let color = self.working.colors()[index];
        self.model.set_index(ids::GRID, index);
        self.model.set_int(ids::RED, i64::from((color >> 16) & 0xFF));
        self.model.set_int(ids::GREEN, i64::from((color >> 8) & 0xFF));
        self.model.set_int(ids::BLUE, i64::from(color & 0xFF));
        self.model.set_text(ids::HEX, hex_of(color));
        self.model.set_text(ids::SELECTED, format!("{index:02X}"));
    }

    fn set_color(&mut self, index: usize, color: u32) {
        let mut colors = *self.working.colors();
        colors[index] = color & 0x00FF_FFFF;
        self.working.set_colors(colors);
        self.select(index);
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        match id {
            ids::GRID => {
                let index = value.as_index();
                self.select(index);
                Vec::new()
            }
            ids::RED | ids::GREEN | ids::BLUE => {
                self.model.set(id, value);
                let index = self.selected();
                let red = self.model.int_at(ids::RED, 0) as u32;
                let green = self.model.int_at(ids::GREEN, 0) as u32;
                let blue = self.model.int_at(ids::BLUE, 0) as u32;
                let color = (red << 16) | (green << 8) | blue;
                let mut colors = *self.working.colors();
                colors[index] = color;
                self.working.set_colors(colors);
                self.model.set_text(ids::HEX, hex_of(color));
                vec![SessionAction::SetPalette(self.working)]
            }
            ids::HEX => {
                let text = value.as_text().trim().trim_start_matches('#');
                if let Ok(color) = u32::from_str_radix(text, 16) {
                    let index = self.selected();
                    self.set_color(index, color);
                    self.model.set_text(ids::HEX, hex_of(color));
                    return vec![SessionAction::SetPalette(self.working)];
                }
                self.model.set(id, value);
                Vec::new()
            }
            ids::PRESET => {
                self.model.set(id, value);
                let preset = self.model.index_at(ids::PRESET, 0) as u32;
                if let Some(palette) = palette_preset(preset) {
                    self.working = palette;
                    self.select(self.selected());
                    return vec![SessionAction::SetPalette(self.working)];
                }
                Vec::new()
            }
            _ => {
                self.model.set(id, value);
                Vec::new()
            }
        }
    }

    pub fn monochrome(&mut self) -> Vec<SessionAction> {
        self.working = self.working.monochrome();
        self.select(self.selected());
        vec![SessionAction::SetPalette(self.working)]
    }

    pub fn green(&mut self) -> Vec<SessionAction> {
        self.working = self.working.green();
        self.select(self.selected());
        vec![SessionAction::SetPalette(self.working)]
    }

    pub fn reset(&mut self) -> Vec<SessionAction> {
        self.working = Palette::default();
        self.select(self.selected());
        vec![SessionAction::SetPalette(self.working)]
    }

    pub fn import(&mut self, path: &Path) -> Result<Vec<SessionAction>, String> {
        let data = std::fs::read(path).map_err(|error| format!("{path:?}: {error}"))?;
        let palette = palette_from_pal(&data).map_err(|error| error.to_string())?;
        self.working = palette;
        self.select(self.selected());
        self.status = format!("Imported {}", path.display());
        Ok(vec![SessionAction::SetPalette(self.working)])
    }

    pub fn export(&mut self, path: &Path) -> Result<(), String> {
        let data = self.working.to_pal_file();
        crate::config::atomic_write(path, &data).map_err(|error| error.to_string())?;
        self.status = format!("Exported {}", path.display());
        Ok(())
    }

    /// Commits the working palette as the new applied baseline.
    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        self.applied = self.working;
        self.model.mark_applied();
        self.status = "Palette applied.".to_string();
        Ok(vec![SessionAction::SetPalette(self.working)])
    }

    /// Restores the last applied palette (data *and* rendered frame).
    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.working = self.applied;
        self.model.rollback();
        self.select(self.selected());
        vec![SessionAction::SetPalette(self.applied)]
    }

    pub fn colors(&self) -> [u32; 64] {
        *self.working.colors()
    }
}

pub fn hex_of(color: u32) -> String {
    format!("#{:06X}", color & 0x00FF_FFFF)
}

pub fn rgb_of(color: u32) -> (u8, u8, u8) {
    (
        ((color >> 16) & 0xFF) as u8,
        ((color >> 8) & 0xFF) as u8,
        (color & 0xFF) as u8,
    )
}

/// Renders a synthetic 256x240 frame through a palette so tests can assert that
/// the *rendered pixels* follow palette changes (no GPU required).
pub fn render_probe_frame(palette: &Palette, width: u32, height: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let index = (((x / 8) + (y / 8) * 8) % 64) as u8;
            let color = palette.lookup(index, 0);
            rgba.push(((color >> 16) & 0xFF) as u8);
            rgba.push(((color >> 8) & 0xFF) as u8);
            rgba.push((color & 0xFF) as u8);
            rgba.push(0xFF);
        }
    }
    rgba
}
