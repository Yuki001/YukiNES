//! Mapper 490 — K-3101 (`490.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the `$6000-$7FFF` address latch, the
//! DIP-driven `$8000-$FFFF` read intercept, the `$A001` write gate and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{LowMap, Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 490.
pub struct Mapper490 {
    core: Nes2Mmc3Core,
    /// `reg` — the low byte of the last `$6000-$7FFF` write address.
    reg: u8,
    /// `pad` — DIP value, advanced on every soft reset.
    pad: u8,
}

impl Mapper490 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper490 {
        let mut board = Mapper490 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            reg: 0,
            pad: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `Power`: the outer latch is *not* cleared (`reg` = 0 from construction).
    fn power(&mut self, cart: &mut CartData) {
        self.pad = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `Reset`.
    fn reset_board(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.pad = self.pad.wrapping_add(1);
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `sync`: NROM-512/256 plus the outer CHR bits.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        if (reg & 0x20) != 0 {
            self.core.set_prg32(i32::from(reg >> 1));
        } else {
            self.core.set_prg16(0x8000, i32::from(reg));
            self.core.set_prg16(0xC000, i32::from(reg));
        }
        let chr_or = (i32::from(reg) << 4) & !0xFF;
        self.core.sync_chr(0xFF, chr_or);
        self.core.sync_mirror(cart);
    }

    /// `interceptPRGRead`.
    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        let target = if (self.reg & 0x80) != 0 {
            (addr & !1) | u16::from(self.pad & 1)
        } else {
            addr
        };
        self.core.read_prg(cart, target)
    }

    /// `MMC3_readWRAM`.
    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        let allowed =
            (self.core.a001b & 0x80) != 0 || self.core.mmc3_type == MMC3_TYPE_AX5202P;
        if !allowed {
            return (addr >> 8) as u8;
        }
        match self.core.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            // The board has no WRAM chip, so an unmapped window reads zero.
            LowMap::Wram(_) | LowMap::Nothing => 0,
        }
    }

    /// `MMC3_writeWRAM` with this board's `writeReg`.
    fn write_low(&mut self, cart: &mut CartData, addr: u16, _value: u8) {
        let gate = ((self.core.a001b & 0x80) != 0
            || self.core.mmc3_type == MMC3_TYPE_AX5202P)
            && (self.core.a001b & 0x40) == 0;
        if !gate {
            return;
        }
        self.reg = (addr & 0xFF) as u8;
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
        w.write_u8(self.pad);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.pad = r.read_u8()?;
        Ok(())
    }
}

impl Mapper for Mapper490 {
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

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.read_rom(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.read_rom(cart, addr)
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

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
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
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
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
