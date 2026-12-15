//! Byte searches survive closing the modal dialog, but end with the loaded image.
use super::cheats_dialog::{CheatsState, MIN_LIST_HEIGHT_DIP};
use crate::i18n::{t, tf};
use yukines_bridge::tools::Cheat;
use yukines_native_ui::{DialogControlSpec as Control, DialogLayoutSpec as Layout, DialogTabSpec};

pub const RESET: u16 = 3201;
pub const WRAM: u16 = 3202;
pub const VALUE: u16 = 3203;
pub const EQUAL: u16 = 3204;
pub const NOT_EQUAL: u16 = 3205;
pub const INCREASED: u16 = 3206;
pub const DECREASED: u16 = 3207;
pub const UNCHANGED: u16 = 3208;
pub const RESULTS: u16 = 3209;
pub const STATUS: u16 = 3210;
pub const FREEZE: u16 = 3211;
pub const ADD: u16 = 3212;

#[derive(Clone, Copy)]
pub enum Filter {
    Reset,
    Equal(u8),
    NotEqual(u8),
    Increased,
    Decreased,
    Unchanged,
}

#[derive(Clone)]
pub struct Candidate {
    pub address: u16,
    pub previous: u8,
    pub value: u8,
}

#[derive(Default, Clone)]
pub struct CheatFinder {
    pub results: Vec<Candidate>,
    pub wram: bool,
    pub scans: usize,
}

impl CheatFinder {
    pub fn scan(&mut self, read: impl Fn(u16) -> u8, wram: bool, filter: Filter) {
        if self.scans == 0 || self.wram != wram || matches!(filter, Filter::Reset) {
            self.wram = wram;
            self.scans = 0;
            let end = if wram { 0x8000 } else { 0x6000 };
            self.results = (0..0x800)
                .chain(0x6000..end)
                .map(|address| {
                    let value = read(address);
                    Candidate {
                        address,
                        previous: value,
                        value,
                    }
                })
                .collect();
        }
        self.results.retain_mut(|entry| {
            entry.previous = entry.value;
            if self.scans > 0 {
                entry.value = read(entry.address);
            }
            match filter {
                Filter::Reset => true,
                Filter::Equal(v) => entry.value == v,
                Filter::NotEqual(v) => entry.value != v,
                Filter::Increased => entry.value > entry.previous,
                Filter::Decreased => entry.value < entry.previous,
                Filter::Unchanged => entry.value == entry.previous,
            }
        });
        self.scans += 1;
    }

    pub fn items(&self) -> Vec<String> {
        let byte = |value: u8| format!("{value}  (${value:02X})");
        self.results
            .iter()
            .map(|c| {
                let previous = if self.scans == 1 {
                    "—".to_owned()
                } else {
                    byte(c.previous)
                };
                format!(
                    "${:04X}\t{}\t{previous}\t{}",
                    c.address,
                    if c.address < 0x800 { "RAM" } else { "WRAM" },
                    byte(c.value)
                )
            })
            .collect()
    }

    pub fn status(&self) -> String {
        if self.scans == 0 {
            t("finder.start")
        } else if self.results.is_empty() {
            t("finder.empty")
        } else if self.results.len() == 1 {
            t("finder.single")
        } else {
            tf(
                "finder.count",
                &[
                    ("count", &self.results.len().to_string()),
                    ("scan", &self.scans.to_string()),
                ],
            )
        }
    }
}

impl CheatsState {
    pub fn finder_tab(&self) -> DialogTabSpec {
        let button = |id, key| Layout::Control(Control::button(id, t(key), false));
        let step = |id, key, rows| Layout::group(id, t(key), Layout::vstack(6, rows));
        let start = step(
            3215,
            "finder.step_start",
            vec![
                Layout::Control(Control::hint(3213, t("finder.example"))),
                Layout::hstack(
                    8,
                    vec![
                        Layout::Control(Control::label(3214, t("finder.value"))).fixed_width(154),
                        Layout::Control(Control::edit(VALUE, self.model.text_at(VALUE)))
                            .fixed_width(84),
                        button(EQUAL, "finder.equal"),
                        button(NOT_EQUAL, "finder.not_equal"),
                        Layout::spacer(),
                        button(RESET, "finder.reset"),
                    ],
                ),
                Layout::Control(Control::check(WRAM, t("finder.wram"), self.finder.wram)),
            ],
        );
        let refine = step(
            3216,
            "finder.step_refine",
            vec![
                Layout::Control(Control::hint(3218, t("finder.hint"))),
                Layout::hstack(
                    8,
                    vec![
                        Layout::Control(Control::label(3219, t("finder.compare"))).fixed_width(154),
                        button(INCREASED, "finder.increased"),
                        button(DECREASED, "finder.decreased"),
                        button(UNCHANGED, "finder.unchanged"),
                    ],
                ),
            ],
        );
        let results = step(
            3217,
            "finder.step_results",
            vec![
                Layout::Control(Control::label(STATUS, self.finder.status())),
                Layout::Control(
                    Control::table(
                        RESULTS,
                        vec![
                            (t("finder.address"), 130),
                            (t("finder.region"), 112),
                            (t("finder.previous"), 188),
                            (t("finder.current"), 160),
                        ],
                        self.finder.items(),
                        0,
                    )
                    .with_height(190)
                    .with_min_list_height(MIN_LIST_HEIGHT_DIP),
                ),
                Layout::hstack(
                    8,
                    vec![
                        button(FREEZE, "finder.freeze"),
                        button(ADD, "finder.add"),
                        Layout::Control(Control::hint(3220, t("finder.apply_hint"))),
                    ],
                ),
            ],
        );
        DialogTabSpec {
            title: t("finder.title"),
            layout: Layout::vstack(8, vec![start, refine, results]),
        }
    }

    pub fn filter(&self, control: u16) -> Result<Filter, String> {
        let byte = || {
            let text = self.model.text_at(VALUE).trim();
            match text
                .strip_prefix('$')
                .or_else(|| text.strip_prefix("0x"))
                .or_else(|| text.strip_prefix("0X"))
            {
                Some(hex) => u8::from_str_radix(hex, 16),
                None => text.parse(),
            }
            .map_err(|_| t("finder.invalid"))
        };
        match control {
            RESET => Ok(Filter::Reset),
            EQUAL => Ok(Filter::Equal(byte()?)),
            NOT_EQUAL => Ok(Filter::NotEqual(byte()?)),
            _ if self.finder.scans == 0 => Err(t("finder.start")),
            INCREASED => Ok(Filter::Increased),
            DECREASED => Ok(Filter::Decreased),
            UNCHANGED => Ok(Filter::Unchanged),
            _ => Err(t("finder.start")),
        }
    }

    pub fn set_finder(&mut self, finder: CheatFinder) {
        self.model.set_bool(WRAM, finder.wram);
        self.model.set_index(RESULTS, 0);
        self.finder = finder;
    }

    pub fn add_result(&mut self, enabled: bool) -> bool {
        let Some(hit) = self.finder.results.get(self.model.index_at(RESULTS, 0)) else {
            return false;
        };
        let mut cheat = Cheat::new(hit.address, hit.value);
        cheat.enabled = enabled;
        self.add(cheat);
        true
    }
}
