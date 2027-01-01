//! AppKit glyph rasterization into a premultiplied RGBA bitmap. The same
//! pixel format feeds Metal surfaces, the OSD and the NSF transport.
use super::ns;
use crate::text_layer::{TextFace, TextRun};
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::AnyObject,
    AnyThread,
};
use objc2_app_kit::*;
use objc2_foundation::{NSAttributedStringKey, NSDictionary, NSPoint, NSSize};

fn attributes(
    font: &NSFont,
    color: &NSColor,
) -> Retained<NSDictionary<NSAttributedStringKey, AnyObject>> {
    // Both keys are NSString constants and both values match their declared classes.
    unsafe {
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[font.as_ref(), color.as_ref()],
        )
    }
}

pub fn measure_text_width(text: &str, dpi: u32) -> i32 {
    autoreleasepool(|_| {
        let font = NSFont::systemFontOfSize(12.);
        let attrs = attributes(&font, &NSColor::blackColor());
        let width = unsafe { ns(text).sizeWithAttributes(Some(&attrs)).width };
        (width * f64::from(dpi) / 96.).ceil() as i32
    })
}

pub(super) fn bitmap(w: i32, h: i32) -> Result<Retained<NSBitmapImageRep>, String> {
    if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
        return Err(format!("Invalid bitmap {w}x{h}"));
    }
    // Null planes allocate owned storage. One packed plane, four 8-bit channels.
    unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), w as _, h as _, 8, 4, true, false,
            NSDeviceRGBColorSpace, (w * 4) as _, 32,
        )
    }.filter(|rep| !rep.bitmapData().is_null() && rep.bytesPerRow() == (w*4) as _)
    .ok_or_else(|| format!("Cannot allocate RGBA bitmap {w}x{h}"))
}

pub(super) fn rgba_bitmap(
    w: u32,
    h: u32,
    rgba: &[u8],
) -> Result<Retained<NSBitmapImageRep>, String> {
    if u64::from(w) * u64::from(h) != (rgba.len() / 4) as u64 || rgba.len() % 4 != 0 {
        return Err("Invalid RGBA buffer".into());
    }
    let rep = bitmap(w as i32, h as i32)?;
    // The bitmap above is private until attached to the image.
    let dst = unsafe { std::slice::from_raw_parts_mut(rep.bitmapData(), rgba.len()) };
    for (to, from) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let a = u16::from(from[3]);
        for c in 0..3 {
            to[c] = ((u16::from(from[c]) * a + 127) / 255) as u8;
        }
        to[3] = a as u8;
    }
    Ok(rep)
}

pub(super) fn image(w: u32, h: u32, rgba: &[u8]) -> Result<Retained<NSImage>, String> {
    let rep = rgba_bitmap(w, h, rgba)?;
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(w.into(), h.into()));
    image.addRepresentation(&rep);
    Ok(image)
}

/// Private drawing storage. Published layers own independent RGBA pixels.
pub(crate) struct GlyphMask {
    size: (i32, i32),
    bitmap: Retained<NSBitmapImageRep>,
}

pub(crate) fn rasterize_text(
    canvas: &mut [u8],
    w: i32,
    h: i32,
    runs: &[TextRun],
    touched: &mut [bool],
    mask: &mut Option<GlyphMask>,
) -> Result<(), String> {
    autoreleasepool(|_| {
        if mask.as_ref().is_none_or(|m| m.size != (w, h)) {
            *mask = Some(GlyphMask {
                size: (w, h),
                bitmap: bitmap(w, h)?,
            });
        }
        let rep = &mask.as_ref().expect("glyph bitmap created").bitmap;
        let stride = w as usize * 4;
        if canvas.len() != stride * h as usize || touched.len() != h as usize {
            return Err("Invalid text layer dimensions".into());
        }
        // Reset every row, including any overhang from the preceding frame.
        unsafe {
            std::ptr::copy_nonoverlapping(canvas.as_ptr(), rep.bitmapData(), canvas.len());
        }
        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(rep)
            .ok_or("Cannot create text context")?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        for run in runs {
            let size = f64::from(run.height.max(1));
            let weight = unsafe {
                if run.bold {
                    NSFontWeightBold
                } else {
                    NSFontWeightRegular
                }
            };
            let font = match run.face {
                TextFace::Mono => NSFont::monospacedSystemFontOfSize_weight(size, weight),
                TextFace::Message => NSFont::systemFontOfSize_weight(size, weight),
            };
            let [r, g, b, a] = run.color.map(|v| f64::from(v) / 255.);
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a);
            let attrs = attributes(&font, &color);
            let text = ns(&run.text);
            // NSGraphicsContext has a bottom-left origin. Runs use the top of the glyph cell.
            unsafe {
                let y = f64::from(h - run.y) - text.sizeWithAttributes(Some(&attrs)).height;
                text.drawAtPoint_withAttributes(NSPoint::new(run.x.into(), y), Some(&attrs));
            }
        }
        NSGraphicsContext::restoreGraphicsState_class();
        // Compare against the original fills and lines. Untouched rows start
        // transparent, so this also catches antialiasing and fallback glyphs
        // outside the measured cell without dirtying the gap between HUDs.
        let pixels = unsafe { std::slice::from_raw_parts(rep.bitmapData(), canvas.len()) };
        for ((src, dst), covered) in pixels
            .chunks_exact(stride)
            .zip(canvas.chunks_exact_mut(stride))
            .zip(touched)
        {
            if src != dst {
                *covered = true;
                dst.copy_from_slice(src);
            }
        }
        Ok(())
    })
}
