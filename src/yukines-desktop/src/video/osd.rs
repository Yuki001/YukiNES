//! GPU-composited OSD layout (tips, counters, movie status and graphical NES pads).
//!
//! The layout is pure data; `yukines-native-ui::text_layer` rasterizes it and
//! `Shaders/osd.wgsl` composites the layer over the game frame on the GPU *before* the single
//! `viewportOpacity` multiply in skin mode.

#[path = "tips.rs"]
mod tips;
pub use tips::Tips;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fill {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub rgba: [u8; 4],
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Text {
    pub x: i32,
    pub y: i32,
    pub height: i32,
    pub bold: bool,
    pub mono: bool,
    pub rgba: [u8; 4],
    /// Draw a 1px black outline instead of relying on a dark backing rectangle.
    pub outline: bool,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MovieOsdStatus {
    #[default]
    None,
    Recording {
        frame: usize,
    },
    Playing {
        frame: usize,
        total: usize,
    },
}

/// Persistent RTA header lines assembled by the desktop from reliable media
/// metadata. Empty/absent values are simply never added by the caller.
#[derive(Debug, Clone, Default)]
pub struct RtaInfo {
    /// Short RTA badge (e.g. "RTA"), drawn in the accent color.
    pub tag: Option<String>,
    /// Version, ROM checksum, region, mapper/submapper rows.
    pub lines: Vec<String>,
}

/// Short-lived ROM identity banner shown on load and soft/hard reset.
#[derive(Debug, Clone, Default)]
pub struct RtaBanner {
    pub lines: Vec<String>,
}

/// Pure-data description of the built-in timer HUD, produced by the desktop
/// from a `TimerSnapshot` and composited with the same GPU OSD layer.
#[derive(Debug, Clone, Default)]
pub struct TimerHud {
    pub rows: Vec<(String, [u8; 4])>,
    /// 3x3 anchor grid: 0..8 (row * 3 + column).
    pub position: u8,
    pub offset_x: i32,
    pub offset_y: i32,
    pub scale_percent: u32,
    pub background_opacity: u32,
    pub show_background: bool,
    pub show_border: bool,
    pub show_shadow: bool,
}

#[derive(Debug, Clone, Default)]
pub struct OsdLayout {
    pub fills: Vec<Fill>,
    pub text: Vec<Text>,
}

impl OsdLayout {
    pub fn is_empty(&self) -> bool {
        self.fills.is_empty() && self.text.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct OsdState {
    pub show_fps: bool,
    pub fps: f32,
    pub show_frame_counter: bool,
    pub frame_count: u64,
    pub show_lag_counter: bool,
    pub lag_count: u64,
    pub last_frame_lagged: bool,
    pub show_movie_status: bool,
    pub movie_status: MovieOsdStatus,
    /// Whether the active movie session is Read-Only (versus Read+Write).
    pub movie_read_only: bool,
    pub show_input: bool,
    /// Number of NES controller widgets to draw (1-4).
    pub input_players: u8,
    pub pads: [u16; 4],
    pub turbo: [(bool, bool); 4],
    /// Normal (non-turbo) button sources for each pad, low 8 bits of `InputState::pad`.
    pub regular: [u8; 4],
    pub enabled: bool,
    /// Independent RTA racing HUD; when false all legacy OSD behavior is unchanged.
    pub rta: bool,
    /// 0 = top-left, 1 = top-right, 2 = bottom-left, 3 = bottom-right.
    pub rta_position: u8,
    /// HUD alpha percentage (20..=100).
    pub rta_opacity: u8,
    /// Give turbo buttons their own color (yellow) and orange for normal+turbo.
    pub rta_turbo_color: bool,
    pub rta_info: RtaInfo,
    pub rta_banner: Option<RtaBanner>,
    /// Optional built-in timer overlay; independent of `rta`.
    pub timer: Option<TimerHud>,
}

impl Default for OsdState {
    fn default() -> Self {
        Self {
            show_fps: false,
            fps: 0.0,
            show_frame_counter: false,
            frame_count: 0,
            show_lag_counter: false,
            lag_count: 0,
            last_frame_lagged: false,
            show_movie_status: false,
            movie_status: MovieOsdStatus::None,
            movie_read_only: false,
            show_input: false,
            input_players: 0,
            pads: [0; 4],
            turbo: [(false, false); 4],
            regular: [0; 4],
            enabled: false,
            rta: false,
            rta_position: 0,
            rta_opacity: 100,
            rta_turbo_color: false,
            rta_info: RtaInfo::default(),
            rta_banner: None,
            timer: None,
        }
    }
}

const OSD_BG: [u8; 4] = [0, 0, 0, 140];
const OSD_FPS: [u8; 4] = [0, 255, 0, 255];
const OSD_FRAME: [u8; 4] = [255, 255, 255, 255];
const OSD_LAG: [u8; 4] = [255, 224, 128, 255];
const OSD_LAG_ACTIVE: [u8; 4] = [255, 96, 96, 255];
const OSD_MOVIE_NONE: [u8; 4] = [192, 192, 192, 255];
const OSD_MOVIE_REC: [u8; 4] = [255, 96, 96, 255];
const OSD_MOVIE_PLAY: [u8; 4] = [128, 224, 255, 255];
const TIP_BG: [u8; 4] = [12, 18, 26, 224];
const TIP_ERROR_BG: [u8; 4] = [70, 16, 22, 232];
const TIP_ERROR_TEXT: [u8; 4] = [255, 212, 206, 255];
const PAD_BORDER: [u8; 4] = [20, 20, 26, 240];
const PAD_SHELL_FILL: [u8; 4] = [208, 208, 214, 172];
const PAD_SHELL_SHADE: [u8; 4] = [158, 158, 168, 164];
const PAD_IDLE: [u8; 4] = [26, 26, 32, 255];
const PAD_PIVOT: [u8; 4] = [96, 96, 106, 255];
const PAD_BADGE: [u8; 4] = [42, 42, 50, 255];
const PAD_PRESSED: [u8; 4] = [255, 255, 255, 255];
const PAD_TURBO: [u8; 4] = [255, 210, 64, 255];
const PAD_BOTH: [u8; 4] = [255, 165, 0, 255];
const RTA_TAG_COLOR: [u8; 4] = [120, 230, 255, 255];
const RTA_BANNER_COLOR: [u8; 4] = [255, 255, 255, 255];
const PAD_GLYPH_OFF: [u8; 4] = [232, 232, 238, 240];
const PAD_GLYPH_ON: [u8; 4] = [24, 24, 30, 255];
const MARGIN: i32 = 4;
/// Logical dimensions (in 1x NES pixels) of one graphical NES controller widget.
pub const PAD_LOGICAL_W: i32 = 44;
pub const PAD_LOGICAL_H: i32 = 18;
const PAD_LOGICAL_GAP: i32 = 2;
/// Consolas advance width is ~0.60 of the font height.
const ADVANCE_RATIO: f32 = 0.60;

pub fn frame_row(frame_count: u64, movie_status: MovieOsdStatus) -> String {
    match movie_status {
        MovieOsdStatus::None => format!("Frame: {frame_count}"),
        MovieOsdStatus::Recording { frame } => format!("Frame: {frame}"),
        MovieOsdStatus::Playing { frame, total } => format!("Frame: {frame}/{total}"),
    }
}

pub fn lag_row(lag_count: u64, lagged: bool) -> String {
    if lagged {
        format!("Lag: {lag_count} *")
    } else {
        format!("Lag: {lag_count}")
    }
}

pub fn movie_status_row(movie_status: MovieOsdStatus, read_only: bool) -> String {
    let mode = if read_only { "R-O" } else { "R+W" };
    match movie_status {
        MovieOsdStatus::None => "No Movie".to_string(),
        MovieOsdStatus::Recording { frame } => format!("REC {frame} {mode}"),
        MovieOsdStatus::Playing { frame, total } => format!("PLAY {frame}/{total} {mode}"),
    }
}

struct PadCanvas<'a> {
    fills: &'a mut Vec<Fill>,
    origin_x: i32,
    origin_y: i32,
    scale: i32,
}

impl PadCanvas<'_> {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
        self.fills.push(Fill {
            x: self.origin_x + x * self.scale,
            y: self.origin_y + y * self.scale,
            w: w * self.scale,
            h: h * self.scale,
            rgba,
        });
    }

    /// Draws a crisp 3x5 pixel bitmap digit (`1`..=`4`) at `(dx, dy)` in controller coordinates.
    fn player_digit(&mut self, player: usize, dx: i32, dy: i32, rgba: [u8; 4]) {
        let rects: &[(i32, i32)] = match player {
            1 => &[
                (1, 0),
                (0, 1),
                (1, 1),
                (1, 2),
                (1, 3),
                (0, 4),
                (1, 4),
                (2, 4),
            ],
            2 => &[
                (0, 0),
                (1, 0),
                (2, 0),
                (2, 1),
                (0, 2),
                (1, 2),
                (2, 2),
                (0, 3),
                (0, 4),
                (1, 4),
                (2, 4),
            ],
            3 => &[
                (0, 0),
                (1, 0),
                (2, 0),
                (2, 1),
                (0, 2),
                (1, 2),
                (2, 2),
                (2, 3),
                (0, 4),
                (1, 4),
                (2, 4),
            ],
            4 => &[
                (0, 0),
                (2, 0),
                (0, 1),
                (2, 1),
                (0, 2),
                (1, 2),
                (2, 2),
                (2, 3),
                (2, 4),
            ],
            _ => &[],
        };
        for &(rx, ry) in rects {
            self.rect(dx + rx, dy + ry, 1, 1, rgba);
        }
    }
}

/// 3x5 pixel glyphs for the face-button legends.
const GLYPH_B: &[(i32, i32)] = &[
    (0, 0),
    (1, 0),
    (0, 1),
    (2, 1),
    (0, 2),
    (1, 2),
    (0, 3),
    (2, 3),
    (0, 4),
    (1, 4),
];
const GLYPH_A: &[(i32, i32)] = &[
    (1, 0),
    (0, 1),
    (2, 1),
    (0, 2),
    (1, 2),
    (2, 2),
    (0, 3),
    (2, 3),
    (0, 4),
    (2, 4),
];

#[derive(Clone, Copy)]
struct PadSnapshot {
    pad: u16,
    turbo: (bool, bool),
    regular: (bool, bool),
    rta_turbo_color: bool,
}

/// Draws one 44x18 NES controller in the style of Mesen's input HUD: a rounded
/// translucent shell with a 4-way cross D-pad, SELECT/START pills, round A/B face
/// buttons with raised legends, a player badge, and turbo indicators.
fn push_controller_widget(
    fills: &mut Vec<Fill>,
    origin: (i32, i32),
    scale: i32,
    player: usize,
    snapshot: PadSnapshot,
) {
    let PadSnapshot {
        pad,
        turbo,
        regular,
        rta_turbo_color,
    } = snapshot;
    let mut c = PadCanvas {
        fills,
        origin_x: origin.0,
        origin_y: origin.1,
        scale,
    };
    let btn_color = |pressed: bool| if pressed { PAD_PRESSED } else { PAD_IDLE };
    let face_color = |pressed: bool, turbo_held: bool, normal_held: bool| {
        if rta_turbo_color {
            match (normal_held, turbo_held) {
                (true, true) => PAD_BOTH,
                (false, true) => PAD_TURBO,
                (true, false) => PAD_PRESSED,
                (false, false) => PAD_IDLE,
            }
        } else if pressed {
            PAD_PRESSED
        } else if turbo_held {
            PAD_TURBO
        } else {
            PAD_IDLE
        }
    };
    let glyph_color = |pressed: bool, turbo_held: bool, normal_held: bool| {
        if pressed || turbo_held || normal_held {
            PAD_GLYPH_ON
        } else {
            PAD_GLYPH_OFF
        }
    };

    // Rounded 1-unit shell outline plus a translucent body with a bottom bevel.
    for row in 0..PAD_LOGICAL_H {
        let inset = match row {
            0 => 2,
            1 => 1,
            r if r == PAD_LOGICAL_H - 2 => 1,
            r if r == PAD_LOGICAL_H - 1 => 2,
            _ => 0,
        };
        c.rect(inset, row, PAD_LOGICAL_W - inset * 2, 1, PAD_BORDER);
    }
    for row in 1..PAD_LOGICAL_H - 1 {
        let inset = match row {
            1 => 2,
            2 => 1,
            r if r == PAD_LOGICAL_H - 3 => 1,
            r if r == PAD_LOGICAL_H - 2 => 2,
            _ => 1,
        };
        c.rect(inset, row, PAD_LOGICAL_W - inset * 2, 1, PAD_SHELL_FILL);
    }
    c.rect(2, PAD_LOGICAL_H - 3, PAD_LOGICAL_W - 4, 1, PAD_SHELL_SHADE);

    // D-pad: a contiguous cross centered at (10, 9), split into non-overlapping arms
    // around a neutral pivot so pressed directions highlight independently.
    c.rect(9, 4, 3, 4, btn_color(pad & 0x10 != 0)); // Up
    c.rect(9, 11, 3, 4, btn_color(pad & 0x20 != 0)); // Down
    c.rect(5, 8, 4, 3, btn_color(pad & 0x40 != 0)); // Left
    c.rect(12, 8, 4, 3, btn_color(pad & 0x80 != 0)); // Right
    c.rect(9, 8, 3, 3, PAD_PIVOT);

    // SELECT / START pills as short rounded keys.
    let pill = |c: &mut PadCanvas<'_>, x: i32, pressed: bool| {
        let color = btn_color(pressed);
        c.rect(x + 1, 12, 3, 1, color);
        c.rect(x, 13, 5, 1, color);
        c.rect(x + 1, 14, 3, 1, color);
    };
    pill(&mut c, 17, pad & 0x04 != 0);
    pill(&mut c, 23, pad & 0x08 != 0);

    // Player index badge centered between the D-pad and the face buttons.
    c.rect(21, 2, 5, 1, PAD_BADGE);
    c.rect(20, 3, 7, 5, PAD_BADGE);
    c.rect(21, 8, 5, 1, PAD_BADGE);
    c.player_digit(player, 22, 3, PAD_GLYPH_OFF);

    // Amber turbo indicators above each face button so a simultaneous
    // normal+turbo press still shows the white face plus the turbo marker.
    // In RTA color mode the face itself already carries yellow/orange, so the
    // extra marker is omitted to keep the two color states distinct.
    if !rta_turbo_color {
        if turbo.1 {
            c.rect(29, 5, 3, 1, PAD_TURBO);
        }
        if turbo.0 {
            c.rect(37, 3, 3, 1, PAD_TURBO);
        }
    }

    // Round 7x7 face buttons with 3x5 pixel legends. B sits lower-left, A upper-right,
    // matching the physical NES controller layout.
    let round_button = |c: &mut PadCanvas<'_>,
                        bx: i32,
                        by: i32,
                        glyph: &[(i32, i32)],
                        pressed: bool,
                        turbo_held: bool,
                        normal_held: bool| {
        const INSETS: [i32; 7] = [2, 1, 0, 0, 0, 1, 2];
        let face = face_color(pressed, turbo_held, normal_held);
        for (row, inset) in INSETS.iter().enumerate() {
            c.rect(bx + inset, by + row as i32, 7 - inset * 2, 1, face);
        }
        let glyph_rgba = glyph_color(pressed, turbo_held, normal_held);
        for &(gx, gy) in glyph {
            c.rect(bx + 2 + gx, by + 1 + gy, 1, 1, glyph_rgba);
        }
    };
    round_button(&mut c, 27, 7, GLYPH_B, pad & 0x02 != 0, turbo.1, regular.1);
    round_button(&mut c, 35, 5, GLYPH_A, pad & 0x01 != 0, turbo.0, regular.0);
}

/// Layout in the canonical 256x240 NES pixel space (used by tests and the NSF screen).
pub fn layout(state: &OsdState) -> OsdLayout {
    layout_pixels(state, 256, 240)
}

// The native message face is proportional. Estimate advances in ems so a
// visible tip doesn't require a native font measurement on every frame.
fn tip_advance(ch: char) -> f32 {
    match ch {
        ' ' | 'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '!' | '\'' => 0.30,
        'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.90,
        _ if ch.is_ascii_uppercase() => 0.70,
        _ if ch.is_ascii() => 0.56,
        // Font fallback for bold CJK glyphs can advance beyond one em.
        _ => 1.12,
    }
}

fn tip_row(message: &str, error: bool, width: i32, height: i32) -> Option<(Fill, Text)> {
    let message = message.trim();
    let available = width - 2 * MARGIN;
    if message.is_empty() || available < 20 || height - 2 * MARGIN < 16 {
        return None;
    }
    let ems: f32 = message.chars().map(tip_advance).sum();
    // One em of total horizontal padding. Reduce the font before shortening
    // unusually long translations, keeping the ellipsis within the panel.
    let fit = (available as f32 / (ems + 1.0)).floor() as i32;
    let font = (height / 36).clamp(10, 22).min(fit).max(10);
    let budget = (available - font) as f32 / font as f32;
    let mut used = 0.0;
    let mut text = String::new();
    for ch in message.chars() {
        let advance = tip_advance(ch);
        if ems > budget && used + advance + 1.0 > budget {
            text.push('…');
            used += 1.0;
            break;
        }
        text.push(if ch.is_whitespace() || ch.is_control() {
            ' '
        } else {
            ch
        });
        used += advance;
    }
    let w = ((used * font as f32).ceil() as i32 + font).min(available);
    // The rasterizer takes an em height. Reserve space for the full native
    // line cell and its descent, then position both elements above the pads.
    let panel = Fill {
        x: MARGIN,
        y: 0,
        w,
        h: (font + 2 * (font / 3)).min(height - 2 * MARGIN),
        rgba: if error { TIP_ERROR_BG } else { TIP_BG },
    };
    let label = Text {
        x: panel.x + font / 2,
        y: font / 6,
        height: font,
        bold: true,
        mono: false,
        rgba: if error { TIP_ERROR_TEXT } else { OSD_FRAME },
        outline: false,
        text,
    };
    Some((panel, label))
}

/// The native text rasterizer accepts at most 4096 pixels per axis. On
/// larger displays, scale only the overlay and preserve its aspect ratio.
pub fn raster_size((w, h): (u32, u32)) -> (u32, u32) {
    let longest = w.max(h);
    if longest <= 4096 || w == 0 || h == 0 {
        return (w, h);
    }
    let fit = |size: u32| (u64::from(size) * 4096 / u64::from(longest)).max(1) as u32;
    (fit(w), fit(h))
}

/// Layout in physical pixels of the viewport layer.
///
/// Text counters stack from the top-left corner and graphical NES controllers sit at the
/// bottom-left corner, scaled to integer pixels so borders and button glyphs stay sharp.
pub fn layout_pixels(state: &OsdState, width: i32, height: i32) -> OsdLayout {
    layout_with_tip(state, width, height, None)
}

/// Left-align one transient message at the bottom, just above any visible pads.
/// The boolean in the tip marks errors.
pub fn layout_with_tip(
    state: &OsdState,
    width: i32,
    height: i32,
    tip: Option<(&str, bool)>,
) -> OsdLayout {
    let mut out = OsdLayout::default();
    if !state.enabled || width < 2 * MARGIN + 8 || height < 2 * MARGIN + 8 {
        return out;
    }
    if state.rta {
        return layout_rta(state, width, height, tip);
    }
    let tip = tip.and_then(|(message, error)| tip_row(message, error, width, height));
    // The transient tip floats just above the controller widgets. It never
    // reserves a full-width strip, so counters, pads and the timer keep the
    // exact same anchors whether a tip is visible or not.
    let hud_height = height;
    let avail_w = width - 2 * MARGIN;
    let candidates: &[(i32, i32)] = if !state.show_input {
        &[]
    } else {
        match state.input_players.clamp(1, 4) {
            1 => &[(1, 1)],
            2 => &[(2, 1), (1, 2)],
            3 => &[(3, 1), (1, 3)],
            _ => &[(4, 1), (2, 2), (1, 4)],
        }
    };
    let grid = candidates.iter().find_map(|&(cols, rows)| {
        let req_w = cols * PAD_LOGICAL_W + (cols - 1) * PAD_LOGICAL_GAP;
        let req_h = rows * PAD_LOGICAL_H + (rows - 1) * PAD_LOGICAL_GAP;
        (avail_w >= req_w && hud_height - 2 * MARGIN >= req_h).then_some((cols, rows, req_w, req_h))
    });
    let mut rows: Vec<(String, [u8; 4])> = Vec::new();
    if state.show_fps {
        rows.push((format!("{:.1} FPS", state.fps), OSD_FPS));
    }
    if state.show_frame_counter {
        rows.push((frame_row(state.frame_count, state.movie_status), OSD_FRAME));
    }
    if state.show_lag_counter {
        let color = if state.last_frame_lagged {
            OSD_LAG_ACTIVE
        } else {
            OSD_LAG
        };
        rows.push((lag_row(state.lag_count, state.last_frame_lagged), color));
    }
    if state.show_movie_status {
        let color = match state.movie_status {
            MovieOsdStatus::None => OSD_MOVIE_NONE,
            MovieOsdStatus::Recording { .. } => OSD_MOVIE_REC,
            MovieOsdStatus::Playing { .. } => OSD_MOVIE_PLAY,
        };
        rows.push((movie_status_row(state.movie_status, state.movie_read_only), color));
    }

    let mut y_after_text = MARGIN;
    if !rows.is_empty() {
        // A transient message floats above the pads and never displaces the
        // counters or the controller grid.
        let text_bottom = height - MARGIN;
        let above_pads = height - 3 * MARGIN - PAD_LOGICAL_H;
        let avail_text_h = if state.show_input && above_pads >= 8 {
            above_pads
        } else {
            text_bottom - MARGIN
        };
        let longest = rows
            .iter()
            .map(|(text, _)| text.chars().count())
            .max()
            .unwrap_or(1) as f32;
        let max_row_h = ((avail_text_h as f32 / rows.len() as f32) - 2.0).max(8.0);
        let natural_row = (height as f32 / 24.0).clamp(10.0, 34.0).min(max_row_h);
        let available_w = (width - 2 * MARGIN).max(1) as f32;
        let fit_h = (available_w / longest.max(1.0)) / ADVANCE_RATIO;
        let font_height = natural_row.min(fit_h).max(8.0);
        let advance = font_height * ADVANCE_RATIO;
        let row_h = font_height.round() as i32;
        let step = row_h + 2;
        let mut y = MARGIN;
        for (text, rgba) in rows {
            if y + row_h > text_bottom {
                break;
            }
            let row_width = ((text.chars().count() as f32) * advance).ceil() as i32;
            out.fills.push(Fill {
                x: MARGIN,
                y,
                w: row_width.min(width - 2 * MARGIN).max(1),
                h: row_h,
                rgba: OSD_BG,
            });
            out.text.push(Text {
                x: MARGIN,
                y,
                height: row_h,
                bold: false,
                mono: true,
                rgba,
                outline: false,
                text,
            });
            y += step;
        }
        y_after_text = y;
    }

    let mut tip_bottom = height - MARGIN;
    if let Some((cols, rows, req_w, req_h)) = grid {
        let avail_h = hud_height - MARGIN - y_after_text;
        let target_scale = (width / 256).min(height / 240).clamp(1, 6);
        if avail_h >= req_h {
            let scale = target_scale
                .min(avail_w / req_w)
                .min(avail_h / req_h)
                .max(1);
            let pad_w = PAD_LOGICAL_W * scale;
            let pad_h = PAD_LOGICAL_H * scale;
            let gap = PAD_LOGICAL_GAP * scale;
            let total_h = rows * pad_h + (rows - 1) * gap;
            let base_y = height - MARGIN - total_h;
            tip_bottom = base_y - MARGIN;
            for idx in 0..(cols * rows) as usize {
                let col = (idx as i32) % cols;
                let row = (idx as i32) / cols;
                let ox = MARGIN + col * (pad_w + gap);
                let oy = base_y + row * (pad_h + gap);
                push_controller_widget(
                    &mut out.fills,
                    (ox, oy),
                    scale,
                    idx + 1,
                    PadSnapshot {
                        pad: state.pads[idx],
                        turbo: state.turbo[idx],
                        regular: (state.regular[idx] & 1 != 0, state.regular[idx] & 2 != 0),
                        rta_turbo_color: false,
                    },
                );
            }
        }
    }
    let mut tip_rect = None;
    if let Some((mut panel, mut label)) = tip {
        panel.y = (tip_bottom - panel.h).max(MARGIN);
        label.y += panel.y;
        tip_rect = Some((panel.x, panel.y, panel.x + panel.w, panel.y + panel.h));
        // Keep text backgrounds in run order, ahead of controller geometry.
        out.fills.insert(out.text.len(), panel);
        out.text.push(label);
    }
    if let Some(timer) = &state.timer {
        push_timer_hud(&mut out, timer, width, height, tip_rect);
    }
    out
}

fn scale_alpha(rgba: [u8; 4], opacity: u8) -> [u8; 4] {
    let mut scaled = rgba;
    scaled[3] = (u32::from(rgba[3]) * u32::from(opacity.clamp(20, 100)) / 100) as u8;
    scaled
}

// Reserve the wider native monospace advance (about 0.62 em) and a full
// cell for CJK fallback. Right-aligned rows have only a few pixels to spare.
fn rta_width_ems(text: &str) -> f32 {
    text.chars().map(|ch| if ch.is_ascii() { 0.62 } else { 1.0 }).sum()
}

// A native glyph cell includes the descent below the em, especially visible
// on a large bottom-aligned timer with a state label such as "Running".
fn rta_row_height(font_height: i32) -> i32 {
    font_height + (font_height + 4) / 5
}

/// Composites the built-in timer into the pure-data OSD layout. Picks the
/// least-occluded 3x3 anchor (after applying X/Y offsets) so it never overlaps
/// existing counters, controller widgets or the transient tip strip.
fn push_timer_hud(
    out: &mut OsdLayout,
    hud: &TimerHud,
    width: i32,
    height: i32,
    tip_rect: Option<(i32, i32, i32, i32)>,
) {
    if hud.rows.is_empty() || width < 40 || height < 20 {
        return;
    }
    let scale = (hud.scale_percent.clamp(50, 300)) as f32 / 100.0;
    let mut row_h = ((height as f32 / 26.0).clamp(9.0, 24.0) * scale)
        .round()
        .max(8.0) as i32;
    let longest = hud
        .rows
        .iter()
        .map(|(line, _)| rta_width_ems(line))
        .fold(1.0, f32::max);
    let max_w = width - 2 * MARGIN - 4;
    row_h = row_h.min((max_w as f32 / longest).floor() as i32).max(8);
    let row_w = ((longest * row_h as f32).ceil() as i32).min(max_w);
    let step = rta_row_height(row_h);
    let block_w = row_w + 4;
    let block_h = hud.rows.len() as i32 * step + 4;
    let max_y = height - MARGIN;

    let mut avoid: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(out.fills.len() + out.text.len() + 1);
    avoid.extend(
        out.fills
            .iter()
            .map(|f| (f.x, f.y, f.x + f.w, f.y + f.h)),
    );
    avoid.extend(out.text.iter().map(|t| {
        let w = (t.height as f32 * rta_width_ems(&t.text)).ceil() as i32;
        (t.x, t.y, t.x + w, t.y + rta_row_height(t.height))
    }));
    if let Some(rect) = tip_rect {
        avoid.push(rect);
    }
    let overlap = |x: i32, y: i32| -> i64 {
        let x2 = x + block_w;
        let y2 = y + block_h;
        avoid
            .iter()
            .map(|&(ax1, ay1, ax2, ay2)| {
                let w = (x2.min(ax2) - x.max(ax1)).max(0) as i64;
                let h = (y2.min(ay2) - y.max(ay1)).max(0) as i64;
                w * h
            })
            .sum()
    };

    let preferred = hud.position.clamp(0, 8);
    let mut best = (i64::MAX, MARGIN, MARGIN);
    for position in 0..9u8 {
        let (h, v) = (position % 3, position / 3);
        let base_x = match h {
            0 => MARGIN,
            1 => (width - block_w) / 2,
            _ => width - MARGIN - block_w,
        };
        let base_y = match v {
            0 => MARGIN,
            1 => (max_y - MARGIN - block_h) / 2,
            _ => max_y - block_h,
        };
        let x = (base_x + hud.offset_x).clamp(0, (width - block_w).max(0));
        let y = (base_y + hud.offset_y).clamp(0, (max_y - block_h).max(0));
        let penalty = overlap(x, y) + if position == preferred { 0 } else { 1 };
        if penalty < best.0 {
            best = (penalty, x, y);
        }
    }
    let (_, x, y) = best;
    let bg_alpha = ((hud.background_opacity.clamp(0, 100) * 255) / 100) as u8;
    if hud.show_background && bg_alpha > 0 {
        out.fills.push(Fill {
            x,
            y,
            w: block_w,
            h: block_h,
            rgba: [0, 0, 0, bg_alpha],
        });
    }
    if hud.show_border {
        let border = [110, 130, 150, 220];
        out.fills.push(Fill { x, y, w: block_w, h: 1, rgba: border });
        out.fills.push(Fill {
            x,
            y: y + block_h - 1,
            w: block_w,
            h: 1,
            rgba: border,
        });
        out.fills.push(Fill { x, y, w: 1, h: block_h, rgba: border });
        out.fills.push(Fill {
            x: x + block_w - 1,
            y,
            w: 1,
            h: block_h,
            rgba: border,
        });
    }
    for (index, (line, rgba)) in hud.rows.iter().enumerate() {
        let ly = y + 2 + index as i32 * step;
        if hud.show_shadow {
            out.text.push(Text {
                x: x + 3,
                y: ly + 1,
                height: row_h,
                bold: false,
                mono: true,
                rgba: [0, 0, 0, 170],
                outline: false,
                text: line.clone(),
            });
        }
        out.text.push(Text {
            x: x + 2,
            y: ly,
            height: row_h,
            bold: false,
            mono: true,
            rgba: *rgba,
            outline: true,
            text: line.clone(),
        });
    }
}

/// RTA racing HUD layout. Uses the same input snapshot as the normal OSD, but
/// splits ROM/racing info and runtime counters into opposite text columns and
/// applies a single opacity. Controller widgets stay at the legacy bottom-left
/// anchor so enabling RTA never moves the button display.
/// The legacy layout above is untouched when `state.rta` is false.
fn layout_rta(
    state: &OsdState,
    width: i32,
    height: i32,
    tip: Option<(&str, bool)>,
) -> OsdLayout {
    let mut out = OsdLayout::default();
    let tip = tip.and_then(|(message, error)| tip_row(message, error, width, height));
    // The tip is anchored immediately above the controller widgets. Runtime
    // columns and pads use the full viewport height so a transient message
    // never shifts the RTA HUD.
    let hud_h = height;
    if width < 2 * MARGIN + 8 || hud_h < 2 * MARGIN + 8 {
        return out;
    }
    let right_info = matches!(state.rta_position, 1 | 3);
    let bottom = matches!(state.rta_position, 2 | 3);
    let avail_w = width - 2 * MARGIN;
    let opacity = state.rta_opacity.clamp(20, 100);

    // Controllers use the exact same anchor and candidate grid as the legacy
    // OSD, independently of `rta_position` and of the text columns.
    let candidates: &[(i32, i32)] = if !state.show_input {
        &[]
    } else {
        match state.input_players.clamp(1, 4) {
            1 => &[(1, 1)],
            2 => &[(2, 1), (1, 2)],
            3 => &[(3, 1), (1, 3)],
            _ => &[(4, 1), (2, 2), (1, 4)],
        }
    };
    let pad_grid = candidates.iter().find_map(|&(cols, rows)| {
        let req_w = cols * PAD_LOGICAL_W + (cols - 1) * PAD_LOGICAL_GAP;
        let req_h = rows * PAD_LOGICAL_H + (rows - 1) * PAD_LOGICAL_GAP;
        (avail_w >= req_w && hud_h - 2 * MARGIN >= req_h).then_some((cols, rows, req_w, req_h))
    });
    let pad = pad_grid.map(|(cols, rows, req_w, req_h)| {
        let scale = (width / 256)
            .min(height / 240)
            .clamp(1, 6)
            .min(avail_w / req_w)
            .min((hud_h - 2 * MARGIN) / req_h)
            .max(1);
        let pad_w = PAD_LOGICAL_W * scale;
        let pad_h = PAD_LOGICAL_H * scale;
        let gap = PAD_LOGICAL_GAP * scale;
        (
            cols,
            rows,
            scale,
            pad_w,
            pad_h,
            gap,
            rows * pad_h + (rows - 1) * gap,
        )
    });
    let pad_top = pad.map_or(hud_h, |(_, _, _, _, _, _, total_h)| {
        hud_h - MARGIN - total_h
    });

    let mut info_lines: Vec<(String, [u8; 4])> = Vec::new();
    if let Some(banner) = &state.rta_banner {
        for line in &banner.lines {
            if !line.trim().is_empty() {
                info_lines.push((line.clone(), RTA_BANNER_COLOR));
            }
        }
    }
    if let Some(tag) = state.rta_info.tag.as_deref().filter(|tag| !tag.is_empty()) {
        info_lines.push((tag.to_string(), RTA_TAG_COLOR));
    }
    for line in &state.rta_info.lines {
        if !line.trim().is_empty() {
            info_lines.push((line.clone(), OSD_FRAME));
        }
    }
    let mut status_lines: Vec<(String, [u8; 4])> = Vec::new();
    if state.show_fps {
        status_lines.push((format!("{:.1} FPS", state.fps), OSD_FPS));
    }
    if state.show_frame_counter {
        status_lines.push((frame_row(state.frame_count, state.movie_status), OSD_FRAME));
    }
    if state.show_lag_counter {
        // Fixed text and color: a per-frame "*" / red flash would make the
        // right-aligned counter jitter horizontally and distract during racing.
        status_lines.push((format!("Lag: {}", state.lag_count), OSD_LAG));
    }
    if state.show_movie_status {
        let color = match state.movie_status {
            MovieOsdStatus::None => OSD_MOVIE_NONE,
            MovieOsdStatus::Recording { .. } => OSD_MOVIE_REC,
            MovieOsdStatus::Playing { .. } => OSD_MOVIE_PLAY,
        };
        status_lines.push((movie_status_row(state.movie_status, state.movie_read_only), color));
    }

    let col_w = ((width - 3 * MARGIN) / 2).max(1);
    let left_x = MARGIN;
    let right_x = width - MARGIN - col_w;
    let layout_column = |lines: &[(String, [u8; 4])],
                         start_x: i32,
                         align_right: bool,
                         align_bottom: bool,
                         avoid_pad: bool,
                         out: &mut OsdLayout| {
        if lines.is_empty() {
            return;
        }
        let min_y = MARGIN;
        let max_y = if avoid_pad {
            pad_top - MARGIN
        } else {
            hud_h - MARGIN
        };
        let avail_h = max_y - min_y;
        if avail_h < 8 {
            return;
        }
        let longest = lines
            .iter()
            .map(|(text, _)| rta_width_ems(text))
            .fold(1.0, f32::max);
        let fit_w = (col_w as f32 / longest).floor();
        let mut row_h =
            ((height as f32 / 26.0).clamp(9.0, 24.0).min(fit_w).round() as i32).max(8);
        let mut step = rta_row_height(row_h);
        while lines.len() as i32 * step > avail_h && row_h > 8 {
            row_h -= 1;
            step = rta_row_height(row_h);
        }
        let max_lines = (avail_h / step) as usize;
        let shown: &[(String, [u8; 4])] = if align_bottom {
            &lines[lines.len().saturating_sub(max_lines)..]
        } else {
            &lines[..lines.len().min(max_lines)]
        };
        let first_y = if align_bottom {
            max_y - shown.len() as i32 * step
        } else {
            min_y
        };
        for (index, (text, rgba)) in shown.iter().enumerate() {
            let row_width = ((rta_width_ems(text) * row_h as f32).ceil() as i32).clamp(1, col_w);
            let x = if align_right {
                start_x + col_w - row_width
            } else {
                start_x
            };
            let y = first_y + index as i32 * step;
            // RTA text is composited directly over the game frame without a
            // dark backing rectangle; controller widgets and the tip strip
            // remain unchanged.
            out.text.push(Text {
                x,
                y,
                height: row_h,
                bold: false,
                mono: true,
                rgba: scale_alpha(*rgba, opacity),
                outline: true,
                text: text.clone(),
            });
        }
    };

    layout_column(
        &info_lines,
        if right_info { right_x } else { left_x },
        right_info,
        bottom,
        !right_info,
        &mut out,
    );
    layout_column(
        &status_lines,
        if right_info { left_x } else { right_x },
        !right_info,
        true,
        right_info,
        &mut out,
    );

    // Outlined RTA rows have no background fills. Draw the tip panel before the pads.
    let mut tip_rect = None;
    if let Some((mut panel, mut label)) = tip {
        panel.y = (pad_top - MARGIN - panel.h).max(MARGIN);
        label.y += panel.y;
        tip_rect = Some((panel.x, panel.y, panel.x + panel.w, panel.y + panel.h));
        out.fills.push(panel);
        out.text.push(label);
    }

    if let Some((cols, rows, scale, pad_w, pad_h, gap, total_h)) = pad {
        let base_x = MARGIN;
        let base_y = hud_h - MARGIN - total_h;
        let before = out.fills.len();
        for idx in 0..(cols * rows) as usize {
            let col = (idx as i32) % cols;
            let row = (idx as i32) / cols;
            push_controller_widget(
                &mut out.fills,
                (base_x + col * (pad_w + gap), base_y + row * (pad_h + gap)),
                scale,
                idx + 1,
                PadSnapshot {
                    pad: state.pads[idx],
                    turbo: state.turbo[idx],
                    regular: (state.regular[idx] & 1 != 0, state.regular[idx] & 2 != 0),
                    rta_turbo_color: state.rta_turbo_color,
                },
            );
        }
        for fill in &mut out.fills[before..] {
            fill.rgba = scale_alpha(fill.rgba, opacity);
        }
    }

    if let Some(timer) = &state.timer {
        push_timer_hud(&mut out, timer, width, height, tip_rect);
    }
    out
}

/// Client pixels are already in the final (rotated, flipped and letterboxed)
/// viewport. Keeping them here also distinguishes the two VS monitors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crosshair {
    pub style: u32,
    pub x: u16,
    pub y: u16,
}

impl Crosshair {
    pub fn at(
        style: u32,
        layout: &crate::video_layout::VideoLayout,
        x: i32,
        y: i32,
    ) -> Option<Self> {
        if !matches!(style, 1 | 2) || layout.client_to_nes(x, y).is_none() {
            return None;
        }
        Some(Self {
            style,
            x: x.try_into().ok()?,
            y: y.try_into().ok()?,
        })
    }
}
