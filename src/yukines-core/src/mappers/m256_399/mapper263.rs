//! Mapper 263 — KOF97 (`kof97.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the scrambled `$8000-$A000` /
//! `$C000-$F000` register decode and the stock MMC3 windows are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 263.
pub struct Mapper263 {
    core: Nes2Mmc3Core,
}

impl Mapper263 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper263 {
        let mut board = Mapper263 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `MMC3RegReset`: leaves the `$A000`/`$A001` latches (and therefore the
    /// mirroring / WRAM-control state) alone.
    fn mmc3_reset_regs(&mut self) {
        let (a000b, a001b) = (self.core.a000b, self.core.a001b);
        self.core.reset_regs();
        self.core.a000b = a000b;
        self.core.a001b = a001b;
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.sync_prg(0x7F, 0);
        self.core.sync_chr(0xFF, 0);
        self.core.sync_mirror(cart);
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if !(0x8000..=0xA000).contains(&addr) && !(0xC000..=0xF000).contains(&addr) {
            return;
        }
        let data = (value & 0xD8)
            | ((value & 0x20) >> 4)
            | ((value & 0x04) << 3)
            | ((value & 0x02) >> 1)
            | ((value & 0x01) << 2);
        if addr < 0xC000 {
            let target = if addr == 0x9000 { 0x8001 } else { addr };
            self.core.write_cmd(target, data);
            self.sync(cart);
        } else {
            let target = if addr == 0xD000 {
                0xC001
            } else if addr == 0xF000 {
                0xE001
            } else {
                addr
            };
            self.core.write_irq(target, data);
        }
    }
}

impl Mapper for Mapper263 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3_reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3_reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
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
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
