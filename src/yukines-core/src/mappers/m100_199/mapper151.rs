//! Mapper 151 — 3x8 KiB PRG + fixed last bank, 2x4 KiB CHR (no WRAM).
//!
//! The eight registers are
//! indexed by address bits 12-14, `$E000-$FFFF` stays on the last 8 KiB PRG
//! bank, and `$6000-$7FFF` reads back open bus.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 151.
pub struct Mapper151 {
    regs: [u8; 8],
}

impl Mapper151 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper151 {
        Mapper151 { regs: [0; 8] }
    }
}

impl Mapper for Mapper151 {
    fn power_on(&mut self, _cart: &mut CartData) {
        self.regs.fill(0);
    }

    fn wram_enabled(&self) -> bool {
        false // no WRAM on this board
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.regs[0])
        } else if addr < 0xC000 {
            i32::from(self.regs[2])
        } else if addr < 0xE000 {
            i32::from(self.regs[4])
        } else {
            banks - 1
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.regs[0])
        } else if addr < 0xC000 {
            i32::from(self.regs[2])
        } else if addr < 0xE000 {
            i32::from(self.regs[4])
        } else {
            banks - 1
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.regs[((addr >> 12) & 7) as usize] = value;
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF // open bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = if addr < 0x1000 {
            i32::from(self.regs[6])
        } else {
            i32::from(self.regs[7])
        };
        cart.chr
            .get((bank.rem_euclid(banks) * 4096) as usize | usize::from(addr & 0x0FFF))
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
        w.write_bytes(&self.regs);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        Ok(())
    }
}
