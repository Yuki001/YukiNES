//! Mapper 116 — Huang-2 MMC1/MMC3/VRC hybrid (submapper modes).
//!
//! The `$4020-$5FFF` "writeReg"
//! path selects between the resident MMC1, MMC3 and VRC2 register files; each
//! soft reset advances to the next 128 KiB game in the multicart and reruns
//! the power-on register initialisation.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn mirror_from_bit(bit: bool) -> Mirroring {
    if bit {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// Mapper 116.
pub struct Mapper116 {
    mmc1_regs: [u8; 4],
    mmc3_regs: [u8; 8],
    vrc_chr: [u16; 8],
    vrc_prg: [u8; 2],
    mmc1_buffer: u8,
    mmc1_shift: u8,
    mmc3_cmd: u8,
    vrc_mirr: u8,
    reg: u8,
    game: u8,
    irq_latch: u8,
    irq_counter: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq_asserted: bool,
    ppu_cycle: i64,
    last_a12_high_cycle: i64,
    submapper: u8,
}

impl Mapper116 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper116 {
        let mut board = Mapper116 {
            mmc1_regs: [0; 4],
            mmc3_regs: [0; 8],
            vrc_chr: [0; 8],
            vrc_prg: [0; 2],
            mmc1_buffer: 0,
            mmc1_shift: 0,
            mmc3_cmd: 0,
            vrc_mirr: 0,
            reg: 0,
            game: 0,
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_asserted: false,
            ppu_cycle: 0,
            last_a12_high_cycle: -16,
            submapper: cart.submapper,
        };
        board.initialize_asics();
        board
    }

    fn is_mmc1(&self) -> bool {
        (self.reg & 2) != 0
    }

    fn is_mmc3(&self) -> bool {
        (self.reg & 1) != 0
    }

    fn initialize_asics(&mut self) {
        self.mmc1_regs = [0x0C, 0, 0, 0];
        self.mmc1_buffer = 0;
        self.mmc1_shift = 0;

        self.mmc3_regs = [0, 2, 4, 5, 6, 7, 0, 1];
        self.mmc3_cmd = 0;
        self.irq_latch = 0;
        self.irq_counter = 0;
        self.irq_reload = false;
        self.irq_enabled = false;
        self.irq_asserted = false;
        self.ppu_cycle = 0;
        self.last_a12_high_cycle = -16;

        self.vrc_chr = [0xFF, 0xFF, 0xFF, 0xFF, 4, 5, 6, 7];
        self.vrc_prg = [0, 1];
        self.vrc_mirr = 0;
        self.reg = 1;
    }

    fn prg_and(&self) -> i32 {
        if self.submapper == 3 {
            if self.game != 0 {
                0x0F
            } else {
                0x1F
            }
        } else {
            0x3F
        }
    }

    fn prg_or(&self) -> i32 {
        if self.submapper == 3 {
            (i32::from(self.game) << 4) & !self.prg_and()
        } else {
            0
        }
    }

    fn chr_and(&self) -> i32 {
        if self.submapper == 3 {
            if self.game != 0 {
                0x7F
            } else {
                0xFF
            }
        } else {
            0xFF
        }
    }

    fn chr_or(&self) -> i32 {
        if self.submapper == 3 {
            (i32::from(self.game) << 7) & !self.chr_and()
        } else {
            (i32::from(self.reg) << 6) & 0x100
        }
    }

    fn update_mmc1_mirror(&mut self, cart: &mut CartData) {
        cart.mirroring = match self.mmc1_regs[0] & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
    }

    fn update_mmc3_mirror(&mut self, cart: &mut CartData, v: u8) {
        cart.mirroring = mirror_from_bit((v & 1) != 0);
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 16384);
        if self.is_mmc1() {
            let mode = (self.mmc1_regs[0] >> 2) & 3;
            let mut bank = i32::from(self.mmc1_regs[3]);
            if self.submapper == 2 {
                bank >>= 1;
            }
            let prg_and = self.prg_and() >> 1;
            let prg_or = self.prg_or() >> 1;
            let slot = if addr < 0xC000 { 0 } else { 1 };
            let b = match mode {
                0 | 1 => ((((bank & !1) | slot) & prg_and) | prg_or).rem_euclid(prg_banks),
                2 => {
                    if addr < 0xC000 {
                        prg_or.rem_euclid(prg_banks)
                    } else {
                        ((bank & prg_and) | prg_or).rem_euclid(prg_banks)
                    }
                }
                _ => {
                    if addr < 0xC000 {
                        ((bank & prg_and) | prg_or).rem_euclid(prg_banks)
                    } else {
                        (((prg_banks - 1) & prg_and) | prg_or).rem_euclid(prg_banks)
                    }
                }
            };
            return cart
                .prg
                .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if self.is_mmc3() {
            let mut b = if addr < 0xA000 {
                if (self.mmc3_cmd & 0x40) == 0 {
                    i32::from(self.mmc3_regs[6])
                } else {
                    banks8 - 2
                }
            } else if addr < 0xC000 {
                i32::from(self.mmc3_regs[7])
            } else if addr < 0xE000 {
                if (self.mmc3_cmd & 0x40) == 0 {
                    banks8 - 2
                } else {
                    i32::from(self.mmc3_regs[6])
                }
            } else {
                banks8 - 1
            };
            b = (b & self.prg_and()) | self.prg_or();
            b
        } else {
            let mut b = if addr < 0xC000 {
                i32::from(self.vrc_prg[((addr >> 13) & 1) as usize])
            } else if addr < 0xE000 {
                banks8 - 2
            } else {
                banks8 - 1
            };
            b = (b & self.prg_and()) | self.prg_or();
            b
        };
        cart.prg
            .get((bank.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = if self.is_mmc1() {
            let chr_mode = (self.mmc1_regs[0] >> 4) & 1;
            let chr_and = self.chr_and() >> 2;
            let chr_or = self.chr_or() >> 2;
            let cb = if chr_mode == 0 || addr < 0x1000 {
                i32::from(self.mmc1_regs[1])
            } else {
                i32::from(self.mmc1_regs[2])
            };
            let bank4 = if chr_mode == 0 {
                (cb & !1) + i32::from((addr >> 12) & 1)
            } else {
                cb
            };
            let bank4 = (bank4 & chr_and) | chr_or;
            bank4 * 4 + i32::from((addr >> 10) & 3)
        } else if self.is_mmc3() {
            let slot = i32::from(addr >> 10);
            let cbase = if (self.mmc3_cmd & 0x80) != 0 { 0x1000 } else { 0 };
            let phys = cbase ^ (slot * 0x400);
            let b = if phys < 0x1000 {
                let reg = ((phys >> 11) & 1) as usize;
                (i32::from(self.mmc3_regs[reg]) & !1) + ((phys >> 10) & 1)
            } else {
                i32::from(self.mmc3_regs[(2 + ((phys - 0x1000) >> 10)) as usize])
            };
            (b & self.chr_and()) | self.chr_or()
        } else {
            let b = i32::from(self.vrc_chr[(addr >> 10) as usize]);
            (b & self.chr_and()) | self.chr_or()
        };
        cart.chr
            .get((bank.rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }
}

impl Mapper for Mapper116 {
    fn irq_line(&self) -> bool {
        self.is_mmc3() && self.irq_asserted && self.irq_enabled
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.game = 0;
        self.initialize_asics();
        self.update_mmc3_mirror(cart, 0);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.game = self.game.wrapping_add(1);
        if self.game == 1 {
            self.game += 1; // the first game is twice as large
        }
        let games = cart.prg.len() as i32 / (128 * 1024);
        if i32::from(self.game) >= games {
            self.game = 0;
        }
        self.initialize_asics();
        self.update_mmc3_mirror(cart, 0);
    }

    // writeReg at $4020-$5FFF: bit 8 selects the mode register
    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (addr & 0x100) == 0 {
            return;
        }
        let previous = self.reg;
        self.reg = value;
        if ((previous ^ value) & 3) != 0
            && (value & 2) != 0
            && (previous & 2) == 0
            && self.submapper != 1
        {
            self.mmc1_regs[0] |= 0x0C;
            self.mmc1_buffer = 0;
            self.mmc1_shift = 0;
            self.irq_asserted = false;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        if self.is_mmc1() {
            if (value & 0x80) != 0 {
                self.mmc1_buffer = 0;
                self.mmc1_shift = 0;
                self.mmc1_regs[0] |= 0x0C;
                self.update_mmc1_mirror(cart);
                return;
            }
            self.mmc1_buffer |= (value & 1) << self.mmc1_shift;
            self.mmc1_shift += 1;
            if self.mmc1_shift == 5 {
                let reg = ((addr >> 13) & 3) as usize;
                self.mmc1_regs[reg] = self.mmc1_buffer;
                self.mmc1_buffer = 0;
                self.mmc1_shift = 0;
                self.update_mmc1_mirror(cart);
            }
            return;
        }
        if self.is_mmc3() {
            match addr & 0xE001 {
                0x8000 => self.mmc3_cmd = value,
                0x8001 => self.mmc3_regs[(self.mmc3_cmd & 7) as usize] = value,
                0xA000 => self.update_mmc3_mirror(cart, value),
                0xC000 => self.irq_latch = value,
                0xC001 => self.irq_reload = true,
                0xE000 => {
                    self.irq_enabled = false;
                    self.irq_asserted = false;
                }
                0xE001 => self.irq_enabled = true,
                _ => {}
            }
            return;
        }
        // VRC2 mode (A0/A1 = 0x01/0x02)
        let a = (addr & 0xF000)
            | (if (addr & 0x01) != 0 { 1 } else { 0 })
            | (if (addr & 0x02) != 0 { 2 } else { 0 });
        match a & 0xF000 {
            0x8000 | 0xA000 => self.vrc_prg[((a >> 13) & 1) as usize] = value,
            0x9000 => {
                if (a & 3) == 0 {
                    self.vrc_mirr = value;
                    cart.mirroring = mirror_from_bit((self.vrc_mirr & 1) != 0);
                }
            }
            0xB000..=0xE000 => {
                let index = (((a - 0xB000) >> 11) | ((a >> 1) & 1)) as usize;
                if (a & 1) != 0 {
                    self.vrc_chr[index] = (self.vrc_chr[index] & 0x0F) | (u16::from(value) << 4);
                } else {
                    self.vrc_chr[index] = (self.vrc_chr[index] & !0x0F) | u16::from(value & 0x0F);
                }
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        self.ppu_cycle += 1;
        if !self.is_mmc3() || (addr_bus & 0x1000) == 0 {
            return;
        }
        if self.ppu_cycle - self.last_a12_high_cycle >= 16 {
            let old = self.irq_counter;
            let reload = self.irq_reload;
            if old == 0 || reload {
                self.irq_counter = self.irq_latch;
                self.irq_reload = false;
            } else {
                self.irq_counter -= 1;
            }
            if self.irq_counter == 0 && (old != 0 || reload) && self.irq_enabled {
                self.irq_asserted = true;
            }
        }
        self.last_a12_high_cycle = self.ppu_cycle;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.mmc1_regs);
        w.write_bytes(&self.mmc3_regs);
        for x in self.vrc_chr {
            w.write_u16(x);
        }
        w.write_bytes(&self.vrc_prg);
        w.write_u8(self.mmc1_buffer);
        w.write_u8(self.mmc1_shift);
        w.write_u8(self.mmc3_cmd);
        w.write_u8(self.vrc_mirr);
        w.write_u8(self.reg);
        w.write_u8(self.game);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_counter);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
        w.write_i64(self.ppu_cycle);
        w.write_i64(self.last_a12_high_cycle);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.mmc1_regs)?;
        r.read_into(&mut self.mmc3_regs)?;
        for x in &mut self.vrc_chr {
            *x = r.read_u16()?;
        }
        r.read_into(&mut self.vrc_prg)?;
        self.mmc1_buffer = r.read_u8()?;
        self.mmc1_shift = r.read_u8()?;
        self.mmc3_cmd = r.read_u8()?;
        self.vrc_mirr = r.read_u8()?;
        self.reg = r.read_u8()?;
        self.game = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        self.ppu_cycle = r.read_i64()?;
        self.last_a12_high_cycle = r.read_i64()?;
        Ok(())
    }
}
