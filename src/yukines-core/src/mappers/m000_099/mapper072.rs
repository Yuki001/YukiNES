//! Mapper 72 — Jaleco JF-17 write-anywhere latch.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 72.
pub struct Mapper072 {
    preg: u8,
    creg: u8,
}

impl Mapper072 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper072 {
        Mapper072 { preg: 0, creg: 0 }
    }

    /// M72Write: whole `$6000-$FFFF` range.
    fn latch_write(&mut self, value: u8) {
        if (value & 0x80) != 0 {
            self.preg = value & 0x0F;
        }
        if (value & 0x40) != 0 {
            self.creg = value & 0x0F;
        }
    }
}

impl Mapper for Mapper072 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // no WRAM at $6000-$7FFF
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latch_write(value);
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latch_write(value);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.preg) % banks
        } else {
            banks - 1 // $C000: ~0
        };
        cart.prg
            .get((bank * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.preg) % banks
        } else {
            banks - 1
        };
        cart.prg
            .get((bank * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let b = i32::from(self.creg) % banks;
        cart.chr
            .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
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
        w.write_u8(self.preg);
        w.write_u8(self.creg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.preg = r.read_u8()?;
        self.creg = r.read_u8()?;
        Ok(())
    }
}
