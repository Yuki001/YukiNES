//! Mapper 108 — FDS conversion with a PRG bank at `$6000`.
//!
//! `$6000-$7FFF` exposes the
//! latch-selected 8 KiB bank, `$8000-$FFFF` is fixed to the last 32 KiB, and
//! writes outside `$9000-$EFFF` update the latch.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 108.
pub struct Mapper108 {
    reg: u8,
}

impl Mapper108 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper108 {
        Mapper108 { reg: 0 }
    }
}

impl Mapper for Mapper108 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        cart.prg
            .get(
                (i32::from(self.reg).rem_euclid(prg_banks) * 8192) as usize
                    | usize::from(addr & 0x1FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // setprg32(0x8000, ~0): last 32 KiB
        let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get(((banks32 - 1) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get(((banks32 - 1) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !(0x9000..0xF000).contains(&addr) {
            self.reg = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.chr
            .get(usize::from(addr & 0x1FFF))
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
        w.write_u8(self.reg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        Ok(())
    }
}
