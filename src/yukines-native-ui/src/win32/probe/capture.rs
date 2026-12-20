use super::super::{
    capture_dialog_dwm_rgba, capture_dialog_gdi_rgba, capture_screen_rect_rgba, client_rect_screen,
    window_rect_screen,
};
use crate::{host::Dialog, probe::Image};

pub fn capture_dialog(dialog: &Dialog, hidden: bool, switched: bool) -> Result<Image, String> {
    if hidden {
        return Err("A visible window is required for native capture".into());
    }
    let hwnd = dialog.hwnd();
    let (wx, wy, ww, wh) = window_rect_screen(hwnd).ok_or("Missing dialog bounds")?;
    let (cx, cy, cw, ch) = client_rect_screen(hwnd).ok_or("Missing dialog client area")?;
    let origin = (cx - wx, cy - wy);

    // A newly selected page can still be partially painted on the DWM
    // surface. Ask the controls to paint synchronously into the bitmap first.
    let (origin, cw, ch) = if switched {
        // Exclude the tab strip and footer from the content check.
        (
            (origin.0 + cw / 20, origin.1 + ch / 10),
            cw * 9 / 10,
            ch * 8 / 10,
        )
    } else {
        (origin, cw, ch)
    };
    let mut problems = Vec::new();
    let mut accepted = None;
    for gdi in [switched, !switched] {
        let (kind, capture) = if gdi {
            ("gdi", capture_dialog_gdi_rgba(hwnd))
        } else {
            ("dwm", capture_dialog_dwm_rgba(hwnd))
        };
        accepted = try_capture(kind, capture, origin, (cw, ch), &mut problems);
        if accepted.is_some() {
            break;
        }
    }
    if accepted.is_none() {
        accepted = try_capture(
            "screen",
            capture_screen_rect_rgba(wx, wy, ww, wh),
            origin,
            (cw, ch),
            &mut problems,
        );
    }
    accepted
        .map(Image::Rgba)
        .ok_or_else(|| problems.join(" | "))
}

/// Accepts a capture only when the client area is actually painted.
fn try_capture(
    kind: &str,
    capture: Result<(u32, u32, Vec<u8>), String>,
    origin: (i32, i32),
    client: (i32, i32),
    problems: &mut Vec<String>,
) -> Option<(u32, u32, Vec<u8>)> {
    match capture {
        Ok((width, height, rgba)) => {
            if width <= 200 || height <= 150 {
                problems.push(format!("{kind}: {width}x{height} is too small"));
                return None;
            }
            match painted_stats(&rgba, width, height, origin, client) {
                Ok(stats) if stats.painted() => Some((width, height, rgba)),
                Ok(stats) => {
                    problems.push(format!("{kind}: {}", stats.describe()));
                    None
                }
                Err(error) => {
                    problems.push(format!("{kind}: {error}"));
                    None
                }
            }
        }
        Err(error) => {
            problems.push(format!("{kind}: {error}"));
            None
        }
    }
}

struct PaintStats {
    mean_luma: f64,
    spread: i32,
    black_fraction: f64,
    sampled: usize,
}

impl PaintStats {
    fn painted(&self) -> bool {
        self.mean_luma >= 40.0 && self.spread >= 30 && self.black_fraction < 0.5
    }

    fn describe(&self) -> String {
        format!(
            "mean luma {:.1}, spread {}, black {:.0}% of {} samples",
            self.mean_luma,
            self.spread,
            self.black_fraction * 100.0,
            self.sampled
        )
    }
}

/// Samples the client area of a captured window and reports how much of it was
/// painted (luminance mean/spread + pure-black fraction).
fn painted_stats(
    rgba: &[u8],
    width: u32,
    height: u32,
    origin: (i32, i32),
    client: (i32, i32),
) -> Result<PaintStats, String> {
    if rgba.len() < (width as usize) * (height as usize) * 4 {
        return Err("captured buffer is smaller than the image".to_string());
    }
    let (ox, oy) = origin;
    let (cw, ch) = client;
    if cw <= 4 || ch <= 4 {
        return Err(format!("client area {cw}x{ch} is empty"));
    }
    let x0 = ox.max(0) as u32 + 2;
    let y0 = oy.max(0) as u32 + 2;
    let x1 = ((ox + cw) as u32).min(width.saturating_sub(2));
    let y1 = ((oy + ch) as u32).min(height.saturating_sub(2));
    if x1 <= x0 || y1 <= y0 {
        return Err(format!(
            "client area {cw}x{ch} at ({ox},{oy}) is outside the capture {width}x{height}"
        ));
    }
    let mut sum = 0.0f64;
    let mut count = 0usize;
    let mut black = 0usize;
    let mut min = 255i32;
    let mut max = 0i32;
    let step = 4u32;
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let index = ((y as usize) * (width as usize) + x as usize) * 4;
            let r = i32::from(rgba[index]);
            let g = i32::from(rgba[index + 1]);
            let b = i32::from(rgba[index + 2]);
            let luma = (r * 30 + g * 59 + b * 11) / 100;
            sum += f64::from(luma);
            count += 1;
            if luma < 8 {
                black += 1;
            }
            min = min.min(luma);
            max = max.max(luma);
            x += step;
        }
        y += step;
    }
    if count == 0 {
        return Err("no client-area samples".to_string());
    }
    Ok(PaintStats {
        mean_luma: sum / count as f64,
        spread: max - min,
        black_fraction: black as f64 / count as f64,
        sampled: count,
    })
}
