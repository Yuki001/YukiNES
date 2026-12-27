//! X1-017 internal RAM gates and CPU-cycle IRQ, shared by mappers 82 and 552.

use crate::error::EmuResult;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub(crate) struct X1017Ports {
    enabled: u8,
    last_data: [u8; 5],
    latch: u8,
    control: u8,
    counter: u16,
}

impl X1017Ports {
    pub(crate) fn new() -> Self {
        Self {
            enabled: 0,
            last_data: [0; 5],
            latch: 0,
            control: 0,
            counter: 17,
        }
    }

    fn ram_index(&self, addr: u16) -> Option<usize> {
        // Three independent banks of 2 KiB, 2 KiB and 1 KiB.
        if !(0x6000..=0x73FF).contains(&addr) {
            return None;
        }
        let offset = addr - 0x6000;
        (self.enabled & (1 << (offset >> 11)) != 0).then_some(usize::from(offset))
    }

    pub(crate) fn peek(&self, cart: &CartData, addr: u16) -> u8 {
        let Some(i) = self.ram_index(addr) else {
            // The ASIC pulls down the data lines in disabled banks and gaps.
            return 0;
        };
        // The first address in each 1 KiB page exposes that page's data latch.
        if i & 0x3FF == 0 {
            self.last_data[i >> 10]
        } else {
            cart.wram[i]
        }
    }

    pub(crate) fn read(&mut self, cart: &CartData, addr: u16) -> u8 {
        if let Some(i) = self.ram_index(addr) {
            if i & 0x3FF != 0 {
                self.last_data[i >> 10] = cart.wram[i];
            }
            self.last_data[i >> 10]
        } else {
            0
        }
    }

    pub(crate) fn write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr {
            0x7EF7..=0x7EF9 => {
                let gate = usize::from(addr - 0x7EF7);
                let key = [0xCA, 0x69, 0x84][gate];
                self.enabled = (self.enabled & !(1 << gate)) | (u8::from(value == key) << gate);
            }
            0x7EFD => {
                self.latch = value;
                if !self.counting() {
                    self.counter = self.reload() + 16;
                }
            }
            0x7EFE => {
                self.control = value;
                if !self.counting() {
                    self.counter = self.reload() + 16;
                }
            }
            0x7EFF => self.counter = self.reload(),
            _ => {
                if let Some(i) = self.ram_index(addr) {
                    cart.wram[i] = value;
                    self.last_data[i >> 10] = value;
                }
            }
        }
    }

    fn counting(&self) -> bool {
        self.control & 5 == 1
    }

    // Acknowledging restarts the timer one prescaler period sooner than
    // holding it stopped. The zero latch bypasses the prescaler.
    fn reload(&self) -> u16 {
        if self.latch == 0 {
            1
        } else {
            (u16::from(self.latch) + 1) * 16
        }
    }

    pub(crate) fn tick(&mut self) {
        if self.counting() {
            self.counter = self.counter.saturating_sub(1);
        } else {
            self.counter = self.reload() + 16;
        }
    }

    pub(crate) fn irq_line(&self) -> bool {
        self.control & 2 != 0 && self.counter == 0
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(b"X117");
        w.write_u8(self.enabled);
        w.write_u8(self.latch);
        w.write_u8(self.control);
        w.write_u16(self.counter);
        w.write_bytes(&self.last_data);
    }

    pub(crate) fn load(&mut self, cart: &CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        if r.consume_prefix(b"X117") {
            self.enabled = r.read_u8()? & 7;
            self.latch = r.read_u8()?;
            self.control = r.read_u8()?;
            self.counter = r.read_u16()?;
            r.read_into(&mut self.last_data)?;
        } else {
            // Old states exposed all RAM and had no running timer.
            *self = Self::new();
            self.enabled = 7;
            self.last_data = std::array::from_fn(|page| cart.wram[page << 10]);
        }
        Ok(())
    }
}
