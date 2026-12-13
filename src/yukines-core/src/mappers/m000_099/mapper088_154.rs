//! Mappers 88 (Namco 118 variant) and 154 (single-screen variant).
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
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

/// Mappers 88 and 154.
pub struct Mapper088 {
    is154: bool,
    reg: [u8; 8],
    mirror: u8,
    cmd: u8,
}

impl Mapper088 {
    /// Creates the board (`is154` selects the single-screen variant).
    pub fn new(is154: bool, cart: &mut CartData) -> Mapper088 {
        let board = Mapper088 {
            is154,
            reg: [0; 8],
            mirror: 0,
            cmd: 0,
        };
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        if self.is154 {
            cart.mirroring = if (self.mirror & 1) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
        }
    }

    fn prg_bank(&self, addr: u16) -> i32 {
        if addr < 0xA000 {
            i32::from(self.reg[6])
        } else if addr < 0xC000 {
            i32::from(self.reg[7])
        } else if addr < 0xE000 {
            -2 // ~1 -> second-to-last
        } else {
            -1 // ~0 -> last
        }
    }
}

impl Mapper for Mapper088 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.is154, cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0x8001 {
            0x8000 => {
                self.cmd = value & 7;
                self.mirror = value >> 6;
                self.update_mirror(cart);
            }
            _ => self.reg[usize::from(self.cmd & 7)] = value,
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let banks1 = i32::max(1, cart.chr.len() as i32 / 1024);
        if addr < 0x0800 {
            let b = (i32::from(self.reg[0] >> 1)).rem_euclid(banks2);
            return cart
                .chr
                .get((b * 2048) as usize | usize::from(addr & 0x7FF))
                .copied()
                .unwrap_or(0);
        }
        if addr < 0x1000 {
            let b = (i32::from(self.reg[1] >> 1)).rem_euclid(banks2);
            return cart
                .chr
                .get((b * 2048) as usize | usize::from(addr & 0x7FF))
                .copied()
                .unwrap_or(0);
        }
        let idx = usize::from((addr - 0x1000) >> 10);
        let b = i32::from(self.reg[2 + idx] | 0x40).rem_euclid(banks1);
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
        w.write_u8(self.mirror);
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.cmd = r.read_u8()?;
        self.mirror = r.read_u8()?;
        r.read_into(&mut self.reg)?;
        self.update_mirror(cart);
        Ok(())
    }
}
