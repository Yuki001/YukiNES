//! CPU register decoders for the board selected by $5006/$5007.
use super::{timer::Timer, Coolgirl, EmuResult, Mapper342, StateReader, StateWriter};

#[derive(Default)]
pub(super) struct Inner {
    pub timer: Timer,
    pub upper_latch: bool,
    pub rendering: bool,
    serial: u8,
    serial_bits: u8,
    index: u8,
    product: [u8; 2],
    protection: [u8; 6],
}

impl Inner {
    pub fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.timer.control);
        w.write_u16(self.timer.latch);
        w.write_u16(self.timer.count);
        w.write_u16(self.timer.divider);
        w.write_bool(self.timer.toggle);
        w.write_bool(self.upper_latch);
        w.write_bool(self.rendering);
        w.write_u8(self.serial);
        w.write_u8(self.serial_bits);
        w.write_u8(self.index);
        w.write_bytes(&self.product);
        w.write_bytes(&self.protection);
    }
    pub fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let mut inner = Self {
            timer: Timer {
                control: r.read_u8()?,
                latch: r.read_u16()?,
                count: r.read_u16()?,
                divider: r.read_u16()?,
                toggle: r.read_bool()?,
            },
            upper_latch: r.read_bool()?,
            rendering: r.read_bool()?,
            serial: r.read_u8()?,
            serial_bits: r.read_u8()? % 5,
            index: r.read_u8()?,
            ..Self::default()
        };
        r.read_into(&mut inner.product)?;
        r.read_into(&mut inner.protection)?;
        Ok(inner)
    }
    pub fn read(&self, g: &Coolgirl, a: u16, bus: u8, irq: bool) -> u8 {
        let p = self.protection;
        match g.mapper {
            0 if a >= 0x5000 => 0,
            6 if a & 0x7700 == 0x5100 => p[0] | p[1] | p[2] | !p[3],
            6 if a & 0x7700 == 0x5500 => {
                if p[5] & 1 != 0 {
                    p[2]
                } else {
                    p[1]
                }
            }
            0x0d if matches!(a, 0x5800 | 0x5801) => (u16::from(self.product[0])
                * u16::from(self.product[1]))
            .to_le_bytes()[usize::from(a & 1)],
            0x0f if a == 0x5204 => u8::from(irq) << 7 | u8::from(self.rendering) << 6,
            0x1d if a & 0xe100 == 0x4100 => (g.prg[0] & 12) << 2,
            0x23 if a >= 0x5000 => g.flags & 3,
            _ => bus,
        }
    }
}

fn nibble(reg: &mut u16, n: usize, v: u8) {
    let shift = n * 4;
    *reg = (*reg & !(15 << shift)) | (u16::from(v & 15) << shift);
}
fn byte(reg: &mut u16, high: bool, v: u8) {
    let mut bytes = reg.to_le_bytes();
    bytes[usize::from(high)] = v;
    *reg = u16::from_le_bytes(bytes);
}

impl Mapper342 {
    pub(super) fn write_low_register(&mut self, a: u16, v: u8) {
        let g = &mut self.cg;
        let x = &mut self.inner;
        let d = u16::from(v);
        match g.mapper {
            6 if a & 0x7000 == 0x5000 => {
                let p = &mut x.protection;
                match a {
                    0x5101 => {
                        if p[4] != 0 && v == 0 {
                            p[5] ^= 1;
                        }
                        p[4] = v;
                    }
                    0x5100 if v == 6 => {
                        g.prg_mode &= !1;
                        g.prg[1] = 12;
                    }
                    _ => match (a >> 8) & 3 {
                        0 => {
                            g.prg_mode |= 1;
                            g.prg[0] = (g.prg[0] & 0xc3) | ((v & 15) << 2);
                            g.chr_mode = v >> 7;
                            p[1] = v;
                        }
                        1 => p[3] = v,
                        2 => {
                            g.prg_mode |= 1;
                            g.prg[0] = (g.prg[0] & 63) | (v << 6);
                            p[0] = v;
                        }
                        _ => p[2] = v,
                    },
                }
            }
            0x0c if a >= 0x6000 => g.chr[0] = ((d & 1) << 4) | ((d & 2) << 2),
            0x0d if matches!(a, 0x5800 | 0x5801) => x.product[usize::from(a & 1)] = v,
            0x0f => match a {
                0x5105 => {
                    g.four_screen = v == 255;
                    g.mirroring = [2, 0, 1, 3][usize::from((v >> 2 & 1) | (v >> 3 & 2))];
                }
                0x5115 => {
                    g.prg[0] = v & 30;
                    g.prg[1] = v & 30 | 1;
                }
                0x5116 | 0x5117 => g.prg[usize::from(a & 3)] = v & 31,
                0x5120..=0x5123 => g.chr[usize::from(a & 3)] = d,
                0x5128..=0x512b => g.chr[4 + usize::from(a & 3)] = d,
                0x5203 => {
                    x.timer.latch = d;
                    self.core.irq_asserted = false;
                }
                0x5204 => {
                    x.timer.control = v >> 7;
                    self.core.irq_asserted = false;
                }
                _ => {}
            },
            0x1b if a & 0x6100 == 0x4100 => {
                g.chr[0] = (d & 7) << 3;
                g.prg[0] = (v & 8) >> 1;
            }
            0x1c if a & 0x6100 == 0x4100 => {
                g.chr[0] = (d & 3) << 3;
                g.prg[0] = v & 4;
            }
            0x1f if a >= 0x6000 => {
                g.chr[0] = (d & 7) << 2;
                g.chr[4] = 16 | ((d & 0x30) >> 2);
            }
            0x20 if a >= 0x7000 => {
                g.prg[0] = (v & 3) << 2;
                g.chr[0] = (d & 12) << 1;
            }
            _ => {}
        }
    }

    fn mmc1(&mut self, a: u16, v: u8) {
        let g = &mut self.cg;
        let x = &mut self.inner;
        if v & 128 != 0 {
            x.serial = 0;
            x.serial_bits = 0;
            g.prg_mode = 0;
            g.prg[2] |= 30;
            return;
        }
        x.serial |= (v & 1) << x.serial_bits;
        x.serial_bits += 1;
        if x.serial_bits != 5 {
            return;
        }
        x.serial_bits = 0;
        let data = std::mem::take(&mut x.serial);
        match (a >> 13) & 3 {
            0 => {
                match (data >> 2) & 3 {
                    3 => {
                        g.prg_mode = 0;
                        g.prg[2] |= 30;
                    }
                    2 => {
                        g.prg_mode = 1;
                        g.prg[2] &= !30;
                    }
                    _ => g.prg_mode = 7,
                }
                g.chr_mode = (data & 16) >> 2;
                g.mirroring = (data & 3) ^ 2;
            }
            1 => {
                g.chr[0] = u16::from(data) << 2;
                if g.flags & 1 != 0 {
                    g.sram_page = 3 ^ ((data >> 3) & 1);
                }
                for slot in [0, 2] {
                    g.prg[slot] = (g.prg[slot] & !32) | ((data & 16) << 1);
                }
            }
            2 => g.chr[4] = u16::from(data) << 2,
            _ => {
                g.prg[0] = (g.prg[0] & !30) | ((data & 15) << 1);
                g.sram_enabled = data & 16 == 0;
            }
        }
    }

    pub(super) fn write_high_register(&mut self, a: u16, v: u8) {
        let g = &mut self.cg;
        let x = &mut self.inner;
        let t = &mut x.timer;
        let irq = &mut self.core.irq_asserted;
        let d = u16::from(v);
        let page = usize::from((a >> 12) & 7);
        let i = usize::from(a & 7);
        let j = i & 3;
        match g.mapper {
            3 => {
                g.prg[0] = (v & 7) << 1;
                g.chr[0] = (d >> 4) << 3;
                g.mirroring = ((v >> 3) & 1) ^ 1;
            }
            4 => {
                g.prg[0] = (v & 31) << 1;
                g.mirroring = (v >> 7) ^ 1;
            }
            5 => {
                g.prg[0] = (v & 0x70) >> 3;
                g.can_write_chr = v & 1 != 0;
            }
            7 => match page * 4 + j {
                n @ 0..=5 => {
                    let mut bank = u16::from(g.prg[n / 2]);
                    nibble(&mut bank, n & 1, v);
                    g.prg[n / 2] = bank as u8;
                }
                n @ 8..=23 => nibble(&mut g.chr[n / 2 - 4], n & 1, v),
                24..=27 => nibble(&mut t.latch, j, v),
                28 => {
                    t.count = t.latch;
                    *irq = false;
                }
                29 => {
                    t.control = v & 15;
                    *irq = false;
                }
                30 => g.mirroring = [1, 0, 2, 3][usize::from(v & 3)],
                _ => {}
            },
            9 => {
                g.prg[0] = ((a & 0x780) >> 5) as u8;
                g.chr[0] = ((a & 7) << 5) | ((d & 3) << 3);
                g.mirroring = ((a >> 13) & 1) as u8;
            }
            0x0a => {
                g.prg[0] = (v & 3) << 2;
                g.chr[0] = (d >> 4) << 3;
            }
            0x0d => match page {
                0 => g.prg[j] = v & 63,
                1 => g.chr[i] = d,
                4 => match i {
                    0 | 2 | 3 => {
                        self.core.irq_enabled = i == 3 || (i == 0 && v & 1 != 0);
                        if !self.core.irq_enabled {
                            *irq = false;
                        }
                    }
                    5 => {
                        self.core.irq_latch = v ^ x.index;
                        self.core.irq_reload = true;
                    }
                    6 => x.index = v,
                    _ => {}
                },
                5 if j == 1 => g.mirroring = v & 3,
                _ => {}
            },
            0x0e => match (page, i) {
                (0 | 2 | 4, 0) => g.prg[page / 2] = v & 63,
                (1, 1) => g.mirroring = v >> 7,
                (1, 3) => {
                    t.control = v >> 7;
                    *irq = false;
                }
                (1, 4) => {
                    t.count = t.latch;
                    *irq = false;
                }
                (1, 5 | 6) => byte(&mut t.latch, i == 5, v),
                (3, _) => g.chr[i] = d,
                _ => {}
            },
            0x10 => self.mmc1(a, v),
            0x11 => match page {
                2 => g.prg[0] = (v & 15) << (g.flags & 1),
                3..=6 => g.chr[[0, 1, 4, 5][page - 3]] = (d & 31) << 2,
                7 => g.mirroring = v & 1,
                _ => {}
            },
            0x12 | 0x1e => {
                g.chr[0] = (d & 15) << 3;
                g.prg[0] = v >> 4 << 1;
                if g.mapper == 0x12 && g.flags & 1 != 0 {
                    g.prg[0] &= 15;
                    g.mirroring = 2 | (v >> 7);
                }
            }
            0x13 => match page {
                0..=3 => nibble(&mut t.latch, page, v),
                4 => t.vrc_control(v, irq),
                5 => t.vrc_ack(irq),
                7 => g.prg[0] = (v & 7) << 1,
                _ => {}
            },
            0x15 => match page / 2 {
                0 => x.index = v & 7,
                1 => match usize::from(x.index & 7) {
                    n @ 0..=1 => g.prg[n] = v & 63,
                    n => g.chr[[0, 2, 4, 5, 6, 7][n - 2]] = d,
                },
                3 => g.mirroring = v & 1,
                _ => {}
            },
            0x16 => match page / 2 * 4 + j {
                0 => {
                    g.prg[0] = v & 63;
                    if g.flags & 1 == 0 {
                        g.mirroring = (v >> 6) & 1;
                    }
                }
                1 => g.prg[1] = v & 63,
                2 | 3 => g.chr[(j - 2) * 2] = d << 1,
                4..=7 => g.chr[4 + j] = d,
                8 => self.core.irq_latch = !v,
                9 => self.core.irq_reload = true,
                10 => self.core.irq_enabled = true,
                11 => {
                    self.core.irq_enabled = false;
                    *irq = false;
                }
                12 if g.flags & 1 != 0 => g.mirroring = (v >> 6) & 1,
                _ => {}
            },
            0x17 => match (page & 4) | j {
                0 => g.chr[0] = (d & 31) << 3,
                4 => g.prg_bank_6000 = v & 15,
                5 => g.mirroring = (v >> 3) & 1,
                6 => {
                    t.control = v & 2;
                    if t.control == 0 {
                        t.count = 0;
                        *irq = false;
                    }
                }
                _ => {}
            },
            0x18 => {
                // A0/A1 may be wired to any even/odd pair of the low byte.
                let even = usize::from(a & 0x55 != 0);
                let odd = usize::from(a & 0xaa != 0);
                let sub = if g.flags & 1 == 0 {
                    odd * 2 + even
                } else {
                    even * 2 + odd
                };
                match page {
                    0 | 2 => g.prg[page / 2] = v & 31,
                    1 if sub < 2 => {
                        if v != 255 {
                            g.mirroring = v & 3;
                        }
                    }
                    1 => g.prg_mode = 4 | ((v >> 1) & 1),
                    3..=6 => nibble(&mut g.chr[(page - 3) * 2 + sub / 2], sub & 1, v),
                    _ => match sub {
                        0 | 1 => nibble(&mut t.latch, sub, v),
                        2 => t.vrc_control(v, irq),
                        _ => t.vrc_ack(irq),
                    },
                }
            }
            0x19 => match page / 2 {
                0 => x.index = v & 15,
                1 => match usize::from(x.index & 15) {
                    n @ 0..=7 => g.chr[n] = d,
                    8 => {
                        g.sram_enabled = v & 128 != 0;
                        g.map_rom_on_6000 = v & 64 == 0;
                        g.prg_bank_6000 = v & 63;
                    }
                    n @ 9..=11 => g.prg[n - 9] = v & 63,
                    12 => g.mirroring = v & 3,
                    13 => {
                        t.control = v;
                        *irq = false;
                    }
                    n => byte(&mut t.count, n == 15, v),
                },
                _ => {}
            },
            0x1a => match page {
                0 | 2 => g.prg[page / 2] = v & 63,
                1 => {
                    g.prg_mode = 4 | ((v >> 1) & 1);
                    g.mirroring = v & 1;
                }
                3 => g.chr[i] = d,
                _ => {}
            },
            0x1d if a < 0xfffe => {
                g.prg[0] = (v >> 4) << 2;
                g.chr[0] = (d & 15) << 3;
            }
            0x22 => match page {
                0 | 2 | 4 => g.prg[page / 2] = v & 15,
                1 => {
                    g.mirroring = v & 1;
                    g.chr[0] = (g.chr[0] & 63) | ((d & 2) << 5);
                    g.chr[4] = (g.chr[4] & 63) | ((d & 4) << 4);
                }
                6 | 7 => {
                    let bank = &mut g.chr[(page - 6) * 4];
                    *bank = (*bank & 64) | ((d & 15) << 2);
                }
                _ => {}
            },
            0x23 => match (a >> 8) & 3 {
                1 => {
                    g.mirroring = v & 3;
                    t.toggle = v & 128 != 0;
                }
                2 => {
                    byte(&mut t.count, i & 1 != 0, v);
                    if i & 1 == 0 {
                        *irq = false;
                    } else {
                        t.control = u8::from(t.toggle);
                    }
                }
                3 if a & 16 == 0 => {
                    if j == 3 {
                        g.prg_bank_6000 = v;
                    } else {
                        g.prg[j] = v;
                    }
                }
                3 if g.flags & 4 == 0 => g.chr[i] = d,
                3 if matches!(i, 0 | 1 | 6 | 7) => {
                    g.chr[if i < 2 { 2 * i } else { 2 * i - 8 }] = d << 1
                }
                _ => {}
            },
            0x24 if a & 0x800 == 0 => *irq = false,
            0x24 => match page {
                0..=3 => g.chr[page * 2] = (d & 63) << 1,
                4 => {
                    t.toggle = !t.toggle;
                    byte(&mut t.count, t.toggle, v);
                }
                5 => {
                    t.toggle = false;
                    t.control = v & 16;
                }
                6 => g.mirroring = v & 3,
                _ => g.prg[0] = (v & 15) << 1,
            },
            0x25 => {
                g.prg[0] = (v & 0x70) >> 3;
                g.chr[0] = ((d & 128) >> 1) | ((d & 7) << 3);
                g.mirroring = 2 | ((v >> 3) & 1);
            }
            _ => {}
        }
    }
}
