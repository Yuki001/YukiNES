//! Mapper 395 — Realtec 8210 (`boards/395.c`).
//!
//! Legacy `GenMMC3_*` board whose two outer registers are selected by `A4`
//! inside `$6000-$7FFF` (`EXPREGS[0]` for `A4=0`, `EXPREGS[1]` for `A4=1`).
//! They supply the PRG/CHR OR masks and masks, and bit 7 of `EXPREGS[1]` locks
//! the pair.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 395.
pub struct Mapper395 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]` (`$6000-$7FFF`, `A4 = 0`): PRG/CHR bank bits 4-5.
    exp0: u8,
    /// `EXPREGS[1]` (`A4 = 1`): the outer bank bits and the lock bit 7.
    exp1: u8,
}

impl Mapper395 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper395 {
        let mut board = Mapper395 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 0;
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

    /// `395.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let exp1 = self.exp1;
        let prg_mask = if (exp1 & 8) != 0 { 0x0F } else { 0x1F };
        let prg =
            (i32::from(exp0 & 0x30) << 1) | (i32::from(exp0 & 8) << 4) | (i32::from(exp1 & 1) << 4);
        for slot in 0..4u8 {
            let bank = (self.mmc3.prg_bank(slot) & prg_mask) | prg;
            self.mmc3.prg8[usize::from(slot)] = bank;
        }
        let chr_mask = if (exp1 & 0x40) != 0 { 0x7F } else { 0xFF };
        let chr = (i32::from(exp1 & 0x10) << 3)
            | (i32::from(exp0 & 0x30) << 4)
            | (i32::from(exp1 & 0x20) << 5);
        for slot in 0..8u8 {
            let bank = (self.mmc3.chr_bank(slot) & chr_mask) | chr;
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
        self.mmc3.sync_mirror(cart);
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (self.exp1 & 0x80) == 0 {
            if ((addr >> 4) & 1) == 0 {
                self.exp0 = value;
            } else {
                self.exp1 = value;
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

impl Mapper for Mapper395 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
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
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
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

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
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
        Ok(())
    }
}
