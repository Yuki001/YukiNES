//! Premultiplied RGBA layers shared by the OSD and NSF player.
use crate::backend::text_layer::rasterize_text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFace {
    /// Proportional UI message font.
    Message,
    /// Monospaced console style face (FPS / controller OSD / NSF player chrome).
    Mono,
}

#[derive(Debug, Clone)]
pub struct TextRun {
    pub x: i32,
    pub y: i32,
    /// Logical pixel height of the glyph cell.
    pub height: i32,
    pub face: TextFace,
    pub bold: bool,
    /// Straight (non-premultiplied) RGB plus an 0..255 alpha multiplier.
    pub color: [u8; 4],
    /// Optional 1px outline color drawn behind the glyphs (straight RGBA).
    pub outline: Option<[u8; 4]>,
    pub text: String,
}

#[derive(Debug, Clone, Copy)]
pub struct FillRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub color: [u8; 4],
}

#[derive(Debug, Clone, Copy)]
pub struct StrokeLine {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    pub color: [u8; 4],
}

/// Rasterizes fills, then 1px lines, then text into a premultiplied RGBA8 layer.
pub fn render_layer(
    width: i32,
    height: i32,
    fills: &[FillRect],
    lines: &[StrokeLine],
    runs: &[TextRun],
) -> Result<Vec<u8>, String> {
    if width <= 0 || height <= 0 || width > 4096 || height > 4096 {
        return Err(format!("invalid OSD layer size {width}x{height}"));
    }
    let (w, h) = (width as usize, height as usize);
    let mut canvas = vec![0u8; w * h * 4];
    for fill in fills {
        blend_rect(&mut canvas, w, h, *fill);
    }
    for line in lines {
        blend_line(&mut canvas, w, h, *line);
    }
    let outlined = expand_outlines(runs);
    if !outlined.is_empty() {
        rasterize_text(&mut canvas, width, height, &outlined)?;
    }
    Ok(canvas)
}

const OUTLINE_OFFSETS: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// Expands outlined runs into eight 1px black neighbouring copies plus the
/// original glyph run. Keeping this in the shared layer gives Win32 and macOS
/// identical text outlines without changing either platform's glyph backend.
fn expand_outlines(runs: &[TextRun]) -> Vec<TextRun> {
    let mut out = Vec::with_capacity(runs.len() * 9);
    for run in runs {
        if let Some(outline) = run.outline {
            let color = [
                outline[0],
                outline[1],
                outline[2],
                (u32::from(outline[3]) * u32::from(run.color[3]) / 255) as u8,
            ];
            for (dx, dy) in OUTLINE_OFFSETS {
                let mut stroke = run.clone();
                stroke.x += dx;
                stroke.y += dy;
                stroke.color = color;
                stroke.outline = None;
                out.push(stroke);
            }
        }
        out.push(run.clone());
    }
    out
}

pub(crate) fn blend_pixel(canvas: &mut [u8], dst: usize, color: [u8; 4]) {
    let sa = u32::from(color[3]);
    if sa == 0 {
        return;
    }
    let ia = 255 - sa;
    for channel in 0..3 {
        let premul_src = u32::from(color[channel]) * sa / 255;
        canvas[dst + channel] = (premul_src + u32::from(canvas[dst + channel]) * ia / 255) as u8;
    }
    canvas[dst + 3] = (sa + u32::from(canvas[dst + 3]) * ia / 255) as u8;
}

fn blend_rect(canvas: &mut [u8], w: usize, h: usize, rect: FillRect) {
    let x0 = rect.x.max(0) as usize;
    let y0 = rect.y.max(0) as usize;
    let x1 = (rect.x.saturating_add(rect.w).max(0) as usize).min(w);
    let y1 = (rect.y.saturating_add(rect.h).max(0) as usize).min(h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for y in y0..y1 {
        for x in x0..x1 {
            let dst = (y * w + x) * 4;
            blend_pixel(canvas, dst, rect.color);
        }
    }
}

fn blend_line(canvas: &mut [u8], w: usize, h: usize, line: StrokeLine) {
    let (mut x, mut y) = (line.x1, line.y1);
    let (x2, y2) = (line.x2, line.y2);
    let dx = (x2 - x).abs();
    let dy = -(y2 - y).abs();
    let sx = if x < x2 { 1 } else { -1 };
    let sy = if y < y2 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
            let dst = (y as usize * w + x as usize) * 4;
            blend_pixel(canvas, dst, line.color);
        }
        if x == x2 && y == y2 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}
