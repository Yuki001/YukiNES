//! `KG256`: a four-register multicart
//! with a `$8000` CHR latch.
//!
//! Registers are aliased at `$6000` through `$6003` (the write address bits are
//! the index) and every `$8000-$FFFF` write hits register 2, the CHR bank.
//! Register 1 bit 4 selects 16 KiB versus 32 KiB PRG windows, register 1 bit 5
//! is the outer block bit, and register 0 bit 4 selects the mirroring. `$6000`
//! reads have no handler, so they return open bus.

use super::{chr_byte, prg_byte};
use crate::mappers::common::mmc3::bank_mask;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `KG256`: four `$6000` aliases plus a `$8000` CHR latch.
#[derive(Clone, Debug)]
pub struct Kg256 {
    regs: [u8; 4],
}

impl Default for Kg256 {
    fn default() -> Self {
        Kg256::new()
    }
}

impl Kg256 {
    /// Creates the board.
    pub fn new() -> Kg256 {
        Kg256 { regs: [0; 4] }
    }

    fn sync(&self, cart: &mut CartData) {
        cart.mirroring = if (self.regs[0] >> 4) & 1 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn outer(&self) -> i32 {
        if (self.regs[1] & 0x20) != 0 {
            1
        } else {
            0
        }
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let r = self.outer();
        if (self.regs[1] >> 4) & 1 != 0 {
            let banks = i32::max(1, cart.prg.len() as i32 / 16384);
            let bank = (i32::from(self.regs[1] & 0x07) | (r << 3)) & bank_mask(banks);
            // A 16 KiB window covers `$8000-$9FFF` + `$A000-$BFFF`
            // (resp. `$C000-$DFFF` + `$E000-$FFFF`).
            let half = usize::from((addr >> 13) & 1) * 0x2000;
            prg_byte(
                cart,
                (bank as usize) * 16384 + half + usize::from(addr & 0x1FFF),
            )
        } else {
            let banks = i32::max(1, cart.prg.len() as i32 / 32768);
            let bank = (i32::from((self.regs[1] >> 1) & 0x03) | (r << 2)) & bank_mask(banks);
            prg_byte(cart, (bank as usize) * 32768 + usize::from(addr & 0x7FFF))
        }
    }

    fn chr_bank(&self) -> i32 {
        let r = self.outer();
        if (self.regs[1] >> 4) & 1 != 0 {
            i32::from(self.regs[0] & 0x07) | (r << 3)
        } else {
            i32::from(self.regs[2] & 0x01) | (r << 3)
        }
    }
}

impl Mapper for Kg256 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.regs = [0; 4];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs[0] = 0;
        self.regs[1] = 0;
        self.regs[2] = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.regs[2] = value;
        } else if addr >= 0x6000 {
            self.regs[usize::from(addr & 0x03)] = value;
        } else {
            return;
        }
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        // No read handler at `$6000-$7FFF`: open bus.
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.regs[usize::from(addr & 0x03)] = value;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let bank = self.chr_bank() & bank_mask(banks);
        chr_byte(cart, (bank as usize) * 8192 + usize::from(addr & 0x1FFF))
    }

    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &PpuBusCtx) {}

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        r.read_into(&mut self.regs)?;
        self.sync(cart);
        Ok(())
    }
}
