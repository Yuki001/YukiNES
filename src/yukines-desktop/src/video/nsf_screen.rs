//! NSF layout and hit testing use 256×240 logical coordinates. Text and controls are
//! rasterized at the output scale, independently of the audio-driven GPU spectrum.

use super::osd::{Fill, Text};
use crate::video_layout::VideoLayout;

pub const WIDTH: i32 = 256;
pub const HEIGHT: i32 = 240;
pub const SPECTRUM_BAR_COUNT: usize = 224;
const FFT_SIZE: usize = 8192;
const FREQUENCY_EDGES: [f64; 9] = [
    20.0, 150.0, 400.0, 700.0, 1000.0, 2000.0, 4000.0, 6000.0, 20000.0,
];
const BAND_WEIGHTS: [f64; 8] = [0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.25, 1.25];

pub const PREVIOUS: (i32, i32, i32, i32) = (16, 194, 44, 29);
pub const PLAY: (i32, i32, i32, i32) = (66, 194, 68, 29);
pub const NEXT: (i32, i32, i32, i32) = (140, 194, 44, 29);
pub const LIST: (i32, i32, i32, i32) = (190, 194, 50, 29);
pub const TRACK_BAR: (i32, i32, i32, i32) = (16, 179, 224, 10);
pub const GRAPH: (i32, i32, i32, i32) = (15, 52, SPECTRUM_BAR_COUNT as i32 + 2, 96);

const ACCENT: [u8; 4] = [119, 194, 255, 255];
const MUTED: [u8; 4] = [167, 182, 200, 255];
const PRIMARY: [u8; 4] = [244, 248, 255, 255];
const DIM: [u8; 4] = [58, 70, 87, 255];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NsfAction {
    None,
    Previous,
    PlayPause,
    Next,
    TrackList,
    SelectTrack(i32),
}

#[derive(Debug, Clone)]
pub struct SpectrumBars {
    pub x0: i32,
    pub y_base: i32,
    pub pitch: i32,
    pub width: i32,
    pub max_height: i32,
    pub count: i32,
}

/// One 1px line: start, end and straight RGBA colour.
pub type ScreenLine = ((i32, i32), (i32, i32), [u8; 4]);

#[derive(Debug, Clone)]
pub struct NsfScreenLayout {
    pub fills: Vec<Fill>,
    pub lines: Vec<ScreenLine>,
    pub text: Vec<Text>,
    pub bars: SpectrumBars,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NsfScreenState {
    pub title: String,
    pub artist: String,
    pub copyright: String,
    pub song: i32,
    pub total_songs: i32,
    pub elapsed_secs: f64,
    pub paused: bool,
}

/// All inputs to the cached text and controls. The clock changes only once a second.
#[derive(Debug, Clone, PartialEq)]
pub struct NsfPanel {
    pub state: NsfScreenState,
    pub duration_ms: Option<u32>,
    pub fade_ms: u32,
    /// Invalidate cached labels even when switching languages while paused.
    pub language: String,
    pub tip: Option<(String, bool)>,
}

/// Capture the player and its matching spectrum before the next audio block arrives.
pub struct NsfFrame {
    pub panel: NsfPanel,
    pub spectrum: [f32; SPECTRUM_BAR_COUNT],
    pub elapsed_ms: u64,
}

impl NsfFrame {
    /// Advance the time indicator with the audio clock, including short effects
    /// and the fade. The track selector remains independent of this fraction.
    pub fn playback_fraction(&self) -> Option<f32> {
        let total = u64::from(self.panel.duration_ms?) + u64::from(self.panel.fade_ms);
        (total != 0).then(|| self.elapsed_ms.min(total) as f32 / total as f32)
    }
}

/// Integer steps keep edges aligned and avoid reallocating on every resize event.
/// Bound the native glyph bitmap and the GPU render target even on a 4K display.
pub fn display_scale(layout: &VideoLayout) -> u32 {
    let rect = layout.output_rect;
    let (w, h) = if layout.rotation & 1 == 0 {
        (rect.w, rect.h)
    } else {
        (rect.h, rect.w)
    };
    (w.max(1) as u32)
        .div_ceil(layout.source_w.max(1))
        .max((h.max(1) as u32).div_ceil(layout.source_h.max(1)))
        .clamp(1, 6)
}

impl NsfPanel {
    pub fn layout(&self) -> NsfScreenLayout {
        layout_with_tip(
            &self.state,
            self.duration_ms,
            self.fade_ms,
            self.tip.as_ref().map(|(s, error)| (s.as_str(), *error)),
        )
    }
}

/// The dark spectrum-graph interior drawn by the GPU shader (not by the overlay layer).
pub fn graph_rect() -> (i32, i32, i32, i32) {
    GRAPH
}

pub fn bar_count() -> i32 {
    SPECTRUM_BAR_COUNT as i32
}

pub fn bars() -> SpectrumBars {
    let y_base = GRAPH.1 + GRAPH.3 - 13;
    SpectrumBars {
        x0: GRAPH.0 + 1,
        y_base,
        pitch: 1,
        width: 1,
        max_height: y_base - GRAPH.1 - 1,
        count: bar_count(),
    }
}

/// 8192-point FFT spectrum analyzer grouped into eight logarithmic frequency bands.
pub struct NsfSpectrumAnalyzer {
    samples: Vec<f64>,
    window: Vec<f64>,
    fft_re: Vec<f64>,
    fft_im: Vec<f64>,
    write: usize,
    filled: usize,
    frames_since_analysis: u32,
    levels: [f32; SPECTRUM_BAR_COUNT],
}

impl Default for NsfSpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl NsfSpectrumAnalyzer {
    pub fn new() -> Self {
        let mut window = vec![0.0f64; FFT_SIZE];
        let denom = (FFT_SIZE - 1) as f64;
        for (i, slot) in window.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / denom).cos());
        }
        Self {
            samples: vec![0.0; FFT_SIZE],
            window,
            fft_re: vec![0.0; FFT_SIZE],
            fft_im: vec![0.0; FFT_SIZE],
            write: 0,
            filled: 0,
            frames_since_analysis: 0,
            levels: [0.0; SPECTRUM_BAR_COUNT],
        }
    }

    pub fn reset(&mut self) {
        self.write = 0;
        self.filled = 0;
        self.frames_since_analysis = 0;
        self.levels.fill(0.0);
    }

    pub fn levels(&self) -> &[f32; SPECTRUM_BAR_COUNT] {
        &self.levels
    }

    pub fn push(&mut self, samples: &[i16], sample_rate: u32, channels: u16) {
        let step = usize::from(channels.max(1));
        for frame in samples.chunks_exact(step) {
            let mono = if step == 1 {
                f64::from(frame[0])
            } else {
                frame.iter().map(|&s| f64::from(s)).sum::<f64>() / step as f64
            };
            self.samples[self.write] = mono;
            self.write = (self.write + 1) % FFT_SIZE;
            if self.filled < FFT_SIZE {
                self.filled += 1;
            }
        }
        if self.filled < FFT_SIZE {
            return;
        }
        self.frames_since_analysis += 1;
        if self.frames_since_analysis < 2 {
            return;
        }
        self.frames_since_analysis = 0;
        self.analyze(sample_rate.max(1));
    }

    fn analyze(&mut self, sample_rate: u32) {
        // Circular buffer starts at the oldest sample once full.
        for i in 0..FFT_SIZE {
            self.fft_re[i] = self.samples[(self.write + i) % FFT_SIZE] * self.window[i];
            self.fft_im[i] = 0.0;
        }

        // In-place radix-2 Cooley-Tukey FFT.
        let mut j = 0usize;
        for i in 1..FFT_SIZE {
            let mut bit = FFT_SIZE >> 1;
            while (j & bit) != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            if i < j {
                self.fft_re.swap(i, j);
                self.fft_im.swap(i, j);
            }
        }
        let mut length = 2usize;
        while length <= FFT_SIZE {
            let half = length >> 1;
            let angle = -std::f64::consts::TAU / length as f64;
            let w_re = angle.cos();
            let w_im = angle.sin();
            let mut start = 0usize;
            while start < FFT_SIZE {
                let (mut phase_re, mut phase_im) = (1.0f64, 0.0f64);
                for k in 0..half {
                    let i0 = start + k;
                    let i1 = i0 + half;
                    let even_re = self.fft_re[i0];
                    let even_im = self.fft_im[i0];
                    let odd_re = self.fft_re[i1] * phase_re - self.fft_im[i1] * phase_im;
                    let odd_im = self.fft_re[i1] * phase_im + self.fft_im[i1] * phase_re;
                    self.fft_re[i0] = even_re + odd_re;
                    self.fft_im[i0] = even_im + odd_im;
                    self.fft_re[i1] = even_re - odd_re;
                    self.fft_im[i1] = even_im - odd_im;
                    let next_re = phase_re * w_re - phase_im * w_im;
                    let next_im = phase_re * w_im + phase_im * w_re;
                    phase_re = next_re;
                    phase_im = next_im;
                }
                start += length;
            }
            length <<= 1;
        }

        let rate = f64::from(sample_rate);
        let fft_size_f = FFT_SIZE as f64;
        for range in 0..8 {
            let width = (FREQUENCY_EDGES[range + 1] - FREQUENCY_EDGES[range]) / 28.0;
            for column in 0..28 {
                let low = FREQUENCY_EDGES[range] + column as f64 * width;
                let high = low + width;
                let first = ((low * fft_size_f / rate).floor() as usize).clamp(1, FFT_SIZE / 2);
                let last = ((high * fft_size_f / rate).ceil() as usize).clamp(1, FFT_SIZE / 2 - 1);
                let mut amplitude = 0.0f64;
                if first <= last {
                    for bin in first..=last {
                        amplitude += self.fft_re[bin].hypot(self.fft_im[bin]) / fft_size_f;
                    }
                    amplitude /= (last - first + 1) as f64;
                }
                let level = (1.0 + amplitude * BAND_WEIGHTS[range]).log2() / 12.0;
                self.levels[range * 28 + column] = level.clamp(0.0, 1.0) as f32;
            }
        }
    }
}

fn includes(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && y >= rect.1 && x < rect.0 + rect.2 && y < rect.1 + rect.3
}

/// Hit test in 256x240 player coordinates (callers apply the unified `VideoLayout` inverse
/// transform first, including rotation and horizontal flip).
pub fn hit_test(x: i32, y: i32, total_songs: i32) -> NsfAction {
    if includes(PREVIOUS, x, y) {
        return NsfAction::Previous;
    }
    if includes(PLAY, x, y) {
        return NsfAction::PlayPause;
    }
    if includes(NEXT, x, y) {
        return NsfAction::Next;
    }
    if includes(LIST, x, y) {
        return NsfAction::TrackList;
    }
    if includes(TRACK_BAR, x, y) && total_songs > 0 {
        let fraction = f64::from(x - TRACK_BAR.0) * f64::from(total_songs - 1)
            / f64::from((TRACK_BAR.2 - 1).max(1));
        let song = 1 + fraction.round() as i32;
        return NsfAction::SelectTrack(song.clamp(1, total_songs));
    }
    NsfAction::None
}

fn text(run: &str, x: i32, y: i32, height: i32, bold: bool, rgba: [u8; 4]) -> Text {
    Text {
        x,
        y,
        height,
        bold,
        mono: true,
        rgba,
        outline: false,
        text: run.to_string(),
    }
}

pub fn layout(state: &NsfScreenState) -> NsfScreenLayout {
    layout_with_timing(state, None, 0)
}

fn char_width(ch: char, height: i32) -> i32 {
    if ch.is_ascii() {
        (height * 3 + 2) / 5
    } else {
        height
    }
}

fn fit_text(value: &str, height: i32, width: i32) -> String {
    let mut remaining = width;
    let mut result = String::new();
    for ch in value.chars() {
        remaining -= char_width(ch, height);
        if remaining < 0 {
            result.pop();
            result.push('…');
            break;
        }
        result.push(if ch.is_control() { ' ' } else { ch });
    }
    result
}

pub fn layout_with_timing(
    state: &NsfScreenState,
    duration_ms: Option<u32>,
    fade_ms: u32,
) -> NsfScreenLayout {
    layout_with_tip(state, duration_ms, fade_ms, None)
}

pub fn layout_with_tip(
    state: &NsfScreenState,
    duration_ms: Option<u32>,
    fade_ms: u32,
    tip: Option<(&str, bool)>,
) -> NsfScreenLayout {
    use crate::i18n::t;

    let (left, track_y, width, track_h) = TRACK_BAR;
    let right = left + width;
    let mut fills = Vec::new();
    let mut fill = |x, y, w, h, rgba| fills.push(Fill { x, y, w, h, rgba });
    let mut lines = Vec::new();
    let mut runs = Vec::new();

    // Leave the top right for the file format and playback indicator.
    let title = if state.title.trim().is_empty() {
        t("nsf.untitled")
    } else {
        fit_text(&state.title, 15, width - 40)
    };
    let artist = if state.artist.trim().is_empty() {
        t("nsf.artist_unknown")
    } else {
        fit_text(&state.artist, 11, width)
    };
    let has_credit = !state.copyright.trim().is_empty();
    let heading_y = if has_credit { 6 } else { 11 };
    runs.push(text(&title, left, heading_y, 15, true, PRIMARY));
    runs.push(text(
        &artist,
        left,
        heading_y + 18,
        11,
        false,
        [203, 216, 231, 255],
    ));
    if has_credit {
        runs.push(text(
            &fit_text(&state.copyright, 9, width),
            left,
            37,
            9,
            false,
            MUTED,
        ));
    }
    let status = if state.paused { MUTED } else { ACCENT };
    runs.push(text("NSF", right - 17, heading_y + 4, 10, true, status));
    let heights = if state.paused { [9, 0, 9] } else { [5, 10, 7] };
    for (index, height) in heights.into_iter().enumerate() {
        if height > 0 {
            fill(
                right - 31 + index as i32 * 4,
                heading_y + 13 - height,
                2,
                height,
                status,
            );
        }
    }

    // The graph spans eight frequency bands. Keep its legend outside the active bars.
    let bars = bars();
    let (gx, gy, gw, gh) = GRAPH;
    let bottom = gy + gh - 1;
    lines.push(((gx, gy), (gx + gw - 1, gy), DIM));
    lines.push(((gx, bottom), (gx + gw - 1, bottom), DIM));
    let labels = ["20Hz", "150", "400", "700", "1k", "2k", "4k", "6k", "20k"];
    for (index, label) in labels.into_iter().enumerate() {
        let anchor = bars.x0 + index as i32 * bars.count / 8;
        let label_width = label.len() as i32 * char_width('0', 8);
        let x = (anchor - label_width / 2).clamp(left, right - label_width);
        runs.push(text(label, x, bars.y_base + 1, 8, false, MUTED));
    }

    // Only the text changes once per second. The shader advances the progress bar.
    let mut clock = elapsed_text(state.elapsed_secs);
    if let Some(duration) = duration_ms {
        clock.push_str(&format!(
            " / {}",
            elapsed_text(f64::from(duration) / 1000.0)
        ));
        if fade_ms > 0 {
            clock.push_str(&format!(" + {}", elapsed_text(f64::from(fade_ms) / 1000.0)));
        }
    }

    let total = state.total_songs.max(1);
    let song = state.song.clamp(1, total);
    let number = format!("{song:02} / {total:02}");
    let number_height = if number.len() > 7 { 12 } else { 14 };
    let available = width - number.len() as i32 * char_width('0', number_height) - 6;
    if clock.len() as i32 * char_width('0', 8) > available {
        clock.retain(|c| c != ' ');
    }
    let clock_height = (8..=12)
        .rev()
        .find(|&h| clock.len() as i32 * char_width('0', h) <= available)
        .unwrap_or(8);
    let clock = fit_text(&clock, clock_height, available);
    let clock_x = right
        - clock
            .chars()
            .map(|c| char_width(c, clock_height))
            .sum::<i32>();
    runs.push(text(&number, left, 157, number_height, true, PRIMARY));
    runs.push(text(
        &clock,
        clock_x,
        158 + (12 - clock_height) / 2,
        clock_height,
        false,
        PRIMARY,
    ));

    let center = track_y + track_h / 2;
    let track_x = |n: i32| left + ((n - 1) * (width - 1) + (total - 1) / 2) / (total - 1).max(1);
    fill(left, center - 1, width, 2, DIM);
    if total > 1 {
        let step = if total <= width / 4 { 1 } else { 10 };
        for track in (1..total).step_by(step).chain([total]) {
            fill(track_x(track), center - 2, 1, 4, MUTED);
        }
    }
    fill(track_x(song) - 1, track_y, 3, track_h, ACCENT);

    for rect in [PREVIOUS, PLAY, NEXT, LIST] {
        let color = if rect == PLAY {
            ACCENT
        } else {
            [39, 49, 63, 255]
        };
        fill(rect.0, rect.1, rect.2, rect.3, color);
    }

    let (hint, color) = match tip {
        Some((message, error)) => (
            fit_text(message, 9, width),
            if error { [255, 133, 123, 255] } else { PRIMARY },
        ),
        None if state.paused => (t("status.paused"), ACCENT),
        None if total == 1 => (String::new(), MUTED),
        None => (fit_text(&t("nsf.controls"), 9, width), MUTED),
    };
    let hint_width: i32 = hint.chars().map(|ch| char_width(ch, 9)).sum();
    runs.push(text(&hint, (WIDTH - hint_width) / 2, 225, 9, false, color));

    NsfScreenLayout {
        fills,
        lines,
        text: runs,
        bars,
    }
}

pub fn elapsed_text(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}
