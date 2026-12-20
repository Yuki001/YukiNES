//! Mapper 376 — YY841155C and NT-687 Super 3-in-1.
//!
//! D7 selects between fixed 16/32 KiB windows and the MMC3. NT-687
//! reverses this selection, swaps two outer PRG lines and reads the
//! solder pads only with A1 high. Its reset button clears the outer
//! latches while leaving the ASIC's inner registers powered.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_AX5202P, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 376.
pub struct Mapper376 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]` (`$6000`): PRG/CHR outer bank bits and the mode flags.
    exp0: u8,
    /// `EXPREGS[1]` (`$6001`): the upper CHR/PRG bank bit.
    exp1: u8,
    /// `EXPREGS[2]`: `$6000-$7FFF` readback and the reset-incremented DIP.
    exp2: u8,
    /// Reserved in the state layout. The outer register ports take priority.
    wram: Vec<u8>,
}

impl Mapper376 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper376 {
        let mut board = Mapper376 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
            exp2: 0,
            wram: vec![0u8; 1024],
        };
        if cart.submapper == 1 {
            board.mmc3.mmc3_type = MMC3_TYPE_AX5202P;
            board.mmc3.ax5202p = Some(Default::default());
        }
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = if cart.submapper == 1 { 0x80 } else { 0 };
        self.exp1 = 0;
        self.exp2 = if cart.submapper == 1 {
            cart.dip_switch
        } else {
            0
        };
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

    /// `376.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let exp1 = self.exp1;
        let rev1 = cart.submapper == 1;
        let base = if rev1 {
            self.mmc3.sync_chr(0xFF, i32::from(exp0 & 0x40) << 2);
            i32::from((exp0 & 7) | ((exp1 & 1) << 3) | ((exp0 & 0x40) >> 2))
        } else {
            self.mmc3.sync_chr(
                0x7F,
                (i32::from(exp0 & 0x40) << 1) | (i32::from(exp1 & 1) << 8),
            );
            i32::from((exp0 & 7) | ((exp0 & 0x40) >> 3) | ((exp1 & 1) << 4))
        };
        if (exp0 & 0x80 != 0) != rev1 {
            if exp0 & 0x20 != 0 {
                self.mmc3.set_prg32(base >> 1);
            } else {
                self.mmc3.set_prg16(0x8000, base);
                self.mmc3.set_prg16(0xC000, base);
            }
        } else {
            let outer = if rev1 { (base << 1) & !15 } else { base << 1 };
            self.mmc3.sync_prg(15, outer);
        }
        self.mmc3.sync_mirror(cart);
    }

    fn read_low(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if cart.submapper != 1 {
            return self.exp2;
        }
        if addr & 2 != 0 {
            cart.dip_switch
        } else {
            ctx.open_bus
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if cart.submapper == 1 && addr & 2 != 0 {
            return;
        }
        if (addr & 1) == 0 {
            self.exp0 = value;
        } else {
            self.exp1 = value;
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

impl Mapper for Mapper376 {
    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        if cart.submapper != 1 {
            return false;
        }
        self.exp2 = value;
        cart.dip_switch = value;
        true
    }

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
        self.exp0 = if cart.submapper == 1 { 0x80 } else { 0 };
        self.exp1 = 0;
        if cart.submapper != 1 {
            self.exp2 = self.exp2.wrapping_add(1);
            self.reset_regs();
        }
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
            return self.read_low(cart, addr, ctx);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr, ctx);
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

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr, ctx)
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

    fn wants_cpu_tick(&self) -> bool {
        self.mmc3.ax5202p.is_some()
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        self.mmc3.tick_ax5202p();
    }

    fn ppu_clock(&mut self, _: &mut CartData, addr: u16, ctx: &PpuBusCtx) {
        self.mmc3.clock_ppu(addr, ctx);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.exp0);
        w.write_u8(self.exp1);
        w.write_u8(self.exp2);
        w.write_sized_bytes(&self.wram);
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
        if cart.submapper == 1 {
            cart.dip_switch = self.exp2;
        }
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        self.sync(cart);
        Ok(())
    }
}
