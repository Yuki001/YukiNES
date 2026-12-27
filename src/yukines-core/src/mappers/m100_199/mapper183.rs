//! Mapper 183 — VRC4e variant with address-latched PRG at `$6000`.
//! CPU A2/A3 select the four IRQ ports at `$F000/$F004/$F008/$F00C`.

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
        self.core.irq_line()
    }

    fn wants_cpu_tick(&self) -> bool {
        self.core.wants_cpu_tick()
    }

    fn cpu_tick(&mut self, cart: &mut CartData, ctx: &CpuBusCtx) {
        self.core.cpu_tick(cart, ctx);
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

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return self.peek_wram(cart, addr, ctx.open_bus);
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

    // The WRAM enable signal selects the $6000 PRG latch.
    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_wram(cart, addr, ctx.open_bus)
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
    fn peek_wram(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if (self.core.misc & 1) == 0 {
            return open_bus;
        }
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = i32::from(self.prg6) % prg_banks;
        cart.prg
            .get((bank * 8192) as usize | (addr & 0x1FFF) as usize)
            .copied()
            .unwrap_or(0)
    }
}
