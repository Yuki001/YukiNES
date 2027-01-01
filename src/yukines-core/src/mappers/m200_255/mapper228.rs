//! Mapper 228 — Action 52 / Cheetahmen II.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

/// Mapper 228.
pub struct Mapper228 {
    mram: [u8; 4],
    areg: u16,
    vreg: u8,
}

impl Mapper228 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper228 {
        let board = Mapper228 {
            mram: [0; 4],
            areg: 0x8000,
            vreg: 0,
        };
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if ((self.areg >> 13) & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn chr_bank(&self, cart: &CartData) -> usize {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let bank = i32::from(self.vreg & 0x3) | ((i32::from(self.areg & 0xF)) << 2);
        (bank.rem_euclid(banks) * 8192) as usize
    }
}

impl Mapper for Mapper228 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    // M228Reset (also used as Power).
    fn reset(&mut self, cart: &mut CartData) {
        self.areg = 0x8000;
        self.vreg = 0;
        self.mram = [0; 4];
        self.update_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let mut page = i32::from((self.areg >> 7) & 0x3F);
        if (page & 0x30) == 0x30 {
            page -= 0x10;
        }
        let prgl = (page << 1) + i32::from(((self.areg >> 6) & 1) & ((self.areg >> 5) & 1));
        let prgh = prgl + i32::from(((self.areg >> 5) & 1) ^ 1);
        let page = if addr < 0xC000 { prgl } else { prgh };
        prg_page(cart, page, 16384, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let mut page = i32::from((self.areg >> 7) & 0x3F);
        if (page & 0x30) == 0x30 {
            page -= 0x10;
        }
        let prgl = (page << 1) + i32::from(((self.areg >> 6) & 1) & ((self.areg >> 5) & 1));
        let prgh = prgl + i32::from(((self.areg >> 5) & 1) ^ 1);
        let page = if addr < 0xC000 { prgl } else { prgh };
        prg_page(cart, page, 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.areg = addr;
        self.vreg = value;
        self.update_mirror(cart);
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x5000 {
            self.mram[usize::from(addr & 3)]
        } else {
            0xFF
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x5000 {
            self.mram[usize::from(addr & 3)] = value & 0x0F;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let index = self.chr_bank(cart) | usize::from(addr & 0x1FFF);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = self.chr_bank(cart) | usize::from(addr & 0x1FFF);
        if cart.chr_is_ram && index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.mram);
        w.write_u16(self.areg);
        w.write_u8(self.vreg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.mram)?;
        self.areg = r.read_u16()?;
        self.vreg = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
