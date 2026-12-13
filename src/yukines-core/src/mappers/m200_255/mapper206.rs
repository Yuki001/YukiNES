//! Mapper 206 — Namco 118 (no mirroring control, no IRQ).
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg8(cart: &CartData, bank: i32, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / 8192);
    let b = bank.rem_euclid(banks);
    cart.prg
        .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
        .copied()
        .unwrap_or(0)
}

/// Mapper 206.
pub struct Mapper206 {
    cmd: u8,
    dregs: [u8; 8],
}

impl Mapper206 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper206 {
        let mut board = Mapper206 {
            cmd: 0,
            dregs: [0; 8],
        };
        board.dregs[6] = 0;
        board.dregs[7] = 1;
        board
    }

    fn prg_bank(&self, addr: u16) -> i32 {
        if addr < 0xA000 {
            i32::from(self.dregs[6])
        } else if addr < 0xC000 {
            i32::from(self.dregs[7])
        } else if addr < 0xE000 {
            -2 // ~1
        } else {
            -1 // ~0
        }
    }
}

impl Mapper for Mapper206 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0x8001 {
            0x8000 => self.cmd = value & 0x07,
            _ => {
                let mut v = value;
                if self.cmd <= 0x05 {
                    v &= 0x3F;
                } else {
                    v &= 0x0F;
                }
                if self.cmd <= 0x01 {
                    v >>= 1;
                }
                self.dregs[usize::from(self.cmd & 0x07)] = v;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let banks1 = i32::max(1, cart.chr.len() as i32 / 1024);
        if addr < 0x0800 {
            let b = i32::from(self.dregs[0]).rem_euclid(banks2);
            return cart
                .chr
                .get((b * 2048) as usize | usize::from(addr & 0x7FF))
                .copied()
                .unwrap_or(0);
        }
        if addr < 0x1000 {
            let b = i32::from(self.dregs[1]).rem_euclid(banks2);
            return cart
                .chr
                .get((b * 2048) as usize | usize::from(addr & 0x7FF))
                .copied()
                .unwrap_or(0);
        }
        let idx = usize::from((addr - 0x1000) >> 10);
        let b = i32::from(self.dregs[2 + idx]).rem_euclid(banks1);
        cart.chr
            .get((b * 1024) as usize | usize::from(addr & 0x3FF))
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
        w.write_u8(self.cmd);
        w.write_bytes(&self.dregs);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.cmd = r.read_u8()?;
        r.read_into(&mut self.dregs)?;
        Ok(())
    }
}
