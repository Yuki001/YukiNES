//! Mapper 170 — simple protection latch.
//!
//! Writes to `$6502` and `$7000` latch D6. Reads at `$7001` and `$7777`
//! return the latched bit on D7. PRG stays fixed to the first and last 16 KiB.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 170.
pub struct Mapper170 {
    reg: u8,
}

impl Mapper170 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper170 {
        Mapper170 { reg: 0 }
    }
}

impl Mapper for Mapper170 {
    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = 0;
    }

    fn wram_enabled(&self) -> bool {
        false // $6000-$7FFF holds protection regs
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr == 0x7001 || addr == 0x7777 {
            self.reg | (ctx.open_bus & 0x7F)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr == 0x6502 || addr == 0x7000 {
            self.reg = (value << 1) & 0x80;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 { 0 } else { banks - 1 };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 { 0 } else { banks - 1 };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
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
        w.write_u8(self.reg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()? & 0x80;
        Ok(())
    }
}
