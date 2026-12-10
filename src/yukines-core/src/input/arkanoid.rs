//! Arkanoid paddle (Vaus) controller.
//! `src/core/input/arkanoid.c` (GPLv2, Fabio Cavallo).
//!
//! The paddle position is sampled on the falling edge of the `$4016`/`$4017`
//! strobe and latched as `~x`. Reads shift the data out on bit 4 and report the
//! button on bit 3. Paddle x range: 98..242.

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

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

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_i32(self.aim_x);
        w.write_bool(self.button);
        w.write_u8(self.rdx);
        w.write_bool(self.prev_strobe);
    }

    pub(crate) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        Ok(Self {
            aim_x: r.read_i32()?,
            button: r.read_bool()?,
            rdx: r.read_u8()?,
            prev_strobe: r.read_bool()?,
        })
    }
}

/// Famicom expansion Vaus with a 9-bit conversion, most significant bit first.
#[derive(Clone, Debug)]
pub(crate) struct FamicomArkanoid {
    pub(crate) aim_x: i32,
    pub(crate) button: bool,
    serial: u8,
    tail: u8,
}

impl Default for FamicomArkanoid {
    fn default() -> Self {
        Self {
            aim_x: 128,
            button: false,
            serial: 0,
            tail: 1,
        }
    }
}

impl FamicomArkanoid {
    pub(crate) fn latch(&mut self) {
        let position = 156 + self.aim_x.clamp(0, 255) * (484 - 156) / 255;
        self.serial = !(position >> 1) as u8;
        // The converter's low bit is wired into the shift register's input.
        self.tail = (!position & 1) as u8;
    }

    pub(crate) fn read(&mut self) -> u8 {
        let bit = self.serial >> 7;
        self.serial = (self.serial << 1) | self.tail;
        bit
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_i32(self.aim_x);
        w.write_bool(self.button);
        w.write_u8(self.serial);
        w.write_u8(self.tail);
    }

    pub(crate) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        Ok(Self {
            aim_x: r.read_i32()?,
            button: r.read_bool()?,
            serial: r.read_u8()?,
            tail: r.read_u8()? & 1,
        })
    }
}
