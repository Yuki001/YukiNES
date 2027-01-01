//! CPU rasterization of text/rectangle layers for GPU-composited OSD and the NSF player screen.
//!
//! The layer is produced once per frame (only when its content changed) and uploaded to the GPU,
//! where `osd.wgsl` / `nsf-screen.wgsl` do the actual composition into the viewport layer. All GDI
//! usage stays inside this module (Win32 API isolation rule).

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
    GetBoundsRect, GetDC, ReleaseDC, SelectObject, SetBkMode, SetBoundsRect, SetTextColor, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS, DCB_ACCUMULATE, DCB_ENABLE, DCB_RESET,
    DEFAULT_CHARSET, DIB_RGB_COLORS, FF_DONTCARE, FONT_QUALITY, HBITMAP, OUT_TT_PRECIS, TRANSPARENT,
};

const ANTIALIASED_QUALITY: FONT_QUALITY = 4;
/// `DT_SINGLELINE | DT_NOPREFIX`: draw one line and keep `&` literal (NSF titles such as
/// "Sunsoft & Co" must not become mnemonic prefixes).
const DT_SINGLELINE_NOPREFIX: u32 = 0x0000_0020 | 0x0000_0800;

pub use crate::text_layer::*;
use crate::text_layer::blend_pixel;

/// A top-down 32-bit mask for a single viewport. The owning renderer
/// stays on the window thread and never shares this pointer with a frame.
pub(crate) struct GlyphMask {
    size: (i32, i32),
    bitmap: HBITMAP,
    bits: *mut u8,
}

impl Drop for GlyphMask {
    fn drop(&mut self) {
        // Each drawing DC deselects the bitmap before it is released.
        unsafe { DeleteObject(self.bitmap) };
    }
}

pub(crate) fn rasterize_text(
    canvas: &mut [u8],
    width: i32,
    height: i32,
    runs: &[TextRun],
    touched: &mut [bool],
    mask: &mut Option<GlyphMask>,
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
        if mask.as_ref().is_none_or(|m| m.size != (width, height)) {
            *mask = None;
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
            *mask = Some(GlyphMask {
                size: (width, height),
                bitmap: dib,
                bits: bits.cast(),
            });
        }
        let dib = mask.as_ref().expect("glyph mask created");
        let old = SelectObject(mem_dc, dib.bitmap);
        if old.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            *mask = None;
            return Err("Cannot select text bitmap".into());
        }
        // Reuse storage only. Clear all pixels even if a previous native
        // draw reported incomplete bounds or a fallback font was selected.
        let bits = dib.bits;
        bits.write_bytes(0, pixel_count * 4);
        SetBoundsRect(mem_dc, null(), DCB_ENABLE | DCB_RESET);
        SetBkMode(mem_dc, TRANSPARENT as i32);
        SetTextColor(mem_dc, 0x00FF_FFFF);
        // Outlined runs expand into 9 draws per glyph line; reuse GDI fonts
        // across the identical (height, weight, face) groups.
        let mut font_cache: Vec<(i32, i32, Vec<u16>, isize)> = Vec::new();

        for run in runs {
            if run.text.is_empty() || run.x >= width || run.y >= height {
                continue;
            }
            let font_height = run.height.abs().max(1);
            let weight: i32 = if run.bold { 700 } else { 400 };
            let face = match run.face {
                TextFace::Mono => to_wide("Consolas"),
                TextFace::Message => to_wide("Segoe UI"),
            };
            let font = if let Some((_, _, _, handle)) = font_cache
                .iter()
                .find(|(h, w, f, _)| *h == font_height && *w == weight && *f == face)
            {
                *handle as _
            } else {
                let created = CreateFontW(
                    -font_height,
                    0,
                    0,
                    0,
                    weight,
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
                if !created.is_null() {
                    font_cache.push((font_height, weight, face, created as isize));
                }
                created
            };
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
            }
            // Let GDI account for font fallback and glyph overhang. If bounds tracking
            // is unavailable, DrawTextW still clips to the supplied rectangle.
            GdiFlush();
            let mut bounds = rect;
            if GetBoundsRect(mem_dc, &mut bounds, DCB_RESET) & DCB_ACCUMULATE == 0 {
                bounds = rect;
            }
            let left = bounds.left.clamp(0, width);
            let right = bounds.right.clamp(left, width);
            let pixels = std::slice::from_raw_parts_mut(bits, pixel_count * 4);
            for y in bounds.top.max(0)..bounds.bottom.min(height) {
                let start = ((y * width + left) * 4) as usize;
                let end = ((y * width + right) * 4) as usize;
                let row = &mut pixels[start..end];
                let mut covered = false;
                for (index, src) in row.chunks_exact(4).enumerate() {
                    // The brightest channel is the anti-aliased coverage on black.
                    let coverage = src[0].max(src[1]).max(src[2]);
                    if coverage == 0 {
                        continue;
                    }
                    covered = true;
                    let alpha = u32::from(coverage) * u32::from(run.color[3]) / 255;
                    blend_pixel(
                        canvas,
                        start + index * 4,
                        [run.color[0], run.color[1], run.color[2], alpha as u8],
                    );
                }
                touched[y as usize] |= covered;
                row.fill(0);
            }
        }

        for (_, _, _, handle) in font_cache {
            DeleteObject(handle as _);
        }
        SelectObject(mem_dc, old);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
    }
    Ok(())
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
