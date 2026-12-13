//! Mapper 53 — SuperVision (Sachen / Thin Chen).
//!
//! `$6000-$7FFF`
//! holds the 8 KiB mode/outer bank, `$8000-$FFFF` the 16 KiB page select; reads
//! from `$6000` and below expose the last 8 KiB page.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 53.
pub struct Mapper053 {
    cmd0: u8,
    cmd1: u8,
}

impl Mapper053 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper053 {
        Mapper053 { cmd0: 0, cmd1: 0 }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        // setmirror(((cmd0 & 0x20) >> 5) ^ 1): bit=0 -> vertical
        cart.mirroring = if ((self.cmd0 & 0x20) >> 5) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper053 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
        self.update_mirror(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = ((i32::from(self.cmd0 & 0xF) << 4) | 0xF) + 4;
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        if (self.cmd0 & 0x10) != 0 {
            let base = (i32::from(self.cmd0 & 0xF) << 3) | i32::from(self.cmd1 & 7);
            if addr < 0xC000 {
                return prg_page(cart, base + 2, 16384, addr);
            }
            let base = (i32::from(self.cmd0 & 0xF) << 3) | 7;
            return prg_page(cart, base + 2, 16384, addr);
        }
        // otherwise the first 32KB bank (bank 0)
        prg_page(cart, 0, 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        if (self.cmd0 & 0x10) != 0 {
            let base = (i32::from(self.cmd0 & 0xF) << 3) | i32::from(self.cmd1 & 7);
            if addr < 0xC000 {
                return prg_page(cart, base + 2, 16384, addr);
            }
            let base = (i32::from(self.cmd0 & 0xF) << 3) | 7;
            return prg_page(cart, base + 2, 16384, addr);
        }
        prg_page(cart, 0, 32768, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.cmd1 = value;
        }
        // writes >= $8000 re-sync mirroring
        self.update_mirror(cart);
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (self.cmd0 & 0x10) == 0 {
            self.cmd0 = value;
        }
        self.update_mirror(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.cmd0);
        w.write_u8(self.cmd1);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.cmd0 = r.read_u8()?;
        self.cmd1 = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
