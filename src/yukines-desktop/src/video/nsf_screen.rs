//! NSF player screen layout and hit testing in 256x240 NES pixel space.
//!
//! Layout mirrors the reference `NsfPlayerScreen` geometry exactly so that hit tests and pointer
//! mapping stay identical. The text/graphics layer is rasterized by native-ui and the spectrum
//! bars are drawn by `Shaders/nsf-screen.wgsl` from the single per-frame audio analysis.

use super::osd::{Fill, Text};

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
pub const GRAPH: (i32, i32, i32, i32) = (15, 119, 226, 46);

/// Graph trough colour, kept in sync with `Shaders/nsf-screen.wgsl`.
pub const GRAPH_TROUGH: [u8; 4] = [3, 10, 4, 255];
const ACCENT: [u8; 4] = [85, 255, 112, 255];
const MUTED: [u8; 4] = [91, 162, 99, 255];
const PRIMARY: [u8; 4] = [184, 255, 190, 255];
const DIM: [u8; 4] = [29, 70, 34, 255];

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

#[derive(Debug, Clone)]
pub struct NsfScreenState {
    pub title: String,
    pub artist: String,
    pub copyright: String,
    pub song: i32,
    pub total_songs: i32,
    pub elapsed_secs: f64,
    pub paused: bool,
}

/// The dark spectrum-graph interior drawn by the GPU shader (not by the overlay layer).
pub fn graph_rect() -> (i32, i32, i32, i32) {
    GRAPH
}

pub fn bar_count() -> i32 {
    SPECTRUM_BAR_COUNT as i32
}

pub fn bars() -> SpectrumBars {
    SpectrumBars {
        x0: GRAPH.0 + 1,
        y_base: 153,
        pitch: 1,
        width: 1,
        max_height: 32,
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
                let level = (1.0 + amplitude * BAND_WEIGHTS[range]).log2() * 32.0 / 12.0;
                let quantized = level.round().clamp(0.0, 32.0) as f32;
                self.levels[range * 28 + column] = quantized / 32.0;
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

fn fit_text(value: &str, height: i32) -> String {
    let mut remaining = 220;
    let mut result = String::new();
    for ch in value.chars() {
        remaining -= if ch.is_ascii() { (height * 3 + 4) / 5 } else { height };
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
    // NOTE: the full-screen gradient and the spectrum-graph trough are drawn procedurally by
    // `Shaders/nsf-screen.wgsl`; this overlay layer must stay transparent there so the live GPU
    // spectrum bars are not occluded.
    let mut fills = vec![
        // Accent block.
        Fill {
            x: 15,
            y: 14,
            w: 4,
            h: 4,
            rgba: ACCENT,
        },
        // Track-bar trough.
        Fill {
            x: TRACK_BAR.0,
            y: TRACK_BAR.1,
            w: TRACK_BAR.2,
            h: TRACK_BAR.3,
            rgba: [18, 51, 23, 255],
        },
    ];
    // Transport buttons.
    for (rect, primary) in [
        (PREVIOUS, false),
        (PLAY, true),
        (NEXT, false),
        (LIST, false),
    ] {
        fills.push(Fill {
            x: rect.0,
            y: rect.1,
            w: rect.2,
            h: rect.3,
            rgba: if primary {
                [10, 43, 15, 255]
            } else {
                [6, 22, 9, 255]
            },
        });
    }

    let mut lines = Vec::new();
    lines.push(((15, 29), (241, 29), DIM));
    // Graph border (the interior/trough itself is painted by `nsf-screen.wgsl`).
    let (gx, gy, gw, gh) = GRAPH;
    lines.push(((gx, gy), (gx + gw - 1, gy), DIM));
    lines.push(((gx, gy + gh - 1), (gx + gw - 1, gy + gh - 1), DIM));
    lines.push(((gx, gy), (gx, gy + gh - 1), DIM));
    lines.push(((gx + gw - 1, gy), (gx + gw - 1, gy + gh - 1), DIM));
    for band in 1..8 {
        let x = GRAPH.0 + 1 + band * 28;
        lines.push(((x, GRAPH.1 + 1), (x, 153), DIM));
    }
    for (rect, primary) in [
        (PREVIOUS, false),
        (PLAY, true),
        (NEXT, false),
        (LIST, false),
    ] {
        let color = if primary { ACCENT } else { [37, 111, 45, 255] };
        lines.push((
            (rect.0, rect.1),
            (rect.0 + rect.2 - 1, rect.1),
            color,
        ));
        lines.push((
            (rect.0, rect.1 + rect.3 - 1),
            (rect.0 + rect.2 - 1, rect.1 + rect.3 - 1),
            color,
        ));
        lines.push((
            (rect.0, rect.1),
            (rect.0, rect.1 + rect.3 - 1),
            color,
        ));
        lines.push((
            (rect.0 + rect.2 - 1, rect.1),
            (rect.0 + rect.2 - 1, rect.1 + rect.3 - 1),
            color,
        ));
    }

    let mut clock = elapsed_text(state.elapsed_secs);
    if let Some(duration) = duration_ms {
        clock.push_str(&format!(" / {}", elapsed_text(f64::from(duration) / 1000.0)));
        if fade_ms > 0 {
            clock.push_str(&format!(" + {}", elapsed_text(f64::from(fade_ms) / 1000.0)));
        }
    }
    let clock_height = if clock.len() > 21 { 8 } else { 10 };
    let clock_x = 239 - clock.len() as i32 * (clock_height * 3 / 5);
    let title = fit_text(&state.title, 14);
    let artist = fit_text(&state.artist, 11);
    let mut text_runs = vec![
        text("NES / MUSIC PLAYER", 23, 10, 8, true, ACCENT),
        text("NSF", 221, 10, 8, true, MUTED),
        text(
            if state.title.trim().is_empty() {
                "Untitled soundtrack"
            } else {
                &title
            },
            15,
            34,
            14,
            true,
            PRIMARY,
        ),
        text(
            if state.artist.trim().is_empty() {
                "Unknown artist"
            } else {
                &artist
            },
            16,
            56,
            11,
            false,
            MUTED,
        ),
        text(
            &format!("{:02} / {:02}", state.song, state.total_songs.max(1)),
            14,
            83,
            22,
            true,
            PRIMARY,
        ),
        text(
            if state.paused { "PAUSED" } else { "NOW PLAYING" },
            171,
            93,
            8,
            true,
            if state.paused { MUTED } else { ACCENT },
        ),
        text(&clock, clock_x, 106, clock_height, false, MUTED),
        text("SPECTRUM  /  Hz", 16, 109, 8, true, MUTED),
        text("SELECT TRACK", 16, 168, 8, true, MUTED),
        text("CLICK TO JUMP", 173, 168, 8, true, MUTED),
        match tip {
            Some((message, error)) => {
                let color = if error { [255, 128, 112, 255] } else { PRIMARY };
                text(&fit_text(message, 10), 16, 225, 10, true, color)
            }
            None => text("LEFT / RIGHT: TRACK     P: PAUSE", 30, 225, 8, true, MUTED),
        },
        text("|<", 30, 202, 11, false, ACCENT),
        text(if state.paused { "PLAY" } else { "PAUSE" }, 82, 202, 11, false, ACCENT),
        text(">|", 154, 202, 11, false, ACCENT),
        text("LIST", 201, 202, 11, false, ACCENT),
    ];
    if !state.copyright.trim().is_empty() {
        text_runs.push(text(&fit_text(&state.copyright, 8), 16, 72, 8, false, MUTED));
    }
    for (index, label) in ["20", "150", "400", "700", "1k", "2k", "4k", "6k", "20k"]
        .into_iter()
        .enumerate()
    {
        let mut x = GRAPH.0 + 1 + index as i32 * 28;
        if index == 7 {
            x -= 7;
        }
        if index == 8 {
            x -= 14;
        }
        text_runs.push(text(label, x, 155, 7, false, MUTED));
    }
    // Track position bar + marker.
    let fraction = if state.total_songs > 1 {
        f64::from(state.song - 1) / f64::from(state.total_songs - 1)
    } else {
        0.0
    };
    let marker_x = TRACK_BAR.0
        + (fraction * f64::from(TRACK_BAR.2 - 1)).round() as i32;
    fills.push(Fill {
        x: TRACK_BAR.0,
        y: TRACK_BAR.1,
        w: (marker_x - TRACK_BAR.0 + 1).max(2),
        h: TRACK_BAR.3,
        rgba: ACCENT,
    });
    fills.push(Fill {
        x: marker_x - 1,
        y: TRACK_BAR.1 - 2,
        w: 3,
        h: TRACK_BAR.3 + 4,
        rgba: [205, 255, 210, 255],
    });

    NsfScreenLayout {
        fills,
        lines,
        text: text_runs,
        bars: bars(),
    }
}

pub fn elapsed_text(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}
