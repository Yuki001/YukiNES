//! Third-party ASIC models hosted by the NES 2.0 W5B supervisor boards
//! (`446` SMD172B and `468` BlazePro CPLD).
//!
//! The C implementations live in `boards/asic_*.c`; each one keeps its own
//! register file, bank-value callbacks and IRQ counter. Only the state machine
//! is ported here — the window programming (`setprg8`/`setchr1`) belongs to the
//! host boards (`mapper446` / `mapper468`), exactly like the C `sync`
//! callbacks.

/// Which ASIC currently owns `$8000-$FFFF`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asic {
    /// `boards/mmc3.c` (legacy `GenMMC3_*`).
    Mmc3Legacy,
    /// `boards/asic_mmc3.c`.
    Mmc3Asic,
    /// `boards/asic_mmc1.c`.
    Mmc1,
    /// `boards/asic_latch.c` (NROM/UNROM/CNROM/GNROM latches).
    Latch,
    /// `boards/asic_vrc2and4.c` in VRC2 mode.
    Vrc2,
    /// `boards/asic_vrc2and4.c` in VRC4 mode.
    Vrc4,
    /// `boards/asic_vrc6.c`.
    Vrc6,
    /// `boards/asic_vrc7.c`.
    Vrc7,
    /// `boards/asic_vrc1.c`.
    Vrc1,
    /// `boards/asic_vrc3.c`.
    Vrc3,
    /// `boards/asic_fme7.c`.
    Fme7,
    /// `boards/asic_h3001.c`.
    H3001,
    /// `boards/asic_tc3294.c` (MMC3 core plus a four-write outer latch).
    Tc3294,
    /// Board-private decoder (`IF12`, `LF36`, Nanjing, supervisor).
    Custom,
    /// Supervisor flash-ROM window.
    Flash,
}

/// `boards/asic_mmc3.c`.
#[derive(Clone, Copy, Debug)]
pub struct AsicMmC3 {
    pub index: u8,
    pub regs: [u8; 8],
    pub mirroring: u8,
    pub wram: u8,
    pub reload_value: u8,
    pub reload_request: bool,
    pub irq_enable: bool,
    pub counter: u8,
    pub irq_asserted: bool,
}

impl AsicMmC3 {
    pub fn new() -> AsicMmC3 {
        let mut state = AsicMmC3 {
            index: 0,
            regs: [0; 8],
            mirroring: 0,
            wram: 0,
            reload_value: 0,
            reload_request: false,
            irq_enable: false,
            counter: 0,
            irq_asserted: false,
        };
        state.clear();
        state
    }

    pub fn clear(&mut self) {
        self.regs = [0, 2, 4, 5, 6, 7, 0, 1];
        self.index = 0;
        self.mirroring = 0;
        self.wram = 0;
        self.reload_value = 0;
        self.reload_request = false;
        self.irq_enable = false;
        self.counter = 0;
        self.irq_asserted = false;
    }

    /// `MMC3_getPRGBank`.
    pub fn prg_bank(&self, bank: u8) -> i32 {
        let mut bank = bank & 3;
        if (self.index & 0x40) != 0 && (bank & 1) == 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | i32::from(bank & 1)
        } else {
            i32::from(self.regs[(6 | (bank & 1)) as usize])
        }
    }

    /// `MMC3_getCHRBank`.
    pub fn chr_bank(&self, bank: u8) -> i32 {
        let mut bank = bank & 7;
        if (self.index & 0x80) != 0 {
            bank ^= 4;
        }
        if (bank & 4) != 0 {
            i32::from(self.regs[(bank - 2) as usize])
        } else {
            (i32::from(self.regs[(bank >> 1) as usize]) & !1) | i32::from(bank & 1)
        }
    }

    /// `MMC3_clockCounter`; `rev_b` is false only for `MMC3_TYPE_NEC`.
    pub fn clock(&mut self, rev_b: bool) {
        let previous = self.counter;
        let reload = self.reload_request;
        if reload || previous == 0 {
            self.counter = self.reload_value;
        } else {
            self.counter = self.counter.wrapping_sub(1);
        }
        if (previous != 0 || rev_b || reload) && self.counter == 0 && self.irq_enable {
            self.irq_asserted = true;
        }
        self.reload_request = false;
    }
}

/// `boards/asic_mmc1.c`.
#[derive(Clone, Copy, Debug)]
pub struct Mmc1 {
    pub reg: [u8; 4],
    pub bits: u8,
    pub shift: u8,
    pub filter: u8,
}

impl Mmc1 {
    pub fn new() -> Mmc1 {
        let mut state = Mmc1 {
            reg: [0; 4],
            bits: 0,
            shift: 0,
            filter: 0,
        };
        state.clear();
        state
    }

    /// `MMC1_clear`: `"Bad News Baseball"` is sensitive to the CHR registers.
    pub fn clear(&mut self) {
        self.reg = [0x0C, 0, 0, 0];
        self.bits = 0;
        self.shift = 0;
        self.filter = 0;
    }

    /// `MMC1_getPRGBank` for `MMC1_TYPE_MMC1B`.
    pub fn prg_bank(&self, bank: u8) -> i32 {
        let result = if (self.reg[0] & 0x08) != 0 {
            if (self.reg[0] & 0x04) != 0 {
                i32::from(self.reg[3]) | (i32::from(bank) * 0xF)
            } else {
                i32::from(self.reg[3]) & (i32::from(bank) * 0xF)
            }
        } else {
            (i32::from(self.reg[3]) & !1) | i32::from(bank)
        };
        result & 0x0F
    }

    /// `MMC1_getCHRBank`.
    pub fn chr_bank(&self, bank: u8) -> i32 {
        if (self.reg[0] & 0x10) != 0 {
            i32::from(self.reg[1 + bank as usize])
        } else {
            (i32::from(self.reg[1]) & !1) | i32::from(bank)
        }
    }

    /// `MMC1_syncMirror` selector.
    pub fn mirroring(&self) -> u8 {
        if (self.reg[0] & 2) != 0 {
            if (self.reg[0] & 1) != 0 {
                0
            } else {
                1
            }
        } else if (self.reg[0] & 1) != 0 {
            3
        } else {
            2
        }
    }

    /// `MMC1_cpuCycle`: a two-cycle write filter.
    pub fn tick(&mut self) {
        if self.filter > 0 {
            self.filter -= 1;
        }
    }
}

/// `boards/asic_latch.c`.
#[derive(Clone, Copy, Debug)]
pub struct Latch {
    pub address: u16,
    pub data: u8,
}

impl Latch {
    pub fn new() -> Latch {
        Latch {
            address: 0,
            data: 0,
        }
    }

    pub fn clear(&mut self) {
        self.address = 0;
        self.data = 0;
    }
}

/// `boards/asic_vrc2and4.c`.
#[derive(Clone, Copy, Debug)]
pub struct Vrc24 {
    pub prg: [u8; 2],
    pub chr: [u16; 8],
    pub mirroring: u8,
    pub misc: u8,
    pub is_vrc4: bool,
    pub pin_a0: u16,
    pub pin_a1: u16,
    pub use_repeat: bool,
    pub latch: u8,
    pub mode: u8,
    pub count: u8,
    pub cycles: i16,
    pub pins: u8,
    pub irq_asserted: bool,
}

impl Vrc24 {
    pub fn new() -> Vrc24 {
        let mut state = Vrc24 {
            prg: [0; 2],
            chr: [0; 8],
            mirroring: 0,
            misc: 1,
            is_vrc4: true,
            pin_a0: 0x05,
            pin_a1: 0x0A,
            use_repeat: true,
            latch: 0,
            mode: 0,
            count: 0,
            cycles: 0,
            pins: 0,
            irq_asserted: false,
        };
        state.clear();
        state
    }

    pub fn configure(&mut self, is_vrc4: bool, a0: u16, a1: u16, use_repeat: bool) {
        self.is_vrc4 = is_vrc4;
        self.pin_a0 = a0;
        self.pin_a1 = a1;
        self.use_repeat = use_repeat;
    }

    pub fn clear(&mut self) {
        self.prg = [0, 0];
        self.chr = [0, 1, 2, 3, 4, 5, 6, 7];
        self.mirroring = 0;
        self.pins = 0;
        self.latch = 0;
        self.mode = 0;
        self.count = 0;
        self.cycles = 0;
        self.misc = 1;
        self.irq_asserted = false;
    }

    /// `VRC24_getPRGBank`.
    pub fn prg_bank(&self, bank: u8) -> i32 {
        let mut bank = bank;
        if (bank & 1) == 0 && (self.misc & 2) != 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | i32::from(bank & 1)
        } else {
            i32::from(self.prg[(bank & 1) as usize])
        }
    }

    /// `VRC24_writeReg` with the chip's own address lines.
    pub fn write(&mut self, addr: u16, value: u8) {
        let mut effective = addr & 0xF000;
        if (addr & self.pin_a0) != 0 {
            effective |= 1;
        }
        if (addr & self.pin_a1) != 0 {
            effective |= 2;
        }
        match effective & 0xF000 {
            0x8000 | 0xA000 => {
                self.prg[((effective >> 13) & 1) as usize] = value;
            }
            0x9000 => {
                if !self.is_vrc4 || (effective & 3) == 0 {
                    self.mirroring = value;
                } else if self.is_vrc4 && (effective & 3) == 2 {
                    self.misc = value;
                }
            }
            0xF000 => {
                if self.is_vrc4 {
                    match effective & 3 {
                        0 => self.latch = (self.latch & 0xF0) | (value & 0x0F),
                        1 => self.latch = (self.latch & 0x0F) | (value << 4),
                        2 => {
                            self.mode = value;
                            if (self.mode & 0x02) != 0 {
                                self.count = self.latch;
                                self.cycles = 341;
                            }
                            self.irq_asserted = false;
                        }
                        _ => {
                            if self.use_repeat {
                                self.mode = (self.mode & !0x02) | ((self.mode << 1) & 0x02);
                            }
                            self.irq_asserted = false;
                        }
                    }
                }
            }
            _ => {
                let index = ((effective.wrapping_sub(0xB000)) >> 11 | (effective >> 1) & 1) as usize;
                let index = index & 7;
                if (effective & 1) != 0 {
                    self.chr[index] = (self.chr[index] & 0x0F) | (u16::from(value) << 4);
                } else {
                    self.chr[index] = (self.chr[index] & !0x0F) | u16::from(value & 0x0F);
                }
            }
        }
    }

    /// `VRC4_cpuCycle`.
    pub fn tick(&mut self) {
        if (self.mode & 0x02) != 0 {
            self.cycles -= 3;
            if (self.mode & 0x04) != 0 || self.cycles <= 0 {
                if (self.mode & 0x04) == 0 {
                    self.cycles += 341;
                }
                self.count = self.count.wrapping_add(1);
                if self.count == 0 {
                    self.count = self.latch;
                    self.irq_asserted = true;
                }
            }
        }
    }

    pub fn mirroring_code(&self) -> u8 {
        if self.is_vrc4 && (self.mirroring & 2) != 0 {
            2 + (self.mirroring & 1)
        } else if (self.mirroring & 1) != 0 {
            0
        } else {
            1
        }
    }
}

/// `boards/asic_vrc6.c`.
#[derive(Clone, Copy, Debug)]
pub struct Vrc6 {
    pub prg: [u8; 2],
    pub chr: [u8; 8],
    pub misc: u8,
    pub latch: u8,
    pub mode: u8,
    pub count: u8,
    pub cycles: i16,
    pub pin_a0: u16,
    pub pin_a1: u16,
    pub irq_asserted: bool,
}

impl Vrc6 {
    pub fn new() -> Vrc6 {
        let mut state = Vrc6 {
            prg: [0; 2],
            chr: [0; 8],
            misc: 0,
            latch: 0,
            mode: 0,
            count: 0,
            cycles: 0,
            pin_a0: 1,
            pin_a1: 2,
            irq_asserted: false,
        };
        state.clear();
        state
    }

    pub fn configure(&mut self, a0: u16, a1: u16) {
        self.pin_a0 = a0;
        self.pin_a1 = a1;
    }

    pub fn clear(&mut self) {
        self.prg = [0, 0xFE];
        self.chr = [0, 1, 2, 3, 4, 5, 6, 7];
        self.misc = 0;
        self.latch = 0;
        self.mode = 0;
        self.count = 0;
        self.cycles = 0;
        self.irq_asserted = false;
    }

    pub fn prg_bank(&self, bank: u8) -> i32 {
        if (bank & 2) != 0 {
            if (bank & 1) != 0 {
                0xFF
            } else {
                i32::from(self.prg[1])
            }
        } else {
            i32::from(self.prg[0]) << 1 | i32::from(bank & 1)
        }
    }

    pub fn chr_bank(&self, bank: u8) -> i32 {
        i32::from(self.chr[(bank & 7) as usize])
    }

    pub fn mirroring_code(&self) -> u8 {
        if (self.misc & 8) != 0 {
            2 + (self.misc >> 2 & 1)
        } else if (self.misc & 4) != 0 {
            0
        } else {
            1
        }
    }

    /// `VRC6_writeReg`.
    pub fn write(&mut self, addr: u16, value: u8) {
        let mut index = 0u16;
        if (addr & self.pin_a0) != 0 {
            index |= 1;
        }
        if (addr & self.pin_a1) != 0 {
            index |= 2;
        }
        match (addr >> 12) & 7 {
            0 | 4 => self.prg[((addr >> 14) & 1) as usize] = value,
            3 => {
                if index == 3 {
                    self.misc = value;
                }
            }
            5 | 6 => {
                let slot = (((addr >> 11) & 4) | index) as usize;
                self.chr[slot & 7] = value;
            }
            7 => match index {
                0 => self.latch = value,
                1 => {
                    self.mode = value;
                    if (self.mode & 0x02) != 0 {
                        self.count = self.latch;
                        self.cycles = 341;
                    }
                    self.irq_asserted = false;
                }
                2 => {
                    self.mode = (self.mode & !0x02) | ((self.mode << 1) & 0x02);
                    self.irq_asserted = false;
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// `VRC6_cpuCycle`.
    pub fn tick(&mut self) {
        if (self.mode & 0x02) != 0 {
            self.cycles -= 3;
            if (self.mode & 0x04) != 0 || self.cycles <= 0 {
                if (self.mode & 0x04) == 0 {
                    self.cycles += 341;
                }
                self.count = self.count.wrapping_add(1);
                if self.count == 0 {
                    self.count = self.latch;
                    self.irq_asserted = true;
                }
            }
        }
    }
}

/// `boards/asic_vrc7.c`.
#[derive(Clone, Copy, Debug)]
pub struct Vrc7 {
    pub prg: [u8; 3],
    pub chr: [u8; 8],
    pub misc: u8,
    pub latch: u8,
    pub mode: u8,
    pub count: u8,
    pub cycles: i16,
    pub pin_a0: u16,
    pub irq_asserted: bool,
}

impl Vrc7 {
    pub fn new() -> Vrc7 {
        let mut state = Vrc7 {
            prg: [0; 3],
            chr: [0; 8],
            misc: 0,
            latch: 0,
            mode: 0,
            count: 0,
            cycles: 0,
            pin_a0: 0x18,
            irq_asserted: false,
        };
        state.clear();
        state
    }

    pub fn configure(&mut self, a0: u16) {
        self.pin_a0 = a0;
    }

    pub fn clear(&mut self) {
        self.prg = [0, 1, 0xFE];
        self.chr = [0, 1, 2, 3, 4, 5, 6, 7];
        self.misc = 0;
        self.latch = 0;
        self.mode = 0;
        self.count = 0;
        self.cycles = 0;
        self.irq_asserted = false;
    }

    pub fn mirroring_code(&self) -> u8 {
        if (self.misc & 2) != 0 {
            2 + (self.misc & 1)
        } else if (self.misc & 1) != 0 {
            0
        } else {
            1
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        let index = u16::from((addr & self.pin_a0) != 0);
        match (addr >> 12) & 7 {
            0 => self.prg[(index & 1) as usize] = value,
            1 => {
                if index == 0 {
                    self.prg[2] = value;
                }
            }
            2..=5 => {
                let slot = (((addr.wrapping_sub(0xA000)) >> 11) & 6 | index) as usize;
                self.chr[slot & 7] = value;
            }
            6 => {
                if index == 0 {
                    self.misc = value;
                } else {
                    self.latch = value;
                }
            }
            _ => {
                if index == 0 {
                    self.mode = value;
                    if (self.mode & 0x02) != 0 {
                        self.count = self.latch;
                        self.cycles = 341;
                    }
                    self.irq_asserted = false;
                } else {
                    self.mode = (self.mode & !0x02) | ((self.mode << 1) & 0x02);
                    self.irq_asserted = false;
                }
            }
        }
    }

    pub fn tick(&mut self) {
        if (self.mode & 0x02) != 0 {
            self.cycles -= 3;
            if (self.mode & 0x04) != 0 || self.cycles <= 0 {
                if (self.mode & 0x04) == 0 {
                    self.cycles += 341;
                }
                self.count = self.count.wrapping_add(1);
                if self.count == 0 {
                    self.count = self.latch;
                    self.irq_asserted = true;
                }
            }
        }
    }
}

/// `boards/asic_vrc1.c`.
#[derive(Clone, Copy, Debug)]
pub struct Vrc1 {
    pub reg: [u8; 8],
}

impl Vrc1 {
    pub fn new() -> Vrc1 {
        let mut state = Vrc1 { reg: [0; 8] };
        state.clear();
        state
    }

    pub fn clear(&mut self) {
        self.reg = [0x00, 0, 2, 0, 0x00, 0, 2, 0];
    }

    pub fn mirroring_code(&self) -> u8 {
        if (self.reg[1] & 1) != 0 {
            0
        } else {
            1
        }
    }
}

/// `boards/asic_vrc3.c`.
#[derive(Clone, Copy, Debug)]
pub struct Vrc3 {
    pub prg: u8,
    pub irq: u8,
    pub count: u16,
    pub reload: u16,
    pub irq_asserted: bool,
}

impl Vrc3 {
    pub fn new() -> Vrc3 {
        Vrc3 {
            prg: 0,
            irq: 0,
            count: 0,
            reload: 0,
            irq_asserted: false,
        }
    }

    pub fn clear(&mut self) {
        self.prg = 0;
        self.irq = 0;
        self.count = 0;
        self.reload = 0;
        self.irq_asserted = false;
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        match (addr >> 12) & 7 {
            0..=3 => {
                let value = u16::from(value & 0x0F);
                let shift = (addr >> 10) & 0xC;
                self.reload = (self.reload & !(0xF << shift)) | (value << shift);
            }
            4 => {
                self.irq = value;
                if (self.irq & 2) != 0 {
                    self.count = self.reload;
                }
            }
            5 => {
                self.irq = (self.irq & !2) | ((self.irq << 1) & 1);
                self.irq_asserted = false;
            }
            7 => self.prg = value,
            _ => {}
        }
    }

    pub fn tick(&mut self) {
        let mask: u16 = if (self.irq & 4) != 0 { 0xFF } else { 0xFFFF };
        let previous = self.count;
        self.count = self.count.wrapping_add(1);
        if (previous & mask) == mask {
            self.count = self.reload;
            self.irq_asserted = true;
        }
    }
}

/// `boards/asic_fme7.c`.
#[derive(Clone, Copy, Debug)]
pub struct Fme7 {
    pub index: u8,
    pub reg: [u8; 16],
    pub irq_asserted: bool,
}

impl Fme7 {
    pub fn new() -> Fme7 {
        Fme7 {
            index: 0,
            reg: [0; 16],
            irq_asserted: false,
        }
    }

    pub fn clear(&mut self) {
        self.index = 0;
        self.reg = [0; 16];
        self.irq_asserted = false;
    }

    pub fn mirroring_code(&self) -> u8 {
        if (self.reg[12] & 2) != 0 {
            2 + (self.reg[12] & 1)
        } else if (self.reg[12] & 1) != 0 {
            0
        } else {
            1
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        if (addr & 0x2000) != 0 {
            self.reg[(self.index & 0xF) as usize] = value;
            if (self.index & 0xF) == 13 {
                self.irq_asserted = false;
            }
        } else {
            self.index = value;
        }
    }

    pub fn tick(&mut self) {
        let counter = u16::from(self.reg[14]) | (u16::from(self.reg[15]) << 8);
        let next = counter.wrapping_sub(1);
        if (self.reg[13] & 0x80) != 0 && next == 0 && (self.reg[13] & 0x01) != 0 {
            self.irq_asserted = true;
        }
        self.reg[14] = next as u8;
        self.reg[15] = (next >> 8) as u8;
    }
}

/// `boards/asic_h3001.c`.
#[derive(Clone, Copy, Debug)]
pub struct H3001 {
    pub prg: [u8; 2],
    pub chr: [u8; 8],
    pub layout: u8,
    pub nt: u8,
    pub irq: u8,
    pub reload: u16,
    pub count: u16,
    pub irq_asserted: bool,
}

impl H3001 {
    pub fn new() -> H3001 {
        let mut state = H3001 {
            prg: [0; 2],
            chr: [0; 8],
            layout: 0,
            nt: 0,
            irq: 0,
            reload: 0,
            count: 0,
            irq_asserted: false,
        };
        state.clear();
        state
    }

    pub fn clear(&mut self) {
        self.prg = [0, 1];
        for (index, value) in self.chr.iter_mut().enumerate() {
            *value = index as u8;
        }
        self.layout = 0;
        self.nt = 0;
        self.irq = 0;
        self.reload = 0;
        self.count = 0;
        self.irq_asserted = false;
    }

    pub fn prg_bank(&self, bank: u8) -> i32 {
        let mut bank = bank;
        if (self.layout & 0x80) != 0 && (bank & 1) == 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | i32::from(bank & 1)
        } else {
            i32::from(self.prg[(bank & 1) as usize])
        }
    }

    pub fn mirroring_code(&self) -> u8 {
        if (self.nt & 0x40) != 0 {
            if (self.nt & 0x80) != 0 {
                3
            } else {
                2
            }
        } else if (self.nt & 0x80) != 0 {
            0
        } else {
            1
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        match (addr >> 12) & 7 {
            0 | 2 => self.prg[((addr >> 13) & 1) as usize] = value,
            1 => match addr & 7 {
                0 => self.layout = value,
                1 => self.nt = value,
                3 => {
                    self.irq = value;
                    self.irq_asserted = false;
                }
                4 => {
                    self.count = self.reload;
                    self.irq_asserted = false;
                }
                5 => self.reload = (self.reload & 0x00FF) | (u16::from(value) << 8),
                6 => self.reload = (self.reload & 0xFF00) | u16::from(value),
                _ => {}
            },
            3 => self.chr[(addr & 7) as usize] = value,
            _ => {}
        }
    }

    pub fn tick(&mut self) {
        if (self.irq & 0x80) != 0 {
            self.count = self.count.wrapping_sub(1);
            if self.count == 0 {
                self.irq_asserted = true;
                self.irq = 0;
            }
        }
    }
}

/// `boards/asic_tc3294.c` outer latch (the MMC3 side is [`AsicMmC3`]).
#[derive(Clone, Copy, Debug)]
pub struct Tc3294 {
    pub index: u8,
    pub reg: [u8; 4],
}

impl Tc3294 {
    pub fn new() -> Tc3294 {
        let mut state = Tc3294 {
            index: 0,
            reg: [0; 4],
        };
        state.clear();
        state
    }

    pub fn clear(&mut self) {
        self.reg = [0x00, 0x00, 0x0F, 0x00];
        self.index = 0;
    }
}

// Each ASIC model boots from its hardware reset state, so `Default` is the
// same as `new`.
impl Default for AsicMmC3 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Mmc1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Latch {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Vrc24 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Vrc6 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Vrc7 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Vrc1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Vrc3 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Fme7 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for H3001 {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for Tc3294 {
    fn default() -> Self {
        Self::new()
    }
}

