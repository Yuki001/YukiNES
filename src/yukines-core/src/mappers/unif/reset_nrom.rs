//! `BMC-RESETNROM-XIN1` / `BMC-KS106C` (UNIF boards `RESETNROM-XIN1` and
//! `KS106C`, hardware `resetnromxin1.c`): a NROM multicart whose only register
//! is the reset button.
//!
//! Every soft reset advances a shared PRG/CHR block counter, so `$8000-$FFFF`
//! switches to the next 32 KiB game and the CHR latch follows the same index.
//! `KS106C` wraps the counter at four games (`limit = 3`), `RESETNROM-XIN1` at
//! two (`limit = 1`).

use super::{chr_byte, prg_byte};
use crate::mappers::common::mmc3::bank_mask;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `BMC-RESETNROM-XIN1` / `BMC-KS106C`: soft reset advances a shared PRG+CHR
/// block counter.
#[derive(Clone, Debug)]
pub struct ResetNrom {
    gameblock: u8,
    limit: u8,
}

impl ResetNrom {
    /// Creates the board; `ks106c` selects the 4-in-1 wrap limit.
    pub fn new(ks106c: bool) -> ResetNrom {
        ResetNrom {
            gameblock: 0,
            limit: if ks106c { 0x03 } else { 0x01 },
        }
    }

    fn prg_base(&self, cart: &CartData) -> usize {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        ((i32::from(self.gameblock) & bank_mask(banks)) as usize) * 32768
    }

    fn chr_base(&self, cart: &CartData) -> usize {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let bank = i32::from(self.gameblock) & i32::from(self.limit);
        ((bank & bank_mask(banks)) as usize) * 8192
    }
}

impl Mapper for ResetNrom {
    fn power_on(&mut self, _cart: &mut CartData) {
        self.gameblock = 0;
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.gameblock = self.gameblock.wrapping_add(1) & self.limit;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        prg_byte(cart, self.prg_base(cart) + usize::from(addr & 0x7FFF))
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        prg_byte(cart, self.prg_base(cart) + usize::from(addr & 0x7FFF))
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_byte(cart, self.chr_base(cart) + usize::from(addr & 0x1FFF))
    }

    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &PpuBusCtx) {}

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.gameblock);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        self.gameblock = r.read_u8()?;
        Ok(())
    }
}
