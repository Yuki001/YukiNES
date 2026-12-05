//! Mapper 291 — Kasheng 2-in-1 (`291.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$6000-$7FFF` outer latch and the
//! 32 KiB / MMC3 switchable PRG modes it selects are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 291.
pub struct Mapper291 {
    /// `EXPREGS[]`.
    exp: [u8; 8],
    core: Nes2Mmc3Core,
}

impl Mapper291 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper291 {
        let mut board = Mapper291 {
            exp: [0; 8],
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
        for slot in 0..8usize {
            let bank = self.core.chr_bank(slot as u8) | ((i32::from(self.exp[0]) << 2) & 0x100);
            self.core.chr1k[slot] = ChrSrc::Chip(bank);
        }
        if (self.exp[0] & 0x20) != 0 {
            let bank = i32::from((self.exp[0] >> 1) & 3) | i32::from((self.exp[0] >> 4) & 4);
            self.core.set_prg32(bank);
        } else {
            for slot in 0..4usize {
                let bank =
                    (self.core.prg_bank(slot as u8) & 0x0F) | i32::from((self.exp[0] >> 2) & 0x10);
                self.core.prg8[slot] = bank;
            }
        }
        self.core.sync_mirror(cart);
    }
}

impl Mapper for Mapper291 {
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
        self.exp = [0; 8];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp[0] = 0;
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
        if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.core.write_irq(addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.exp[0] = val;
        self.sync(cart);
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
