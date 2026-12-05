//! Mappers 162 (Waixing FS304) / 163 (Nanjing FC-001).
//!
//! And `boards/163.c`. A 32 KiB
//! PRG bank is selected through `$5000-$57FF`, backed by 8 KiB WRAM; both
//! variants switch the 4 KiB CHR half mid-frame from the `hblank` hook, which
//! this port approximates by sampling the scanline at PPU dot 320.
//!
//! Mapper 163 additionally implements the Nanjing protection feedback bit and
//! the "swap register bits" quirk that excludes register 2 for 1 MiB PRG ROMs.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Which Waixing board variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaixingKind {
    /// Waixing FS304.
    M162,
    /// Nanjing FC-001.
    M163,
}

/// Mappers 162/163: 32 KB PRG bank from `$5000-$57FF`, 8 KB WRAM, mid-frame
/// CHR switch.
pub struct MapperWaixing {
    kind: WaixingKind,
    reg: [u8; 4],
    scanline: i32,
}

impl MapperWaixing {
    /// Creates the board.
    pub fn new(kind: WaixingKind, _cart: &mut CartData) -> MapperWaixing {
        MapperWaixing {
            kind,
            reg: [0; 4],
            scanline: 0,
        }
    }

    fn prg_bank32(&self) -> i32 {
        match self.kind {
            WaixingKind::M162 => {
                let reg = self.reg;
                (i32::from(reg[2]) << 4)
                    | (i32::from(reg[0]) & 0x0C)
                    | if (reg[3] & 0x04) != 0 { 0x00 } else { 0x02 }
                    | if (reg[3] & 0x04) != 0 {
                        i32::from(reg[0]) & 0x02
                    } else {
                        0
                    }
                    | if (reg[3] & 0x01) != 0 {
                        0
                    } else {
                        (i32::from(reg[1]) >> 1) & 0x01
                    }
                    | if (reg[3] & 0x04) == 0 && (reg[3] & 0x01) != 0 {
                        0x01
                    } else {
                        0
                    }
                    | if (reg[3] & 0x04) != 0 && (reg[3] & 0x01) != 0 {
                        i32::from(reg[0]) & 0x01
                    } else {
                        0
                    }
            }
            WaixingKind::M163 => {
                (i32::from(self.reg[2]) << 4)
                    | (i32::from(self.reg[0]) & 0x0F)
                    | if (self.reg[3] & 0x04) != 0 { 0x00 } else { 0x03 }
            }
        }
    }

    fn read_reg(&self) -> u8 {
        match self.kind {
            WaixingKind::M162 => 0x00,
            // Nanjing FC-001 protection feedback
            WaixingKind::M163 => !self.reg[1] & 0x04,
        }
    }

    fn write_reg(&mut self, addr: u16, value: u8, cart: &CartData) {
        let index = ((addr >> 8) & 3) as usize;
        match self.kind {
            WaixingKind::M162 => self.reg[index] = value,
            WaixingKind::M163 => {
                let mut value = value;
                // Swap bits of registers 0-2 again if the "swap bits" bit is
                // set. Exclude register 2 when PRG-ROM is 1 MiB (64 x 16KB).
                if (self.reg[3] & 0x01) != 0
                    && index <= if cart.prg.len() / 16384 == 64 { 1 } else { 2 }
                {
                    value = (value & !3) | ((value >> 1) & 1) | ((value << 1) & 2);
                }
                if (addr & 1) != 0 {
                    // A0=1: flip the feedback bit on falling edges of D0
                    if (self.reg[1] & 0x01) != 0 && (value & 0x01) == 0 {
                        self.reg[1] ^= 0x04;
                    }
                } else {
                    self.reg[index] = value;
                }
            }
        }
    }

    /// `hblank()`: when `reg[0].7` is set and `scanline < 239`, both
    /// 4 KiB CHR halves show bank (scanline >= 127 ? 1 : 0).
    fn chr_bank4(&self, addr: u16) -> i32 {
        if (self.reg[0] & 0x80) != 0 && self.scanline < 239 {
            if self.scanline >= 127 {
                1
            } else {
                0
            }
        } else {
            i32::from((addr >> 12) & 1)
        }
    }
}

impl Mapper for MapperWaixing {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = [0; 4];
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.reg = [0; 4];
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg_bank32().rem_euclid(banks) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg_bank32().rem_euclid(banks) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // hardware read handler covers $5000-$57FF only
        if (0x5000..=0x57FF).contains(&addr) {
            self.read_reg()
        } else {
            0xFF
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // hardware write handler covers $5000-$57FF only
        if (0x5000..=0x57FF).contains(&addr) {
            self.write_reg(addr, value, cart);
        }
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        cart.chr
            .get((self.chr_bank4(addr).rem_euclid(banks) * 4096) as usize | usize::from(addr & 0x0FFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let banks = i32::max(1, cart.chr.len() as i32 / 4096);
            let index = (self.chr_bank4(addr).rem_euclid(banks) * 4096) as usize
                | usize::from(addr & 0x0FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    // calls hblank after rendering the current line and before
    // advancing its scanline counter. Sample before dots 321-336 prefetch the
    // first background tiles for the following line.
    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.dot == 320 && ctx.render_enabled {
            self.scanline = if ctx.is_pre_render_line {
                0
            } else {
                ctx.scanline
            };
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_i32(self.scanline);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.scanline = r.read_i32()?;
        Ok(())
    }
}
