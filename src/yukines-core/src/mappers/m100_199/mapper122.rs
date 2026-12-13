//! Mapper 122 — unlicensed CHR 4 KiB select.
//!
//! PRG is fixed to the first
//! 32 KiB, the low bit of each write address selects which of the two 4 KiB
//! CHR registers to update, and a soft reset returns both to zero.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 122.
pub struct Mapper122 {
    reg: [u8; 2],
}

impl Mapper122 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper122 {
        Mapper122 { reg: [0; 2] }
    }
}

impl Mapper for Mapper122 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.reg = [0; 2];
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // sync: setprg32(0x8000, 0) — fixed to the first 32KB
        if cart.prg.is_empty() {
            return 0;
        }
        cart.prg
            .get(usize::from(addr & 0x7FFF) % cart.prg.len())
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if cart.prg.is_empty() {
            return 0;
        }
        cart.prg
            .get(usize::from(addr & 0x7FFF) % cart.prg.len())
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.reg[(addr & 1) as usize] = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks4 = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = if addr < 0x1000 {
            i32::from(self.reg[0])
        } else {
            i32::from(self.reg[1])
        };
        cart.chr
            .get((bank.rem_euclid(banks4) * 4096) as usize | usize::from(addr & 0xFFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
