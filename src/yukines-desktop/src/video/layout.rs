use crate::video_frame::NES_SIZE;
use yukines_native_ui::layout::RectI32;

/// Visible region of a native frame, calculated from margins in NES pixels.
pub struct FrameCrop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl FrameCrop {
    pub fn from_overscan(
        (width, height): (u32, u32),
        [top, bottom, left, right]: [u32; 4],
    ) -> Self {
        let scale =
            |margin: u32, size: u32, standard: u32| margin.min(standard / 2 - 1) * size / standard;
        let x = scale(left, width, NES_SIZE.0);
        let y = scale(top, height, NES_SIZE.1);
        Self {
            x,
            y,
            width: width - x - scale(right, width, NES_SIZE.0),
            height: height - y - scale(bottom, height, NES_SIZE.1),
        }
    }

    pub fn uv(&self, (width, height): (u32, u32)) -> [f32; 4] {
        [
            self.x as f32 / width as f32,
            self.y as f32 / height as f32,
            self.width as f32 / width as f32,
            self.height as f32 / height as f32,
        ]
    }
}

/// Unified physical-pixel layout shared identically between rendering and mouse/Zapper hit inverse mapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoLayout {
    pub target_w: u32,
    pub target_h: u32,
    pub output_rect: RectI32,
    pub source_w: u32,
    pub source_h: u32,
    /// Rotation in 90-degree CW steps: 0, 1 (90), 2 (180), 3 (270).
    pub rotation: u32,
    pub flip_horizontal: bool,
}

impl VideoLayout {
    /// Unscaled visible frame dimensions after applying pixel aspect ratio and rotation.
    pub fn display_size(
        source_w: u32,
        source_h: u32,
        pixel_aspect: f64,
        rotation_steps: u32,
    ) -> (f64, f64) {
        let width = f64::from(source_w.max(1)) * pixel_aspect;
        let height = f64::from(source_h.max(1));
        if rotation_steps & 1 != 0 {
            (height, width)
        } else {
            (width, height)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        target_w: u32,
        target_h: u32,
        source_w: u32,
        source_h: u32,
        pixel_aspect: f64,
        rotation_steps: u32,
        flip_horizontal: bool,
        stretch: bool,
    ) -> Self {
        let tw = target_w.max(1) as i32;
        let th = target_h.max(1) as i32;
        let rot = rotation_steps & 3;

        let output_rect = if stretch {
            RectI32 {
                x: 0,
                y: 0,
                w: tw,
                h: th,
            }
        } else {
            let (ew, eh) = Self::display_size(source_w, source_h, pixel_aspect, rot);
            let ratio = (ew / eh).max(0.001);
            let dw = tw.min((th as f64 * ratio).round() as i32).max(1);
            let dh = th.min((tw as f64 / ratio).round() as i32).max(1);
            RectI32 {
                x: (tw - dw) / 2,
                y: (th - dh) / 2,
                w: dw,
                h: dh,
            }
        };

        Self {
            target_w: target_w.max(1),
            target_h: target_h.max(1),
            output_rect,
            source_w: source_w.max(1),
            source_h: source_h.max(1),
            rotation: rot,
            flip_horizontal,
        }
    }

    /// Map physical client coordinates inside the game surface back into NES source coordinates (0..source_w, 0..source_h).
    pub fn client_to_nes(&self, client_x: i32, client_y: i32) -> Option<(u16, u16)> {
        if !self.output_rect.contains(client_x, client_y) {
            return None;
        }
        let mut u = ((client_x - self.output_rect.x) as f64 + 0.5) / self.output_rect.w as f64;
        let mut v = ((client_y - self.output_rect.y) as f64 + 0.5) / self.output_rect.h as f64;

        // Undo rotation (forward renders CW by rotation * 90 deg)
        let (ru, rv) = match self.rotation & 3 {
            1 => (v, 1.0 - u),
            2 => (1.0 - u, 1.0 - v),
            3 => (1.0 - v, u),
            _ => (u, v),
        };
        u = ru;
        v = rv;

        if self.flip_horizontal {
            u = 1.0 - u;
        }

        let nx = ((u * self.source_w as f64).floor() as i32).clamp(0, self.source_w as i32 - 1);
        let ny = ((v * self.source_h as f64).floor() as i32).clamp(0, self.source_h as i32 - 1);
        Some((nx as u16, ny as u16))
    }
}
