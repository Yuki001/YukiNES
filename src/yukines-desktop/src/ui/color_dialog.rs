//! Color & composite video tuning dialog: 5 general picture-color controls
//! (brightness, contrast, hue, saturation, gamma) plus 5 composite/S-Video
//! signal controls (sharpness, artifacts, bleed, fringing, resolution).
//!
//! Every edit emits [`SessionAction::SetColorSettings`] for immediate live
//! preview (even while paused), `Apply` commits into the configuration, and
//! `Cancel` rolls back both the model and the rendered frame.

use crate::config::Config;
use crate::i18n::t;
use crate::ui::dialogs::{single_page, SessionAction};
use yukines_bridge::VideoColorSettings;
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

const LABEL_DIP: i32 = 128;
const SLIDER_DIP: i32 = 180;
const GROUP_PICTURE: u16 = 8210;
const GROUP_COMPOSITE: u16 = 8211;
const LABEL_BASE: u16 = 9200;

pub mod ids {
    pub const BRIGHTNESS: u16 = 5201;
    pub const CONTRAST: u16 = 5202;
    pub const HUE: u16 = 5203;
    pub const SATURATION: u16 = 5204;
    pub const GAMMA: u16 = 5205;
    pub const SHARPNESS: u16 = 5206;
    pub const ARTIFACTS: u16 = 5207;
    pub const BLEED: u16 = 5208;
    pub const FRINGING: u16 = 5209;
    pub const RESOLUTION: u16 = 5210;
    pub const RESET: u16 = 5211;
    pub const HINT: u16 = 5212;
}

const SLIDERS: [(u16, &str, &str); 10] = [
    (ids::BRIGHTNESS, "ColorBrightness", "color.brightness"),
    (ids::CONTRAST, "ColorContrast", "color.contrast"),
    (ids::HUE, "ColorHue", "color.hue"),
    (ids::SATURATION, "ColorSaturation", "color.saturation"),
    (ids::GAMMA, "ColorGamma", "color.gamma"),
    (ids::SHARPNESS, "CompositeSharpness", "color.sharpness"),
    (ids::ARTIFACTS, "CompositeArtifacts", "color.artifacts"),
    (ids::BLEED, "CompositeBleed", "color.bleed"),
    (ids::FRINGING, "CompositeFringing", "color.fringing"),
    (ids::RESOLUTION, "CompositeResolution", "color.resolution"),
];

pub struct ColorTuningState {
    pub config: Config,
    pub model: DialogModel,
}

impl ColorTuningState {
    pub fn new(config: &Config) -> Self {
        let mut model = DialogModel::new();
        for &(id, key, _) in &SLIDERS {
            model.define_int(id, i64::from(config.int(key, 0).clamp(-100, 100)));
        }
        Self {
            config: config.clone(),
            model,
        }
    }

    pub fn current_settings(&self) -> VideoColorSettings {
        VideoColorSettings {
            brightness: self.model.int_at(ids::BRIGHTNESS, 0) as i32,
            contrast: self.model.int_at(ids::CONTRAST, 0) as i32,
            hue: self.model.int_at(ids::HUE, 0) as i32,
            saturation: self.model.int_at(ids::SATURATION, 0) as i32,
            gamma: self.model.int_at(ids::GAMMA, 0) as i32,
            sharpness: self.model.int_at(ids::SHARPNESS, 0) as i32,
            artifacts: self.model.int_at(ids::ARTIFACTS, 0) as i32,
            bleed: self.model.int_at(ids::BLEED, 0) as i32,
            fringing: self.model.int_at(ids::FRINGING, 0) as i32,
            resolution: self.model.int_at(ids::RESOLUTION, 0) as i32,
        }
        .clamped()
    }

    pub fn spec(&self) -> DialogSpec {
        let slider_row = |label_id: u16, id: u16, key: &str| {
            DialogLayoutSpec::row_w(
                LABEL_DIP,
                DialogControlSpec::label(label_id, t(key)),
                DialogControlSpec::trackbar_suffixed(
                    id,
                    self.model.int_at(id, 0),
                    -100,
                    100,
                    "%",
                )
                .with_width(SLIDER_DIP),
            )
        };
        let picture_rows: Vec<_> = SLIDERS[..5]
            .iter()
            .enumerate()
            .map(|(i, &(id, _, label_key))| slider_row(LABEL_BASE + i as u16, id, label_key))
            .collect();
        let composite_rows: Vec<_> = SLIDERS[5..]
            .iter()
            .enumerate()
            .map(|(i, &(id, _, label_key))| slider_row(LABEL_BASE + 5 + i as u16, id, label_key))
            .collect();

        let picture = DialogLayoutSpec::group(
            GROUP_PICTURE,
            t("color.group_picture"),
            DialogLayoutSpec::vstack(6, picture_rows),
        );
        let composite = DialogLayoutSpec::group(
            GROUP_COMPOSITE,
            t("color.group_composite"),
            DialogLayoutSpec::vstack(6, composite_rows),
        );
        let bottom = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::RESET,
                    t("color.reset"),
                    false,
                )),
                DialogLayoutSpec::Control(DialogControlSpec::hint(ids::HINT, t("color.hint"))),
            ],
        );
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::two_column(14, 6, vec![picture], vec![composite]),
                bottom,
            ],
        );
        single_page(&t("color.title"), 760, 0, layout)
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        vec![SessionAction::SetColorSettings(self.current_settings())]
    }

    pub fn reset(&mut self) -> Vec<SessionAction> {
        for &(id, _, _) in &SLIDERS {
            self.model.set_int(id, 0);
        }
        vec![SessionAction::SetColorSettings(
            VideoColorSettings::default(),
        )]
    }

    /// Returns a candidate configuration reflecting the current slider values
    /// without advancing the dialog's rollback baseline yet.
    pub fn stage_config(&self) -> Config {
        let mut config = self.config.clone();
        for &(id, key, _) in &SLIDERS {
            config.set(key, self.model.int_at(id, 0).clamp(-100, 100) as i32);
        }
        config
    }

    /// Advances the applied baseline after persistence has succeeded.
    pub fn commit_staged(&mut self, config: Config) -> Vec<SessionAction> {
        self.config = config;
        self.model.mark_applied();
        vec![
            SessionAction::ApplyLive,
            SessionAction::Status(t("color.applied")),
        ]
    }

    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        let staged = self.stage_config();
        Ok(self.commit_staged(staged))
    }

    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        vec![SessionAction::SetColorSettings(self.current_settings())]
    }
}
