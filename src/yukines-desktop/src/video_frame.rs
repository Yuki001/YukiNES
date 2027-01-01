use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;
use yukines_bridge::FrameView;

pub const NES_SIZE: (u32, u32) = (256, 240);

/// Packed RGBA pixels with their dimensions, shared with the recording queue.
#[derive(Clone)]
pub struct RgbaFrame {
    pub size: (u32, u32),
    pub pixels: Arc<[u8]>,
}

impl Default for RgbaFrame {
    fn default() -> Self {
        let (width, height) = NES_SIZE;
        Self {
            size: NES_SIZE,
            pixels: vec![0; (width * height * 4) as usize].into(),
        }
    }
}

impl From<FrameView<'_>> for RgbaFrame {
    fn from(frame: FrameView<'_>) -> Self {
        Self::from_recycled(frame, None)
    }
}

impl RgbaFrame {
    /// Pack the next image into an unpublished buffer. Screenshots, recording
    /// and the UI may still hold a previous image, so only reuse unique storage.
    pub fn from_recycled(frame: FrameView<'_>, spare: Option<Self>) -> Self {
        let size = (frame.width, frame.height);
        let len = (frame.width * frame.height * 4) as usize;
        if let Some(mut spare) = spare.filter(|f| f.pixels.len() == len) {
            if let Some(dst) = Arc::get_mut(&mut spare.pixels) {
                Self::pack(frame, dst);
                spare.size = size;
                return spare;
            }
        }
        let mut pixels = vec![0; len];
        Self::pack(frame, &mut pixels);
        Self { size, pixels: pixels.into() }
    }

    fn pack(frame: FrameView<'_>, dst: &mut [u8]) {
        let width = frame.width as usize;
        let stride = frame.pitch_pixels as usize;
        for (y, row) in dst.chunks_exact_mut(width * 4).enumerate() {
            let source = &frame.pixels[y * stride..y * stride + width];
            for (dest, pixel) in row.chunks_exact_mut(4).zip(source) {
                let [b, g, r, _] = pixel.to_le_bytes();
                dest.copy_from_slice(&[r, g, b, 255]);
            }
        }
    }

    /// Crop the two monitor images independently. Keep the original frame
    /// untouched for native screenshots, recordings and future redraws.
    pub fn crop_vs_dual(&self, crop: crate::video_layout::FrameCrop) -> Result<Self, String> {
        let (w, h) = self.size;
        if (w, h) != (NES_SIZE.0 * 2, NES_SIZE.1)
            || self.pixels.len() != (w * h * 4) as usize
            || (crop.x | crop.width) & 1 != 0
            || crop.width == 0
            || crop.height == 0
            || crop.x.saturating_add(crop.width) > w
            || crop.y.saturating_add(crop.height) > h
        {
            return Err("Invalid VS dual-screen crop".into());
        }
        if (crop.width, crop.height) == self.size {
            return Ok(self.clone());
        }
        let left = (crop.x / 2) as usize * 4;
        let span = (crop.width / 2) as usize * 4;
        let mut pixels = Vec::with_capacity((crop.width * crop.height * 4) as usize);
        let stride = w as usize * 4;
        for row in self
            .pixels
            .chunks_exact(stride)
            .skip(crop.y as usize)
            .take(crop.height as usize)
        {
            for screen in row.chunks_exact(stride / 2) {
                pixels.extend_from_slice(&screen[left..left + span]);
            }
        }
        Ok(Self {
            size: (crop.width, crop.height),
            pixels: pixels.into(),
        })
    }

    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        save_rgba_png(path, self.size.0, self.size.1, &self.pixels)
    }
}

pub fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {parent:?}: {e}"))?;
    }
    let file = File::create(path).map_err(|e| format!("create png {path:?}: {e}"))?;
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder
        .write_header()
        .map_err(|e| format!("png header {path:?}: {e}"))?;
    png_writer
        .write_image_data(rgba)
        .map_err(|e| format!("png write {path:?}: {e}"))?;
    Ok(())
}
