//! CPU-clocked IRQ circuits. Only one inner board is active at a time.
#[derive(Default)]
pub(super) struct Timer {
    pub control: u8,
    pub latch: u16,
    pub count: u16,
    pub divider: u16,
    pub toggle: bool,
}

impl Timer {
    pub fn vrc_control(&mut self, v: u8, irq: &mut bool) {
        self.control = v & 7;
        if v & 2 != 0 {
            self.count = self.latch;
            self.divider = 0;
        }
        *irq = false;
    }
    pub fn vrc_ack(&mut self, irq: &mut bool) {
        self.control = (self.control & !2) | ((self.control & 1) << 1);
        *irq = false;
    }
    pub fn tick(&mut self, mapper: u8, irq: &mut bool) {
        let c = self.control;
        match mapper {
            // SS88006 stops the borrow chain at a configurable nibble.
            0x07 if c & 1 != 0 => {
                let mask = if c & 8 != 0 {
                    15
                } else if c & 4 != 0 {
                    255
                } else if c & 2 != 0 {
                    4095
                } else {
                    65535
                };
                *irq |= self.count & mask == 0;
                self.count = (self.count & !mask) | (self.count.wrapping_sub(1) & mask);
            }
            0x0e if c != 0 && self.count != 0 => {
                self.count -= 1;
                *irq |= self.count == 0;
            }
            0x13 | 0x18 if c & 2 != 0 => {
                if mapper == 0x18 && c & 4 == 0 {
                    self.divider = self.divider.wrapping_add(3);
                    if self.divider < 341 {
                        return;
                    }
                    self.divider -= 341;
                }
                let mask = if mapper == 0x18 || c & 4 != 0 {
                    255
                } else {
                    65535
                };
                if self.count & mask == mask {
                    self.count = self.latch;
                    *irq = true;
                } else {
                    self.count += 1;
                }
            }
            0x17 if c != 0 => {
                self.count = self.count.wrapping_add(1) & 0x7fff;
                *irq = self.count >= 0x6000;
            }
            0x19 if c & 0x80 != 0 => {
                self.count = self.count.wrapping_sub(1);
                *irq |= c & 1 != 0 && self.count == 0xffff;
            }
            0x23 | 0x24 if c != 0 => {
                self.count = self.count.wrapping_sub(1);
                if self.count == 0xffff {
                    *irq = true;
                    if mapper == 0x24 {
                        self.control = 0;
                    }
                }
            }
            _ => {}
        }
    }
}
