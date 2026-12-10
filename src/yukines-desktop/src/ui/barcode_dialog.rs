//! Shared entry dialog for cartridge and expansion-port barcode readers.

use std::hash::{BuildHasher, RandomState};

use crate::i18n::t;
use crate::ui::dialogs::page_with_footer;
use yukines_native_ui::{
    dialog_ids, DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

pub const CODE: u16 = 6100;
pub const GENERATE: u16 = 6101;
pub const STATUS: u16 = 6102;

pub struct BarcodeState {
    pub model: DialogModel,
}

impl Default for BarcodeState {
    fn default() -> Self {
        let mut model = DialogModel::default();
        model.define_text(CODE, "");
        Self { model }
    }
}

impl BarcodeState {
    pub fn spec(&self) -> DialogSpec {
        let controls = vec![
            DialogControlSpec::hint(STATUS, t("barcode.prompt")),
            DialogControlSpec::edit(CODE, self.model.text_at(CODE)),
            DialogControlSpec::button(GENERATE, t("barcode.generate"), false),
        ];
        page_with_footer(
            &t("barcode.title"),
            420,
            185,
            DialogLayoutSpec::vstack(
                8,
                controls.into_iter().map(DialogLayoutSpec::Control).collect(),
            ),
            vec![
                DialogControlSpec::button(dialog_ids::OK, t("barcode.send"), true),
                DialogControlSpec::button(dialog_ids::CANCEL, t("common.cancel"), false),
            ],
        )
    }

    pub fn code(&self) -> Option<&str> {
        let code = self.model.text_at(CODE).trim();
        (matches!(code.len(), 8 | 13) && code.bytes().all(|digit| digit.is_ascii_digit()))
            .then_some(code)
    }

    pub fn generate(&mut self) {
        let number = RandomState::new().hash_one(0u8) % 1_000_000_000_000;
        let digits = format!("{number:012}");
        let sum: u32 = digits
            .bytes()
            .enumerate()
            .map(|(i, digit)| u32::from(digit - b'0') * if i % 2 == 0 { 1 } else { 3 })
            .sum();
        let check = (10 - sum % 10) % 10;
        self.model
            .set(CODE, DialogValue::Text(format!("{digits}{check}")));
    }
}
