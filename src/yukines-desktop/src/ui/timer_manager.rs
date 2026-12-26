//! Phase 3D: run history viewer and split plan editor dialog.

use super::dialogs::{single_page, SessionAction};
use crate::i18n::t;
use crate::rta::history::RunRecord;
use crate::rta::splits::SplitPlan;
use crate::rta::timer_display::format_time;
use crate::rta::timer_config::TimerFormat;
use yukines_native_ui::{
    DialogControlSpec,
    DialogLayoutSpec,
    DialogModel,
    DialogSpec,
    DialogValue,
};

pub mod ids {
    pub const HISTORY: u16 = 2200;
    pub const DETAIL: u16 = 2201;
    pub const DELETE: u16 = 2202;
    pub const CLEAR: u16 = 2203;
    pub const EXPORT_JSON: u16 = 2204;
    pub const EXPORT_CSV: u16 = 2205;
    pub const SPLIT_JSON: u16 = 2206;
    pub const SPLIT_EXAMPLE: u16 = 2207;
    pub const SPLIT_APPLY: u16 = 2208;
}

pub struct TimerManagerState {
    pub model: DialogModel,
    pub records: Vec<RunRecord>,
    pub split_plan_json: String,
}

impl TimerManagerState {
    pub fn new(records: Vec<RunRecord>, split_plan_json: String) -> Self {
        let mut model = DialogModel::default();
        let items: Vec<String> = records
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let name = r.game_name.clone().unwrap_or_else(|| t("rta.timer.unknown_rom"));
                format!(
                    "#{} {} {} ({})",
                    i + 1,
                    name,
                    format_time(r.real_time_ms, TimerFormat::HhMmSsMmm, false, true),
                    if r.is_clean() { "OK" } else { "!" }
                )
            })
            .collect();
        model.define_index(ids::HISTORY, 0);
        model.define_text(ids::DETAIL, records.first().map_or_else(String::new, detail_for));
        model.define_text(ids::SPLIT_JSON, split_plan_json.clone());
        let _ = items;
        Self {
            model,
            records,
            split_plan_json,
        }
    }

    pub fn spec(&self) -> DialogSpec {
        let m = &self.model;
        let items: Vec<String> = self
            .records
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let name = r.game_name.clone().unwrap_or_else(|| t("rta.timer.unknown_rom"));
                format!(
                    "#{} {} {} ({})",
                    i + 1,
                    name,
                    format_time(r.real_time_ms, TimerFormat::HhMmSsMmm, false, true),
                    if r.is_clean() { "OK" } else { "!" }
                )
            })
            .collect();
        let fallback = vec![t("rta.timer.no_history")];
        let list = if items.is_empty() { &fallback } else { &items };
        single_page(
            &t("settings.timer.open_manager"),
            720,
            560,
            DialogLayoutSpec::vstack(
                8,
                vec![
                    DialogLayoutSpec::group(
                        100,
                        t("settings.timer.group.history"),
                        DialogLayoutSpec::vstack(
                            6,
                            vec![
                                label_row(
                                    2300,
                                    "settings.timer.history_list",
                                    DialogControlSpec::combo(
                                        ids::HISTORY,
                                        list.clone(),
                                        m.index_at(ids::HISTORY, 0),
                                        460,
                                    ),
                                ),
                                label_row(
                                    2301,
                                    "settings.timer.history_detail",
                                    DialogControlSpec::edit(ids::DETAIL, m.text_at(ids::DETAIL)),
                                ),
                                DialogLayoutSpec::hstack(
                                    8,
                                    vec![
                                        DialogControlSpec::button(ids::DELETE, t("settings.timer.history_delete"), false),
                                        DialogControlSpec::button(ids::CLEAR, t("settings.timer.history_clear"), false),
                                        DialogControlSpec::button(ids::EXPORT_JSON, t("settings.timer.export_json"), false),
                                        DialogControlSpec::button(ids::EXPORT_CSV, t("settings.timer.export_csv"), false),
                                    ]
                                    .into_iter()
                                    .map(DialogLayoutSpec::Control)
                                    .collect(),
                                ),
                            ],
                        ),
                    ),
                    DialogLayoutSpec::group(
                        101,
                        t("settings.timer.group.splits"),
                        DialogLayoutSpec::vstack(
                            6,
                            vec![
                                label_row(
                                    2302,
                                    "settings.timer.split_plan",
                                    DialogControlSpec::edit(ids::SPLIT_JSON, m.text_at(ids::SPLIT_JSON)),
                                ),
                                DialogLayoutSpec::hstack(
                                    8,
                                    vec![
                                        DialogControlSpec::button(ids::SPLIT_EXAMPLE, t("settings.timer.split_example"), false),
                                        DialogControlSpec::button(ids::SPLIT_APPLY, t("common.apply"), false),
                                    ]
                                    .into_iter()
                                    .map(DialogLayoutSpec::Control)
                                    .collect(),
                                ),
                            ],
                        ),
                    ),
                ],
            ),
        )
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        if id == ids::HISTORY {
            let index = self.model.index_at(ids::HISTORY, 0);
            let detail = self.records.get(index).map_or_else(String::new, detail_for);
            self.model.set_text(ids::DETAIL, detail);
        }
        if id == ids::SPLIT_EXAMPLE {
            self.model.set_text(
                ids::SPLIT_JSON,
                SplitPlan::mega_man_example().to_json().replace('\n', " "),
            );
        }
        Vec::new()
    }

    pub fn selected(&self) -> usize {
        self.model.index_at(ids::HISTORY, 0).min(self.records.len())
    }

    pub fn split_plan_json(&self) -> String {
        self.model.text_at(ids::SPLIT_JSON).to_string()
    }
}

fn detail_for(record: &RunRecord) -> String {
    let crc = record
        .rom_crc32
        .map_or_else(|| "?".to_string(), |v| format!("{v:08X}"));
    format!(
        "{} | CRC {} | Mapper {} | {} | RTA {} | {} | EMU {} | Frame {} | Lag {} | Splits {} | Anomalies {} | {} -> {}",
        record.game_name.as_deref().unwrap_or("?"),
        crc,
        record.mapper.map_or_else(|| "?".to_string(), |v| v.to_string()),
        record.region.as_deref().unwrap_or("?"),
        record.rta_mode,
        format_time(record.real_time_ms, TimerFormat::HhMmSsMmm, true, true),
        format_time(record.emulation_time_ms, TimerFormat::HhMmSsMmm, true, true),
        record.total_frames,
        record.lag_frames,
        record.splits.len(),
        record.anomalies.join("/"),
        record.started_on.as_deref().unwrap_or("?"),
        record.finished_on.as_deref().unwrap_or("?"),
    )
}

fn label_row(id: u16, key: &str, control: DialogControlSpec) -> DialogLayoutSpec {
    DialogLayoutSpec::hstack(
        8,
        vec![
            DialogLayoutSpec::Control(
                DialogControlSpec::label(id, t(key)).fixed().with_width(150),
            ),
            DialogLayoutSpec::Control(control),
        ],
    )
}
