//! Mapper 506 / 736 — GA-009.
//!
//! A0 and A1 drive different PRG and CHR group lines. Only 506
//! gates the address latch through WRAM protection.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 506.
pub struct Mapper506 {
    core: Nes2Mmc3Core,
    /// `reg` — the low byte of the last `$6000-$7FFF` write address.
    reg: u8,
    extra_irq_clock: bool,
}

impl Mapper506 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper506 {
        let mut board = Mapper506 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            reg: 0,
            extra_irq_clock: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `Reset`.
    fn reset_board(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        let prg_and = if (reg & 0x03) != 0x03 { 0x0F } else { 0x1F };
        let chr_and = if (reg & 0x03) != 0 { 0x7F } else { 0xFF };
        let prg_or = ((i32::from(reg) << 5) & 0x20) | ((i32::from(reg) << 3) & 0x10);
        let chr_or = ((i32::from(reg) << 7) & 0x100) | ((i32::from(!reg) << 7) & 0x80);
        self.sync_prg(cart, prg_and, prg_or & !prg_and);
        self.core.sync_chr(chr_and, chr_or & !chr_and);
        self.core.sync_mirror(cart);
    }

    fn sync_prg(&mut self, cart: &mut CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.extra_irq_clock = self.core.needs_extra_irq_clock(cart);
    }

    /// `MMC3_writeWRAM` with this board's `writeReg`.
    fn write_low(&mut self, cart: &mut CartData, addr: u16, _value: u8) {
        if cart.mapper_number != 736 && !self.core.asic_wram_writable() {
            return;
        }
        self.reg = addr as u8 & if cart.mapper_number == 736 { 3 } else { 0xFF };
        self.sync(cart);
    }

    /// `MMC3_writeReg`.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn save(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_bool(self.extra_irq_clock);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.extra_irq_clock = r.read_bool()?;
        Ok(())
    }
}

impl Mapper for Mapper506 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reset_board(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.core.read_prg(cart, addr)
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

    fn peek_cpu_wram(&self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        self.core.clock_hblank_irq(ctx, self.extra_irq_clock);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.load(cart, r)
    }
}
