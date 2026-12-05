//! CPU rasterization of text/rectangle layers for GPU-composited OSD and the NSF player screen.
//!
//! The layer is produced once per frame (only when its content changed) and uploaded to the GPU,
//! where `osd.wgsl` / `nsf-screen.wgsl` do the actual composition into the viewport layer. All GDI
//! usage stays inside this module (Win32 API isolation rule).

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetDC,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, FF_DONTCARE, FONT_QUALITY, OUT_TT_PRECIS,
    TRANSPARENT,
};

const ANTIALIASED_QUALITY: FONT_QUALITY = 4;
/// `DT_SINGLELINE | DT_NOPREFIX`: draw one line and keep `&` literal (NSF titles such as
/// "Sunsoft & Co" must not become mnemonic prefixes).
const DT_SINGLELINE_NOPREFIX: u32 = 0x0000_0020 | 0x0000_0800;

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
    /// Logical pixel height of the glyph cell (passed to GDI as a negative height).
    pub height: i32,
    pub face: TextFace,
    pub bold: bool,
    /// Straight (non-premultiplied) RGB plus an 0..255 alpha multiplier.
    pub color: [u8; 4],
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
    if !runs.is_empty() {
        rasterize_text(&mut canvas, width, height, runs)?;
    }
    Ok(canvas)
}

fn blend_pixel(canvas: &mut [u8], dst: usize, color: [u8; 4]) {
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
    let x1 = ((rect.x + rect.w) as usize).min(w);
    let y1 = ((rect.y + rect.h) as usize).min(h);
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

fn rasterize_text(
    canvas: &mut [u8],
    width: i32,
    height: i32,
    runs: &[TextRun],
) -> Result<(), String> {
    let pixel_count = (width as usize) * (height as usize);
    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err("GetDC(null) failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            return Err("CreateCompatibleDC failed".to_string());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed(); 1],
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dib.is_null() || bits.is_null() {
            if !dib.is_null() {
                DeleteObject(dib);
            }
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err("CreateDIBSection failed".to_string());
        }
        let old = SelectObject(mem_dc, dib);
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, pixel_count * 4);
        SetBkMode(mem_dc, TRANSPARENT as i32);
        SetTextColor(mem_dc, 0x00FF_FFFF);

        for run in runs {
            pixels.fill(0);
            let face = match run.face {
                TextFace::Mono => to_wide("Consolas"),
                TextFace::Message => to_wide("Segoe UI"),
            };
            let font = CreateFontW(
                -run.height.abs().max(1),
                0,
                0,
                0,
                if run.bold { 700 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_TT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32,
                FF_DONTCARE as u32,
                face.as_ptr(),
            );
            let previous = if font.is_null() {
                null_mut()
            } else {
                SelectObject(mem_dc, font)
            };
            let mut rect = RECT {
                left: run.x,
                top: run.y,
                right: width,
                bottom: height,
            };
            let text = to_wide(&run.text);
            DrawTextW(
                mem_dc,
                text.as_ptr(),
                (text.len() - 1) as i32,
                &mut rect,
                DT_SINGLELINE_NOPREFIX,
            );
            if !font.is_null() {
                SelectObject(mem_dc, previous);
                DeleteObject(font);
            }
            // GDI renders white-on-black: the brightest channel is the anti-aliased coverage.
            for (index, src) in pixels.chunks_exact(4).enumerate() {
                let coverage = src[0].max(src[1]).max(src[2]);
                if coverage == 0 {
                    continue;
                }
                let alpha = u32::from(coverage) * u32::from(run.color[3]) / 255;
                blend_pixel(
                    canvas,
                    index * 4,
                    [run.color[0], run.color[1], run.color[2], alpha as u8],
                );
            }
        }

        SelectObject(mem_dc, old);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
    }
    Ok(())
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
