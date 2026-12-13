//! Mapper 32 — IREM G-101.
//!
//! Submapper 1
//! (Major League) hardwires single-screen mirroring and disables PRG swap.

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

/// Mapper 32.
pub struct Mapper032 {
    preg: [u8; 2],
    creg: [u8; 8],
    mirr: u8,
    major_league: bool,
}

impl Mapper032 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper032 {
        let board = Mapper032 {
            preg: [0; 2],
            creg: [0; 8],
            mirr: 0,
            major_league: cart.submapper == 1,
        };
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        if self.major_league {
            cart.mirroring = Mirroring::SingleLow; // hardwired
            return;
        }
        cart.mirroring = if (self.mirr & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn prg_bank(&self, addr: u16) -> i32 {
        // submapper 1 (Major League) hardwires PRG swap off
        let swap = !self.major_league && (self.mirr & 2) != 0;
        if !swap {
            if addr < 0xA000 {
                i32::from(self.preg[0])
            } else if addr < 0xC000 {
                i32::from(self.preg[1])
            } else if addr < 0xE000 {
                -2
            } else {
                -1
            }
        } else if addr < 0xA000 {
            -2 // $8000 shows ~1
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[0]) // $C000 shows preg[0]
        } else {
            -1
        }
    }
}

impl Mapper for Mapper032 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x8000..=0x8FFF).contains(&addr) {
            self.preg[0] = value;
        } else if (0x9000..=0x9FFF).contains(&addr) {
            self.mirr = value;
            self.update_mirror(cart);
        } else if (0xA000..=0xAFFF).contains(&addr) {
            self.preg[1] = value;
        } else if (0xB000..=0xBFFF).contains(&addr) {
            self.creg[usize::from(addr & 7)] = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = i32::from(self.creg[usize::from(addr >> 10)]).rem_euclid(banks);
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
        w.write_u8(self.preg[0]);
        w.write_u8(self.preg[1]);
        w.write_bytes(&self.creg);
        w.write_u8(self.mirr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.preg[0] = r.read_u8()?;
        self.preg[1] = r.read_u8()?;
        r.read_into(&mut self.creg)?;
        self.mirr = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
