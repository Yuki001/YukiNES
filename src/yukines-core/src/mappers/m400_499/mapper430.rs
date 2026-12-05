//! Mapper 430 — 831031C/T-308 (`boards/430.c`).
//!
//! Legacy `GenMMC3_*` board with one outer register behind `$6000-$7FFF` that
//! only accepts writes while `$A001` D7 is set and D6 is clear
//! (`MMC3CanWriteToWRAM`). It carries the upper PRG/CHR bank bits; bit 3 swaps
//! the four MMC3 PRG windows for the `reg[6]`/`reg[7]` pairs.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 430.
pub struct Mapper430 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]`: upper PRG/CHR bank bits and the PRG slot mode.
    exp0: u8,
}

impl Mapper430 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper430 {
        let mut board = Mapper430 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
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

    /// `430.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let chr_mask = if (exp0 & 4) != 0 { 0x7F } else { 0xFF };
        let chr_base = (i32::from(exp0) << 6) & !chr_mask;
        for slot in 0..8u8 {
            let bank = chr_base | (self.mmc3.chr_bank(slot) & chr_mask);
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
        let base = (i32::from(exp0) << 4) & 0x30;
        if (exp0 & 8) != 0 {
            let r6 = i32::from(self.mmc3.regs[6]);
            let r7 = i32::from(self.mmc3.regs[7]);
            self.mmc3.prg8[0] = base | ((r6 & !2) & 0x0F);
            self.mmc3.prg8[1] = base | ((r7 & !2) & 0x0F);
            self.mmc3.prg8[2] = base | ((r6 | 2) & 0x0F);
            self.mmc3.prg8[3] = base | ((r7 | 2) & 0x0F);
        } else {
            for slot in 0..4u8 {
                let bank = base | (self.mmc3.prg_bank(slot) & 0x0F);
                self.mmc3.prg8[usize::from(slot)] = bank;
            }
        }
        self.mmc3.sync_mirror(cart);
    }

    /// `MMC3CanWriteToWRAM`: `$A001` D7 set, D6 clear.
    fn can_write_wram(&self) -> bool {
        (self.mmc3.a001b & 0x80) != 0 && (self.mmc3.a001b & 0x40) == 0
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, _value: u8) {
        if self.can_write_wram() {
            self.exp0 = (addr & 0xFF) as u8;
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

impl Mapper for Mapper430 {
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
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        Ok(())
    }
}
