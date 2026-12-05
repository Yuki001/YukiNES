//! Zapper light gun (port 2, `$4017`): D3 = trigger (0 = pulled),
//! D4 = light sense (0 = detected).
//!
//! Light is evaluated against the pixels already rendered this frame at the aim
//! point (games flash a bright target for a few frames and poll `$4017`
//! meanwhile). The Zapper holds no reference to the PPU: the caller passes the
//! current scanline plus the framebuffer.

/// Zapper light gun state.
#[derive(Clone, Debug, Default)]
pub struct Zapper {
    /// Aim point in NES pixel coordinates (0-255, 0-239).
    pub aim_x: i32,
    pub aim_y: i32,
    /// Trigger currently pulled.
    pub trigger: bool,
}

impl Zapper {
    /// Creates a Zapper at the given aim point.
    pub fn new(aim_x: i32, aim_y: i32, trigger: bool) -> Self {
        Zapper {
            aim_x,
            aim_y,
            trigger,
        }
    }

    /// Reads `$4017`.
    pub fn read(&self, open_bus: u8, scanline: i32, framebuffer: &[u32]) -> u8 {
        let light = self.light_detected(scanline, framebuffer);
        (open_bus & 0xE0) | if self.trigger { 0 } else { 0x08 } | if light { 0 } else { 0x10 }
    }

    /// True when a bright pixel is under the aim point this frame.
    pub fn light_detected(&self, scanline: i32, framebuffer: &[u32]) -> bool {
        // the aim point must have been rendered already this frame
        if !(0..=239).contains(&self.aim_y) || !(0..=255).contains(&self.aim_x) {
            return false;
        }
        if self.aim_y >= scanline {
            return false;
        }

        // check a small window around the aim point for a bright pixel
        for dy in -2..=2 {
            let y = self.aim_y + dy;
            if !(0..=239).contains(&y) {
                continue;
            }
            for dx in -2..=2 {
                let x = self.aim_x + dx;
                if !(0..=255).contains(&x) {
                    continue;
                }
                let index = (y * 256 + x) as usize;
                let argb = framebuffer.get(index).copied().unwrap_or(0);
                let lum = ((argb >> 16) & 0xFF) + ((argb >> 8) & 0xFF) + (argb & 0xFF);
                if lum > 300 {
                    return true; // bright target (white-ish)
                }
            }
        }
        false
    }
}
