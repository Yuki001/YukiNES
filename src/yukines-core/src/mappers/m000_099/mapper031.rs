//! iNES mapper 31: infiniteneslives custom board with eight independent 4 KiB
//! PRG banks.
//!
//! Split out of
//! `mappers/misc1.rs` with unchanged behaviour and save-state layout.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 31.
pub struct Mapper031 {
    preg: [u8; 8],
}

impl Mapper031 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper031 {
        let mut preg = [0u8; 8];
        preg[7] = 0xFF; // power-on: $F000 = ~0 (last 4 KiB bank)
        Mapper031 { preg }
    }
}

impl Mapper for Mapper031 {
    // No WRAM on this board: hardware has no $6000-$7FFF handlers.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn power_on(&mut self, _cart: &mut CartData) {
        self.preg = [0u8; 8];
        self.preg[7] = 0xFF;
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x5000 {
            self.preg[usize::from(addr & 7)] = value;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        let banks = i32::max(1, cart.prg.len() as i32 / 4096);
        let bank = i32::from(self.preg[usize::from((addr >> 12) - 8)]).rem_euclid(banks);
        cart.prg
            .get((bank * 4096) as usize | usize::from(addr & 0xFFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(0)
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
        w.write_bytes(&self.preg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.preg)?;
        Ok(())
    }
}
