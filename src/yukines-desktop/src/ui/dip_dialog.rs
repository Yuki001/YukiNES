//! Native DIP-switch configuration dialog for VS System and multicart boards.

use crate::i18n::{t, tf};
use crate::ui::dialogs::page_with_footer;
use yukines_native_ui::{
    dialog_ids, DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

pub const DIP_BIT_BASE: u16 = 6200; // 6200..=6207 for bits 0..=7
pub const SUMMARY: u16 = 6210;
pub const SUMMARY_LABEL: u16 = 6211;
pub const ALL_OFF: u16 = 6212;
pub const APPLY_RESET: u16 = 6213;

pub struct DipState {
    pub model: DialogModel,
    pub is_vs: bool,
}

impl DipState {
    pub fn new(current: u8, is_vs: bool) -> Self {
        let mut model = DialogModel::default();
        for bit in 0..8u8 {
            model.define_bool(DIP_BIT_BASE + u16::from(bit), (current & (1 << bit)) != 0);
        }
        Self { model, is_vs }
    }

    pub fn value(&self) -> u8 {
        let mut out = 0u8;
        for bit in 0..8u8 {
            if self.model.bool_at(DIP_BIT_BASE + u16::from(bit), false) {
                out |= 1 << bit;
            }
        }
        out
    }

    pub fn clear_all(&mut self) {
        for bit in 0..8u16 {
            self.model.set(DIP_BIT_BASE + bit, DialogValue::Bool(false));
        }
    }

    pub fn spec(&self) -> DialogSpec {
        let val = self.value();
        let left: Vec<_> = (0..4u8)
            .map(|bit| {
                let id = DIP_BIT_BASE + u16::from(bit);
                let label = tf(
                    "dip.switch_label",
                    &[
                        ("index", &(bit + 1).to_string()),
                        ("bit", &bit.to_string()),
                    ],
                );
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    id,
                    label,
                    self.model.bool_at(id, false),
                ))
            })
            .collect();
        let right: Vec<_> = (4..8u8)
            .map(|bit| {
                let id = DIP_BIT_BASE + u16::from(bit);
                let label = tf(
                    "dip.switch_label",
                    &[
                        ("index", &(bit + 1).to_string()),
                        ("bit", &bit.to_string()),
                    ],
                );
                DialogLayoutSpec::Control(DialogControlSpec::check(
                    id,
                    label,
                    self.model.bool_at(id, false),
                ))
            })
            .collect();
        let prompt = if self.is_vs {
            t("dip.hint_vs")
        } else {
            t("dip.hint_cart")
        };
        let summary = tf(
            "dip.value_summary",
            &[("hex", &format!("0x{val:02X}")), ("bin", &format!("{val:08b}"))],
        );
        let body = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::hint(SUMMARY, prompt)),
                DialogLayoutSpec::Control(DialogControlSpec::label(SUMMARY_LABEL, summary)),
                DialogLayoutSpec::two_column(16, 6, left, right),
            ],
        );
        page_with_footer(
            &t("dip.title"),
            520,
            260,
            body,
            vec![
                DialogControlSpec::button(ALL_OFF, t("dip.all_off"), false),
                DialogControlSpec::button(APPLY_RESET, t("dip.apply_reset"), false),
                DialogControlSpec::button(dialog_ids::OK, t("common.ok"), true),
                DialogControlSpec::button(dialog_ids::CANCEL, t("common.cancel"), false),
            ],
        )
    }
}
