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
        let mut pixels = vec![0; (frame.width * frame.height * 4) as usize];
        let width = frame.width as usize;
        let stride = frame.pitch_pixels as usize;
        for (y, row) in pixels.chunks_exact_mut(width * 4).enumerate() {
            let source = &frame.pixels[y * stride..y * stride + width];
            for (dest, pixel) in row.chunks_exact_mut(4).zip(source) {
                let [b, g, r, _] = pixel.to_le_bytes();
                dest.copy_from_slice(&[r, g, b, 255]);
            }
        }
        Self {
            size: (frame.width, frame.height),
            pixels: pixels.into(),
        }
    }
}

impl RgbaFrame {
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
