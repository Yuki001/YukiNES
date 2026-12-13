//! Mapper 14 — Huang-2 hybrid (MMC3 / VRC2 switchable at `$A131`).
//!
//! The board powers up in VRC2
//! mode (`$A131` bit 1 clear) and switches to MMC3 semantics once bit 1 is set;
//! both register files stay resident, and the MMC3 A12 scanline counter only
//! advances while MMC3 mode is selected.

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

/// Mapper 14.
pub struct Mapper014 {
    mmc3_regs: [u8; 8],
    vrc_chr: [u16; 8],
    vrc_prg: [u8; 2],
    mmc3_cmd: u8,
    vrc_mirr: u8,
    reg: u8,
    irq_latch: u8,
    irq_count: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq_asserted: bool,
    ppu_cycle: i64,
    last_a12: i64,
}

impl Mapper014 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper014 {
        let mut chr = [0u16; 8];
        for (i, slot) in chr.iter_mut().enumerate() {
            *slot = i as u16;
        }
        Mapper014 {
            mmc3_regs: [0; 8],
            vrc_chr: chr,
            vrc_prg: [0; 2],
            mmc3_cmd: 0,
            vrc_mirr: 0,
            reg: 0,
            irq_latch: 0,
            irq_count: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_asserted: false,
            ppu_cycle: 0,
            last_a12: -16,
        }
    }

    fn is_mmc3(&self) -> bool {
        (self.reg & 2) != 0
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let prg_banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if self.is_mmc3() {
            if addr < 0xA000 {
                if (self.mmc3_cmd & 0x40) == 0 {
                    i32::from(self.mmc3_regs[6])
                } else {
                    prg_banks8 - 2
                }
            } else if addr < 0xC000 {
                i32::from(self.mmc3_regs[7])
            } else if addr < 0xE000 {
                if (self.mmc3_cmd & 0x40) == 0 {
                    prg_banks8 - 2
                } else {
                    i32::from(self.mmc3_regs[6])
                }
            } else {
                prg_banks8 - 1
            }
        } else if addr < 0xA000 {
            i32::from(self.vrc_prg[0])
        } else if addr < 0xC000 {
            i32::from(self.vrc_prg[1])
        } else if addr < 0xE000 {
            prg_banks8 - 2
        } else {
            prg_banks8 - 1
        };
        let index = (bank.rem_euclid(prg_banks8) * 8192) as usize | usize::from(addr & 0x1FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let addr = addr & 0x1FFF;
        let chr_banks1 = i32::max(1, cart.chr.len() as i32 / 1024);
        let mut bank;
        if self.is_mmc3() {
            let slot = i32::from(addr >> 10);
            let cbase = if (self.mmc3_cmd & 0x80) != 0 { 0x1000 } else { 0 };
            let phys = cbase ^ (slot * 0x400);
            if phys < 0x1000 {
                let reg = ((phys >> 11) & 1) as usize;
                bank = (i32::from(self.mmc3_regs[reg]) & !1) + ((phys >> 10) & 1);
            } else {
                bank = i32::from(self.mmc3_regs[(2 + ((phys - 0x1000) >> 10)) as usize]);
            }
            let chr_slot = phys >> 10;
            let shift = if (chr_slot & 4) == 0 {
                5
            } else if (chr_slot & 2) == 0 {
                3
            } else {
                1
            };
            bank |= (i32::from(self.reg) << shift) & 0x100;
        } else {
            let chr_slot = i32::from(addr >> 10);
            bank = i32::from(self.vrc_chr[addr as usize >> 10]);
            let shift = if (chr_slot & 4) == 0 {
                5
            } else if (chr_slot & 2) == 0 {
                3
            } else {
                1
            };
            bank |= (i32::from(self.reg) << shift) & 0x100;
        }
        let index = (bank.rem_euclid(chr_banks1) * 1024) as usize | usize::from(addr & 0x3FF);
        cart.chr.get(index).copied().unwrap_or(0)
    }
}

impl Mapper for Mapper014 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn irq_line(&self) -> bool {
        (self.reg & 2) != 0 && self.irq_asserted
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
        if addr == 0xA131 {
            self.reg = value;
            return;
        }
        if addr < 0x8000 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        if self.is_mmc3() {
            match addr & 0xE001 {
                0x8000 => self.mmc3_cmd = value,
                0x8001 => self.mmc3_regs[(self.mmc3_cmd & 7) as usize] = value,
                0xA000 => cart.mirroring = mirror_from_bit((value & 1) != 0),
                0xC000 => self.irq_latch = value,
                0xC001 => self.irq_reload = true,
                0xE000 => {
                    self.irq_asserted = false;
                    self.irq_enabled = false;
                }
                0xE001 => self.irq_enabled = true,
                _ => {}
            }
        } else {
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
                        self.vrc_chr[index] =
                            (self.vrc_chr[index] & 0x0F) | (u16::from(value) << 4);
                    } else {
                        self.vrc_chr[index] = (self.vrc_chr[index] & !0x0F) | u16::from(value & 0x0F);
                    }
                }
                _ => {}
            }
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
        if !self.is_mmc3() {
            return;
        }
        self.ppu_cycle += 1;
        if (addr_bus & 0x1000) != 0 {
            if self.ppu_cycle - self.last_a12 >= 16 {
                let count = self.irq_count;
                if count == 0 || self.irq_reload {
                    self.irq_count = self.irq_latch;
                    self.irq_reload = false;
                } else {
                    self.irq_count -= 1;
                }
                if count != 0 && self.irq_count == 0 && self.irq_enabled {
                    self.irq_asserted = true;
                }
            }
            self.last_a12 = self.ppu_cycle;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.mmc3_regs);
        w.write_bytes(&self.vrc_prg);
        for x in self.vrc_chr {
            w.write_u16(x);
        }
        w.write_u8(self.mmc3_cmd);
        w.write_u8(self.vrc_mirr);
        w.write_u8(self.reg);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_count);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
        w.write_i64(self.ppu_cycle);
        w.write_i64(self.last_a12);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.mmc3_regs)?;
        r.read_into(&mut self.vrc_prg)?;
        for x in &mut self.vrc_chr {
            *x = r.read_u16()?;
        }
        self.mmc3_cmd = r.read_u8()?;
        self.vrc_mirr = r.read_u8()?;
        self.reg = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        self.ppu_cycle = r.read_i64()?;
        self.last_a12 = r.read_i64()?;
        Ok(())
    }
}
