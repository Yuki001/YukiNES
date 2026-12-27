//! `BMC-RESETNROM-XIN1` / `BMC-KS106C` reset-based NROM multicarts.
//!
//! Every soft reset advances a shared PRG/CHR block counter, so `$8000-$FFFF`
//! switches to the next 32 KiB game and the CHR latch follows the same index.
//! `KS106C` wraps the counter at four games (`limit = 3`), `RESETNROM-XIN1` at
//! two (`limit = 1`). Only KS106C also switches mirroring with the game.

use super::{chr_byte, prg_byte};
use crate::mappers::common::mmc3::bank_mask;
use crate::mappers::common::page_table::mirror_from_code;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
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
    const KS106C_LIMIT: u8 = 0x03;

    /// Creates the board with either two or four games.
    pub fn new(ks106c: bool) -> ResetNrom {
        ResetNrom {
            gameblock: 0,
            limit: if ks106c { Self::KS106C_LIMIT } else { 0x01 },
        }
    }

    fn select_game(&mut self, cart: &mut CartData, game: u8) {
        self.gameblock = game;
        // Explicit single-screen and four-screen UNIF wiring is fixed.
        if self.limit == Self::KS106C_LIMIT
            && matches!(cart.mirroring, Mirroring::Horizontal | Mirroring::Vertical)
        {
            cart.mirroring = mirror_from_code(game & 1);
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
    fn power_on(&mut self, cart: &mut CartData) {
        self.select_game(cart, 0);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.select_game(cart, self.gameblock.wrapping_add(1) & self.limit);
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
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        self.select_game(cart, r.read_u8()?);
        Ok(())
    }
}
