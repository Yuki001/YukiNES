//! Mapper 246 — Fong Shen Bang.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn write_chr_page(cart: &mut CartData, page: i32, size: usize, addr: u16, value: u8) {
    if !cart.chr_is_ram {
        return;
    }
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    if index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 246.
pub struct Mapper246 {
    regs: [u8; 8],
    wram: Vec<u8>,
}

impl Mapper246 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper246 {
        Mapper246 {
            regs: [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0],
            wram: vec![0u8; 8192],
        }
    }
}

impl Mapper for Mapper246 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x6800 {
            return self.wram[usize::from(addr & 0x1FFF)];
        }
        0xFF
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6800 {
            self.regs[usize::from(addr & 7)] = value;
        } else {
            self.wram[usize::from(addr & 0x1FFF)] = value;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.regs[0]),
            a if a < 0xC000 => i32::from(self.regs[1]),
            a if a < 0xE000 => i32::from(self.regs[2]),
            _ => i32::from(self.regs[3]),
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.regs[0]),
            a if a < 0xC000 => i32::from(self.regs[1]),
            a if a < 0xE000 => i32::from(self.regs[2]),
            _ => i32::from(self.regs[3]),
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let bank = (addr >> 11) as usize;
        let v =
            (i32::from(self.regs[4 + bank]).rem_euclid(banks2)) * 2 + i32::from((addr >> 10) & 1);
        let index = (v * 1024) as usize | usize::from(addr & 0x3FF);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr_page(cart, 0, 8192, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        r.read_into(&mut self.wram)?;
        Ok(())
    }
}
