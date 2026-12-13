//! Mapper 174 — address-latch multicart.
//!
//! Every write latches the
//! address; bit 7 selects a single 32 KiB PRG bank, otherwise the low bits
//! repeat one 16 KiB NROM-128 bank. The 8 KiB CHR bank follows latch address
//! bits 1-3 and mirroring follows address bit 0.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 174.
pub struct Mapper174 {
    latch_addr: u16,
    latch_data: u8,
}

impl Mapper174 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper174 {
        Mapper174 {
            latch_addr: 0,
            latch_data: 0,
        }
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = if ((self.latch_addr & 1) ^ 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }
}

impl Mapper for Mapper174 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    // soft reset returns to the menu bank
    fn reset(&mut self, _cart: &mut CartData) {
        self.latch_addr = 0;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.latch_addr & 0x80) != 0 {
            // setprg32(0x8000, (latch.addr >> 5) & 3)
            let banks = i32::max(1, cart.prg.len() as i32 / 32768);
            return cart
                .prg
                .get(
                    (((i32::from(self.latch_addr) >> 5) & 3).rem_euclid(banks) * 32768) as usize
                        | usize::from(addr & 0x7FFF),
                )
                .copied()
                .unwrap_or(0);
        }
        // setprg16(0x8000, (latch.addr >> 4) & 7) twice (NROM-128 style)
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        cart.prg
            .get(
                (((i32::from(self.latch_addr) >> 4) & 7).rem_euclid(banks16) * 16384) as usize
                    | usize::from(addr & 0x3FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.latch_addr & 0x80) != 0 {
            let banks = i32::max(1, cart.prg.len() as i32 / 32768);
            return cart
                .prg
                .get(
                    (((i32::from(self.latch_addr) >> 5) & 3).rem_euclid(banks) * 32768) as usize
                        | usize::from(addr & 0x7FFF),
                )
                .copied()
                .unwrap_or(0);
        }
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        cart.prg
            .get(
                (((i32::from(self.latch_addr) >> 4) & 7).rem_euclid(banks16) * 16384) as usize
                    | usize::from(addr & 0x3FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latch_addr = addr;
        self.latch_data = value;
        self.update_mirroring(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF // open bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        cart.chr
            .get(
                (((i32::from(self.latch_addr) >> 1) & 7).rem_euclid(banks) * 8192) as usize
                    | usize::from(addr & 0x1FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let banks = i32::max(1, cart.chr.len() as i32 / 8192);
            let index = (((i32::from(self.latch_addr) >> 1) & 7).rem_euclid(banks) * 8192) as usize
                | usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.latch_addr);
        w.write_u8(self.latch_data);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latch_addr = r.read_u16()?;
        self.latch_data = r.read_u8()?;
        self.update_mirroring(cart);
        Ok(())
    }
}
