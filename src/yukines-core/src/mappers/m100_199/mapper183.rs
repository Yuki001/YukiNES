//! Mapper 183 — G-Spot Games VRC4 variant with a `$6000` PRG page.
//!
//! The board wraps
//! the VRC2/VRC4 core from [`crate::mappers::families::vrc24`].

use crate::error::EmuResult;
use crate::mappers::families::vrc24::MapperVrc24;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 183: G-Spot Games VRC4 variant with a `$6000` PRG page.
#[derive(Clone, Debug)]
pub struct Mapper183 {
    core: MapperVrc24,
    prg6: u8,
}

impl Mapper183 {
    /// Creates the mapper 183 board.
    pub fn new(cart: &mut CartData) -> Mapper183 {
        Mapper183 {
            core: MapperVrc24::new(cart, true, 0x04, 0x08, true, false),
            prg6: 0,
        }
    }
}

impl Mapper for Mapper183 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn irq_line(&self) -> bool {
        false
    }

    fn wants_cpu_tick(&self) -> bool {
        false
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return self.cpu_read_wram(cart, addr, ctx);
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return self.peek_wram(cart, addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            self.cpu_write_wram(cart, addr, value, ctx);
            return;
        }
        self.core.write_prg(cart, addr, value);
    }

    // the $6000 PRG bank register is the WRAM slot, gated by
    // misc bit 0 like VRC24 readWRAM/writeWRAM.
    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.peek_wram(cart, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, _val: u8, _ctx: &CpuBusCtx) {
        if (self.core.misc & 1) != 0 {
            self.prg6 = (addr & 0xFF) as u8;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save_core(w);
        w.write_u8(self.prg6);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load_core(cart, r)?;
        self.prg6 = r.read_u8()?;
        Ok(())
    }
}

impl Mapper183 {
    fn peek_wram(&self, cart: &CartData, addr: u16) -> u8 {
        if (self.core.misc & 1) == 0 {
            return (addr >> 8) as u8;
        }
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = i32::from(self.prg6) % prg_banks;
        cart.prg
            .get((bank * 8192) as usize | (addr & 0x1FFF) as usize)
            .copied()
            .unwrap_or(0)
    }
}
