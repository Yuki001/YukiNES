use crate::history::STRIDE;
use crate::i18n::{t, tf};
use crate::ui::dialogs::page_with_footer;
use crate::video_frame::RgbaFrame;
use std::collections::VecDeque;
use std::sync::mpsc::Receiver;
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

type PreviewJob = Receiver<Result<VecDeque<RgbaFrame>, String>>;

/// Lives only in the paused viewer. Keep a single outstanding worker job
/// and at most two unconsumed images when requesting the next checkpoint.
#[derive(Default)]
struct Playback {
    next: usize,
    ready: VecDeque<RgbaFrame>,
    pending: Option<PreviewJob>,
}

pub struct Viewer {
    pub model: DialogModel,
    pub total: usize,
    pub first: usize,
    pub last: usize,
    pub fps: f64,
    bytes: usize,
    pub playing: bool,
    due: Instant,
    playback: Playback,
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
            playback: Playback::default(),
        }
    }
    pub fn position(&self) -> usize {
        self.model.int_at(POSITION, 1) as usize
    }
    pub fn seek(&mut self, position: usize) {
        self.playback = Playback::default();
        self.set_position(position);
    }

    fn set_position(&mut self, position: usize) {
        self.model
            .set_int(POSITION, position.clamp(1, self.total) as i64);
    }

    /// During playback the worker renders adjacent frames while the current
    /// image is on screen. Seeking or pausing drops both ready and pending
    /// images. Takeover and clip export always use the original timeline.
    pub fn preview_frame(
        &mut self,
        mut request: impl FnMut(usize, usize) -> Result<PreviewJob, String>,
    ) -> Result<RgbaFrame, String> {
        let at = self.position();
        let mut playback = std::mem::take(&mut self.playback);
        if playback.next != at {
            playback = Playback::default();
        }
        if playback.ready.is_empty() {
            let job = match playback.pending.take() {
                Some(job) => job,
                None => request(at, if self.playing { 2 } else { 1 })?,
            };
            playback.ready = job.recv().map_err(|_| "Emulation thread stopped".to_owned())??;
        }
        let frame = playback.ready.pop_front().ok_or_else(|| t("history.empty"))?;
        if self.playing && at < self.total {
            playback.next = at + 1;
            let first = playback.next + playback.ready.len();
            if playback.pending.is_none() && playback.ready.len() <= 2 && first <= self.total {
                playback.pending = Some(request(first, STRIDE)?);
            }
            self.playback = playback;
        }
        Ok(frame)
    }

    /// The modal viewer runs on its own clock while live emulation is paused.
    pub fn playback_delay(&self, now: Instant) -> Option<Duration> {
        self.playing.then(|| self.due.saturating_duration_since(now))
    }

    pub fn tick(&mut self) -> bool {
        self.tick_at(Instant::now())
    }

    pub fn tick_at(&mut self, now: Instant) -> bool {
        if !self.playing || now < self.due {
            return false;
        }
        // Carry normal event-loop jitter forward against the original clock.
        // After a missed period restart here, never skipping a preview frame.
        let period = Duration::from_secs_f64(1.0 / self.fps);
        let next = self.due + period;
        self.due = if next <= now { now + period } else { next };
        self.set_position(self.position() + 1);
        if self.position() == self.total {
            self.playing = false;
        }
        true
    }
    pub fn button(&mut self, id: u16) {
        self.playback = Playback::default();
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
