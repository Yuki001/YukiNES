//! Mapper 412 — Henggedianzi FK-206 (`boards/412.c`).
//!
//! Legacy `GenMMC3_*` board with five outer registers. `$6000-$7FFF` writes
//! land in a rotating four-entry file (`EXPREGS[0..3]`, indexed by `A0`/`A1`)
//! unless `EXPREGS[1]` bit 0 locks the window; `EXPREGS[4]` is both the
//! `$5000-$5FFF` readback and what `$6000-$7FFF` reads return, and the reset
//! button increments it.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 412.
pub struct Mapper412 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]`: `$8000`-mode CHR bank (bits 2-7).
    exp0: u8,
    /// `EXPREGS[1]`: PRG/CHR masks, the `$6000` lock bit 0.
    exp1: u8,
    /// `EXPREGS[2]`: PRG mode bits and the fixed 32/16 KiB bank.
    exp2: u8,
    /// `EXPREGS[3]`: free register, part of the rotating file.
    exp3: u8,
    /// `EXPREGS[4]`: `$5000-$5FFF`/`$6000-$7FFF` readback and the reset DIP.
    exp4: u8,
}

impl Mapper412 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper412 {
        let mut board = Mapper412 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
            exp2: 0,
            exp3: 0,
            exp4: 0,
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0;
        self.exp3 = 0;
        self.exp4 = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    /// `MMC3RegReset` plus the `X6502_Reset` IRQ-latch clear. `$A000`/`$A001`
    /// survive a reset.
    fn reset_regs(&mut self) {
        let a000b = self.mmc3.a000b;
        let a001b = self.mmc3.a001b;
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
    }

    /// `412.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp1 = self.exp1;
        let exp2 = self.exp2;
        let prg_and = 0x0F
            | if (exp1 & 0x02) != 0 { 0x00 } else { 0x20 }
            | if (exp1 & 0x10) != 0 { 0x00 } else { 0x10 };
        let prg_or = if (exp1 & 0x40) != 0 { 0x10 } else { 0x00 }
            | if (exp1 & 0x04) != 0 { 0x20 } else { 0x00 };
        if (exp2 & 0x02) != 0 {
            if (exp2 & 0x04) != 0 {
                self.mmc3.set_prg32(i32::from(exp2 >> 4));
            } else {
                self.mmc3.set_prg16(0x8000, i32::from(exp2 >> 3));
                self.mmc3.set_prg16(0xC000, i32::from(exp2 >> 3));
            }
        } else {
            for slot in 0..4u8 {
                let bank = (self.mmc3.prg_bank(slot) & prg_and) | (prg_or & !prg_and);
                self.mmc3.prg8[usize::from(slot)] = bank;
            }
        }
        let chr_and = if (exp1 & 0x20) != 0 { 0x7F } else { 0xFF };
        let chr_or = if (exp1 & 0x80) != 0 { 0x80 } else { 0x00 }
            | if (exp1 & 0x08) != 0 { 0x100 } else { 0x000 };
        if (exp2 & 0x02) != 0 {
            self.mmc3.set_chr8(i32::from(self.exp0 >> 2));
        } else {
            for slot in 0..8u8 {
                let bank = (self.mmc3.chr_bank(slot) & chr_and) | (chr_or & !chr_and);
                self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
            }
        }
        self.mmc3.sync_mirror(cart);
    }

    /// `$4020-$5FFF` read: `EXPREGS[4]` answers inside `$5000-$5FFF`.
    fn read_exp(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            self.exp4
        } else {
            ctx.open_bus
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (self.exp1 & 0x01) == 0 {
            match addr & 3 {
                0 => self.exp0 = value,
                1 => self.exp1 = value,
                2 => self.exp2 = value,
                _ => self.exp3 = value,
            }
            self.sync(cart);
        }
    }

    /// `$8000-$FFFF` write (`MMC3_writeReg` of `boards/mmc3.c`).
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
            self.mmc3.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.mmc3.write_irq(addr, value);
        }
    }
}

impl Mapper for Mapper412 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0;
        self.exp3 = 0;
        self.exp4 = self.exp4.wrapping_add(1);
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return self.exp4;
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return self.exp4;
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx)
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.exp4
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.mmc3.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.exp0);
        w.write_u8(self.exp1);
        w.write_u8(self.exp2);
        w.write_u8(self.exp3);
        w.write_u8(self.exp4);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        self.exp1 = r.read_u8()?;
        self.exp2 = r.read_u8()?;
        self.exp3 = r.read_u8()?;
        self.exp4 = r.read_u8()?;
        Ok(())
    }
}
