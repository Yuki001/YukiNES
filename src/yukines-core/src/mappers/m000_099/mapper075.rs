//! Mapper 75 — Konami VRC1.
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

/// Mapper 75.
pub struct MapperVrc1 {
    preg: [u8; 3],
    creg: [u8; 2],
    mode: u8,
}

impl MapperVrc1 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> MapperVrc1 {
        let board = MapperVrc1 {
            preg: [0; 3],
            creg: [0; 2],
            mode: 0,
        };
        board.update_all(cart);
        board
    }

    fn update_all(&self, cart: &mut CartData) {
        cart.mirroring = if (self.mode & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for MapperVrc1 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            banks - 1
        };
        prg8(cart, bank, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            banks - 1
        };
        prg8(cart, bank, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF000 {
            0x8000 => self.preg[0] = value,
            0x9000 => {
                self.mode = value;
                self.update_all(cart);
            }
            0xA000 => self.preg[1] = value,
            0xC000 => self.preg[2] = value,
            0xE000 => self.creg[0] = value & 0xF,
            0xF000 => self.creg[1] = value & 0xF,
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = if addr < 0x1000 {
            i32::from(self.creg[0] | ((self.mode & 2) << 3))
        } else {
            i32::from(self.creg[1] | ((self.mode & 4) << 2))
        };
        let b = bank.rem_euclid(banks);
        cart.chr
            .get((b * 4096) as usize | usize::from(addr & 0xFFF))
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
        w.write_u8(self.mode);
        w.write_bytes(&self.creg);
        w.write_bytes(&self.preg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mode = r.read_u8()?;
        r.read_into(&mut self.creg)?;
        r.read_into(&mut self.preg)?;
        self.update_all(cart);
        Ok(())
    }
}
