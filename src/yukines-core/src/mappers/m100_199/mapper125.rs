//! Mapper 125 — LH32 (FDS conversion).
//!
//! `$6000` latches the
//! `$6000-$7FFF` PRG page, `$C000-$DFFF` is board RAM, and the fixed windows are
//! the last three 8 KiB ROM pages.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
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

/// Mapper 125.
pub struct Mapper125 {
    reg: u8,
    wram: Vec<u8>,
}

impl Mapper125 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper125 {
        Mapper125 {
            reg: 0,
            wram: vec![0u8; 8192],
        }
    }
}

impl Mapper for Mapper125 {
    crate::mappers::private_ram!(wram);

    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = 0;
    }

    // $6000-7FFF is PRG ROM, not WRAM
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.reg), 8192, addr) // setprg8(0x6000, reg)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr == 0x6000 {
            self.reg = value; // LH32Write
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xC000 {
            // ~3 / ~2 as uint8 bank numbers, wrapped by the PRG mask
            let bank = if addr < 0xA000 { 0xFC } else { 0xFD };
            return prg_page(cart, bank, 8192, addr);
        }
        if addr < 0xE000 {
            return self.wram[usize::from(addr & 0x1FFF)];
        }
        prg_page(cart, 0xFF, 8192, addr) // ~0
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xC000 {
            let bank = if addr < 0xA000 { 0xFC } else { 0xFD };
            return prg_page(cart, bank, 8192, addr);
        }
        if addr < 0xE000 {
            return self.wram[usize::from(addr & 0x1FFF)];
        }
        prg_page(cart, 0xFF, 8192, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0xC000..0xE000).contains(&addr) {
            self.wram[usize::from(addr & 0x1FFF)] = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr) // setchr8(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        r.read_into(&mut self.wram)?;
        Ok(())
    }
}
