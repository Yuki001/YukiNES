//! Pattern-table address lines latched by a rising PPU A13.

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

#[derive(Default)]
pub(crate) struct NametableLatch {
    high: bool,
    lines: u16,
}

impl NametableLatch {
    pub(crate) fn clock(&mut self, addr: u16) {
        let high = addr & 0x2000 != 0;
        if high && !self.high {
            // Latch the name byte's A9 and A0. The subsequent attribute
            // address keeps A13 high and must not replace either line.
            self.lines = (addr & 0x0201) << 3;
        }
        self.high = high;
    }

    pub(crate) fn pattern(&self, addr: u16, mask: u16) -> u16 {
        (addr & !mask) | (self.lines & mask)
    }

    pub(crate) fn upper(&self) -> bool {
        self.lines & 0x1000 != 0
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(b"A13L");
        w.write_u16(self.lines | (u16::from(self.high) << 13));
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>, old_upper: bool) -> EmuResult<()> {
        let bits = if r.consume_prefix(b"A13L") {
            r.read_u16()?
        } else {
            u16::from(old_upper) << 12
        };
        self.high = bits & 0x2000 != 0;
        self.lines = bits & 0x1008;
        Ok(())
    }
}
