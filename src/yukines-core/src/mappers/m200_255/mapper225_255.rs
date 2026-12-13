//! Mappers 225 / 255 — PCB-018 discrete multigame cart (110-in-1).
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

/// Mappers 225 and 255.
pub struct Mapper225 {
    extra_ram: [u8; 4],
    prg: u8,
    chr: u8,
    mode: u8,
    mirr: u8,
    is255: bool,
}

impl Mapper225 {
    /// Creates the board (`is255` selects the mapper 255 CHR latch formula).
    pub fn new(is255: bool, cart: &mut CartData) -> Mapper225 {
        let board = Mapper225 {
            extra_ram: [0; 4],
            prg: 0,
            chr: 0,
            mode: 0,
            mirr: 0,
            is255,
        };
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.mirr & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    /// M225Reset: clears prg/mode, keeps chr/mirr.
    fn console_reset(&mut self, cart: &mut CartData) {
        self.prg = 0;
        self.mode = 0;
        self.update_mirror(cart);
    }

    fn chr_offset(&self, cart: &CartData, addr: u16) -> usize {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        (i32::from(self.chr).rem_euclid(banks) * 8192) as usize | usize::from(addr & 0x1FFF)
    }
}

impl Mapper for Mapper225 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.is255, cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.console_reset(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let page = if self.mode != 0 {
            i32::from(self.prg) * 2 + i32::from((addr >> 13) & 1)
        } else {
            (i32::from(self.prg) >> 1) * 4 + i32::from((addr >> 13) & 3)
        };
        prg_page(cart, page, 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let page = if self.mode != 0 {
            i32::from(self.prg) * 2 + i32::from((addr >> 13) & 1)
        } else {
            (i32::from(self.prg) >> 1) * 4 + i32::from((addr >> 13) & 3)
        };
        prg_page(cart, page, 8192, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let bank = u8::from(((addr >> 14) & 1) != 0);
        self.mirr = ((addr >> 13) & 1) as u8;
        self.mode = ((addr >> 12) & 1) as u8;
        self.chr = if self.is255 {
            (value & 0x03) | ((addr & 0x3C) as u8) | (bank << 6)
        } else {
            ((addr & 0x3F) as u8) | (bank << 6)
        };
        self.prg = (((addr >> 6) & 0x3F) as u8) | (bank << 6);
        self.update_mirror(cart);
    }

    // $5000-$5FFF: extra nibble RAM, only when A11 set (M225LoRead/M225LoWrite).
    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x5000 && (addr & 0x800) != 0 {
            self.extra_ram[usize::from(addr & 3)]
        } else {
            0xFF
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x5000 && (addr & 0x800) != 0 {
            self.extra_ram[usize::from(addr & 3)] = value & 0x0F;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let index = self.chr_offset(cart, addr);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = self.chr_offset(cart, addr);
        if cart.chr_is_ram && index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.extra_ram);
        w.write_u8(self.prg);
        w.write_u8(self.chr);
        w.write_u8(self.mode);
        w.write_u8(self.mirr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.extra_ram)?;
        self.prg = r.read_u8()?;
        self.chr = r.read_u8()?;
        self.mode = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
