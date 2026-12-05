//! Mapper 321 — 820310 (`321.c`), driven by `boards/asic_mmc3.c`.
//!
//! Split out of `mappers/nes2_w5a.rs`; the `AX5202P` type (WRAM access never
//! depends on `$A001` D7), the `$6000-$7FFF` outer-register gate and the
//! `MMC3_clear` reset are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 321.
pub struct Mapper321 {
    /// `EXPREGS[]`.
    exp: [u8; 8],
    core: Nes2Mmc3Core,
}

impl Mapper321 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper321 {
        let mut board = Mapper321 {
            exp: [0; 8],
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg = i32::from(self.exp[0]);
        if (reg & 0x08) != 0 {
            self.core.set_prg32((reg & 0x04) | ((reg >> 4) & 0x03));
        } else {
            self.core.sync_prg(0x0F, (reg << 2) & !0x0F);
        }
        self.core.sync_chr(0x7F, (reg << 5) & !0x7F);
        self.core.sync_mirror(cart);
    }
}

impl Mapper for Mapper321 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.exp = [0; 8];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp[0] = 0;
        // `MMC3_clear` also drops the mirroring / WRAM-control latches.
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.core.reset_regs();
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
        if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.core.write_irq(addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.core.asic_wram_readable() {
            0
        } else {
            (addr >> 8) as u8
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, val: u8, _ctx: &CpuBusCtx) {
        // `asic_mmc3.c`'s write gate keeps the `$A001` D6 check even for the
        // AX5202P type.
        let readable = (self.core.a001b & 0x80) != 0 || self.core.mmc3_type == MMC3_TYPE_AX5202P;
        if readable && (self.core.a001b & 0x40) == 0 {
            self.exp[0] = val;
            self.sync(cart);
        }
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
        w.write_bytes(&self.exp);
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.exp)?;
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
