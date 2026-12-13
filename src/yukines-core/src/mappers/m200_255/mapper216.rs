//! Mapper 216 — "Bonza" / RacerMate Challenge II.
//!
//! Both register files
//! come from the write ADDRESS, not the data byte: A0 selects the 32 KiB PRG page
//! and A1-A3 the 8 KiB CHR page. `$5000` returns a stubbed SIM-card value.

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

/// Mapper 216.
pub struct Mapper216 {
    prg_reg: u8,
    chr_reg: u8,
}

impl Mapper216 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper216 {
        Mapper216 {
            prg_reg: 0,
            chr_reg: 0,
        }
    }
}

impl Mapper for Mapper216 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // no WRAM on this board
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF // open bus
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // setprg32
        prg_page(cart, i32::from(self.prg_reg), 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.prg_reg), 32768, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        // register data is taken from the address, not the value
        self.prg_reg = (addr & 1) as u8;
        self.chr_reg = ((addr & 0x0E) >> 1) as u8;
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr == 0x5000 {
            0 // SIM card stub read
        } else {
            0xFF
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(chr_reg)
        chr_page(cart, i32::from(self.chr_reg), 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let index = (i32::from(self.chr_reg).rem_euclid(banks) * 8192) as usize
            | usize::from(addr & 0x1FFF);
        write_chr(cart, index, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.prg_reg);
        w.write_u8(self.chr_reg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.prg_reg = r.read_u8()?;
        self.chr_reg = r.read_u8()?;
        Ok(())
    }
}
