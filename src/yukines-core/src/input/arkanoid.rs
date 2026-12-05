//! Arkanoid paddle (Vaus) controller.
//! `src/core/input/arkanoid.c` (GPLv2, Fabio Cavallo).
//!
//! The paddle position is sampled on the falling edge of the `$4016`/`$4017`
//! strobe and latched as `~x`. Reads shift the data out on bit 4 and report the
//! button on bit 3. Paddle x range: 98..242.

const START_X: i32 = 98;
const STOP_X: i32 = 242;

/// One Arkanoid paddle.
#[derive(Clone, Debug)]
pub struct Arkanoid {
    /// Aim point in NES pixel coordinates (0-255), fed by the UI.
    pub aim_x: i32,
    /// Paddle button currently pressed.
    pub button: bool,
    rdx: u8,
    prev_strobe: bool,
}

impl Default for Arkanoid {
    fn default() -> Self {
        Arkanoid {
            aim_x: 0,
            button: false,
            rdx: (-START_X) as u8,
            prev_strobe: false,
        }
    }
}

impl Arkanoid {
    /// Creates a paddle with an initial aim point.
    pub fn new(aim_x: i32, button: bool) -> Self {
        Arkanoid {
            aim_x,
            button,
            ..Arkanoid::default()
        }
    }

    /// Called on every `$4016` write; latches on the falling edge of bit 0.
    pub fn write_strobe(&mut self, value: u8) {
        if self.prev_strobe && (value & 0x01) == 0 {
            let ratio = (STOP_X - START_X) as f32 / STOP_X as f32;
            let x = (START_X + (self.aim_x as f32 * ratio) as i32).clamp(START_X, STOP_X);
            self.rdx = !(x as u8);
        }
        self.prev_strobe = (value & 0x01) != 0;
    }

    /// Reads the shifted paddle value.
    pub fn read(&mut self, open_bus: u8) -> u8 {
        let value = (open_bus & 0xE7) | ((self.rdx & 0x80) >> 3) | if self.button { 0x08 } else { 0 };
        self.rdx <<= 1;
        value
    }
}
