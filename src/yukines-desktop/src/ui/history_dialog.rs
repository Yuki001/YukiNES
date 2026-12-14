use crate::i18n::{t, tf};
use crate::ui::dialogs::page_with_footer;
use std::time::{Duration, Instant};
use yukines_native_ui::{
    dialog_ids, DialogControlKind, DialogControlSpec as C, DialogLayoutSpec as L, DialogModel,
    DialogSpec,
};

pub const PREVIEW: u16 = 6500;
pub const POSITION: u16 = 6501;
pub const SUMMARY: u16 = 6502;
pub const PREVIOUS: u16 = 6503;
pub const NEXT: u16 = 6504;
pub const PLAY: u16 = 6505;
pub const IN: u16 = 6506;
pub const OUT: u16 = 6507;
pub const RANGE: u16 = 6508;
pub const EXPORT: u16 = 6509;

pub struct Viewer {
    pub model: DialogModel,
    pub total: usize,
    pub first: usize,
    pub last: usize,
    pub fps: f64,
    bytes: usize,
    pub playing: bool,
    due: Instant,
}

impl Viewer {
    pub fn new(total: usize, fps: f64, bytes: usize) -> Self {
        let mut model = DialogModel::default();
        model.define_int(POSITION, total as i64);
        Self {
            model,
            total,
            first: 1,
            last: total,
            fps,
            bytes,
            playing: false,
            due: Instant::now(),
        }
    }
    pub fn position(&self) -> usize {
        self.model.int_at(POSITION, 1) as usize
    }
    pub fn seek(&mut self, position: usize) {
        self.model
            .set_int(POSITION, position.clamp(1, self.total) as i64);
    }
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        if !self.playing || now < self.due {
            return false;
        }
        self.due = now + Duration::from_secs_f64(1.0 / self.fps);
        self.seek(self.position() + 1);
        if self.position() == self.total {
            self.playing = false;
        }
        true
    }
    pub fn button(&mut self, id: u16) {
        let at = self.position();
        let playing = self.playing;
        self.playing = false;
        match id {
            PREVIOUS => self.seek(at - 1),
            NEXT => self.seek(at + 1),
            PLAY => {
                if at == self.total {
                    self.seek(1);
                }
                self.playing = !playing;
                self.due = Instant::now() + Duration::from_secs_f64(1.0 / self.fps);
            }
            IN => {
                self.first = at;
                self.last = self.last.max(at);
            }
            OUT => {
                self.last = at;
                self.first = self.first.min(at);
            }
            _ => {}
        }
    }
    pub fn summary(&self) -> String {
        let millis = ((self.total - self.position()) as f64 * 1000.0 / self.fps).round() as usize;
        tf(
            "history.summary",
            &[
                (
                    "time",
                    &format!(
                        "-{:02}:{:02}.{:03}",
                        millis / 60000,
                        millis / 1000 % 60,
                        millis % 1000
                    ),
                ),
                ("frame", &self.position().to_string()),
                ("total", &self.total.to_string()),
                ("memory", &format!("{:.2}", self.bytes as f64 / 1048576.0)),
            ],
        )
    }
    pub fn range(&self) -> String {
        tf(
            "history.selection",
            &[
                ("first", &self.first.to_string()),
                ("last", &self.last.to_string()),
                ("count", &(self.last - self.first + 1).to_string()),
            ],
        )
    }
    pub fn play_text(&self) -> String {
        t(if self.playing {
            "history.pause"
        } else {
            "history.play"
        })
    }
    pub fn spec(&self) -> DialogSpec {
        let preview = C {
            id: PREVIEW,
            text: String::new(),
            kind: DialogControlKind::FramePreview,
            pref_w_dip: 320,
            pref_h_dip: 264,
            expand_x: true,
        };
        let button = |id, label| L::control(C::button(id, t(label), false));
        let body = L::vstack(
            8,
            vec![
                L::control(preview),
                L::control(C::label(SUMMARY, self.summary())),
                L::control(C {
                    expand_x: true,
                    ..C::trackbar_without_readout(
                        POSITION,
                        self.position() as i64,
                        1,
                        self.total as i64,
                    )
                }),
                L::hstack(
                    6,
                    vec![
                        button(PREVIOUS, "history.previous"),
                        button(PLAY, "history.play"),
                        button(NEXT, "history.next"),
                        button(IN, "history.in"),
                        button(OUT, "history.out"),
                    ],
                ),
                L::control(C::label(RANGE, self.range())),
            ],
        );
        page_with_footer(
            &t("history.title"),
            600,
            500,
            body,
            vec![
                C::button(EXPORT, t("history.export"), false),
                C::button(dialog_ids::OK, t("history.resume"), true),
                C::button(dialog_ids::CANCEL, t("common.cancel"), false),
            ],
        )
    }
}
