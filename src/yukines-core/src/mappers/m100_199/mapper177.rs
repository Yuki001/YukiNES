//! Mapper 177 — Henggedianzi education cartridge.
//!
//! Any write stores the 32 KiB
//! PRG bank (bits 0-4) and updates mirroring from bit 5; a soft reset returns
//! to the menu bank.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 177.
pub struct Mapper177 {
    reg: u8,
}

impl Mapper177 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper177 {
        Mapper177 { reg: 0 }
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = if (((self.reg & 0x20) >> 5) ^ 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }
}

impl Mapper for Mapper177 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // soft reset returns to the menu bank
    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.update_mirroring(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get(
                ((i32::from(self.reg) & 0x1F).rem_euclid(banks) * 32768) as usize
                    | usize::from(addr & 0x7FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get(
                ((i32::from(self.reg) & 0x1F).rem_euclid(banks) * 32768) as usize
                    | usize::from(addr & 0x7FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.reg = value;
        self.update_mirroring(cart);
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
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.update_mirroring(cart);
        Ok(())
    }
}
