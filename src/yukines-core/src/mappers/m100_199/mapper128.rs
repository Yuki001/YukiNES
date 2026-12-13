//! Mapper 128 — latch + outer bank (Q-Tai multigame).
//!
//! Every write latches its
//! address as the outer bank source (frozen once `$F000` is reached) and its
//! data as the inner bank; mirroring follows outer-address bit 1.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn mirror_from_bit(bit: bool) -> Mirroring {
    if bit {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// Mapper 128.
pub struct Mapper128 {
    outer: u16,
    latch_addr: u16,
    latch_data: u8,
}

impl Mapper128 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper128 {
        Mapper128 {
            outer: 0,
            latch_addr: 0,
            latch_data: 0,
        }
    }
}

impl Mapper for Mapper128 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.outer >> 2) | i32::from(self.latch_data & 7)
        } else {
            i32::from(self.outer >> 2) | 7
        };
        cart.prg
            .get((bank.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.outer >> 2) | i32::from(self.latch_data & 7)
        } else {
            i32::from(self.outer >> 2) | 7
        };
        cart.prg
            .get((bank.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.outer < 0xF000 {
            self.outer = addr;
        }
        self.latch_addr = addr;
        self.latch_data = value;
        cart.mirroring = mirror_from_bit(((self.outer >> 1) & 1) != 0);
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
        w.write_u16(self.outer);
        w.write_u16(self.latch_addr);
        w.write_u8(self.latch_data);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.outer = r.read_u16()?;
        self.latch_addr = r.read_u16()?;
        self.latch_data = r.read_u8()?;
        Ok(())
    }
}
