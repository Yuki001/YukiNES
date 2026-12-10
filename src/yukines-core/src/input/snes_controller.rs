//! Standard-port SNES gamepad, with a 16-clock report on D0.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Debug, Default)]
pub(super) struct SnesController {
    extra: u8,
    shift: u16,
}

impl SnesController {
    pub(super) fn set_extra(&mut self, buttons: u8) {
        self.extra = buttons & 0x0f;
    }

    pub(super) fn latch(&mut self, pad: u8) {
        self.shift = u16::from(pad) | (u16::from(self.extra) << 8);
    }

    pub(super) fn read(&mut self, strobe: bool, pad: u8) -> u8 {
        if strobe {
            return pad & 1;
        }
        let bit = self.shift as u8 & 1;
        self.shift = (self.shift >> 1) | 0x8000;
        bit
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.extra);
        w.write_u16(self.shift);
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let extra = r.read_u8()?;
        if extra > 0x0f {
            return Err(EmuError::corrupt_state("Invalid SNES controller buttons."));
        }
        Ok(Self {
            extra,
            shift: r.read_u16()?,
        })
    }
}
