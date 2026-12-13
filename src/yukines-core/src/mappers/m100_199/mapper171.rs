//! Mapper 171 — JY043 / KS-7058, fixed 32 KiB PRG and two 4 KiB CHR banks.
//!
//! Cartridge mapper implementation.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 171.
pub struct Mapper171 {
    chr: [u8; 2],
}

impl Mapper171 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper171 {
        Mapper171 { chr: [0; 2] }
    }
}

impl Mapper for Mapper171 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if cart.prg.is_empty() {
            return 0;
        }
        cart.prg[usize::from(addr - 0x8000) % cart.prg.len()]
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.chr[usize::from(addr & 1)] = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = i32::from(self.chr[usize::from(addr >> 12)]) % banks;
        cart.chr
            .get((bank * 4096) as usize | usize::from(addr & 0x0FFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = i32::from(self.chr[usize::from(addr >> 12)]) % banks;
        let index = (bank * 4096) as usize | usize::from(addr & 0x0FFF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.chr);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.chr)?;
        Ok(())
    }
}
