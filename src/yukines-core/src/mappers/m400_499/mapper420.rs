//! Mapper 420 — A971210 (`boards/420.c`).
//!
//! Legacy `GenMMC3_*` board with a four-entry outer register file written
//! through `$6000-$7FFF` (`EXPREGS[0..3]`, selected by `A0`/`A1`). `EXPREGS[1]`
//! supplies the CHR OR mask, `EXPREGS[2]` the CHR-RAM/32 KiB PRG bank bit and
//! `EXPREGS[3]` the PRG mask bit.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 420.
pub struct Mapper420 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]`: PRG mode bits and the 32 KiB bank low bits.
    exp0: u8,
    /// `EXPREGS[1]`: CHR OR mask and mask bit.
    exp1: u8,
    /// `EXPREGS[2]`: 32 KiB PRG bank bit 3.
    exp2: u8,
    /// `EXPREGS[3]`: PRG mask bit and PRG OR bit.
    exp3: u8,
}

impl Mapper420 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper420 {
        let mut board = Mapper420 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
            exp2: 0,
            exp3: 0,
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

    /// `420.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp1 = self.exp1;
        let chr_mask = if (exp1 & 0x80) != 0 { 0x7F } else { 0xFF };
        let chr_or = ((i32::from(exp1) << 1) & 0x100) | ((i32::from(exp1) << 5) & 0x80);
        for slot in 0..8u8 {
            let bank = chr_or | (self.mmc3.chr_bank(slot) & chr_mask);
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
        let exp0 = self.exp0;
        if (exp0 & 0x80) != 0 {
            let bank = (i32::from(self.exp2 >> 2) & 8) | ((i32::from(exp0) >> 1) & 7);
            self.mmc3.set_prg32(bank);
        } else {
            let mask = if (exp0 & 0x20) != 0 {
                0x0F
            } else if (self.exp3 & 0x20) != 0 {
                0x1F
            } else {
                0x3F
            };
            let prg_or = (i32::from(self.exp3) << 3) & 0x20;
            for slot in 0..4u8 {
                let bank = prg_or | (self.mmc3.prg_bank(slot) & mask);
                self.mmc3.prg8[usize::from(slot)] = bank;
            }
        }
        self.mmc3.sync_mirror(cart);
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 3 {
            0 => self.exp0 = value,
            1 => self.exp1 = value,
            2 => self.exp2 = value,
            _ => self.exp3 = value,
        }
        self.sync(cart);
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

impl Mapper for Mapper420 {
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
        self.exp2 = 0;
        self.exp3 = 0;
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
        w.write_u8(self.exp2);
        w.write_u8(self.exp3);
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
        Ok(())
    }
}
