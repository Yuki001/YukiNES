//! Convert logical UI geometry to the native text layer before rasterizing glyphs.
use yukines_desktop::nsf_screen::{
    NsfAction, NsfPanel, NsfScreenState, ACCENT, HEIGHT, MUTED, TRANSPORT, WIDTH,
};
use yukines_desktop::osd::{Fill, OsdLayout, Text};
use yukines_native_ui::text_layer::{render_layer, FillRect, TextFace, TextRun};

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

pub fn osd(layout: &OsdLayout, width: i32, height: i32) -> Result<Vec<u8>, String> {
    let fills: Vec<_> = layout.fills.iter().map(|rect| fill(rect, 1)).collect();
    render_layer(width, height, &fills, &[], &runs(&layout.text, 1))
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
    render_layer(
        WIDTH * scale,
        HEIGHT * scale,
        &fills,
        &[],
        &runs(&layout.text, scale),
    )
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
