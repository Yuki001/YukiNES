//! GPU-composited OSD layout (counters, movie status, and graphical NES pad HUD).
//!
//! The layout is pure data; `yukines-native-ui::text_layer` rasterizes it and
//! `Shaders/osd.wgsl` composites the layer over the game frame on the GPU *before* the single
//! `viewportOpacity` multiply in skin mode.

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

#[derive(Debug, Clone, Copy, Default)]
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
    pub show_input: bool,
    pub four_players: bool,
    pub pads: [u16; 4],
    pub turbo: [(bool, bool); 4],
    pub enabled: bool,
}

const OSD_BG: [u8; 4] = [0, 0, 0, 140];
const OSD_FPS: [u8; 4] = [0, 255, 0, 255];
const OSD_FRAME: [u8; 4] = [255, 255, 255, 255];
const OSD_LAG: [u8; 4] = [255, 224, 128, 255];
const OSD_LAG_ACTIVE: [u8; 4] = [255, 96, 96, 255];
const OSD_MOVIE_NONE: [u8; 4] = [192, 192, 192, 255];
const OSD_MOVIE_REC: [u8; 4] = [255, 96, 96, 255];
const OSD_MOVIE_PLAY: [u8; 4] = [128, 224, 255, 255];
const PAD_BORDER: [u8; 4] = [20, 20, 26, 240];
const PAD_SHELL_FILL: [u8; 4] = [208, 208, 214, 172];
const PAD_SHELL_SHADE: [u8; 4] = [158, 158, 168, 164];
const PAD_IDLE: [u8; 4] = [26, 26, 32, 255];
const PAD_PIVOT: [u8; 4] = [96, 96, 106, 255];
const PAD_BADGE: [u8; 4] = [42, 42, 50, 255];
const PAD_PRESSED: [u8; 4] = [255, 255, 255, 255];
const PAD_TURBO: [u8; 4] = [255, 210, 64, 255];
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

pub fn movie_status_row(movie_status: MovieOsdStatus) -> String {
    match movie_status {
        MovieOsdStatus::None => "No Movie".to_string(),
        MovieOsdStatus::Recording { frame } => format!("REC {frame}"),
        MovieOsdStatus::Playing { frame, total } => format!("PLAY {frame}/{total}"),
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

/// Draws one 44x18 NES controller in the style of Mesen's input HUD: a rounded
/// translucent shell with a 4-way cross D-pad, SELECT/START pills, round A/B face
/// buttons with raised legends, a player badge, and turbo indicators.
fn push_controller_widget(
    fills: &mut Vec<Fill>,
    origin_x: i32,
    origin_y: i32,
    scale: i32,
    player: usize,
    pad: u16,
    turbo: (bool, bool),
) {
    let mut c = PadCanvas {
        fills,
        origin_x,
        origin_y,
        scale,
    };
    let btn_color = |pressed: bool| if pressed { PAD_PRESSED } else { PAD_IDLE };
    let face_color = |pressed: bool, turbo_held: bool| {
        if pressed {
            PAD_PRESSED
        } else if turbo_held {
            PAD_TURBO
        } else {
            PAD_IDLE
        }
    };
    let glyph_color = |pressed: bool, turbo_held: bool| {
        if pressed || turbo_held {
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
    if turbo.1 {
        c.rect(29, 5, 3, 1, PAD_TURBO);
    }
    if turbo.0 {
        c.rect(37, 3, 3, 1, PAD_TURBO);
    }

    // Round 7x7 face buttons with 3x5 pixel legends. B sits lower-left, A upper-right,
    // matching the physical NES controller layout.
    let round_button = |c: &mut PadCanvas<'_>,
                        bx: i32,
                        by: i32,
                        glyph: &[(i32, i32)],
                        pressed: bool,
                        turbo_held: bool| {
        const INSETS: [i32; 7] = [2, 1, 0, 0, 0, 1, 2];
        let face = face_color(pressed, turbo_held);
        for (row, inset) in INSETS.iter().enumerate() {
            c.rect(bx + inset, by + row as i32, 7 - inset * 2, 1, face);
        }
        let glyph_rgba = glyph_color(pressed, turbo_held);
        for &(gx, gy) in glyph {
            c.rect(bx + 2 + gx, by + 1 + gy, 1, 1, glyph_rgba);
        }
    };
    round_button(&mut c, 27, 7, GLYPH_B, pad & 0x02 != 0, turbo.1);
    round_button(&mut c, 35, 5, GLYPH_A, pad & 0x01 != 0, turbo.0);
}

/// Layout in the canonical 256x240 NES pixel space (used by tests and the NSF screen).
pub fn layout(state: &OsdState) -> OsdLayout {
    layout_pixels(state, 256, 240)
}

/// Layout in physical pixels of the viewport layer.
///
/// Text counters stack from the top-left corner and graphical NES controllers sit at the
/// bottom-left corner, scaled to integer pixels so borders and button glyphs stay sharp.
pub fn layout_pixels(state: &OsdState, width: i32, height: i32) -> OsdLayout {
    let mut out = OsdLayout::default();
    if !state.enabled
        || (!state.show_fps
            && !state.show_frame_counter
            && !state.show_lag_counter
            && !state.show_movie_status
            && !state.show_input)
    {
        return out;
    }
    if width < 2 * MARGIN + 8 || height < 2 * MARGIN + 8 {
        return out;
    }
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
        rows.push((movie_status_row(state.movie_status), color));
    }

    let mut y_after_text = MARGIN;
    if !rows.is_empty() {
        let reserve_bottom = if state.show_input {
            PAD_LOGICAL_H + MARGIN
        } else {
            0
        };
        let avail_text_h = if height - 2 * MARGIN - reserve_bottom >= 8 {
            height - 2 * MARGIN - reserve_bottom
        } else {
            height - 2 * MARGIN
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
            if y + row_h > height - MARGIN {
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
                text,
            });
            y += step;
        }
        y_after_text = y;
    }

    if state.show_input {
        let pad_count = if state.four_players { 4 } else { 2 };
        let avail_w = width - 2 * MARGIN;
        let avail_h = height - MARGIN - y_after_text;
        let target_scale = (width / 256).min(height / 240).clamp(1, 6);
        let candidates: &[(i32, i32)] = if pad_count == 4 {
            &[(4, 1), (2, 2), (1, 4)]
        } else {
            &[(2, 1), (1, 2)]
        };
        let chosen = candidates.iter().copied().find(|&(cols, rows)| {
            let req_w = cols * PAD_LOGICAL_W + (cols - 1) * PAD_LOGICAL_GAP;
            let req_h = rows * PAD_LOGICAL_H + (rows - 1) * PAD_LOGICAL_GAP;
            avail_w >= req_w && avail_h >= req_h
        });
        if let Some((cols, rows)) = chosen {
            let req_w = cols * PAD_LOGICAL_W + (cols - 1) * PAD_LOGICAL_GAP;
            let req_h = rows * PAD_LOGICAL_H + (rows - 1) * PAD_LOGICAL_GAP;
            let scale = target_scale
                .min(avail_w / req_w)
                .min(avail_h / req_h)
                .max(1);
            let pad_w = PAD_LOGICAL_W * scale;
            let pad_h = PAD_LOGICAL_H * scale;
            let gap = PAD_LOGICAL_GAP * scale;
            let total_h = rows * pad_h + (rows - 1) * gap;
            let base_y = height - MARGIN - total_h;
            for idx in 0..(pad_count as usize) {
                let col = (idx as i32) % cols;
                let row = (idx as i32) / cols;
                let ox = MARGIN + col * (pad_w + gap);
                let oy = base_y + row * (pad_h + gap);
                push_controller_widget(
                    &mut out.fills,
                    ox,
                    oy,
                    scale,
                    idx + 1,
                    state.pads[idx],
                    state.turbo[idx],
                );
            }
        }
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
