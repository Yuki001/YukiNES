//! Convert logical UI geometry to the native text layer before rasterizing glyphs.
use yukines_desktop::nsf_screen::{
    NsfAction, NsfPanel, NsfScreenState, ACCENT, HEIGHT, MUTED, TRANSPORT, WIDTH,
};
use yukines_desktop::osd::{Fill, OsdLayout, Text};
use yukines_native_ui::text_layer::{
    render_layer, FillRect, LayerRenderer, RenderedLayer, TextFace, TextRun,
};

fn fill(rect: &Fill, scale: i32) -> FillRect {
    FillRect {
        x: rect.x * scale,
        y: rect.y * scale,
        w: rect.w * scale,
        h: rect.h * scale,
        color: rect.rgba,
    }
}

fn runs(text: &[Text], scale: i32) -> Vec<TextRun> {
    text.iter()
        .map(|run| TextRun {
            x: run.x * scale,
            y: run.y * scale,
            height: run.height * scale,
            face: if run.mono {
                TextFace::Mono
            } else {
                TextFace::Message
            },
            bold: run.bold,
            color: run.rgba,
            outline: run.outline.then_some([0, 0, 0, 220]),
            text: run.text.clone(),
        })
        .collect()
}

pub fn osd(
    renderer: &mut LayerRenderer,
    layout: &OsdLayout,
    width: i32,
    height: i32,
) -> Result<RenderedLayer, String> {
    let fills: Vec<_> = layout.fills.iter().map(|rect| fill(rect, 1)).collect();
    renderer.render(width, height, &fills, &[], &runs(&layout.text, 1))
}

pub(super) fn nsf(panel: &NsfPanel, scale: i32) -> Result<Vec<u8>, String> {
    let layout = panel.layout();
    let mut fills: Vec<_> = layout.fills.iter().map(|rect| fill(rect, scale)).collect();
    // Grid lines and button borders span inclusive logical pixels. Keep their
    // thickness in proportion to the controls at every output resolution.
    for &((x1, y1), (x2, y2), color) in &layout.lines {
        debug_assert!(x1 == x2 || y1 == y2);
        fills.push(FillRect {
            x: x1.min(x2) * scale,
            y: y1.min(y2) * scale,
            w: ((x2 - x1).abs() + 1) * scale,
            h: ((y2 - y1).abs() + 1) * scale,
            color,
        });
    }
    transport_icons(&mut fills, scale, &panel.state);
    let mut text = runs(&layout.text, scale);
    if scale == 1 {
        text.retain(|run| !compact_label(&mut fills, run));
    }
    render_layer(WIDTH * scale, HEIGHT * scale, &fills, &[], &text)
}

/// A five-pixel cell keeps counters open and leaves a full pixel between
/// adjacent letters at the native resolution used by Slang presets and 1x AVI.
fn compact_label(fills: &mut Vec<FillRect>, run: &TextRun) -> bool {
    if !(8..=9).contains(&run.height) {
        return false;
    }
    let start = fills.len();
    for (index, ch) in run.text.chars().enumerate() {
        // Four bits per row, top to bottom. Use the native font for a whole
        // line if it needs any glyph outside the compact label alphabet.
        let rows: u32 = match ch {
            '0' => 0x6999996,
            '1' => 0x2622227,
            '2' => 0x691248f,
            '3' => 0xe11611e,
            '4' => 0x1359f11,
            '5' => 0xf88e11e,
            '6' => 0x688e996,
            '7' => 0xf112244,
            '8' => 0x6996996,
            '9' => 0x6997116,
            'B' => 0xe99e99e,
            'C' => 0x7888887,
            'D' => 0xe99999e,
            'F' => 0xf88e888,
            'H' => 0x999f999,
            'I' => 0xe44444e,
            'M' => 0x9ff9999,
            'N' => 0x9ddbb99,
            'O' => 0x6999996,
            'Q' => 0x69999a5,
            'R' => 0xe99eaa9,
            'S' => 0x788611e,
            'T' => 0xe444444,
            'V' => 0x9999966,
            'k' => 0x889aca9,
            'z' => 0x00f124f,
            _ => {
                fills.truncate(start);
                return false;
            }
        };
        let left = run.x + index as i32 * 5;
        for y in 0..7 {
            for x in 0..4 {
                if rows & (1 << (27 - y * 4 - x)) != 0 {
                    fills.push(FillRect {
                        x: left + x,
                        y: run.y + 1 + y,
                        w: 1,
                        h: 1,
                        color: run.color,
                    });
                }
            }
        }
    }
    true
}

/// Construct the transport glyphs in physical pixels so their shapes do not
/// depend on symbol coverage in the platform's current fonts.
fn transport_icons(fills: &mut Vec<FillRect>, scale: i32, state: &NsfScreenState) {
    for (rect, action) in TRANSPORT {
        let cx = (2 * rect.0 + rect.2) * scale / 2;
        let cy = (2 * rect.1 + rect.3) * scale / 2;
        let color = match action {
            NsfAction::Shuffle | NsfAction::Repeat if !state.active(action) => MUTED,
            _ => ACCENT,
        };
        let mut draw = |x, y, w, h| {
            fills.push(FillRect {
                x: cx + x,
                y: cy + y,
                w,
                h,
                color,
            })
        };
        let s = scale;
        if matches!(action, NsfAction::Shuffle | NsfAction::Repeat) {
            mode_icon(action, s, draw);
        } else if action == NsfAction::TrackList {
            for y in [-5, -1, 3] {
                draw(-7 * s, y * s, 2 * s, 2 * s);
                draw(-3 * s, y * s, 10 * s, 2 * s);
            }
        } else if action == NsfAction::PlayPause && !state.paused {
            draw(-5 * s, -6 * s, 3 * s, 12 * s);
            draw(2 * s, -6 * s, 3 * s, 12 * s);
        } else {
            let direction = if action == NsfAction::Previous { -1 } else { 1 };
            let play = action == NsfAction::PlayPause;
            let radius = if play { 7 * s } else { 6 * s };
            let tip = if play { 7 * s } else { 4 * s };
            if !play {
                draw(direction * 5 * s - s, -radius, 2 * s, 2 * radius);
            }
            for row in 0..radius {
                let width = (2 * radius - 2 * s) * (2 * (radius - row) - 1) / (2 * radius);
                let x = if direction == 1 {
                    tip - 2 * radius + 2 * s
                } else {
                    -tip + 2 * radius - 2 * s - width
                };
                draw(x, row, width.max(1), 1);
                draw(x, -row - 1, width.max(1), 1);
            }
        }
    }
}

fn mode_icon(action: NsfAction, s: i32, mut draw: impl FnMut(i32, i32, i32, i32)) {
    let shuffle = action == NsfAction::Shuffle;
    for side in [-1, 1] {
        // The two shuffle arrows point right. Rotate the lower repeat arrow by 180°.
        let dir = if shuffle { 1 } else { -side };
        let y = side * 4 * s;
        let base = if shuffle { 5 * s } else { s };
        for column in 0..4 * s {
            let x = base + column;
            let half = 4 * s - column;
            draw(if dir > 0 { x } else { -x - 1 }, y - half, 1, half * 2);
        }
        if shuffle {
            draw(-8 * s, y - s, 4 * s, 2 * s);
            draw(4 * s, y - s, 2 * s, 2 * s);
        } else {
            draw(if dir > 0 { -6 * s } else { -s }, y - s, 7 * s, 2 * s);
            let x = if dir > 0 { -8 * s } else { 6 * s };
            draw(x, if dir > 0 { -3 * s } else { -s }, 2 * s, 4 * s);
            draw(x + dir * s, y - s - side * s, 2 * s, 2 * s);
        }
    }
    if shuffle {
        // Leave a break in the descending path where the arrows cross.
        for x in -4 * s..4 * s {
            draw(x, -x - s - 1, 1, 2 * s);
            if x < -2 * s || x >= 2 * s {
                draw(x, x - s, 1, 2 * s);
            }
        }
    }
}
