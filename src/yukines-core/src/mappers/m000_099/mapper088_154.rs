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
    has_wram: bool,
    is154: bool,
    reg: [u8; 8],
    mirror: u8,
    cmd: u8,
}

impl Mapper088 {
    /// Creates the board (`is154` selects the single-screen variant).
    pub fn new(is154: bool, cart: &mut CartData) -> Mapper088 {
        let board = Mapper088 {
            has_wram: cart.has_prg_ram(),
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

    fn chr_bank(&self, addr: u16) -> i32 {
        // PPU A12 drives CHR A16. R0/R1 select aligned 2 KiB pairs.
        let slot = usize::from((addr >> 10) & 7);
        if slot < 4 {
            i32::from(self.reg[slot / 2] & 0x3E) | (slot as i32 & 1)
        } else {
            i32::from((self.reg[slot - 2] & 0x3F) | 0x40)
        }
    }
}

impl Mapper for Mapper088 {
    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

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
        // The single-screen latch taps D6 independently of the N118.
        if self.is154 && addr >= 0x8000 {
            self.mirror = (value >> 6) & 1;
            self.update_mirror(cart);
        }
        match addr & 0xE001 {
            0x8000 => self.cmd = value & 7,
            0x8001 => self.reg[usize::from(self.cmd & 7)] = value,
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
