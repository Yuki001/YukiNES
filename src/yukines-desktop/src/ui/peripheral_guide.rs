//! Read-only reference dialog documenting controls for expansion & port peripherals.

use crate::i18n::t;
use crate::ui::dialogs::page_with_footer;
use yukines_native_ui::{DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec};

pub const TEXT: u16 = 7201;
pub const HINT: u16 = 7202;
pub const COPY: u16 = 7203;

pub struct PeripheralGuideState {
    pub model: DialogModel,
}

impl Default for PeripheralGuideState {
    fn default() -> Self {
        Self::new()
    }
}

impl PeripheralGuideState {
    pub fn new() -> Self {
        let mut model = DialogModel::new();
        model.define_text(TEXT, guide_text());
        Self { model }
    }

    pub fn spec(&self) -> DialogSpec {
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::hint(
                    HINT,
                    t("peripheral_guide.hint"),
                )),
                DialogLayoutSpec::Control(
                    DialogControlSpec::multiline(TEXT, guide_text(), true).with_height(380),
                ),
            ],
        );
        page_with_footer(
            &t("peripheral_guide.title"),
            760,
            0,
            layout,
            vec![
                DialogControlSpec::button(COPY, t("common.copy"), false),
                DialogControlSpec::button(
                    yukines_native_ui::dialog_ids::CANCEL,
                    t("common.close"),
                    true,
                ),
            ],
        )
    }
}

pub fn guide_text() -> String {
    let sections: [(&str, &[&str]); 4] = [
        (
            "peripheral_guide.section_pointers",
            &[
                "peripheral_guide.item.zapper",
                "peripheral_guide.item.city_patrolman",
                "peripheral_guide.item.arkanoid",
                "peripheral_guide.item.mice",
                "peripheral_guide.item.hori_track",
            ],
        ),
        (
            "peripheral_guide.section_keyboards",
            &[
                "peripheral_guide.item.keyboards",
                "peripheral_guide.item.learning_cards",
                "peripheral_guide.item.pec_slots",
                "peripheral_guide.item.data_recorder",
            ],
        ),
        (
            "peripheral_guide.section_storage",
            &[
                "peripheral_guide.item.floppy",
                "peripheral_guide.item.turbofile",
                "peripheral_guide.item.battle_box",
                "peripheral_guide.item.barcode",
            ],
        ),
        (
            "peripheral_guide.section_controllers",
            &[
                "peripheral_guide.item.snes_controller",
                "peripheral_guide.item.retro",
                "peripheral_guide.item.konami_hyper_shot",
                "peripheral_guide.item.jissen_mahjong",
                "peripheral_guide.item.party_tap",
                "peripheral_guide.item.exciting_boxing",
                "peripheral_guide.item.pachinko",
                "peripheral_guide.item.top_rider",
                "peripheral_guide.item.pokkun_moguraa",
                "peripheral_guide.item.fcns",
                "peripheral_guide.item.power_pad",
                "peripheral_guide.item.microphone",
            ],
        ),
    ];

    let mut lines = Vec::new();
    for (idx, (heading, items)) in sections.iter().enumerate() {
        if idx > 0 {
            lines.push(String::new());
        }
        lines.push(format!("[{}]", t(heading)));
        for key in *items {
            lines.push(format!("• {}", t(key)));
        }
    }
    lines.join("\r\n")
}
