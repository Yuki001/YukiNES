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
    has_wram: bool,
    preg: [u8; 3],
    creg: [u8; 2],
    mode: u8,
}

impl MapperVrc1 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> MapperVrc1 {
        let board = MapperVrc1 {
            has_wram: cart.has_prg_ram(),
            preg: [0; 3],
            creg: [0; 2],
            mode: 0,
        };
        board.update_all(cart);
        board
    }

    fn update_all(&self, cart: &mut CartData) {
        if cart.mirroring.is_four_screen() {
            return;
        }
        cart.mirroring = if (self.mode & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn chr_bank(&self, addr: u16) -> i32 {
        let slot = usize::from((addr >> 12) & 1);
        let high = (self.mode >> (slot + 1)) & 1;
        i32::from(self.creg[slot] | (high << 4))
    }
}

impl Mapper for MapperVrc1 {
    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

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
        cart.read_chr_bank(self.chr_bank(addr), 4096, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        cart.write_chr_bank(self.chr_bank(addr), 4096, usize::from(addr), value);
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
