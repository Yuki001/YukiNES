//! Mapper 213 — address-latched 32/16 KiB PRG board.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 213.
pub struct Mapper213 {
    addr: u16,
}

impl Mapper213 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper213 {
        Mapper213 { addr: 0 }
    }
}

impl Mapper for Mapper213 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        if (self.addr & 0x08) != 0 {
            let bank = i32::from((self.addr >> 1) & !1) | i32::from(self.addr & 1);
            return cart
                .prg
                .get((bank.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        cart.prg
            .get(
                ((i32::from(self.addr) >> 2).rem_euclid(banks32) * 32768) as usize
                    | usize::from(addr & 0x7FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        if (self.addr & 0x08) != 0 {
            let bank = i32::from((self.addr >> 1) & !1) | i32::from(self.addr & 1);
            return cart
                .prg
                .get((bank.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        cart.prg
            .get(
                ((i32::from(self.addr) >> 2).rem_euclid(banks32) * 32768) as usize
                    | usize::from(addr & 0x7FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        self.addr = addr;
        // sync(): setmirror(Latch_address & 0x02 ? MI_H : MI_V)
        cart.mirroring = if (addr & 0x02) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks8 = i32::max(1, cart.chr.len() as i32 / 8192);
        let bank = i32::from((self.addr >> 1) & !1) | i32::from(self.addr & 1);
        cart.chr
            .get((bank.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF))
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
        w.write_u16(self.addr);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        Ok(())
    }
}
