//! Mapper 1: MMC1.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 1: MMC1 (SLROM and friends).
pub struct MapperMmc1 {
    last_write_cycle: Option<i64>,
    shift: i32,
    shift_count: i32,
    control: i32,
    chr_bank0: i32,
    chr_bank1: i32,
    prg_bank: i32,
    banked_wram: bool,
    /// False for UNIF PCBs without a `$6000-$7FFF` WRAM chip.
    has_wram: bool,
}

impl MapperMmc1 {
    /// Creates an MMC1 board.
    ///
    /// SOROM, SZROM and SXROM select WRAM banks via CHR register 0. With the
    /// default 8KB the bus fast path handles `$6000-$7FFF` directly, so the
    /// decision is made once here and exposed through `wram_enabled()`.
    pub fn new(cart: &CartData) -> Self {
        MapperMmc1 {
            banked_wram: cart.wram.len() > 8192,
            has_wram: !cart.from_unif || cart.prg_ram_size > 0,
            ..Self::default()
        }
    }

    fn ram_accessible(&self) -> bool {
        self.has_wram && self.prg_bank & 0x10 == 0
    }

    fn wram_bank(&self, cart: &CartData) -> usize {
        if cart.wram.len() > 16384 {
            ((self.chr_bank0 >> 2) & 3) as usize
        } else if cart.prg_ram_size == 8192 && cart.prg_ram_save_size == 8192 {
            // SOROM selects with D3, SZROM with D4. A high bit selects
            // the battery-backed chip, stored first in the WRAM buffer.
            let shift = if !cart.from_unif && !cart.chr_is_ram { 4 } else { 3 };
            ((!self.chr_bank0 >> shift) & 1) as usize
        } else {
            ((self.chr_bank0 >> 3) & 1) as usize
        }
    }

    fn prg_mode(&self) -> i32 {
        (self.control >> 2) & 3
    }

    fn chr_mode(&self) -> i32 {
        (self.control >> 4) & 1
    }

    fn prg_at(&self, cart: &CartData, index: usize) -> u8 {
        if cart.prg.is_empty() {
            0
        } else {
            let offset = index % cart.prg.len();
            let value = cart.prg[offset];
            // The Mini Mix dumps encode fast paths for the handheld host
            // in place of an MMC1 serial write, a wait and a delay loop.
            // Decode only in the affected physical pages, including peeks.
            match (cart.rom_crc32, offset, value) {
                (0xF540_474E, 0x3DCAA, 0xFB) | (0x5EC8_86A4, 0x3C130, 0xFB) => 0x8D, // STA abs
                (0xF540_474E, 0x3C123, 0xFF) | (0x5EC8_86A4, 0x3C161, 0xFF) => 0xA5, // LDA zp
                (0xF540_474E, 0x3C7BA..=0x3C7BF, 0xFA | 0xEA) => {
                    // DEY/BNE then DEX/BNE, counting down Y for each X.
                    [0x88, 0xD0, 0xFD, 0xCA, 0xD0, 0xFA][offset - 0x3C7BA]
                }
                _ => value,
            }
        }
    }

    fn chr_at(&self, cart: &CartData, index: usize) -> u8 {
        if cart.chr.is_empty() {
            0
        } else {
            cart.chr[index % cart.chr.len()]
        }
    }

    fn chr_bank_at(&self, cart: &CartData, addr: usize) -> usize {
        let chr_banks = (cart.chr.len() / 4096).max(1) as i32;
        if addr < 0x1000 {
            if self.chr_mode() == 0 {
                ((self.chr_bank0 & !1) & (chr_banks - 1)) as usize
            } else {
                (self.chr_bank0 & (chr_banks - 1)) as usize
            }
        } else if self.chr_mode() == 0 {
            (((self.chr_bank0 & !1) + 1) & (chr_banks - 1)) as usize
        } else {
            (self.chr_bank1 & (chr_banks - 1)) as usize
        }
    }
}

impl Default for MapperMmc1 {
    fn default() -> Self {
        MapperMmc1 {
            last_write_cycle: None,
            shift: 0,
            shift_count: 0,
            control: 0x0C,
            chr_bank0: 0,
            chr_bank1: 0,
            prg_bank: 0,
            banked_wram: false,
            has_wram: true,
        }
    }
}

impl Mapper for MapperMmc1 {
    fn reset(&mut self, cart: &mut CartData) {
        // Both Nm vs. Ji builds vector straight to $8000. Only bank 0
        // contains the entry point, before any serial writes can run.
        if matches!(cart.rom_crc32, 0xD73F_6974 | 0x63EE_59F8) {
            self.prg_bank = 0;
            self.control |= 0x0C;
            self.shift = 0;
            self.shift_count = 0;
        }
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
        cart.mirroring = Mirroring::SingleLow;
    }

    fn banked_work_ram<'a>(&'a self, cart: &'a CartData) -> Option<&'a [u8]> {
        if !self.has_wram || !self.banked_wram || cart.wram.is_empty() {
            return None;
        }
        let offset = self.wram_bank(cart) * 8192 % cart.wram.len();
        Some(&cart.wram[offset..(offset + 8192).min(cart.wram.len())])
    }

    fn wram_enabled(&self) -> bool {
        // UNIF MMC1 boards whose PCB has no WRAM chip (`SLROM`, `SGROM`, ...)
        // leave `$6000-$7FFF` floating.
        self.ram_accessible() && !self.banked_wram
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !self.ram_accessible() {
            return ctx.open_bus;
        }
        let index = self.wram_bank(cart) * 8192 + (addr & 0x1FFF) as usize;
        if cart.wram.is_empty() {
            0
        } else {
            cart.wram[index % cart.wram.len()]
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.ram_accessible() {
            return;
        }
        let index = self.wram_bank(cart) * 8192 + (addr & 0x1FFF) as usize;
        let len = cart.wram.len();
        if len > 0 {
            cart.wram[index % len] = value;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if cart.submapper == 5 {
            // SEROM/SHROM/SH1ROM have no PRG banking lines.
            return self.prg_at(cart, usize::from(addr & 0x7FFF));
        }
        let prg_banks = (cart.prg.len() / 16384).max(1) as i32;
        // SUROM/SXROM: CHR reg 0 bit 4 supplies PRG A18
        let offs = if prg_banks > 16 { self.chr_bank0 & 0x10 } else { 0 };
        let prg = self.prg_bank & 0x0F;
        match self.prg_mode() {
            0 | 1 => {
                let bank = ((prg & !1) + offs).rem_euclid(prg_banks);
                self.prg_at(cart, (addr & 0x7FFF) as usize + bank as usize * 16384)
            }
            2 => {
                if addr < 0xC000 {
                    let bank = offs.rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                } else {
                    let bank = (prg + offs).rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                }
            }
            _ => {
                if addr < 0xC000 {
                    let bank = (prg + offs).rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                } else {
                    let bank = (0xF + offs).rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                }
            }
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            self.cpu_write_wram(cart, addr, value, ctx);
            return;
        }

        // A read-modify-write drives the old and new byte on consecutive
        // cycles. Only the first bit enters the shifter. D7 still resets it.
        let last = self.last_write_cycle.replace(ctx.cpu_cycle);
        // The Polynes demo deliberately clocks five bits with INC $FFF8,
        // ASL $FFF8, STA $E000 and needs both writes of each RMW.
        if value & 0x80 == 0
            && last.is_some_and(|t| ctx.cpu_cycle.wrapping_sub(t) == 1)
            && cart.rom_crc32 != 0x9A4B_D541
        {
            return;
        }

        if (value & 0x80) != 0 {
            self.shift = 0;
            self.shift_count = 0;
            self.control |= 0x0C;
            return;
        }

        self.shift |= ((value & 1) as i32) << self.shift_count;
        self.shift_count += 1;
        if self.shift_count < 5 {
            return;
        }
        self.shift_count = 0;

        let reg = (addr >> 13) & 3;
        match reg {
            0 => {
                self.control = self.shift;
                cart.mirroring = match self.control & 3 {
                    0 => Mirroring::SingleLow,
                    1 => Mirroring::SingleHigh,
                    2 => Mirroring::Vertical,
                    _ => Mirroring::Horizontal,
                };
            }
            1 => self.chr_bank0 = self.shift,
            2 => self.chr_bank1 = self.shift,
            _ => self.prg_bank = self.shift,
        }
        self.shift = 0;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = (addr & 0x1FFF) as usize;
        let bank = self.chr_bank_at(cart, addr);
        self.chr_at(cart, (bank * 4096) | (addr & 0x0FFF))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        // banked write so CHR RAM larger than 8KB stays reachable
        if cart.chr_is_ram {
            let addr = (addr & 0x1FFF) as usize;
            let bank = self.chr_bank_at(cart, addr);
            let len = cart.chr.len();
            if len > 0 {
                cart.chr[((bank * 4096) | (addr & 0x0FFF)) % len] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.shift);
        w.write_i32(self.shift_count);
        w.write_i32(self.control);
        w.write_i32(self.chr_bank0);
        w.write_i32(self.chr_bank1);
        w.write_i32(self.prg_bank);
        if let Some(cycle) = self.last_write_cycle {
            w.write_bytes(b"MMC1");
            w.write_i64(cycle);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.shift = r.read_i32()?;
        self.shift_count = r.read_i32()?;
        self.control = r.read_i32()?;
        self.chr_bank0 = r.read_i32()?;
        self.chr_bank1 = r.read_i32()?;
        self.prg_bank = r.read_i32()?;
        self.last_write_cycle = if r.consume_prefix(b"MMC1") {
            Some(r.read_i64()?)
        } else {
            None
        };
        // The control register owns the mirroring: re-apply it so a restored
        // machine reports the same nametable layout as the saved one.
        cart.mirroring = match self.control & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
        Ok(())
    }
}
