//! NES Power Pad, connected to standard port 2.

use super::expansion::MatButtons;
use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Debug, Default)]
pub struct PowerPad {
    buttons: MatButtons,
    low: u8,
    high: u8,
    strobe: bool,
}

impl PowerPad {
    /// Creates a mat, optionally using the mirrored Side B layout.
    pub fn new(side_b: bool) -> Self {
        Self {
            buttons: MatButtons::new(side_b),
            ..Self::default()
        }
    }

    /// Installs the raw 12-button matrix in row-major order.
    pub fn set_buttons(&mut self, buttons: u16) {
        self.buttons.set(buttons);
    }

    /// Latches the button state when strobe falls.
    pub fn write(&mut self, value: u8) {
        let strobe = value & 1 != 0;
        if self.strobe && !strobe {
            self.latch();
        }
        self.strobe = strobe;
    }

    fn latch(&mut self) {
        self.low = self.line([1, 0, 4, 8, 5, 9, 10, 6]);
        self.high = self.line([3, 2, 11, 7]) | 0xF0;
    }

    fn line<const N: usize>(&self, order: [u32; N]) -> u8 {
        order.iter().enumerate().fold(0, |bits, (bit, &button)| {
            bits | (self.buttons.pressed(button) << bit)
        })
    }

    /// Reads serial data on `$4017` D3 and D4.
    pub fn read_4017(&mut self) -> u8 {
        if self.strobe {
            self.latch();
        }
        let value = ((self.high & 1) << 4) | ((self.low & 1) << 3);
        if !self.strobe {
            self.low = (self.low >> 1) | 0x80;
            self.high = (self.high >> 1) | 0x80;
        }
        value
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        self.buttons.save(w);
        w.write_u8(self.low);
        w.write_u8(self.high);
        w.write_bool(self.strobe);
    }

    pub(crate) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        Ok(Self {
            buttons: MatButtons::load(r)?,
            low: r.read_u8()?,
            high: r.read_u8()?,
            strobe: r.read_bool()?,
        })
    }
}
