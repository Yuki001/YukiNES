//! Modeless Log window and the NSF track list window.
//!
//! The Log window never disables the owner and never pauses emulation; it only
//! mirrors the desktop log buffer and offers Copy / Clear / Close.

use crate::i18n::{t, tf};
use crate::ui::dialogs::{page_with_footer, SessionAction};
use yukines_native_ui::{
    DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogValue,
};

pub mod log_ids {
    pub const TEXT: u16 = 7001;
    pub const COPY: u16 = 7002;
    pub const CLEAR: u16 = 7003;
    pub const CLOSE: u16 = 7004;
}

pub mod nsf_ids {
    pub const TRACKS: u16 = 7101;
    pub const SELECT: u16 = 7102;
    pub const REFRESH: u16 = 7103;
    pub const STATUS: u16 = 7104;
}

pub struct LogState {
    pub model: DialogModel,
    pub lines: Vec<String>,
    pub max_lines: usize,
}

impl LogState {
    pub fn new(max_lines: usize) -> Self {
        let mut model = DialogModel::new();
        model.define_text(log_ids::TEXT, "");
        Self {
            model,
            lines: Vec::new(),
            max_lines: max_lines.max(32),
        }
    }

    pub fn append(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
        while self.lines.len() > self.max_lines {
            self.lines.remove(0);
        }
        self.sync_text();
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.sync_text();
    }

    pub fn text(&self) -> String {
        self.lines.join("\r\n")
    }

    fn sync_text(&mut self) {
        self.model.set_text(log_ids::TEXT, self.text());
    }

    pub fn spec(&self) -> DialogSpec {
        // The scrolling Consolas log fills the body; the action bar sits in the
        // dialog footer (no redundant OK/Cancel/Apply).
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![DialogLayoutSpec::Control(
                DialogControlSpec::multiline(
                    log_ids::TEXT,
                    self.model.text_at(log_ids::TEXT),
                    true,
                )
                .with_height(340),
            )],
        );
        page_with_footer(
            &t("log.title"),
            760,
            0,
            layout,
            vec![
                DialogControlSpec::button(log_ids::COPY, t("common.copy"), false),
                DialogControlSpec::button(log_ids::CLEAR, t("common.clear"), false),
                DialogControlSpec::button(
                    yukines_native_ui::dialog_ids::CANCEL,
                    t("common.close"),
                    true,
                ),
            ],
        )
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        Vec::new()
    }
}

/// NSF / NSFe track listing.
pub struct NsfTrack {
    pub number: i32,
    pub title: String,
    pub duration: Option<f64>,
    pub fade_ms: u32,
}

pub struct NsfState {
    pub model: DialogModel,
    pub tracks: Vec<NsfTrack>,
    pub current: i32,
    pub title: String,
}

impl NsfState {
    pub fn new(title: impl Into<String>, total: i32, current: i32) -> Self {
        let total = total.max(1);
        let tracks = (1..=total)
            .map(|number| {
                let num = number.to_string();
                NsfTrack {
                    number,
                    title: tf("nsf.track", &[("number", &num)]),
                    duration: None,
                    fade_ms: 0,
                }
            })
            .collect::<Vec<_>>();
        let mut state = Self {
            model: DialogModel::new(),
            tracks,
            current,
            title: title.into(),
        };
        state.model.define_index(
            nsf_ids::TRACKS,
            (current.max(1) - 1) as usize,
        );
        state.model
            .define_text(nsf_ids::STATUS, state.status_text());
        state
    }

    pub fn from_info(info: &yukines_bridge::NsfInfo) -> Self {
        let title = if info.title.is_empty() { "NSF" } else { &info.title };
        let mut state = Self::new(title, info.total_songs, info.current_song);
        for row in &mut state.tracks {
            let Some(track) = info.metadata.track(row.number) else { continue };
            if !track.label.is_empty() {
                row.title.clone_from(&track.label);
            }
            if !track.author.is_empty() {
                row.title.push_str(" — ");
                row.title.push_str(&track.author);
            }
            if track.sound_effect {
                row.title.push_str(&format!(" [{}]", t("nsf.sfx")));
            }
            let fallback = info.playback.duration_ms;
            row.duration = track.time_ms.or((fallback != 0).then_some(fallback))
                .map(|ms| f64::from(ms) / 1000.0);
            row.fade_ms = track.fade_ms.unwrap_or(info.playback.fade_ms);
        }
        state
    }

    pub fn follow(&mut self, song: i32) {
        // Preserve an in-progress manual selection while playback advances.
        if self.selected_song() == self.current {
            self.model.set_index(nsf_ids::TRACKS, (song - 1) as usize);
        }
        self.current = song;
        self.model.set_text(nsf_ids::STATUS, self.status_text());
    }

    /// Applies NSFe per-track titles (and durations) when available.
    pub fn with_titles(mut self, titles: Vec<(String, Option<f64>)>) -> Self {
        for (index, (title, duration)) in titles.into_iter().enumerate() {
            if let Some(track) = self.tracks.get_mut(index) {
                track.title = title;
                track.duration = duration;
            }
        }
        self.model
            .set_text(nsf_ids::STATUS, self.status_text());
        self
    }

    pub fn status_text(&self) -> String {
        let current = self.current.max(1).to_string();
        let total = self.tracks.len().to_string();
        tf(
            "nsf.status",
            &[("title", &self.title), ("current", &current), ("total", &total)],
        )
    }

    pub fn list_items(&self) -> Vec<String> {
        self.tracks.iter().map(|track| {
            let mut line = format!("{:02}. {}", track.number, track.title);
            if let Some(duration) = track.duration {
                let length = crate::nsf_screen::elapsed_text(duration);
                if track.fade_ms > 0 {
                    let fade = crate::nsf_screen::elapsed_text(f64::from(track.fade_ms) / 1000.0);
                    let timing = tf("nsf.timing", &[("length", &length), ("fade", &fade)]);
                    line.push_str(&format!("  [{timing}]"));
                } else {
                    line.push_str(&format!("  [{length}]"));
                }
            }
            line
        }).collect()
    }

    pub fn spec(&self) -> DialogSpec {
        let items = self.list_items();
        let layout = DialogLayoutSpec::vstack(
            8,
            vec![
                DialogLayoutSpec::Control(DialogControlSpec::label(
                    nsf_ids::STATUS,
                    self.model.text_at(nsf_ids::STATUS),
                )),
                DialogLayoutSpec::Control(
                    DialogControlSpec::listview(
                        nsf_ids::TRACKS,
                        items,
                        self.model.index_at(nsf_ids::TRACKS, 0),
                    )
                    .with_height(320),
                ),
            ],
        );
        page_with_footer(
            &t("nsf.title"),
            560,
            0,
            layout,
            vec![
                DialogControlSpec::button(
                    nsf_ids::SELECT,
                    t("nsf.play_selected"),
                    false,
                ),
                DialogControlSpec::button(nsf_ids::REFRESH, t("common.refresh"), false),
                DialogControlSpec::button(
                    yukines_native_ui::dialog_ids::CANCEL,
                    t("common.close"),
                    true,
                ),
            ],
        )
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        self.model.set(id, value);
        Vec::new()
    }

    /// Track selected in the list (1-based NSF song number).
    pub fn selected_song(&self) -> i32 {
        (self.model.index_at(nsf_ids::TRACKS, 0) as i32 + 1).clamp(1, self.tracks.len() as i32)
    }

    /// Emits the session action that switches to the selected track.
    pub fn select(&mut self) -> Result<Vec<SessionAction>, String> {
        let song = self.selected_song();
        self.current = song;
        self.model
            .set_text(nsf_ids::STATUS, self.status_text());
        self.model.mark_applied();
        let song_s = song.to_string();
        Ok(vec![
            SessionAction::Status(tf("nsf.switching", &[("song", &song_s)])),
            SessionAction::SelectNsfSong(song),
        ])
    }

    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        Vec::new()
    }
}
