//! GPU-composited OSD layout (FPS + controller input), in 256x240 NES pixel space.
//!
//! The layout is pure data; `yukines-native-ui::win32::text_layer` rasterizes it and
//! `Shaders/osd.wgsl` composites the layer over the game frame on the GPU *before* the single
//! `viewportOpacity` multiply in skin mode.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub rgba: [u8; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub x: i32,
    pub y: i32,
    pub height: i32,
    pub bold: bool,
    pub mono: bool,
    pub rgba: [u8; 4],
    pub text: String,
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
    pub show_input: bool,
    pub pads: [u16; 2],
    pub turbo: [(bool, bool); 2],
    pub enabled: bool,
}

const OSD_BG: [u8; 4] = [0, 0, 0, 140];
const OSD_FPS: [u8; 4] = [0, 255, 0, 255];
const OSD_INPUT: [u8; 4] = [255, 255, 255, 255];
const MARGIN: i32 = 4;
/// Consolas advance width is ~0.60 of the font height.
const ADVANCE_RATIO: f32 = 0.60;

/// Formats one controller row exactly like the reference (`P1 < ^ v > B* A* TB* TA* St* Se*`).
pub fn input_row(label: &str, pad: u16, turbo: (bool, bool)) -> String {
    let pressed = |bit: u16| if pad & bit != 0 { '*' } else { '.' };
    let arrow = |bit: u16, glyph: char| if pad & bit != 0 { glyph } else { '.' };
    format!(
        "{label} {} {} {} {}  B{} A{} TB{} TA{} St{} Se{}",
        arrow(0x40, '<'),
        arrow(0x10, '^'),
        arrow(0x20, 'v'),
        arrow(0x80, '>'),
        pressed(0x02),
        pressed(0x01),
        if turbo.1 { '*' } else { '.' },
        if turbo.0 { '*' } else { '.' },
        pressed(0x08),
        pressed(0x04),
    )
}

/// Layout in the canonical 256x240 NES pixel space (used by tests and the NSF screen).
pub fn layout(state: &OsdState) -> OsdLayout {
    layout_pixels(state, 256, 240)
}

/// Layout in physical pixels of the viewport layer.
///
/// The OSD is composited *after* the display pass, so it must be rasterized at the real layer
/// size: the font grows with the viewport yet is always capped so the longest row (the P1/P2
/// controller line) fits completely inside the layer and is never clipped on the right edge.
pub fn layout_pixels(state: &OsdState, width: i32, height: i32) -> OsdLayout {
    let mut out = OsdLayout::default();
    if !state.enabled || (!state.show_fps && !state.show_input) {
        return out;
    }
    let width = width.max(32);
    let height = height.max(24);
    let mut rows: Vec<(String, [u8; 4])> = Vec::new();
    if state.show_fps {
        rows.push((format!("{:.1} FPS", state.fps), OSD_FPS));
    }
    if state.show_input {
        for player in 0..2 {
            rows.push((
                input_row(
                    &format!("P{}", player + 1),
                    state.pads[player],
                    state.turbo[player],
                ),
                OSD_INPUT,
            ));
        }
    }
    let longest = rows
        .iter()
        .map(|(text, _)| text.chars().count())
        .max()
        .unwrap_or(1) as f32;
    let natural_row = (height as f32 / 24.0).clamp(10.0, 34.0);
    let mut advance = natural_row * ADVANCE_RATIO;
    let available = (width - 2 * MARGIN - 2).max(8) as f32;
    let fit = available / longest.max(1.0);
    if advance > fit {
        advance = fit;
    }
    let font_height = (advance / ADVANCE_RATIO).max(8.0);
    let step = font_height.round() as i32 + 2;
    let mut y = MARGIN;
    for (text, rgba) in rows {
        let row_width = ((text.chars().count() as f32) * advance).ceil() as i32;
        out.fills.push(Fill {
            x: MARGIN,
            y,
            w: row_width.min(width - 2 * MARGIN).max(1),
            h: font_height.round() as i32,
            rgba: OSD_BG,
        });
        out.text.push(Text {
            x: MARGIN,
            y,
            height: font_height.round() as i32,
            bold: false,
            mono: true,
            rgba,
            text,
        });
        y += step;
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
    pub fn at(style: u32, layout: &crate::video_layout::VideoLayout, x: i32, y: i32) -> Option<Self> {
        if !matches!(style, 1 | 2) || layout.client_to_nes(x, y).is_none() {
            return None;
        }
        Some(Self { style, x: x.try_into().ok()?, y: y.try_into().ok()? })
    }
}
