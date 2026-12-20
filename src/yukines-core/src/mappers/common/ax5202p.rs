//! A12 qualification and two-stage IRQ reload for AX5202P boards.

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Debug, Default)]
pub(crate) struct Ax5202pIrq {
    filter: u8,
    requested: bool,
    clear_request: bool,
}

impl Ax5202pIrq {
    pub(crate) fn tick(&mut self) {
        self.filter = self.filter.saturating_sub(1);
    }

    pub(crate) fn request(&mut self, counter: &mut u8) {
        *counter |= 0x80;
        self.requested = true;
    }

    /// A high A12 extends the inhibit interval to three CPU clocks. The
    /// reload request crosses into the counter on an unqualified PPU cycle.
    pub(crate) fn clock(
        &mut self,
        addr: u16,
        counter: &mut u8,
        latch: u8,
        reload: &mut bool,
    ) -> bool {
        if self.clear_request {
            self.requested = false;
        }
        let edge = addr & 0x1000 != 0 && self.filter == 0;
        if addr & 0x1000 != 0 {
            self.filter = 3;
        }
        if !edge {
            *reload = self.requested;
            return false;
        }

        let previous = *counter;
        *counter = if *reload || previous == 0 {
            latch
        } else {
            previous - 1
        };
        self.clear_request = *reload;
        previous != 0 && *counter == 0
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(b"AX52");
        w.write_u8(self.filter);
        w.write_bool(self.requested);
        w.write_bool(self.clear_request);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>, reload: bool) -> EmuResult<()> {
        if r.consume_prefix(b"AX52") {
            self.filter = r.read_u8()?.min(3);
            self.requested = r.read_bool()?;
            self.clear_request = r.read_bool()?;
        } else {
            *self = Self {
                requested: reload,
                ..Self::default()
            };
        }
        Ok(())
    }
}
