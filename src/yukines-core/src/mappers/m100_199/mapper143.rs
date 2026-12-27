//! Mapper 143 — TCA01.
//!
//! PRG is fixed. When A8 is high in the expansion window the board drives
//! the inverse of A0–A5 on D0–D5.

use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;

/// Mapper 143.
pub struct Mapper143 {
    _private: (),
}

impl Mapper143 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper143 {
        Mapper143 { _private: () }
    }
}

impl Mapper for Mapper143 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // setprg16(0x8000, 0); setprg16(0xC000, 1)
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 { 0 } else { 1 % banks };
        cart.prg
            .get((bank * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 { 0 } else { 1 % banks };
        cart.prg
            .get((bank * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr & 0xE100 == 0x4100 {
            (ctx.open_bus & 0xC0) | (!addr as u8 & 0x3F)
        } else {
            ctx.open_bus
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(0)
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if cart.chr_is_ram && index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }
}
