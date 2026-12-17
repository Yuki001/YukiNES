//! Stereo setup: all 12 APU/expansion channels with enable, volume and pan,
//! plus stereo delay and preset/reset. `Apply -> edit -> Cancel` rollback is
//! provided by [`DialogModel`] plus the `ApplyLive` session action.

use crate::config::Config;
use crate::i18n::t;
use crate::ui::dialogs::{single_page, SessionAction};
use crate::ui::settings::{audio_channel_label, EPSM_CHANNEL};
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

pub const CHANNEL_NAMES: [&str; 12] = [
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

/// Uniform channel-name width so all volume/pan sliders align into columns.
pub const CHANNEL_LABEL_DIP: i32 = 140;
/// Uniform slider width so the volume/pan columns line up between groups.
pub const CHANNEL_SLIDER_DIP: i32 = 112;
const TOP_LABEL_DIP: i32 = 130;
const GROUP_BUILTIN: u16 = 8200;
const GROUP_EXPANSION: u16 = 8201;

pub const CHANNEL_BASE: u16 = 5000;
pub const CHANNEL_STRIDE: u16 = 4;

pub mod ids {
    pub const ENABLE: u16 = 5100;
    pub const DELAY: u16 = 5101;
    pub const PRESET: u16 = 5102;
    pub const RESET: u16 = 5103;
    pub const HINT: u16 = 5104;
    pub const MASTER: u16 = 5105;
    pub const EPSM_VOLUME: u16 = 5106;
    pub const EPSM_ENABLE: u16 = 5107;
}

pub const PRESETS: [&str; 4] = ["Default", "Wide stereo", "Mono", "Muted"];

fn default_pans() -> [i32; 12] {
    let mut pans = [0i32; 12];
    pans[0] = -50;
    pans[1] = 50;
    pans
}

fn int12_or(config: &Config, key: &str, defaults: [i32; 12]) -> [i32; 12] {
    if config.value(key).is_array() {
        config.decode(key)
    } else {
        defaults
    }
}

pub struct StereoState {
    pub config: Config,
    pub model: DialogModel,
}

impl StereoState {
    pub fn new(config: &Config) -> Self {
        let volumes = int12_or(config, "ChannelVolumes", [100i32; 12]);
        let enabled = config.mixer_enabled();
        let pans = int12_or(config, "ChannelPans", default_pans());
        let mut model = DialogModel::new();
        for channel in 0..12 {
            let base = CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE;
            model.define_bool(base, enabled.get(channel).copied().unwrap_or(true));
            model.define_int(base + 1, i64::from(volumes.get(channel).copied().unwrap_or(100)));
            model.define_int(base + 2, i64::from(pans.get(channel).copied().unwrap_or(0)));
        }
        model.define_bool(ids::ENABLE, config.flag("AudioStereo", false));
        model.define_int(ids::DELAY, i64::from(config.int("StereoDelayMs", 0)));
        model.define_index(ids::PRESET, 0);
        model.define_int(ids::MASTER, 100);
        model.define_bool(ids::EPSM_ENABLE, config.epsm_enabled());
        model.define_int(ids::EPSM_VOLUME, i64::from(config.epsm_volume()));
        Self {
            config: config.clone(),
            model,
        }
    }

    pub fn channel_enabled(&self, channel: usize) -> bool {
        self.model
            .bool_at(CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE, true)
    }

    pub fn channel_volume(&self, channel: usize) -> i64 {
        self.model
            .int_at(CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE + 1, 100)
    }

    pub fn channel_pan(&self, channel: usize) -> i64 {
        self.model
            .int_at(CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE + 2, 0)
    }

    pub fn spec(&self) -> DialogSpec {
        let channel_row = |channel: usize| {
            // EPSM already produces stereo. Leave the pan column empty.
            let (enable, volume, pan) = if channel == EPSM_CHANNEL {
                (ids::EPSM_ENABLE, ids::EPSM_VOLUME, DialogLayoutSpec::spacer())
            } else {
                let base = CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE;
                let pan = DialogControlSpec::trackbar(base + 2, self.channel_pan(channel), -100, 100)
                    .with_width(CHANNEL_SLIDER_DIP);
                (base, base + 1, DialogLayoutSpec::Control(pan))
            };
            DialogLayoutSpec::hstack(
                6,
                vec![
                    DialogLayoutSpec::Control(
                        DialogControlSpec::check(
                            enable,
                            format!("{channel:02} {}", audio_channel_label(channel)),
                            self.model.bool_at(enable, true),
                        )
                        .fixed()
                        .with_width(CHANNEL_LABEL_DIP),
                    ),
                    DialogLayoutSpec::Control(
                        DialogControlSpec::trackbar(
                            volume,
                            self.model.int_at(volume, 100),
                            0,
                            200,
                        )
                        .with_width(CHANNEL_SLIDER_DIP),
                    ),
                    pan,
                ],
            )
        };
        let builtin = DialogLayoutSpec::group(
            GROUP_BUILTIN,
            t("stereo.group_builtin"),
            DialogLayoutSpec::vstack(6, (0..5).map(channel_row).collect()),
        );
        let rows = (5..=EPSM_CHANNEL).map(channel_row).collect();
        let expansion = DialogLayoutSpec::group(
            GROUP_EXPANSION,
            t("stereo.group_expansion"),
            DialogLayoutSpec::vstack(6, rows),
        );
        let top = DialogLayoutSpec::vstack(
            6,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    ids::ENABLE,
                    t("stereo.enable"),
                    self.model.bool_at(ids::ENABLE, false),
                )),
                DialogLayoutSpec::row_w(
                    TOP_LABEL_DIP,
                    DialogControlSpec::label(9100, t("stereo.delay")),
                    DialogControlSpec::spin(ids::DELAY, self.model.int_at(ids::DELAY, 0), 0, 100),
                ),
                DialogLayoutSpec::row_w(
                    TOP_LABEL_DIP,
                    DialogControlSpec::label(9101, t("stereo.preset")),
                    DialogControlSpec::combo(
                        ids::PRESET,
                        vec![
                            t("stereo.preset.default"),
                            t("stereo.preset.wide"),
                            t("stereo.preset.mono"),
                            t("stereo.preset.muted"),
                        ],
                        self.model.index_at(ids::PRESET, 0),
                        170,
                    ),
                ),
                DialogLayoutSpec::row_w(
                    TOP_LABEL_DIP,
                    DialogControlSpec::label(9102, t("stereo.master")),
                    DialogControlSpec::spin(
                        ids::MASTER,
                        self.model.int_at(ids::MASTER, 100),
                        0,
                        200,
                    ),
                ),
            ],
        );
        let bottom = DialogLayoutSpec::hstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::button(
                    ids::RESET,
                    t("stereo.reset"),
                    false,
                )),
                DialogLayoutSpec::Control(
                    DialogControlSpec::hint(ids::HINT, t("stereo.hint"))
                        .fixed()
                        .with_width(320),
                ),
            ],
        );
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                top,
                DialogLayoutSpec::two_column(14, 6, vec![builtin], vec![expansion]),
                bottom,
            ],
        );
        // Auto height: no empty lower half (WinForms `AutoSize`).
        single_page(&t("stereo.title"), 860, 0, layout)
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value.clone());
        if id == ids::PRESET {
            self.apply_preset(self.model.index_at(ids::PRESET, 0));
        }
        Vec::new()
    }

    pub fn apply_preset(&mut self, preset: usize) {
        for channel in 0..12 {
            let base = CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE;
            let pan = match preset {
                1 => {
                    if channel % 2 == 0 {
                        -60
                    } else {
                        60
                    }
                }
                2 => 0,
                _ => 0,
            };
            self.model.set_int(base + 2, pan);
            if preset == 3 {
                self.model.set_bool(base, false);
            }
        }
        if preset == 3 {
            self.model.set_bool(ids::EPSM_ENABLE, false);
        }
        self.model.set_bool(ids::ENABLE, preset == 1);
    }

    pub fn reset(&mut self) {
        for channel in 0..12 {
            let base = CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE;
            self.model.set_bool(base, true);
            self.model.set_int(base + 1, 100);
            self.model
                .set_int(base + 2, if channel == 0 { -50 } else if channel == 1 { 50 } else { 0 });
        }
        self.model.set_bool(ids::EPSM_ENABLE, true);
        self.model.set_int(ids::EPSM_VOLUME, 100);
        self.model.set_int(ids::DELAY, 0);
        self.model.set_bool(ids::ENABLE, false);
        self.model.set_index(ids::PRESET, 0);
    }

    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        let mut volumes = [100i32; 12];
        let mut enabled = [true; 12];
        let mut pans = [0i32; 12];
        for channel in 0..12 {
            let base = CHANNEL_BASE + channel as u16 * CHANNEL_STRIDE;
            volumes[channel] = self.model.int_at(base + 1, 100).clamp(0, 200) as i32;
            enabled[channel] = self.model.bool_at(base, true);
            pans[channel] = self.model.int_at(base + 2, 0).clamp(-100, 100) as i32;
        }
        let mut config = self.config.clone();
        config.set_mixer(enabled, volumes, self.model.bool_at(ids::EPSM_ENABLE, true));
        config.set("EpsmVolume", self.model.int_at(ids::EPSM_VOLUME, 100).clamp(0, 200));
        config.set("ChannelPans", pans);
        config.set("AudioStereo", self.model.bool_at(ids::ENABLE, false));
        config.set(
            "StereoDelayMs",
            self.model.int_at(ids::DELAY, 0).clamp(0, 100) as i32,
        );
        self.config = config;
        self.model.mark_applied();
        Ok(vec![
            SessionAction::ApplyLive,
            SessionAction::Status(t("stereo.applied")),
        ])
    }

    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        vec![SessionAction::ApplyLive]
    }

    pub fn channel_count(&self) -> usize {
        CHANNEL_NAMES.len()
    }
}
