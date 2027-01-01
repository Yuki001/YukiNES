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
    has_wram: bool,
    cmd: u8,
    dregs: [u8; 8],
}

impl Mapper206 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper206 {
        let mut board = Mapper206 {
            has_wram: cart.has_prg_ram(),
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

    fn chr_bank(&self, addr: u16) -> i32 {
        let slot = usize::from((addr >> 10) & 7);
        if slot < 4 {
            i32::from(self.dregs[slot / 2]) * 2 + (slot as i32 & 1)
        } else {
            i32::from(self.dregs[slot - 2])
        }
    }
}

impl Mapper for Mapper206 {
    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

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
        match addr & 0xE001 {
            0x8000 => self.cmd = value & 0x07,
            0x8001 => {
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
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(self.chr_bank(addr), 1024, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        cart.write_chr_bank(self.chr_bank(addr), 1024, usize::from(addr), value);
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
